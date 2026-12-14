// The simplified Trinetra: three destinations (Monitor, History, Explore) and Settings behind a
// gear. Monitor is the home: pick a resource, see it. History is everything over days. Explore holds
// the visual experiences (Bindu, Metro, River, Mosaic, Instruments) and the deeper tools, also
// reachable in context from Monitor ("Connections →", "Agent runs →").
import { useEffect, useState, type ReactNode } from "react";
import { useLive } from "../live/useLive";
import { useConditions } from "../live/Instruments";
import LongRange from "../pulse/LongRange";
import Monitor, { type ResId } from "./Monitor";
import "../live/live.css";
import "../live/cockpit.css";
import "../pulse/pulse.css";
import "./simple.css";

type Tab = "monitor" | "history" | "explore";
const TABS: { id: Tab; label: string }[] = [
  { id: "monitor", label: "Monitor" },
  { id: "history", label: "History" },
  { id: "explore", label: "Explore" },
];

export interface Experience {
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
  { id: "instruments", name: "Instruments", what: "Gauges, tapes and warning lamps, cockpit style.", glyph: "M4 15a8 8 0 0 1 16 0M12 15l4-5M3 19h18", tint: "#e0a072" },
];
export const TOOLS: Experience[] = [
  { id: "runs", name: "Agent runs", what: "Each AI agent task, step by step, on one timeline.", glyph: "M4 5h9M7 9h10M10 13h6M8 17h12M4 5v14", tint: "#d6b04c" },
  { id: "connections", name: "Connections", what: "Every app, service and network your computer reached.", glyph: "M4 6h16M4 12h16M4 18h10", tint: "#9aa6b8" },
  { id: "places", name: "Address lookup", what: "Who owns an address or domain, and where it is registered.", glyph: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18", tint: "#9aa6b8" },
  { id: "packets", name: "Packet inspector", what: "Real packet headers, decoded, for one app or address.", glyph: "M9 3h6M10 3v6l-5 10a1 1 0 0 0 1 2h12a1 1 0 0 0 1-2l-5-10V3", tint: "#9aa6b8" },
  { id: "ai", name: "AI details", what: "AI services reached, models in use and how each value is known.", glyph: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z", tint: "#9aa6b8" },
];
const ALL = [...VIEWS, ...TOOLS];

const Glyph = ({ d, size = 22 }: { d: string; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);

function Explore({ onOpen }: { onOpen: (id: string) => void }) {
  return (
    <div className="sm-explore">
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

function History() {
  const [span, setSpan] = useState(DAY);
  const [win, setWin] = useState(() => ({ from: Date.now() - DAY, to: Date.now() }));
  const pick = (ms: number) => {
    setSpan(ms);
    setWin({ from: Date.now() - ms, to: Date.now() });
  };
  return (
    <div className="sm-history">
      <div className="sm-hbar">
        <p className="sm-muted">Everything this computer did, on one timeline. Brighter means busier; drag across to zoom in.</p>
        <div className="sm-seg" role="group" aria-label="Range">
          {RANGES.map(([t, ms]) => (
            <button key={t} aria-pressed={span === ms && win.to - win.from === ms} onClick={() => pick(ms)}>
              {t}
            </button>
          ))}
        </div>
      </div>
      <LongRange win={win} onRange={setWin} plain />
    </div>
  );
}

function Toggle({ label, hint, on, set }: { label: string; hint?: string; on: boolean; set: (v: boolean) => void }) {
  return (
    <label className="sm-row">
      <span>
        <span className="sm-rowl">{label}</span>
        {hint && <span className="sm-rowh">{hint}</span>}
      </span>
      <input type="checkbox" role="switch" checked={on} onChange={(e) => set(e.target.checked)} />
    </label>
  );
}

function Settings({ onClose, paused, setPaused }: { onClose: () => void; paused: boolean; setPaused: (v: boolean) => void }) {
  const [ai, setAi] = useState(false);
  const [widget, setWidget] = useState(false);
  const [overlay, setOverlay] = useState(true);
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
  return (
    <div className="sm-scrim" onClick={onClose}>
      <aside className="sm-settings" role="dialog" aria-label="Settings" onClick={(e) => e.stopPropagation()}>
        <header>
          <h2>Settings</h2>
          <button className="sm-x" onClick={onClose} aria-label="Close">
            ×
          </button>
        </header>
        <h3>Monitoring</h3>
        <Toggle label="Pause monitoring" hint="Stops recording until you resume." on={paused} set={setPaused} />
        <Toggle label="Track AI agents and model calls" hint="Off by default. Adds agent tasks and token use; nothing leaves this computer." on={ai} set={setAi} />
        <h3>On your desktop</h3>
        <Toggle label="Desktop widget" hint="A small always-visible summary." on={widget} set={setWidget} />
        <Toggle label="In-game overlay" hint="CPU, GPU and frame-time line over full-screen apps. Ctrl+Alt+Shift+O" on={overlay} set={setOverlay} />
        <h3>History and privacy</h3>
        <div className="sm-row">
          <span>
            <span className="sm-rowl">Saved on this computer only</span>
            <span className="sm-rowh">Resources: 14 days per minute. Network: by app and service.</span>
          </span>
          <button className="sm-btn">Delete history…</button>
        </div>
        <p className="sm-about">Trinetra 0.5.0 · No account, no cloud, no telemetry.</p>
      </aside>
    </div>
  );
}

/** `render` draws an Explore entry full screen (the app passes its real pages) */
export default function Simple({ appName, render }: { appName: (id: string) => string; render: (id: string, ctx: { s: ReturnType<typeof useLive>; conditions: ReturnType<typeof useConditions> }) => ReactNode }) {
  const [tab, setTab] = useState<Tab>("monitor");
  const [sel, setSel] = useState<ResId>("cpu");
  const [open, setOpen] = useState<{ id: string; from: Tab } | null>(null);
  const [settings, setSettings] = useState(false);
  const [paused, setPaused] = useState(false);
  const s = useLive(2000, 120_000, true);
  const conditions = useConditions(s);
  const go = (t: Tab) => {
    setTab(t);
    setOpen(null);
  };
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey) return;
      const i = ["1", "2", "3"].indexOf(e.key);
      if (i >= 0) {
        e.preventDefault();
        go(TABS[i].id);
      }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, []);
  const opened = open && ALL.find((x) => x.id === open.id);
  return (
    <div className="sm-app">
      <header className="sm-top">
        <span className="sm-brand">
          <Glyph d="M2 12c4-6.5 16-6.5 20 0-4 6.5-16 6.5-20 0zM12 8.5c1.2 1 1.2 6 0 7-1.2-1-1.2-6 0-7z" size={18} />
          Trinetra
        </span>
        <nav className="sm-tabs" role="tablist" aria-label="Trinetra">
          {TABS.map((t) => (
            <button key={t.id} role="tab" aria-selected={tab === t.id} className={tab === t.id ? "on" : ""} onClick={() => go(t.id)}>
              {t.label}
            </button>
          ))}
        </nav>
        <span className="sm-right">
          {paused && <span className="sm-paused">Paused</span>}
          <button className="sm-gear" onClick={() => setSettings(true)} aria-label="Settings" title="Settings">
            <Glyph d="M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" size={19} />
          </button>
        </span>
      </header>
      <main className="sm-main">
        {opened ? (
          <div className="sm-opened">
            <div className="sm-crumb">
              <button className="sm-link" onClick={() => setOpen(null)}>
                ← {open!.from === "monitor" ? "Monitor" : open!.from === "history" ? "History" : "Explore"}
              </button>
              <span className="sm-cname">{opened.name}</span>
            </div>
            <div className="sm-embed">{render(opened.id, { s, conditions })}</div>
          </div>
        ) : tab === "monitor" ? (
          <Monitor s={s} conditions={conditions} appName={appName} sel={sel} setSel={setSel} onOpen={(id) => setOpen({ id, from: "monitor" })} />
        ) : tab === "history" ? (
          <History />
        ) : (
          <Explore onOpen={(id) => setOpen({ id, from: "explore" })} />
        )}
      </main>
      {settings && <Settings onClose={() => setSettings(false)} paused={paused} setPaused={setPaused} />}
    </div>
  );
}
