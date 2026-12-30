// The whole app with INVENTED values: those drawn in the approved reference, to compare the two.
// ?at=<0..1 of the hour> replays that moment; &scenario=null|busy|noconsent; &section=<nav label>
import { createRoot } from "react-dom/client";
import "../../src/styles.css";

const q = new URLSearchParams(location.search);
const scenario = q.get("scenario") ?? "ref";
const nul = scenario === "null";
// 21:30:00 as in the reference
const target = new Date();
target.setHours(21, 30, 0, 0);
const shift = target.getTime() - Date.now();
const RealDate = Date;
const now = () => RealDate.now() + shift;
(window as any).Date = class extends RealDate {
  constructor(...a: any[]) {
    if (a.length) super(...(a as [any]));
    else super(now());
  }
  static now() {
    return now();
  }
};
localStorage.setItem("trinetra.onboarded", "1");
const Mbps = 1e6 / 8;
// the reference's curve: minute of the hour -> Mbps received
const KEYS: [number, number][] = [[0, 0.5], [2, 8], [4, 15], [6, 26], [6.7, 38], [8, 28], [9, 41], [10, 32], [10.7, 39], [12, 20], [12.8, 3], [15, 1.5], [16.7, 13], [18, 5], [19.8, 1], [20.5, 24], [21.5, 34], [22.5, 28], [24.2, 50], [25.5, 38], [27.2, 52], [28, 44], [29.9, 60], [31, 50], [32, 42], [33.5, 16], [34, 3], [36, 1.5], [38.5, 13], [40, 6], [42.5, 1.5], [44.8, 30], [47, 26], [49, 38], [50.9, 53], [52, 33], [53.5, 40], [54.8, 20], [56.5, 10], [58, 26], [59, 18], [60, 8]];
const curve = (m: number) => {
  m = ((m % 60) + 60) % 60;
  const i = Math.max(1, KEYS.findIndex((k) => k[0] >= m));
  const [a, b] = [KEYS[i - 1], KEYS[i]];
  return a[1] + ((b[1] - a[1]) * (m - a[0])) / (b[0] - a[0]);
};
const noise = (k: number) => Math.abs(Math.sin(k * 12.9898) * 43758.5453) % 1;
const T0 = now();
const minuteOf = (t: number) => (t - (T0 - 3_600_000)) / 60_000;
const rate = (t: number): [number, number] => {
  const v = curve(minuteOf(t)) * (0.88 + 0.24 * noise(Math.floor(t / 20_000)));
  return [v * Mbps, v * (0.22 + 0.16 * noise(Math.floor(t / 20_000) + 7)) * Mbps];
};
const svg = (body: string) => "data:image/svg+xml," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">${body}</svg>`);
const ICONS: Record<string, string | null> = {
  firefox: svg('<circle cx="16" cy="17" r="13" fill="#ff7a18"/><circle cx="17" cy="17" r="7" fill="#7a3cff"/><path d="M4 12C8 4 20 2 27 9c-6-2-10 0-12 3z" fill="#ffd23c"/>'),
  ollama: svg('<path d="M8 30V14c0-4 1-9 3-9s2 3 2 4h6c0-1 0-4 2-4s3 5 3 9v16z" fill="#fff"/><circle cx="13" cy="17" r="1.2"/><circle cx="19" cy="17" r="1.2"/><path d="M14 21h4" stroke="#000"/>'),
  claude: svg('<g stroke="#e9683a" stroke-width="3" stroke-linecap="round"><path d="M16 3v26M3 16h26M7 7l18 18M25 7 7 25"/></g>'),
  codex: svg('<g fill="none" stroke="#fff" stroke-width="2"><circle cx="16" cy="10" r="6"/><circle cx="11" cy="19" r="6"/><circle cx="21" cy="19" r="6"/></g>'),
  dwm: null,
};
const app = (id: string, name: string, i: number, o: number, cpu: number, gpu: number, publisher = "Example") => ({ id, name, publisher, version: "1.0", exe: `C:\\Example\\${id}.exe`, what: null, processes: 3, cpuPct: cpu, ramMb: 640, privateMb: 900, gpuPct: gpu, vramMb: 210, readBps: 12_000, writeBps: 30_000, netInBps: i * Mbps, netOutBps: o * Mbps });
const APPS = [
  app("firefox", "Firefox", 12.4, 1.1, 2, 38), app("ollama", "Ollama", 5.8, 1.6, 18, 4), app("claude", "Claude Code", 4.1, 0.4, 6, 0), app("codex", "Codex", 2.5, 0.1, 3, 0), app("dwm", "Desktop Window Manager", 0.6, 0.0, 12, 0, "Microsoft Corporation"),
  ...Array.from({ length: 12 }, (_, i) => ({ ...app(`h${i}`, `Helper with quite a long name ${i + 1}`, 0.02 / (i + 1), 0.001, 0.1, 0), netInBps: i > 5 ? null : (300 / (i + 1)) * 8, gpuPct: i % 2 ? null : 0 })),
];
const memory = { totalMb: 32_768, availableMb: 10_486, inUseMb: 22_282, commitMb: 38_400, commitLimitMb: 51_200, processPrivateMb: 21_900, processPrivateWsMb: 9400, compressedMb: 1730, cacheMb: 6100, standbyMb: 5700, modifiedMb: 310, kernelPagedMb: 980, kernelNonpagedMb: 1420, gpuSharedMb: 820, residualMb: 1840, processesUnreadable: 4, notes: [] };
const gpus = [{ name: "NVIDIA GeForce RTX 4080", utilPct: 42, dedicatedUsedMb: 5079, dedicatedTotalMb: 16_384, sharedUsedMb: 210, tempC: 57, powerW: 88, engines: [{ name: "3D", pct: 42 }] }];
const system = (since: number) => {
  const t = now(), pts: number[] = [];
  for (let x = Math.ceil(Math.max(since + 1, t - 900_000) / 2000) * 2000; x <= t; x += 2000) pts.push(x);
  const s = { nowMs: t, cpuPct: 18, memory, gpus, diskReadBps: 1e5, diskWriteBps: 4e5, diskBusyPct: 4, netInBps: 24.8 * Mbps, netOutBps: 3.2 * Mbps, apps: APPS, models: [], links: [], pressure: null, points: pts.map((x) => [x, 18 + 6 * noise(x), 22_282, 4, 5e5, ...rate(x)]), gpuPoints: [pts.map((x) => [x, 42 + 6 * noise(x + 1), 5079, 210])], collectors: [{ id: "processes", name: "Processes, memory, disk and GPU", state: "ok", lastMs: t, everyMs: 2000, lost: 0, permission: "", capabilities: [], error: null, fix: null }] };
  return nul ? { ...s, cpuPct: null, memory: null, gpus: [], netInBps: null, netOutBps: null, apps: [], points: [], gpuPoints: [], collectors: [{ ...s.collectors[0], state: "unavailable", error: "The system refused the performance counters.", fix: "Restart Trinetra." }] } : s;
};
const tok = (total: number, calls: number) => ({ calls, uncached: total * 0.05, cacheRead: total * 0.8, cacheWrite: total * 0.1, output: total * 0.05, reasoning: null, total, apiEquivUsd: 3.2, unpricedCalls: 0, reportedUsd: null, failed: 0, unknownCalls: 0, latencyMsAvg: 5200 });
const group = (key: string, label: string, total: number) => ({ key, label, tok: tok(total, 60), sessions: 4, firstMs: T0 - 4e7, lastMs: T0 });
const session = (i: number) => ({ id: `s-${i}`, title: `Example session ${i + 1}`, app: i % 3 ? "Claude Code" : "Codex", project: "C:\\work\\example", model: "example-model", firstMs: T0 - 9e6 * (i + 1), lastMs: T0 - 1e6 * i, tok: tok(420_000 / (i + 1), 40), agents: i % 3 });
const vary = (t: number, m: any) => {
  const k = Math.abs(t - (T0 - 1_800_000)) < 120_000 ? 1 : 0.3 + noise(Math.floor(t / 60_000));
  if (nul) return { ...m, fromMs: null, cpuPct: null, memMb: null, gpus: [], netInBps: null, netOutBps: null, apps: [], appsS: null, appsNetS: null };
  return k === 1 ? m : { ...m, cpuPct: m.cpuPct * k, memMb: m.memMb * (0.7 + 0.3 * k), netInBps: m.netInBps * k, netOutBps: m.netOutBps * k, gpus: m.gpus.map((g: any) => ({ ...g, utilPct: g.utilPct * k })), apps: m.apps.map((a: any, i: number) => ({ ...a, netInBps: a.netInBps * (i % 2 ? k : 1 / k), cpuPct: a.cpuPct * k })) };
};
const v2: Record<string, (a: any) => unknown> = {
  system_now: (a) => system(a.sinceMs),
  traffic_series: ({ query: k }) => {
    const span = k.toMs - k.fromMs;
    const unit = span <= 900_000 ? 1000 : span <= 7_200_000 ? 20_000 : span <= 3 * 864e5 ? 60_000 : 3_600_000;
    const step = Math.ceil(Math.max(1000, span / k.bins) / unit) * unit, start = Math.floor(k.fromMs / step) * step;
    const n = Math.ceil((k.toMs - start) / step);
    return { startMs: start, stepMs: step, resolutionS: unit / 1000, oldestMs: T0 - 9 * 864e5, bins: Array.from({ length: n }, (_, i) => (nul || start + i * step < T0 - 5.5 * 864e5 ? null : span <= 200_000 ? [(3 + 28 * noise(i) * Math.abs(Math.sin(i / 7))) * Mbps, 2 * Mbps] : rate(start + i * step))) };
  },
  // other moments than the reference's differ, so that replay can be seen to change them
  moment: ({ tMs }) => vary(tMs, { tMs, fromMs: tMs - (tMs % 60_000), resolutionS: 60, cpuPct: 18, memMb: 22_282, memTotalMb: 32_768, gpus, netInBps: 24.8 * Mbps, netOutBps: 3.2 * Mbps, apps: APPS.slice(0, 9), appsS: 60, appsNetS: 300 }),
  app_icon: ({ id }) => ICONS[id] ?? null,
  tokens_status: () => ({ consent: scenario !== "noconsent", scanning: false, scanned: 0, toScan: 0, sources: [{ id: "claude_code", name: "Claude Code", detected: true, enabled: true, path: "C:\\Users\\example\\.claude", files: 12, bytes: 9e6, events: 4100, lastEventMs: T0, lastScanMs: T0, error: null, note: "Counts of every call" }], dbBytes: 4e6, retentionDays: 400 }),
  tokens_query: ({ query: k }) => {
    const groups = k.groupBy === "app" ? [group("Claude Code", "Claude Code", 940_000), group("Codex", "Codex", 340_000)] : k.groupBy === "session" ? [0, 1, 2, 3].map((i) => group(`s-${i}`, `Example session ${i + 1}`, 420_000 / (i + 1))) : [group("a", "Example", 1_280_000)];
    return { total: tok(1_280_000, 214), previous: tok(900_000, 180), groups, other: null, series: Array.from({ length: k.bins }, (_, i) => ({ t: k.fromMs + ((k.toMs - k.fromMs) * i) / k.bins, tok: tok(60_000 * noise(i), 9) })), sessions: [0, 1, 2, 3].map(session) };
  },
  tokens_session: () => ({ row: session(0), calls: Array.from({ length: 30 }, (_, i) => ({ id: `c${i}`, t: T0 - 6e6 + i * 2e5, model: "example-model", agent: null, uncached: 900, cacheRead: 20_000 + i * 900, cacheWrite: 1100, output: 700, reasoning: null, context: 22_000 + i * 900, apiEquivUsd: 0.04, latencyMs: 5100, status: "ok", sources: ["claude_code"] })), callsTotal: 30, agents: [], tools: [{ name: "Read", calls: 12 }], files: [], days: [], findings: [] }),
  tokens_budget: () => ({ dailyTokens: null, dailyUsd: null }),
  history_explore: ({ query: k }) => {
    const n = 180, step = (k.toMs - k.fromMs) / n;
    return { resolutionS: 60, binMs: step, bins: Array.from({ length: n }, (_, i) => { const t = k.fromMs + i * step, r = rate(t); return i > 40 && i < 48 ? { t, cpu: null, cpuMax: null, memMb: null, gpu: null, vramMb: null, netIn: null, netOut: null, tokens: null, files: null } : { t, cpu: 14 + 20 * noise(i), cpuMax: 40 + 50 * noise(i), memMb: 21_000 + 2000 * noise(i), gpu: 60 * noise(i + 3), vramMb: 5000, netIn: r[0], netOut: r[1], tokens: Math.round(9000 * noise(i)), files: null }; }), apps: APPS.slice(0, 8).map((a) => ({ id: a.id, name: a.name, cpu: a.cpuPct, memMb: a.privateMb, gpu: a.gpuPct, vramMb: a.vramMb, netBytes: (a.netInBps ?? 0) * 900 })), tokens: [group("C:\\work\\example", "example", 1_280_000)], insights: [], oldestMs: T0 - 9 * 864e5, notes: [] };
  },
  insights_list: () => ({ items: [0, 1, 2].map((i) => ({ id: `i${i}`, kind: "network", t: T0 - 7e6 * (i + 1), endMs: null, title: ["More sent than usual", "A program not seen before", "GPU busy for longer than usual"][i], what: "Firefox sent 1.2 GB between 14:00 and 15:00.", why: "Its usual hour here is under 90 MB (41 hours in 9 days).", appId: "firefox", appName: "Firefox", evidence: "measured", confidence: "medium", link: { view: "app", id: "firefox", fromMs: T0 - 7e6, toMs: T0 }, dismissed: false })), summary: [{ label: "Last night", findings: 1, tokens: 120_000, netBytes: 9e8, newDestinations: 4 }, { label: "Today", findings: 2, tokens: 1_280_000, netBytes: 9.6e9, newDestinations: 11 }], learning: null }),
  insights_prefs: () => ({ sensitivity: "normal", watchCountries: [], watchHosts: [], suppressed: [] }),
  app_explore: ({ id }) => ({ app: APPS.find((a) => a.id === id) ?? APPS[0], users: ["example"], startedMs: T0 - 9e6, path: "C:\\Example\\app.exe", procs: [], links: [], models: [], minutes: [], files: [], tokens: null, insights: [], destinations: [{ kind: "network", name: "Example Network", asn: "64496", bytesIn: 4e7, bytesOut: 2e6 }] }),
  files_status: () => ({ enabled: false, folders: [], excluded: [], retentionDays: 30, watching: 0, events: 0, lost: 0, error: null, attribution: "" }),
  gateway_status: () => ({ enabled: false, running: false, address: null, port: 4141, error: null, requests: 0, active: 0, eventsDropped: 0, providers: [], clients: [], instructions: [] }),
};
const period = (rx: number, tx: number) => ({ start: T0 / 1000 - 7e4, end: T0 / 1000, rx, tx, recRx: 0, recTx: 0, measuredSecs: nul ? 0 : 7e4, state: "measured" });
const GB = 1024 ** 3;
const plain: Record<string, (a: any) => unknown> = {
  ai_status: () => ({ built: true, enabled: true, restartNeeded: false, cloudAnswers: false }),
  now: () => ({ state: "running", message: null, paused: false, interface: "Ethernet", apps: APPS.map((a) => ({ id: a.id, name: a.name, kind: "process", path: a.exe, iconKey: null, connections: 2, activeConnections: 1, bandwidth: { rateIn: a.netInBps, rateOut: a.netOutBps, totalIn: 1e8, totalOut: 1e7 } })), appNames: [], gaps: [], gap: null, places: [], timeline: [] }),
  acct_report: () => ({ granularity: "hour", resolution: "hour", periods: [], total: nul ? period(0, 0) : period(8.4 * GB, 1.2 * GB), peak: null, interfaces: [{ id: "eth", name: "Ethernet", kind: "physical", detail: "Example Ethernet", lastSeen: T0 / 1000, internet: true }, { id: "wifi", name: "Wi-Fi", kind: "physical", detail: "Example Wi-Fi", lastSeen: T0 / 1000, internet: true }], included: ["eth"], recordingSince: T0 / 1000 - 1e6, notes: [] }),
  glance_settings: () => ({ hotkey: "", hotkeyError: null, widget: false, hud: false, overlay: false, liveWindows: true, overlayOffset: [0, 0], overlayHotkey: "CommandOrControl+Shift+O", mainHotkey: "CommandOrControl+Shift+Space", mainHotkeyError: null }),
  live_sessions: () => ({ more: 0, sessions: APPS.slice(0, 5).map((a, i) => ({ id: i, app: a.id, appName: a.name, direction: "out", protocol: "TCP", local: "192.0.2.10", localPort: 50_000 + i, remote: `198.51.100.${i + 1}`, remotePort: 443, host: `host${i}.example.com`, service: "HTTPS", organisation: "Example Network", asn: "64496", country: "", portProtocol: "HTTPS", bytesIn: 4e7 / (i + 1), bytesOut: 2e6, packetsIn: 4e4, packetsOut: 9e3, rateIn: a.netInBps, rateOut: a.netOutBps, observedSecs: 300 * (i + 1), idleSecs: i, active: i < 4, attribution: "confirmed", own: false })) }),
  live_monitors: () => [{ name: "Example display", primary: true, width: 2560, height: 1440 }],
  app_lifecycle: () => [`${Math.floor(T0 / 1000) - 9000} start: pid 1, version 0.0.0`],
  usage_network: ({ bounds }) => ({ cells: bounds.slice(1).flatMap((_: number, bin: number) => APPS.slice(0, 4).map((a, i) => ({ bin, a: a.id, b: "x", label: "Example", bytesIn: (3e8 * noise(bin * 5 + i)) / (i + 1), bytesOut: (4e7 * noise(bin + i)) / (i + 1) }))), covered: bounds.slice(1).map(() => 1), retentionHours: 720, oldest: T0 / 1000 - 1e6, dailyDays: 400 }),
  lab_status: () => ({ mode: "everyday", retainedPackets: 0 }),
  "plugin:window|is_decorated": () => false,
  "plugin:window|is_maximized": () => false,
};
(window as any).__TAURI_INTERNALS__ = {
  metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
  transformCallback: () => 0,
  invoke: async (cmd: string, a: any) => {
    if (cmd === "v2" && v2[a.name]) return structuredClone(v2[a.name](a.args ?? {}));
    if (plain[cmd]) return structuredClone(plain[cmd](a ?? {}));
    if (cmd.startsWith("plugin:")) return 0;
    console.warn("not in fixtures:", cmd, a?.name ?? "");
    throw `not in fixtures: ${cmd} ${a?.name ?? ""}`;
  },
};
(window as any).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
const { default: App } = await import("../../src/App");
const { replayAt } = await import("../../src/v2/deck/replay");
if (q.has("at")) replayAt(T0 - 3_600_000 * (1 - +q.get("at")!), 20_000);
createRoot(document.getElementById("root")!).render(<App />);
