// UI fixtures: Trinetra views in a plain browser with a mocked Tauri bridge, for fast iteration
// without building the app. `npm run fixtures`, then ?view=simple|now|widget|overlay|waterfall|ai|pulse|mosaic|about|welcome
// (&load=quiet|busy, &bg=game, &ovl=line|stack|graph). Data: live.json from live.rs `capture_live`
// (TRINETRA_CAPTURE=<file>), agents.json from report.rs `capture_agents` (on a COPY of a database),
// pulse.json an agent capture; the moving history around the live capture is SYNTHETIC (layout only).
// Commit no personal data: names, paths and private addresses are removed from fixtures.
import { createRoot } from "react-dom/client";
import { useState, type ReactNode } from "react";
import "../src/styles.css";
import { NavContext, type Nav } from "../src/nav";
import { FocusContext, EMPTY_FOCUS, type Focus } from "../src/focus";
import { synthNetHistory, synthOverview } from "./synthHistory";
import { topProcesses } from "./topProcesses";
import { aiGraphFixture } from "./aiGraph";
import { acctFixture, sessionsFixture, usageAiFixture, usageNetworkFixture } from "./tools";
const q = new URLSearchParams(location.search);
const view = q.get("view") ?? "now";
const busy = q.get("load") === "busy";
const cap = await (await fetch("/harness/live.json")).json();
const T0 = Date.now();
const agents = await (await fetch("/harness/agents.json")).json();
const pcap = await (await fetch("/harness/pulse.json")).json();
// the agent capture replayed as if it ended a few minutes ago
const pshift = Date.now() - 6 * 60_000 - Math.max(...pcap.pulse.steps.map((x: any) => x.end_ms));
function pulseNow() {
  const p = structuredClone(pcap.pulse);
  p.steps.forEach((x: any) => ((x.start_ms += pshift), (x.end_ms += pshift)));
  p.tasks.forEach((t: any) => ((t.start_unix_ms += pshift), t.end_unix_ms != null && (t.end_unix_ms += pshift)));
  p.gpu.forEach((g: any) => (g.t_ms += pshift));
  p.sys.forEach((g: any) => (g.t_ms += pshift));
  p.from_ms += pshift;
  p.to_ms += pshift;
  return p;
}
const PERIOD = 2000;
const wave = (t: number, k: number) => Math.sin(t / 9000 + k) * 0.5 + Math.sin(t / 2300 + k * 3) * 0.3;
const clamp = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v));
function sysAt(t: number) {
  const cpu = busy ? 62 + 14 * wave(t, 1) : cap.cpuPct + 4 * wave(t, 1);
  return [t, clamp(cpu, 0, 100), cap.memUsedMb + 300 * wave(t, 2) + (busy ? 2500 : 0), null];
}
function gpuAt(g: any, i: number, t: number) {
  const l = g.latest;
  const u = busy && i === 0 ? 91 + 6 * wave(t, 4) : l.util_pct + 6 * wave(t, 4 + i);
  const temp = l.temp_c == null ? null : l.temp_c + (busy && i === 0 ? 26 : 0) + wave(t, 5);
  const pw = l.power_w == null ? null : busy && i === 0 ? 52 + 3 * wave(t, 6) : l.power_w + wave(t, 6);
  return [t, clamp(u, 0, 100), pw, temp, l.mem_used_mb == null ? null : l.mem_used_mb + (busy && i === 0 ? 7000 : 0)];
}
function snapshot(since: number) {
  const now = Date.now();
  const s = structuredClone(cap);
  const times: number[] = [];
  for (let t = Math.max(since + 1, now - 15 * 60_000, T0 - 15 * 60_000); t <= now; t += PERIOD) times.push(t - ((t - T0) % PERIOD));
  const uniq = [...new Set(times)].filter((t) => t > since && t <= now);
  s.nowMs = now;
  s.topProcesses = topProcesses(now, busy);
  s.topAtMs = now - 6000;
  s.topWindowMs = 15000;
  s.periodMs = PERIOD;
  s.sysPoints = uniq.map(sysAt);
  const last = sysAt(now);
  s.cpuPct = last[1];
  s.memUsedMb = last[2];
  s.gpus = cap.gpus.map((g: any, i: number) => {
    const p = gpuAt(g, i, now);
    return { ...g, points: uniq.map((t) => gpuAt(g, i, t)), latest: { ...g.latest, util_pct: p[1], power_w: p[2], temp_c: p[3], mem_used_mb: p[4] } };
  });
  const pr = s.health.probes[0];
  pr.recent = Array.from({ length: 30 }, (_, k) => [now - (29 - k) * 2000, pr.rttMs + 1.5 * wave(now - (29 - k) * 2000, 7)]);
  return s;
}
const apps = [["cs2", 2_400_000, 90_000], ["Claude Code", 41_000, 12_000], ["Steam Client WebHelper", 5_200, 900], ["OpenSSH for Windows", 1500, 1500]];
let aiOn = true, widgetOn = false, overlayOn = true;
const mock: Record<string, (a: any) => any> = {
  live_snapshot: (a) => snapshot(a.sinceMs ?? 0),
  glance_summary: () => {
    const f = busy ? 1 : 0.02;
    const top = apps.map(([n, i, o], k) => ({ id: String(n), name: n, kind: "app", iconKey: null, rateIn: (i as number) * f * (1 + wave(Date.now(), k) * 0.3), rateOut: (o as number) * f }));
    return { state: "running", message: null, paused: false, interface: "Wi-Fi", rateIn: top.reduce((s, a) => s + a.rateIn, 0), rateOut: top.reduce((s, a) => s + a.rateOut, 0), timeline: Array.from({ length: 60 }, (_, k) => [Math.round(top.reduce((s, a) => s + a.rateIn, 0) * (1 + 0.3 * wave(Date.now() - (59 - k) * 1000, 2))), Math.round(top.reduce((s, a) => s + a.rateOut, 0) * (1 + 0.3 * wave(Date.now() - (59 - k) * 1000, 3)))]) /* SYNTHETIC */, topApps: top, todayIn: 0, todayOut: 0 };
  },
  glance_settings: () => ({ hotkey: "CommandOrControl+Alt+Shift+T", widget: widgetOn, hud: false, overlay: overlayOn, overlayCorner: "top-center", overlayMonitor: null, overlayOffset: [0, 0], overlayHotkey: "CommandOrControl+Alt+Shift+O", overlayHotkeyActive: true, overlayHotkeyError: null, defaultOverlayHotkey: "CommandOrControl+Alt+Shift+O", overlayHideOverTrinetra: true, liveWindows: true }),
  live_monitors: () => [{ name: "\\\\.\\DISPLAY1", primary: true, width: 2560, height: 1600 }, { name: "\\\\.\\DISPLAY2", primary: false, width: 1920, height: 1080 }],
  net_health_config: () => cap.health,
  live_fit: () => null,
  ai_pulse: () => pulseNow(),
  ai_graph: () => aiGraphFixture(q.get("graph") ?? "busy"),
  ai_status: () => ({ built: true, enabled: aiOn, running: aiOn, restartNeeded: false, cloudAnswers: false }),
  ai_overview: () => ({
    generated_unix: Math.floor(Date.now() / 1000),
    window_secs: 86400,
    activity: [],
    answers: [],
    agents,
    agents_error: null,
    hardware: { devices: cap.gpus.map((g: any) => ({ name: g.name, collector: g.collector })), available: ["NVML", "WDDM counters"], unavailable: [], sampling: true, latest: cap.gpus.map((g: any) => g.latest), ai_processes: cap.aiProcesses },
    health: { endpoint: "http://127.0.0.1:4318", cloud_answers: false, receiver: { listening: "127.0.0.1:4318", error: null, requests: 40, records: 356, rejected: 0, busy: 0, duplicates: 0 }, engine: { frames: 0, queue_dropped: 0, conns_tracked: 0, conns_refused: 0, answers: 0, store_error: null, loopback: "harness", cost: { worker_ms: 0, labelling_ms: 0, socket_table_ms: 0 } } },
    notes: [],
  }),
  app_icon: () => null,
  // settings (the harness only remembers them for the session)
  ai_set_enabled: (a) => ((aiOn = a.enabled), { built: true, enabled: aiOn, running: aiOn, restartNeeded: false, cloudAnswers: false }),
  glance_set_widget: (a) => ((widgetOn = a.pinned), true),
  live_set_overlay: (a) => ((overlayOn = a.visible), undefined),
  delete_history: () => undefined,
  // SYNTHETIC long-range history (harness/synthHistory.ts): load=busy has incidents, otherwise calm
  pulse_overview: (a) => synthOverview(a.hours ?? 24, a.bins ?? 288, !busy),
  history: () => synthNetHistory(!busy),
  // SYNTHETIC sessions and usage (harness/tools.ts): ?usage=none has network use but no AI reports
  live_sessions: () => sessionsFixture(),
  usage_network: (a) => usageNetworkFixture(a.pair, a.bounds),
  usage_ai: (a) => usageAiFixture(a.bounds, q.get("usage") === "none"),
  acct_report: (a) => acctFixture(a.request),
  tools_save_csv: (a) => (((window as any).__csv = a.csv), `C:\\Users\\you\\Documents\\${a.name}.csv`),
  // ?view=about&update=idle|checking|upToDate|available|downloading|ready|installing|unavailable|failed|none
  update_set_auto: () => mock.update_status({}),
  update_status: () => {
    const u = q.get("update") ?? "idle";
    if (u === "none") throw new Error("not in this build");
    const base = { current: "0.5.0-rc.3", source: "github.com", channel: "preview", autoCheck: q.get("auto") === "1", unavailable: u === "unavailable" ? "This is a portable copy, not an installed one. Download the new version from the releases page." : null, error: u === "failed" ? "github.com: could not connect" : null };
    const phase = u === "unavailable" || u === "failed" ? "idle" : u;
    return { ...base, phase, version: "0.5.0-rc.4", notes: "Fixes to bandwidth accounting after a restart.\nSmaller history file.", received: 5_400_000, total: 13_391_466 };
  },
  lab_status: () => ({ mode: "everyday", interface: "Wi-Fi", captureFilter: null, retainedPackets: 0, retainedBytes: 0, maxPackets: 50000, maxBytes: 1, evicted: 0, oldestUs: null, newestUs: null }),
};
(window as any).__TAURI_INTERNALS__ = {
  invoke: async (cmd: string, a: any) => {
    if (mock[cmd]) return mock[cmd](a ?? {});
    if (cmd.startsWith("plugin:event|")) return 0;
    (window as any).__unmocked = [...((window as any).__unmocked ?? []), cmd];
    throw new Error("not in harness: " + cmd);
  },
  transformCallback: () => 0,
  metadata: { currentWindow: { label: view }, currentWebview: { label: view } },
};
(window as any).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
const nop = () => {};
const { UpdateNotice } = await import("../src/update/Updates");
const UpdateNoticeFixture = () => <UpdateNotice onOpen={nop} />;
const nav: Nav = { push: nop, go: nop, back: nop, openApp: nop, openService: nop, investigate: nop, filterRiver: nop, inspectPackets: nop } as unknown as Nav;
function Shell({ children }: { children: ReactNode }) {
  const [focus, setF] = useState<Focus>(EMPTY_FOCUS);
  return (
    <NavContext.Provider value={nav}>
      <FocusContext.Provider value={{ focus, set: (p) => setF((f) => ({ ...f, ...p })), clear: () => setF(EMPTY_FOCUS) }}>
        <div className="shell" style={{ display: "block", height: "100vh" }}>
          <main className="content" style={{ height: "100vh" }}>
            <div className="page">{children}</div>
          </main>
        </div>
      </FocusContext.Provider>
    </NavContext.Provider>
  );
}
// overlay look from the query: ovl=line|stack|graph, font, panel, shadow=0
if (q.get("ovl") || q.get("font") || q.get("panel")) {
  const cur = JSON.parse(localStorage.getItem("trinetra.live.v1") ?? "{}");
  cur.overlay = { ...(cur.overlay ?? {}), layout: q.get("ovl") ?? "line", fontPx: Number(q.get("font") ?? 13), panel: Number(q.get("panel") ?? 0), shadow: q.get("shadow") !== "0" };
  if (q.get("all")) cur.overlay.items = ["cpu", "gpu", "vram", "gpuPower", "mem", "net", "ping", "ai"].map((id) => ({ id, on: true }));
  localStorage.setItem("trinetra.live.v1", JSON.stringify(cur));
} else localStorage.removeItem("trinetra.live.v1");
const root = createRoot(document.getElementById("root")!);
if (view === "simple") {
  // the simplified product prototype; Explore opens the real pages that have fixtures
  const { default: Simple } = await import("../src/simple/Simple");
  const { default: Mosaic } = await import("../src/mosaic/Mosaic");
  const { default: Traces } = await import("../src/pulse/Traces");
  const { default: Pulse } = await import("../src/pulse/Pulse");
  const nav2 = nav;
  const render = (id: string) =>
    id === "mosaic" ? <Mosaic appName={(x) => x} /> : id === "traces" ? <Traces appName={(x) => x} /> : id === "pulse" ? <Pulse appName={(x) => x} /> : <p className="sm-placeholder">The existing {id} page opens here unchanged (not in the fixtures harness).</p>;
  root.render(
    <NavContext.Provider value={nav2}>
      <FocusContext.Provider value={{ focus: EMPTY_FOCUS, set: () => {}, clear: () => {} }}>
        <Simple appName={(x) => x} render={render} />
      </FocusContext.Provider>
    </NavContext.Provider>,
  );
} else if (view === "halo") {
  const { default: Halo } = await import("../src/halo/Halo");
  document.body.style.background = "#05070d";
  root.render(<div style={{ padding: 28 }}><Halo onDetail={() => {}} /></div>);
} else if (view === "binduai") {
  // ?graph=busy|sparse|uninstrumented|zero|crowded
  const { default: BinduAI } = await import("../src/bindu/BinduAI");
  root.render(
    <NavContext.Provider value={nav}>
      <FocusContext.Provider value={{ focus: EMPTY_FOCUS, set: () => {}, clear: () => {} }}>
        <main className="content immersive sm-main" style={{ height: "100vh" }}>
          <BinduAI appName={(x) => x} switcher={null} />
        </main>
      </FocusContext.Provider>
    </NavContext.Provider>,
  );
} else if (view === "now") {
  const { default: Now } = await import("../src/live/Now");
  root.render(<Shell><Now appName={(id) => id} /></Shell>);
} else if (view === "mosaic") {
  const { default: Mosaic } = await import("../src/mosaic/Mosaic");
  root.render(<Shell><Mosaic appName={(id) => id} /></Shell>);
} else if (view === "pulse") {
  const { default: Pulse } = await import("../src/pulse/Pulse");
  root.render(<Shell><Pulse appName={(id) => id} /></Shell>);
} else if (view === "about") {
  const { default: About } = await import("../src/About");
  root.render(<Shell><About onWelcome={nop} /></Shell>);
} else if (view === "welcome") {
  const { default: Welcome } = await import("../src/Welcome");
  root.render(<Shell><Welcome snapshot={null} onDone={nop} simple /><UpdateNoticeFixture /></Shell>);
} else if (view === "waterfall") {
  const { default: Traces } = await import("../src/pulse/Traces");
  root.render(<Shell><Traces appName={(id) => id} /></Shell>);
} else if (view === "widget" || view === "overlay") {
  const { default: C } = await import(view === "widget" ? "../src/live/Widget" : "../src/live/Overlay");
  if (q.get("bg") === "game") {
    const st = document.createElement("style");
    st.textContent = "html:has(.loverlay),html:has(.loverlay) body,html:has(.lwidget),html:has(.lwidget) body{background:linear-gradient(115deg,#dfe8ef 0%,#f6efd9 22%,#7c9a6a 38%,#2c3b2a 52%,#b7c9d8 70%,#4d6274 86%,#f3f4f1 100%) !important}";
    document.head.appendChild(st);
  }
  root.render(<C />);
}
