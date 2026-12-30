// The frame of every page: brand and navigation in the title bar, bandwidth of the day below.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useLivePoll } from "../../glance/live";
import { systemNow, type SystemNow } from "../api";
import { fmtBytes, fmtDate, fmtDateTime, fmtTime, sameDay } from "../parts/fmt";
import { useDay } from "./data";
import { Arrow, Eyes } from "./Instruments";
import { goLive, useReplay } from "./replay";
import "./theme.css";
import "./deck.css";

/** The window has no frame of its own where the title bar is drawn here (Windows) */
function useFrameless() {
  const [v, set] = useState<{ on: boolean; max: boolean }>({ on: false, max: false });
  useEffect(() => {
    let off: (() => void) | undefined, gone = false;
    try {
      const w = getCurrentWindow();
      const look = () => Promise.all([w.isDecorated(), w.isMaximized()]).then(([d, max]) => !gone && set({ on: !d, max }), () => {});
      look();
      w.onResized(look).then((f) => (gone ? f() : (off = f)), () => {});
    } catch {
      /* not in the app */
    }
    return () => {
      gone = true;
      off?.();
    };
  }, []);
  return v;
}

export function DeckTop<T extends string>({ items, tab, onTab, settingsOpen, onSettings, children }: { items: { id: T; label: string; what: string }[]; tab: T | null; onTab: (id: T) => void; settingsOpen: boolean; onSettings?: () => void; children?: ReactNode }) {
  const win = useFrameless();
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const d = items[+e.key - 1];
      if (d) {
        e.preventDefault();
        onTab(d.id);
      }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [items, onTab]);
  const act = (f: "minimize" | "toggleMaximize" | "close") => () => void getCurrentWindow()[f]().catch(() => {});
  return (
    <header className="dk-top" data-tauri-drag-region>
      <span className="dk-brand">
        <Eyes />
        TRINETRA
      </span>
      <nav className="dk-nav" aria-label="Trinetra" data-tauri-drag-region>
        {items.map((d, i) => (
          <button key={d.id} aria-current={tab === d.id ? "page" : undefined} onClick={() => onTab(d.id)} title={`${d.what} (Ctrl+${i + 1})`}>
            {d.label.toUpperCase()}
          </button>
        ))}
      </nav>
      <span className="dk-right">
        {children}
        {onSettings && <button className="dk-gear" onClick={onSettings} aria-label="Settings" aria-current={settingsOpen || undefined} title="Settings">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" aria-hidden="true">
            <path d="M10.3 2.5h3.4l.6 2.7 1.9.8 2.4-1.5 2.4 2.4-1.5 2.4.8 1.9 2.7.6v3.4l-2.7.6-.8 1.9 1.5 2.4-2.4 2.4-2.4-1.5-1.9.8-.6 2.7h-3.4l-.6-2.7-1.9-.8-2.4 1.5-2.4-2.4 1.5-2.4-.8-1.9-2.7-.6v-3.4l2.7-.6.8-1.9-1.5-2.4 2.4-2.4 2.4 1.5 1.9-.8z" transform="translate(12 12) scale(.86) translate(-12 -13.5)" />
            <circle cx="12" cy="12" r="2.8" />
          </svg>
        </button>}
        {win.on && (
          <span className="dk-win">
            <button onClick={act("minimize")} aria-label="Minimize" title="Minimize">
              <svg viewBox="0 0 20 20" stroke="currentColor" strokeWidth="2"><path d="M2 10h16" /></svg>
            </button>
            <button onClick={act("toggleMaximize")} aria-label={win.max ? "Restore" : "Maximize"} title={win.max ? "Restore" : "Maximize"}>
              <svg viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="2">{win.max ? <path d="M3 7h10v10H3zM7 7V3h10v10h-4" /> : <path d="M3 3h14v14H3z" />}</svg>
            </button>
            <button onClick={act("close")} aria-label="Close" title="Close: monitoring goes on in the tray">
              <svg viewBox="0 0 20 20" stroke="currentColor" strokeWidth="2"><path d="M3 3l14 14M17 3 3 17" /></svg>
            </button>
          </span>
        )}
      </span>
    </header>
  );
}

function Clock() {
  const [t, setT] = useState(Date.now);
  useEffect(() => {
    let id: ReturnType<typeof setTimeout>;
    const tick = () => {
      if (document.visibilityState === "visible") setT(Date.now());
      id = setTimeout(tick, 1000 - (Date.now() % 1000) + 5);
    };
    tick();
    return () => clearTimeout(id);
  }, []);
  return <>{fmtTime(t, true)}</>;
}

const STATE = { degraded: "incomplete", off: "off", unavailable: "not available", ok: "" };

export function DeckFoot({ onUsage, paused, onResume }: { onUsage: () => void; paused?: boolean; onResume?: () => void }) {
  const { at } = useReplay();
  const { report, error } = useDay();
  const health = useLivePoll(() => systemNow(Number.MAX_SAFE_INTEGER / 2), [], 15_000);
  const [open, setOpen] = useState(false);
  // "off" is the user's own choice, not a fault; a collector that has just started isn't one either:
  // it is a fault when two readings in a row say so
  const before = useRef<{ at: number | undefined; ids: Set<string>; bad: SystemNow["collectors"] }>({ at: undefined, ids: new Set(), bad: [] });
  if (health.value && health.value.nowMs !== before.current.at) {
    const faulty = health.value.collectors.filter((c) => c.state !== "ok" && c.state !== "off");
    before.current = { at: health.value.nowMs, ids: new Set(faulty.map((c) => c.id)), bad: faulty.filter((c) => before.current.ids.has(c.id)) };
  }
  const bad = before.current.bad;
  const t = report?.total;
  const today = at == null || sameDay(at, Date.now());
  const measured = t && (t.measuredSecs > 0 || t.rx + t.tx + t.recRx + t.recTx > 0);
  return (
    <footer className="dk-foot">
      <button onClick={onUsage} title="Data used: by the hour, day, month and program">
        {today ? "Today" : fmtDate(at)}
      </button>
      <i className="dk-sep" />
      <span className="in" title={`Received, by the network adapters' own counters${error ? `. ${error}` : ""}`}>
        <Arrow dir="in" />
        {measured ? fmtBytes(t.rx + t.recRx) : "–"}
      </span>
      <i className="dk-sep" />
      <span className="out" title="Sent, by the network adapters' own counters">
        <Arrow dir="out" />
        {measured ? fmtBytes(t.tx + t.recTx) : "–"}
      </span>
      <span className="grow" />
      {paused && (
        <button className="replay" onClick={onResume} title="Packets aren't recorded while monitoring is paused. Click to resume">
          Network paused · Resume
        </button>
      )}
      {at != null && (
        <button className="replay" onClick={goLive} title="Every page shows this moment. Click to return to live">
          Replaying {fmtDateTime(at, true)} · back to live
        </button>
      )}
      <button className={bad.length || health.error ? "bad" : undefined} onClick={() => setOpen(!open)} aria-expanded={open} title="What is being collected, and how it is going">
        {bad.length || health.error ? `Local collectors: ${bad.length || "no"} ${health.error ? "answer" : bad.length === 1 ? "needs attention" : "need attention"}` : "Local collectors"} · <Clock />
      </button>
      {open && (
        <div className="dk-panel dk-health" role="dialog" aria-label="Collectors">
          <h2 className="dk-title">Local collectors</h2>
          <ul>
            {health.value?.collectors.map((c) => (
              <li key={c.id} data-state={c.state}>
                <b>{c.name}</b> {c.state === "ok" ? "working" : STATE[c.state]}
                {c.error && <p>{c.error}</p>}
                {c.fix && <p className="dk-dim">{c.fix}</p>}
              </li>
            ))}
            {health.error && <li>{health.error}</li>}
          </ul>
          <button className="dk-link" onClick={() => setOpen(false)}>Close</button>
        </div>
      )}
    </footer>
  );
}
