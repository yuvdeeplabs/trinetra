// Trinetra's shell (AI builds): the three eyes. Now (how the computer is doing; Mosaic and
// Instruments are its other lenses), Bindu (relationships; Metro is its other lens), River
// (movement) and Halo (rhythm over time; the timeline strips are its other lens). Tools is the
// fifth: sessions, packets, agent runs and usage in depth. Settings sit behind the gear.
// App.tsx composes these parts with its page stack; the default export is the fixtures harness.
import { useEffect, useState, type ReactNode } from "react";
import { useLive, type LiveState } from "../live/useLive";
import { CockpitBoard, useConditions } from "../live/Instruments";
import LongRange, { DETAIL_MAX } from "../pulse/LongRange";
import Customize from "../live/Customize";
import { glanceWindows, setMainHotkey, setOverlay, type GlanceWindows } from "../live/api";
import { setWidget } from "../glance/platform";
import { aiSetEnabled, aiStatus, type AiStatus } from "../ai/aiApi";
import { deleteHistory } from "../api";
import Halo from "../halo/Halo";
import Tools from "../tools/Tools";
import Sessions from "../tools/Sessions";
import Explorer from "../usage/Explorer";
import type { Preset } from "../usage/model";
import Monitor, { type NetMode, type ResId } from "./Monitor";
import "../live/live.css";
import "../live/cockpit.css";
import "../pulse/pulse.css";
import "./eye.css";
import "./simple.css";

export type Tab = "now" | "tokens" | "programs" | "explore" | "insights" | "tools";
interface Dest {
  id: Tab;
  label: string;
  what: string;
  glyph: string;
  /** the lenses of this destination: [section, name] */
  lenses: [string, string][];
}
export const DESTS: Dest[] = [
  { id: "now", label: "Now", what: "How your computer is doing", glyph: "M4 15a8 8 0 0 1 16 0M12 15l4-5", lenses: [["now", "Now"]] },
  { id: "tokens", label: "AI & Tokens", what: "What AI programs used", glyph: "M12 3l1.800 5.200L19 10l-5.200 1.800L12 17l-1.800-5.200L5 10l5.200-1.800zM5 17v4M3 19h4", lenses: [["tokens", "AI & Tokens"]] },
  { id: "programs", label: "Apps", what: "Every program and what it does", glyph: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z", lenses: [["programs", "Apps"]] },
  { id: "explore", label: "History", what: "Any period, in every measure", glyph: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2", lenses: [["explore", "History"]] },
  { id: "insights", label: "Insights", what: "What was out of the ordinary", glyph: "M4 18l5-6 4 3 7-9M16 6h4v4", lenses: [["insights", "Insights"]] },
  { id: "tools", label: "Tools", what: "Look closer", glyph: "M4 7h9M17 7h3M15 5v4M4 12h3M11 12h9M9 10v4M4 17h11M19 17h1M17 15v4", lenses: [["tools", "Tools"], ["labs", "Labs"]] },
];
const LABS = new Set(["monitor", "mosaic", "instruments", "bindu", "metro", "river", "halo", "timeline", "pulse"]);
/** The destination a page belongs to (null: a tool, opened over whatever was there) */
export const destOf = (section: string): Tab | null => DESTS.find((d) => d.lenses.some(([k]) => k === section))?.id ?? (LABS.has(section) ? "tools" : null);

/** Page names for the back link */
export const PAGE_NAMES: Record<string, string> = {
  sessions: "Live Sessions",
  monitor: "Monitor",
  mosaic: "Mosaic",
  instruments: "Instruments",
  bindu: "Bindu",
  metro: "Metro",
  river: "River",
  halo: "Halo",
  timeline: "Timeline",
  pulse: "Timeline in detail",
  aisettings: "AI integration",
  usage: "Usage Explorer",
  connections: "Apps, services and countries",
  traces: "Agent runs",
  ai: "Services and hardware",
  atlas: "Address lookup",
  lab: "Packet Laboratory",
  history: "Data used",
  ...Object.fromEntries(DESTS.flatMap((d) => d.lenses)),
};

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

export function TopBar({ tab, onTab, paused, onResume, onSettings }: { tab: Tab | null; onTab: (t: Tab) => void; paused: boolean; onResume: () => void; onSettings: () => void }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const i = ["1", "2", "3", "4", "5", "6"].indexOf(e.key);
      if (i >= 0) {
        e.preventDefault();
        onTab(DESTS[i].id);
      }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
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
      <span className="sm-right">
        {paused && (
          <button className="sm-paused" onClick={onResume} title="Network monitoring is paused. Click to resume.">
            Network paused · Resume
          </button>
        )}
        <button className="sm-gear" onClick={onSettings} aria-label="Settings" title="Settings">
          <Glyph d={GEAR} size={18} />
        </button>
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
            <button key={k} aria-pressed={section === k} onClick={() => onLens(k)}>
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

/** The shortcut that opens Trinetra from anywhere: press the keys to change it */
function Shortcut({ win, saved }: { win: GlanceWindows; saved: () => void }) {
  const [rec, setRec] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = (keys: string) => {
    setRec(false);
    setMainHotkey(keys).then(
      () => (setError(null), saved()),
      (e) => (setError(String(e)), saved()),
    );
  };
  const shown = win.mainHotkey.replace("CommandOrControl", "Ctrl");
  const problem = error ?? win.mainHotkeyError;
  return (
    <div className="sm-row static">
      <span>
        <span className="sm-rowl">Open Trinetra from anywhere</span>
        <span className="sm-rowh">{rec ? "Press the new keys, with Ctrl or Alt. Escape cancels." : (problem ?? (win.mainHotkey ? "Opens Now, also when Trinetra is only in the tray." : "No shortcut."))}</span>
      </span>
      <span className="sm-confirm">
        <button
          className="sm-btn"
          onClick={() => setRec(true)}
          onBlur={() => setRec(false)}
          onKeyDown={(e) => {
            if (!rec) return;
            e.preventDefault();
            e.stopPropagation();
            if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
            if (e.key === "Escape") return setRec(false);
            const key = e.code.replace(/^(Key|Digit)/, "");
            save([e.ctrlKey && "CommandOrControl", e.altKey && "Alt", e.shiftKey && "Shift", key].filter(Boolean).join("+"));
          }}
        >
          {rec ? "Press keys…" : shown || "Set…"}
        </button>
        {win.mainHotkey && !rec && (
          <button className="sm-btn" onClick={() => save("")}>
            Remove
          </button>
        )}
      </span>
    </div>
  );
}

/** Settings drawer; every switch calls the real setting. `open` shows a page (history, about). */
export function Settings({ onClose, paused, setPaused, live, open }: { onClose: () => void; paused: boolean | null; setPaused: (v: boolean) => void; live?: LiveState; open: (section: "history" | "about" | "aisettings") => void }) {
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
            <button className="sm-link sm-pad" onClick={() => open("aisettings")}>
              AI usage sources, gateway and file activity →
            </button>
            <h3>On your desktop</h3>
            <Toggle label="Desktop widget" hint="A small always-on-top summary you can place anywhere." on={!!win?.widget} disabled={!win} set={(v) => setWidget(v).then(refresh, fail("The widget"))} />
            {win?.liveWindows && (
              <Toggle label="In-game overlay" hint={`One line of CPU, graphics and network over games. ${win.overlayHotkey.replace("CommandOrControl", "Ctrl").replace(/\+/g, "+")} shows or hides it.`} on={win.overlay} set={(v) => setOverlay(v).then(refresh, fail("The overlay"))} />
            )}
            {win?.liveWindows && <Shortcut win={win} saved={refresh} />}
            <button className="sm-link sm-pad" onClick={() => setMore(true)}>
              Widget and overlay options →
            </button>
            <h3>History and privacy</h3>
            <div className="sm-row static">
              <span>
                <span className="sm-rowl">Saved only on this computer</span>
                <span className="sm-rowh">Resources by the minute for 14 days, then by the hour; network use by app and service; AI usage counts, never prompts or answers.</span>
              </span>
              {confirm ? (
                <span className="sm-confirm">
                  <button className="sm-btn danger" onClick={() => deleteHistory().then(() => (window.dispatchEvent(new Event("trinetra-history-deleted")), setConfirm(false), setMsg("History deleted.")), fail("Deleting history"))}>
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
  const q = new URLSearchParams(location.search);
  const [section, setSection] = useState(q.get("open") ? "tools" : "monitor");
  const [tool, setTool] = useState<string | null>(q.get("open") === "tools" ? null : q.get("open"));
  const [preset, setPreset] = useState<Preset>();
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
      {tool === "sessions" ? <Sessions appName={appName} icon={() => undefined} /> : tool === "usage" ? <Explorer preset={preset} appName={appName} /> : render(tool)}
    </div>
  ) : section === "tools" ? (
    <Tools
      appName={appName}
      onOpen={(id, p) => {
        setPreset(p);
        setTool(id);
      }}
    />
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
      <TopBar tab={tab} onTab={(t) => go(DESTS.find((d) => d.id === t)!.lenses[0][0])} paused={paused} onResume={() => setPausedState(false)} onSettings={() => setSettings(true)} />
      <main className="sm-main">
        {!tool && tab !== "tools" && <LensBar tab={tab} section={section} onLens={go} />}
        {page}
      </main>
      {settings && <Settings onClose={() => setSettings(false)} paused={paused} setPaused={setPausedState} live={s} open={setTool} />}
    </div>
  );
}
