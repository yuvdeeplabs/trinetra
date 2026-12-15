// Trinetra's shell (AI builds): the three eyes. Now (how the computer is doing; Mosaic and
// Instruments are its other lenses), Bindu (relationships; Metro is its other lens), River
// (movement) and Halo (rhythm over time; the timeline strips are its other lens). Tools open in
// context and from the "⋯" menu; Settings sit behind the gear.
// App.tsx composes these parts with its page stack; the default export is the fixtures harness.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useLive, type LiveState } from "../live/useLive";
import { CockpitBoard, useConditions } from "../live/Instruments";
import LongRange, { DETAIL_MAX } from "../pulse/LongRange";
import Customize from "../live/Customize";
import { glanceWindows, setOverlay, type GlanceWindows } from "../live/api";
import { setWidget } from "../glance/platform";
import { aiSetEnabled, aiStatus, type AiStatus } from "../ai/aiApi";
import { deleteHistory } from "../api";
import Halo from "../halo/Halo";
import Monitor, { type NetMode, type ResId } from "./Monitor";
import "../live/live.css";
import "../live/cockpit.css";
import "../pulse/pulse.css";
import "./eye.css";
import "./simple.css";

export type Tab = "now" | "bindu" | "river" | "halo";
interface Dest {
  id: Tab;
  label: string;
  what: string;
  glyph: string;
  /** the lenses of this destination: [section, name] */
  lenses: [string, string][];
}
export const DESTS: Dest[] = [
  { id: "now", label: "Now", what: "How your computer is doing", glyph: "M4 15a8 8 0 0 1 16 0M12 15l4-5", lenses: [["monitor", "Overview"], ["mosaic", "Mosaic"], ["instruments", "Instruments"]] },
  { id: "bindu", label: "Bindu", what: "Who talks to whom", glyph: "M2 12c4-6.5 16-6.5 20 0-4 6.5-16 6.5-20 0zM12 8.5c1.2 1 1.2 6 0 7-1.2-1-1.2-6 0-7z", lenses: [["bindu", "Bindu"], ["metro", "Metro"]] },
  { id: "river", label: "River", what: "Traffic as it flows", glyph: "M3 8c3-3 6 3 9 0s6 3 9 0M3 16c3-3 6 3 9 0s6 3 9 0", lenses: [["river", "River"]] },
  { id: "halo", label: "Halo", what: "The rhythm of your days", glyph: "M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10zM12 2v2.5M12 19.5V22M2 12h2.5M19.5 12H22M4.9 4.9l1.8 1.8M17.3 17.3l1.8 1.8M4.9 19.1l1.8-1.8M17.3 6.7l1.8-1.8", lenses: [["halo", "Halo"], ["timeline", "Timeline"]] },
];
/** The destination a page belongs to (null: a tool, opened over whatever was there) */
export const destOf = (section: string): Tab | null => DESTS.find((d) => d.lenses.some(([k]) => k === section) || (d.id === "now" && section === "now") || (d.id === "halo" && section === "pulse"))?.id ?? null;

export const TOOLS: { id: string; name: string; what: string }[] = [
  { id: "connections", name: "Connections", what: "Every app, service and country reached" },
  { id: "traces", name: "Agent runs", what: "Each AI agent task, step by step" },
  { id: "ai", name: "AI details", what: "Services, models and how each value is known" },
  { id: "atlas", name: "Address lookup", what: "Who owns an address or domain" },
  { id: "lab", name: "Packet inspector", what: "Real packet headers, decoded" },
  { id: "history", name: "Data used", what: "How much each app sent and received" },
];
/** Page names for the back link */
export const PAGE_NAMES: Record<string, string> = Object.fromEntries([...TOOLS.map((t) => [t.id, t.name]), ...DESTS.flatMap((d) => d.lenses)]);

export const Glyph = ({ d, size = 22 }: { d: string; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);

const GEAR = "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z";

/** Trinetra's mark: three eyes, the middle one open */
const Mark = () => (
  <svg width="22" height="14" viewBox="0 0 44 28" aria-hidden="true" className="ey-mark">
    <circle cx="7" cy="14" r="3" />
    <circle cx="37" cy="14" r="3" />
    <path d="M12 14c4-8 16-8 20 0-4 8-16 8-20 0z" fill="none" strokeWidth="2" />
    <circle cx="22" cy="14" r="2.6" className="ey-mark-bindu" />
  </svg>
);

export function TopBar({ tab, onTab, paused, onResume, onSettings, onTool }: { tab: Tab | null; onTab: (t: Tab) => void; paused: boolean; onResume: () => void; onSettings: () => void; onTool: (id: string) => void }) {
  const [menu, setMenu] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMenu(false);
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const i = ["1", "2", "3", "4"].indexOf(e.key);
      if (i >= 0) {
        e.preventDefault();
        onTab(DESTS[i].id);
      }
    };
    const out = (e: MouseEvent) => box.current && !box.current.contains(e.target as Node) && setMenu(false);
    window.addEventListener("keydown", k);
    window.addEventListener("mousedown", out);
    return () => {
      window.removeEventListener("keydown", k);
      window.removeEventListener("mousedown", out);
    };
  }, [onTab]);
  return (
    <header className="sm-top">
      <span className="sm-brand">
        <Mark />
        Trinetra
      </span>
      <nav className="ey-nav" aria-label="Trinetra">
        {DESTS.map((d, i) => (
          <button key={d.id} aria-current={tab === d.id ? "page" : undefined} className={tab === d.id ? "on" : ""} onClick={() => onTab(d.id)} title={`${d.what} (Ctrl+${i + 1})`}>
            <Glyph d={d.glyph} size={16} />
            {d.label}
          </button>
        ))}
      </nav>
      <span className="sm-right" ref={box}>
        {paused && (
          <button className="sm-paused" onClick={onResume} title="Network monitoring is paused. Click to resume.">
            Network paused · Resume
          </button>
        )}
        <button className="sm-gear" aria-label="Tools" aria-expanded={menu} aria-haspopup="menu" title="Tools" onClick={() => setMenu(!menu)}>
          <Glyph d="M5 12h.01M12 12h.01M19 12h.01" size={20} />
        </button>
        <button className="sm-gear" onClick={onSettings} aria-label="Settings" title="Settings">
          <Glyph d={GEAR} size={18} />
        </button>
        {menu && (
          <div className="ey-menu" role="menu" aria-label="Tools">
            <p className="ey-caps">Tools</p>
            {TOOLS.map((t) => (
              <button
                key={t.id}
                role="menuitem"
                onClick={() => {
                  setMenu(false);
                  onTool(t.id);
                }}
              >
                <span>{t.name}</span>
                <span className="ey-menu-what">{t.what}</span>
              </button>
            ))}
          </div>
        )}
      </span>
    </header>
  );
}

/** The lenses of a destination, with what it shows in plain words */
export function LensBar({ tab, section, onLens, floating, inPage }: { tab: Tab; section: string; onLens: (section: string) => void; floating?: boolean; inPage?: boolean }) {
  const d = DESTS.find((x) => x.id === tab)!;
  return (
    <div className={"ey-lensbar" + (floating ? " floating" : "") + (inPage ? " inpage" : "")}>
      <p className="ey-what">{d.what}</p>
      {d.lenses.length > 1 && (
        <div className="ey-lenses" role="group" aria-label={`${d.label} views`}>
          {d.lenses.map(([k, name]) => (
            <button key={k} aria-pressed={section === k || (k === "monitor" && section === "now")} onClick={() => onLens(k)}>
              {name}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Halo, the third eye, as a page */
export function HaloPage({ onDetail }: { onDetail: (r: { from: number; to: number }) => void }) {
  return (
    <div className="ey-halo">
      <h1 className="sr-only" tabIndex={-1}>
        Halo
      </h1>
      <Halo onDetail={onDetail} />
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
/** Halo's other lens: every measure as a strip over 24 hours to 14 days */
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
        Timeline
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
  const [section, setSection] = useState("monitor");
  const [tool, setTool] = useState<string | null>(null);
  const [sel, setSel] = useState<ResId>("cpu");
  const [settings, setSettings] = useState(false);
  const [paused, setPausedState] = useState(false);
  const s = useLive(2000, 120_000, true);
  const conditions = useConditions(s);
  const net: NetMode = paused ? { state: "paused", resume: () => setPausedState(false) } : { state: "on" };
  const tab = destOf(section) ?? "now";
  const go = (sec: string) => {
    setSection(sec);
    setTool(null);
  };
  const page = tool ? (
    <div className="sm-embed">
      <button className="back" onClick={() => setTool(null)}>
        ‹ Back
      </button>
      {render(tool)}
    </div>
  ) : section === "monitor" ? (
    <Monitor s={s} conditions={conditions} appName={appName} sel={sel} setSel={setSel} onOpen={setTool} net={net} />
  ) : section === "instruments" ? (
    <InstrumentsPage s={s} appName={appName} />
  ) : section === "halo" ? (
    <HaloPage onDetail={() => setTool("pulse")} />
  ) : section === "timeline" ? (
    <Timeline onDetail={() => setTool("pulse")} onUsage={() => setTool("history")} />
  ) : (
    <div className="sm-embed">{render(section)}</div>
  );
  return (
    <div className="sm-app">
      <TopBar tab={tool ? null : tab} onTab={(t) => go(DESTS.find((d) => d.id === t)!.lenses[0][0])} paused={paused} onResume={() => setPausedState(false)} onSettings={() => setSettings(true)} onTool={setTool} />
      <main className="sm-main">
        {!tool && <LensBar tab={tab} section={section} onLens={go} />}
        {page}
      </main>
      {settings && <Settings onClose={() => setSettings(false)} paused={paused} setPaused={setPausedState} live={s} open={setTool} />}
    </div>
  );
}
