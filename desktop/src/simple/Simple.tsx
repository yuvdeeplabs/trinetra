// The simplified Trinetra shell (AI builds): three destinations (Monitor, History, Explore) and
// Settings behind a gear. Monitor is the home: pick a resource, see it. History is everything over
// hours to days. Explore holds the visual views (Bindu, Metro, River, Mosaic, Instruments) and the
// deeper tools, which Monitor also opens in context ("Connections →", "Agent runs →").
// App.tsx composes these parts with its page stack; the default export is the fixtures harness.
import { useEffect, useState, type ReactNode } from "react";
import { useLive, type LiveState } from "../live/useLive";
import { CockpitBoard, useConditions } from "../live/Instruments";
import LongRange, { DETAIL_MAX } from "../pulse/LongRange";
import Customize from "../live/Customize";
import { glanceWindows, setOverlay, type GlanceWindows } from "../live/api";
import { setWidget } from "../glance/platform";
import { aiSetEnabled, aiStatus, type AiStatus } from "../ai/aiApi";
import { deleteHistory } from "../api";
import Monitor, { type NetMode, type ResId } from "./Monitor";
import "../live/live.css";
import "../live/cockpit.css";
import "../pulse/pulse.css";
import "./simple.css";

export type Tab = "monitor" | "timeline" | "explore";
export const TABS: { id: Tab; label: string }[] = [
  { id: "monitor", label: "Monitor" },
  { id: "timeline", label: "History" },
  { id: "explore", label: "Explore" },
];

export interface Experience {
  /** the app section it opens */
  id: string;
  name: string;
  what: string;
  glyph: string;
  tint: string;
}

export const VIEWS: Experience[] = [
  { id: "bindu", name: "Bindu", what: "Your apps and everything they talk to, as one living eye.", glyph: "M2 12c4-6.5 16-6.5 20 0-4 6.5-16 6.5-20 0zM12 8.5c1.2 1 1.2 6 0 7-1.2-1-1.2-6 0-7z", tint: "#d6b04c" },
  { id: "metro", name: "Metro", what: "Your network as a transit map: apps, services and the lines between them.", glyph: "M5 6a2 2 0 1 0 0 .1M19 18a2 2 0 1 0 0 .1M5 6h7l4 12h3M12 6v12", tint: "#5fb4d9" },
  { id: "river", name: "River", what: "Traffic flowing past, one lane per app.", glyph: "M3 8c3-3 6 3 9 0s6 3 9 0M3 16c3-3 6 3 9 0s6 3 9 0", tint: "#62c4a8" },
  { id: "mosaic", name: "Mosaic", what: "Who holds your CPU, memory and graphics, drawn by area.", glyph: "M3 3h10v11H3zM15 3h6v6h-6zM15 11h6v10h-6zM3 16h10v5H3z", tint: "#a48cf0" },
  { id: "instruments", name: "Instruments", what: "Gauges and warning lights, cockpit style.", glyph: "M4 15a8 8 0 0 1 16 0M12 15l4-5M3 19h18", tint: "#e0a072" },
];
export const TOOLS: Experience[] = [
  { id: "connections", name: "Connections", what: "Every app, service and country your computer reached.", glyph: "M4 6h16M4 12h16M4 18h10", tint: "" },
  { id: "traces", name: "Agent runs", what: "Each AI agent task, step by step, on one timeline.", glyph: "M4 5h9M7 9h10M10 13h6M8 17h12M4 5v14", tint: "" },
  { id: "ai", name: "AI details", what: "AI services reached, models in use, and how each value is known.", glyph: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z", tint: "" },
  { id: "atlas", name: "Address lookup", what: "Who owns an address or domain, and where it is registered.", glyph: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18", tint: "" },
  { id: "lab", name: "Packet inspector", what: "Real packet headers, decoded, for one app or address.", glyph: "M9 3h6M10 3v6l-5 10a1 1 0 0 0 1 2h12a1 1 0 0 0 1-2l-5-10V3", tint: "" },
];
/** Page names for the back link */
export const PAGE_NAMES: Record<string, string> = Object.fromEntries([...VIEWS, ...TOOLS].map((x) => [x.id, x.name]));

export const Glyph = ({ d, size = 22 }: { d: string; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);

const GEAR = "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z";

export function TopBar({ tab, onTab, paused, onResume, onSettings }: { tab: Tab | null; onTab: (t: Tab) => void; paused: boolean; onResume: () => void; onSettings: () => void }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const i = ["1", "2", "3"].indexOf(e.key);
      if (i >= 0) {
        e.preventDefault();
        onTab(TABS[i].id);
      }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onTab]);
  return (
    <header className="sm-top">
      <span className="sm-brand">
        <Glyph d="M2 12c4-6.5 16-6.5 20 0-4 6.5-16 6.5-20 0zM12 8.5c1.2 1 1.2 6 0 7-1.2-1-1.2-6 0-7z" size={18} />
        Trinetra
      </span>
      <nav className="sm-tabs" aria-label="Trinetra">
        {TABS.map((t, i) => (
          <button key={t.id} aria-current={tab === t.id ? "page" : undefined} className={tab === t.id ? "on" : ""} onClick={() => onTab(t.id)} title={`${t.label} (Ctrl+${i + 1})`}>
            {t.label}
          </button>
        ))}
      </nav>
      <span className="sm-right">
        {paused && (
          <button className="sm-paused" onClick={onResume} title="Network monitoring is paused. Click to resume.">
            Network paused · Resume
          </button>
        )}
        <button className="sm-gear" onClick={onSettings} aria-label="Settings" title="Settings">
          <Glyph d={GEAR} size={19} />
        </button>
      </span>
    </header>
  );
}

export function Explore({ onOpen }: { onOpen: (id: string) => void }) {
  return (
    <div className="sm-explore">
      <h1 className="sr-only" tabIndex={-1}>
        Explore
      </h1>
      <section>
        <h2 className="sm-h">Views</h2>
        <div className="sm-cards">
          {VIEWS.map((v) => (
            <button key={v.id} className="sm-card" onClick={() => onOpen(v.id)} style={{ "--tint": v.tint } as React.CSSProperties}>
              <span className="sm-cart">
                <Glyph d={v.glyph} size={40} />
              </span>
              <span className="sm-cname">{v.name}</span>
              <span className="sm-cwhat">{v.what}</span>
            </button>
          ))}
        </div>
      </section>
      <section>
        <h2 className="sm-h">Tools</h2>
        <div className="sm-tools">
          {TOOLS.map((v) => (
            <button key={v.id} className="sm-tool" onClick={() => onOpen(v.id)}>
              <Glyph d={v.glyph} />
              <span>
                <span className="sm-cname">{v.name}</span>
                <span className="sm-cwhat">{v.what}</span>
              </span>
            </button>
          ))}
        </div>
      </section>
    </div>
  );
}

const DAY = 86_400_000;
const RANGES: [string, number][] = [
  ["24 hours", DAY],
  ["7 days", 7 * DAY],
  ["14 days", 14 * DAY],
];

/** History: the long-range timeline; a range of 6 hours or less opens the detailed timeline */
export function Timeline({ onDetail, onUsage }: { onDetail: (r: { from: number; to: number }) => void; onUsage: () => void }) {
  const [span, setSpan] = useState(DAY);
  const [win, setWin] = useState(() => ({ from: Date.now() - DAY, to: Date.now() }));
  const pick = (ms: number) => {
    setSpan(ms);
    setWin({ from: Date.now() - ms, to: Date.now() });
  };
  const zoom = (w: { from: number; to: number }) => (w.to - w.from <= DETAIL_MAX ? onDetail(w) : setWin(w));
  const whole = win.to - win.from === span;
  return (
    <div className="sm-history">
      <h1 className="sr-only" tabIndex={-1}>
        History
      </h1>
      <div className="sm-hbar">
        <p className="sm-muted">Everything this computer did, on one timeline. Brighter means busier. Drag across a stretch to look closer.</p>
        <div className="sm-seg" role="group" aria-label="Range">
          {RANGES.map(([t, ms]) => (
            <button key={t} aria-pressed={span === ms && whole} onClick={() => pick(ms)}>
              {t}
            </button>
          ))}
        </div>
      </div>
      <LongRange win={win} onRange={zoom} plain />
      <nav className="sm-more" aria-label="More history">
        <button className="sm-link" onClick={() => onDetail({ from: Date.now() - 3_600_000, to: Date.now() })}>
          Last hour in detail →
        </button>
        <button className="sm-link" onClick={onUsage}>
          Data used by each app →
        </button>
      </nav>
    </div>
  );
}

/** The Instruments view: gauges, tapes and warning lights from the same live feed */
export function InstrumentsPage({ s, appName, onApp }: { s: LiveState; appName: (id: string) => string; onApp?: (id: string) => void }) {
  const list = useConditions(s);
  return (
    <div className="sm-instruments">
      <h1 className="sr-only" tabIndex={-1}>
        Instruments
      </h1>
      {s.live ? <CockpitBoard s={s} list={list} appName={appName} onApp={onApp} /> : <p className="sm-muted">Starting…</p>}
    </div>
  );
}

function Toggle({ label, hint, on, set, disabled }: { label: string; hint?: ReactNode; on: boolean; set: (v: boolean) => void; disabled?: boolean }) {
  return (
    <label className={"sm-row" + (disabled ? " off" : "")}>
      <span>
        <span className="sm-rowl">{label}</span>
        {hint && <span className="sm-rowh">{hint}</span>}
      </span>
      <input type="checkbox" role="switch" checked={on} disabled={disabled} onChange={(e) => set(e.target.checked)} />
    </label>
  );
}

/** Settings drawer; every switch calls the real setting. `open` shows a page (history, about). */
export function Settings({ onClose, paused, setPaused, live, open }: { onClose: () => void; paused: boolean | null; setPaused: (v: boolean) => void; live?: LiveState; open: (section: "history" | "about") => void }) {
  const [ai, setAi] = useState<AiStatus | null>(null);
  const [win, setWin] = useState<GlanceWindows | null>(null);
  const [more, setMore] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [msg, setMsg] = useState<string | null>(null);
  const refresh = () => glanceWindows().then(setWin).catch(() => setWin(null));
  useEffect(() => {
    aiStatus().then(setAi).catch(() => setAi(null));
    refresh();
  }, []);
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
  const fail = (what: string) => (e: unknown) => setMsg(`${what} failed: ${String(e)}`);
  return (
    <div className="sm-scrim" onClick={onClose}>
      <aside className="sm-settings" role="dialog" aria-modal="true" aria-label="Settings" onClick={(e) => e.stopPropagation()}>
        {more ? (
          <Customize onClose={() => setMore(false)} live={live} />
        ) : (
          <>
            <header>
              <h2>Settings</h2>
              <button className="sm-x" onClick={onClose} aria-label="Close settings" autoFocus>
                ×
              </button>
            </header>
            <h3>Monitoring</h3>
            <Toggle label="Pause network monitoring" hint="CPU, memory and graphics keep being monitored." on={!!paused} disabled={paused == null} set={setPaused} />
            <Toggle
              label="Track AI agents and model calls"
              hint={ai?.restartNeeded ? "Takes effect when Trinetra restarts." : "Off by default. Adds agent tasks and model calls. Nothing leaves this computer."}
              on={!!ai?.enabled}
              disabled={!ai?.built}
              set={(v) => aiSetEnabled(v, ai?.cloudAnswers ?? false).then(setAi, fail("Changing AI tracking"))}
            />
            <h3>On your desktop</h3>
            <Toggle label="Desktop widget" hint="A small always-on-top summary you can place anywhere." on={!!win?.widget} disabled={!win} set={(v) => setWidget(v).then(refresh, fail("The widget"))} />
            {win?.liveWindows && (
              <Toggle label="In-game overlay" hint={`One line of CPU, graphics and network over games. ${win.overlayHotkey.replace("CommandOrControl", "Ctrl").replace(/\+/g, "+")} shows or hides it.`} on={win.overlay} set={(v) => setOverlay(v).then(refresh, fail("The overlay"))} />
            )}
            <button className="sm-link sm-pad" onClick={() => setMore(true)}>
              Widget and overlay options →
            </button>
            <h3>History and privacy</h3>
            <div className="sm-row static">
              <span>
                <span className="sm-rowl">Saved only on this computer</span>
                <span className="sm-rowh">Resources for 14 days; network use by app and service.</span>
              </span>
              {confirm ? (
                <span className="sm-confirm">
                  <button className="sm-btn danger" onClick={() => deleteHistory().then(() => (setConfirm(false), setMsg("History deleted.")), fail("Deleting history"))}>
                    Delete all
                  </button>
                  <button className="sm-btn" onClick={() => setConfirm(false)}>
                    Cancel
                  </button>
                </span>
              ) : (
                <button className="sm-btn" onClick={() => setConfirm(true)}>
                  Delete history…
                </button>
              )}
            </div>
            <button className="sm-link sm-pad" onClick={() => open("history")}>
              Data used by each app →
            </button>
            {msg && (
              <p className="sm-msg" role="status">
                {msg}
              </p>
            )}
            <p className="sm-about">
              <button className="sm-link" onClick={() => open("about")}>
                About Trinetra
              </button>{" "}
              · No account, no cloud, no telemetry.
            </p>
          </>
        )}
      </aside>
    </div>
  );
}

/** Fixtures harness: the shell with the pages that have fixtures */
export default function Simple({ appName, render }: { appName: (id: string) => string; render: (id: string) => ReactNode }) {
  const [tab, setTab] = useState<Tab>("monitor");
  const [sel, setSel] = useState<ResId>("cpu");
  const [open, setOpen] = useState<string | null>(null);
  const [settings, setSettings] = useState(false);
  const [paused, setPausedState] = useState(false);
  const s = useLive(2000, 120_000, true);
  const conditions = useConditions(s);
  const net: NetMode = paused ? { state: "paused", resume: () => setPausedState(false) } : { state: "on" };
  const go = (t: Tab) => {
    setTab(t);
    setOpen(null);
  };
  return (
    <div className="sm-app">
      <TopBar tab={tab} onTab={go} paused={paused} onResume={() => setPausedState(false)} onSettings={() => setSettings(true)} />
      <main className="sm-main">
        {open ? (
          <div className="sm-embed">
            <button className="sm-link" onClick={() => setOpen(null)}>
              ‹ Back
            </button>
            {open === "instruments" ? <InstrumentsPage s={s} appName={appName} /> : render(open)}
          </div>
        ) : tab === "monitor" ? (
          <Monitor s={s} conditions={conditions} appName={appName} sel={sel} setSel={setSel} onOpen={setOpen} net={net} />
        ) : tab === "timeline" ? (
          <Timeline onDetail={() => setOpen("pulse")} onUsage={() => setOpen("history")} />
        ) : (
          <Explore onOpen={setOpen} />
        )}
      </main>
      {settings && <Settings onClose={() => setSettings(false)} paused={paused} setPaused={setPausedState} live={s} open={setOpen} />}
    </div>
  );
}
