// V2 Now, app list and app explorer in a plain browser. EVERY VALUE HERE IS INVENTED.
// ?view=now|app|apps &scenario=busy|idle|null|noapps|tree|error &theme=dark|light &tab=<text of a tab>
// &pick=<digit> &bench=1 (redraw time of 4 series with 2,000 points each, written to the title and page)
import { useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles.css";
import type { AppExplore as Explored, AppRow, SystemNow } from "../../src/v2/api";
import AppExplore from "../../src/v2/apps/Explore";
import AppsList from "../../src/v2/apps/AppsList";
import Now from "../../src/v2/now/Now";
import { TimeChart, chartStats, type Range } from "../../src/v2/parts";

const q = new URLSearchParams(location.search);
const scenario = q.get("scenario") ?? "busy";
document.documentElement.dataset.theme = q.get("theme") ?? "dark";
if (!q.has("keep")) localStorage.removeItem("trinetra.v2.now.lock");
const busy = scenario === "busy" || scenario === "tree", none = scenario === "null";
const T0 = Date.now();
const wave = (t: number, k: number) => Math.sin(t / 19000 + k) * 0.5 + Math.sin(t / 4300 + k * 3) * 0.3 + Math.sin(t / 1100 + k * 7) * 0.2;
const cl = (v: number, a = 0, b = 100) => Math.max(a, Math.min(b, v));
const TOTAL = 32_510;

const app = (name: string, processes: number, cpuPct: number | null, privateMb: number | null, gpuPct: number | null, vramMb: number | null, io: [number, number] | null, net: [number, number] | null, publisher: string | null = null, what: string | null = null): AppRow => ({
  id: `c:\\program files\\${name.toLowerCase()}\\${name.toLowerCase()}.exe`, name, publisher, version: "1.4.2", exe: `C:\\Program Files\\${name}\\${name}.exe`, what, processes, cpuPct, ramMb: privateMb === null ? null : privateMb * 0.6, privateMb, gpuPct, vramMb, readBps: io?.[0] ?? null, writeBps: io?.[1] ?? null, netInBps: net?.[0] ?? null, netOutBps: net?.[1] ?? null,
});
function apps(now: number): AppRow[] {
  if (scenario === "noapps" || none) return [];
  const j = (v: number, k: number) => Math.max(0, v * (1 + 0.25 * wave(now, k)));
  const b = busy ? 1 : 0.04;
  return [
    app("Ollama", 2, j(11 * b, 1), 1420, busy ? j(91, 2) : 0, busy ? 10_840 : 0, [j(22_000, 3), 0], null, "Ollama", "Runs AI models on this computer"),
    app("Code Assistant", 6, j(6.4 * b, 4), 2310, 0, 118, [j(410_000, 5), j(96_000, 6)], [j(41_000, 7), j(9_200, 8)], "Example Software", "AI coding tool"),
    app("Browser", 24, j(4.8, 9), 3980, j(2.4, 10), 640, [j(88_000, 11), j(240_000, 12)], [j(1_900_000, 13), j(60_000, 14)], "Example Browser Inc.", "Web browser"),
    app("Notebook Runner", 3, j(8 * b, 15), 1890, 0, 0, [j(2_100_000, 16), j(5_400, 17)], null, null, null),
    app("Screen Recorder", 1, j(3.1 * b, 18), 420, busy ? j(6, 19) : 0, 310, [0, j(4_800_000 * b, 20)], null, "Example Media", null),
    app("Antimalware Service", 1, j(1.2, 21), 360, null, null, null, null, "Example Corporation", "Security scanner of the system"),
    app("Desktop Window Manager", 1, j(0.8, 22), 190, j(3, 23), 410, [0, 0], null, "Example Corporation", "Draws the windows"),
    app("Very Long Program Name That Somebody Thought Was A Good Idea Service Host", 12, 0.02, 95, null, null, [0, 0], [120, 60], null, "Hosts services"),
    ...Array.from({ length: 14 }, (_, i) => app(`Helper ${i + 1}`, 1, j(0.1, i), 12 + i * 9, null, null, [0, 0], null)),
  ];
}
const gpu = (t: number) => cl(busy ? (t > T0 - 260_000 ? 95 : 32) + 5 * wave(t, 1) : 3 + 3 * wave(t, 1));
const vram = (t: number) => (busy ? (t > T0 - 270_000 ? 12_340 : 1480) : 1350) + 20 * wave(t, 2);
const inGap = (t: number) => t > T0 - 190_000 && t < T0 - 165_000; // the collector paused
function system(since: number): SystemNow {
  const now = Date.now();
  const ts: number[] = [];
  for (let t = Math.ceil(Math.max(since + 1, now - 900_000) / 2000) * 2000; t <= now; t += 2000) ts.push(t);
  const cpu = (t: number) => cl(busy ? 34 + 16 * wave(t, 3) : 5 + 3 * wave(t, 3));
  const mem = (t: number) => (busy ? 24_300 : 13_900) + 260 * wave(t, 4);
  const disk = (t: number) => cl(busy ? 21 + 20 * wave(t, 5) : 1 + wave(t, 5));
  const nin = (t: number) => Math.max(0, 1_900_000 * (1 + 0.8 * wave(t, 6)));
  const nout = (t: number) => Math.max(0, 420_000 * (1 + 0.7 * wave(t, 8)));
  const base = { nowMs: now, apps: apps(now) };
  if (none)
    return {
      ...base, cpuPct: null, memory: null, gpus: [{ name: "Example GPU", utilPct: null, dedicatedUsedMb: null, dedicatedTotalMb: null, sharedUsedMb: null, tempC: null, powerW: null, engines: [] }], diskReadBps: null, diskWriteBps: null, diskBusyPct: null, netInBps: null, netOutBps: null, models: [], links: [], pressure: null,
      points: ts.map((t) => [t, null, null, null, null, null, null]), gpuPoints: [[]],
      collectors: [
        { id: "cpu", name: "CPU and memory counters", state: "unavailable", lastMs: null, everyMs: 2000, lost: 0, permission: "none", capabilities: [], error: "The system refused the performance counters.", fix: "Run lodctr /R in an administrator prompt, then restart Trinetra." },
        { id: "gpu", name: "GPU counters", state: "unavailable", lastMs: null, everyMs: 2000, lost: 0, permission: "none", capabilities: [], error: "The graphics driver doesn't offer them.", fix: "Install the current driver from the maker of the GPU." },
        { id: "process", name: "Processes", state: "unavailable", lastMs: null, everyMs: 2000, lost: 0, permission: "none", capabilities: [], error: "No process list.", fix: "Restart Trinetra." },
        { id: "net", name: "Network capture", state: "off", lastMs: null, everyMs: null, lost: 0, permission: "capture driver", capabilities: [], error: "The capture driver is not installed.", fix: "Install Npcap." },
      ],
    };
  const client = (i: number, open: boolean) => ({ appId: base.apps[i]?.id ?? "x", name: base.apps[i]?.name ?? "x", pid: 5000 + i * 412, open, lastMs: open ? now : now - 190_000 });
  return {
    ...base, cpuPct: cpu(now),
    memory: { totalMb: TOTAL, availableMb: TOTAL - mem(now), inUseMb: mem(now), commitMb: 38_400, commitLimitMb: 51_200, processPrivateMb: 21_900, processPrivateWsMb: busy ? 9400 : 6900, compressedMb: busy ? 5730 : 900, cacheMb: 6100, standbyMb: 5700, modifiedMb: 310, kernelPagedMb: 980, kernelNonpagedMb: 1420, gpuSharedMb: 820, residualMb: busy ? mem(now) - 17_840 : mem(now) - 10_510, processesUnreadable: 4, notes: ["Compressed memory belongs to programs, but Windows keeps it in one place.", "Part of the kernel's pageable memory may be in the page file."] },
    gpus: [
      { name: "NVIDIA GeForce RTX 5080", utilPct: gpu(now), dedicatedUsedMb: vram(now), dedicatedTotalMb: 16_384, sharedUsedMb: busy ? 640 : 210, tempC: busy ? 71 : 41, powerW: busy ? 248 : 9.4, engines: [{ name: "3D", pct: busy ? 6 : 1.4 }, { name: "Compute", pct: busy ? cl(gpu(now) - 2) : 0 }, { name: "VideoDecode", pct: busy ? 4.2 : 0 }, { name: "VideoEncode", pct: busy ? 11 : 0 }, { name: "Copy", pct: 0.3 }] },
      { name: "AMD Radeon 780M Graphics", utilPct: 4 + 3 * wave(now, 11), dedicatedUsedMb: null, dedicatedTotalMb: null, sharedUsedMb: 180, tempC: null, powerW: null, engines: [{ name: "3D", pct: 4 }] },
    ],
    diskReadBps: busy ? 2_600_000 : 90_000, diskWriteBps: busy ? 5_100_000 : 40_000, diskBusyPct: disk(now), netInBps: nin(now), netOutBps: nout(now),
    models: busy ? [{ engine: "Ollama", model: "example-coder:30b-q4", vramMb: 10_620, sizeMb: 12_100, contextLength: 32_768, expiresMs: now + 280_000, workerPid: 18_244, workerBasis: "measured", clients: [client(1, true), client(3, false)] }] : [],
    links: scenario === "noapps" ? [] : [1, 3].map((i) => ({ clientId: base.apps[i].id, clientName: base.apps[i].name, clientPid: 5000 + i * 412, serverId: base.apps[0].id, serverName: "Ollama", serverPid: 9120, port: 11434, connections: i * 7, firstMs: now - 800_000, lastMs: i === 1 ? now : now - 190_000, open: i === 1 })),
    pressure: busy ? { resource: "gpu", pct: 95, why: "95 % GPU busy time, average of the last 30 seconds" } : null,
    points: ts.map((t) => (inGap(t) ? [t, null, null, null, null, null, null] : [t, cpu(t), mem(t), disk(t), disk(t) * 360_000, nin(t), nout(t)])),
    gpuPoints: [ts.map((t) => (inGap(t) ? [t, null, null, null] : [t, gpu(t), vram(t), busy ? 640 : 210])), ts.map((t) => [t, cl(4 + 3 * wave(t, 11)), null, 180])],
    collectors: scenario === "noapps" ? [{ id: "process", name: "Processes", state: "degraded", lastMs: now, everyMs: 2000, lost: 3, permission: "none", capabilities: [], error: "The process list came back empty.", fix: "Restart Trinetra." }] : [{ id: "cpu", name: "CPU", state: "ok", lastMs: now, everyMs: 2000, lost: 0, permission: "none", capabilities: [], error: null, fix: null }],
  };
}
function explore(id: string, from: number, to: number): Explored {
  const s = system(0), now = Date.now();
  if (scenario === "error") throw "No record of this program";
  const a = s.apps.find((x) => x.id === id) ?? app("Ghost", 0, null, null, null, null, null, null);
  const few = none || scenario === "noapps" || a.processes === 0;
  const count = scenario === "tree" ? 24 : 5;
  return {
    app: few ? { ...a, publisher: null, version: null, exe: null } : a, users: few ? [] : ["DESKTOP\\someone"], startedMs: few ? null : now - 9_300_000, path: few ? null : a.exe,
    procs: few ? [] : Array.from({ length: count }, (_, i) => ({ id: `p${i}`, pid: 4000 + i * 88, parentId: i === 0 ? "outside" : i === 23 ? null : `p${i < 4 ? 0 : i % 3 === 0 ? i - 2 : (i % 3) + 1}`, name: i ? (i % 3 ? "helper.exe" : "renderer.exe") : `${a.name}.exe`, exe: a.exe, user: "DESKTOP\\someone", startedMs: now - 9_300_000 + i * 60_000, services: i === 2 ? ["ExampleUpdate", "ExampleSync"] : [], cpuPct: Math.max(0, 5 / (i + 1) + 0.4 * wave(now, i)), privateMb: 900 / (i + 1) + 20, wsMb: 1000 / (i + 1), gpuPct: i === 1 ? 88 : i > 6 ? null : 0, vramMb: i === 1 ? 10_600 : i > 6 ? null : 0, gpuSharedMb: null, readBps: i ? 0 : 412_000, writeBps: i ? 1200 * i : 96_000 })),
    destinations: few ? null : [],
    links: few ? [] : s.links, models: few ? [] : s.models,
    minutes: few ? [] : Array.from({ length: Math.min(1440, Math.floor((to - from) / 60_000)) }, (_, i) => { const t = from + i * 60_000; return i % 90 > 80 ? [t, null, null, null, null, null] : [t, cl(8 + 7 * wave(t / 20, 1)), 1300 + 400 * wave(t / 60, 2), cl(40 + 50 * wave(t / 30, 3)), 9000 + 1800 * wave(t / 50, 3), Math.max(0, 700_000 * (1 + wave(t / 20, 5)))]; }),
    files: few ? [] : [
      { t: now - 60_000, op: "modify", path: "C:\\work\\example-project\\src\\components\\navigation\\sidebar.tsx", from: null, appId: a.id, appName: a.name, session: "s1", basis: "reported", how: "The program's own record names this edit." },
      { t: now - 140_000, op: "rename", path: "C:\\work\\example-project\\build\\bundle.js", from: "C:\\work\\example-project\\build\\bundle.tmp", appId: a.id, appName: a.name, session: null, basis: "inferred", how: "Only this program wrote to the disk in that second." },
      { t: now - 400_000, op: "create", path: "C:\\work\\example-project\\notes.md", from: null, appId: a.id, appName: a.name, session: null, basis: "measured", how: "The system named the process that opened the file." },
    ],
    tokens: few ? null : { calls: 214, uncached: 184_000, cacheRead: 9_420_000, cacheWrite: 1_240_000, output: 203_000, reasoning: 61_000, total: 11_047_000, apiEquivUsd: 12.84, unpricedCalls: 3, reportedUsd: null, failed: 2, unknownCalls: 5, latencyMsAvg: 7400 },
    insights: few ? [] : [{ id: "i1", kind: "gpu", t: now - 900_000, endMs: now - 200_000, title: "GPU busy for longer than usual", what: "Above 90% for 12 minutes.", why: "Its usual busy period here is under 3 minutes (41 periods in 9 days).", appId: a.id, appName: a.name, evidence: "measured", confidence: "medium", link: { view: "history", id: "", fromMs: now - 900_000, toMs: now }, dismissed: false }],
  };
}
const calls: string[] = [];
(window as any).__TAURI_INTERNALS__ = {
  transformCallback: () => 0,
  invoke: async (cmd: string, a: any) => {
    if (cmd.startsWith("plugin:")) return 0;
    calls.push(cmd);
    if (cmd === "system_now") {
      if (scenario === "error") throw "The background service did not answer";
      return system(a.sinceMs);
    }
    if (cmd === "app_explore") return explore(a.id, a.fromMs, a.toMs);
    throw `not mocked: ${cmd}`;
  },
};
(window as any).__v2 = { calls, chartStats };

function Bench() {
  const N = 2000, [k, setK] = useState(0), [out, setOut] = useState("");
  const [data] = useState(() => {
    const t = Array.from({ length: N }, (_, i) => T0 - (N - i) * 1000);
    return { t, series: [1, 2, 3, 4].map((c) => ({ key: `${c}`, name: `Series ${c}`, color: `var(--v2-c${c})`, values: t.map((x, i) => (i % 400 > 390 ? null : 50 + 45 * wave(x, c))) })) };
  });
  const range: Range = [T0 - N * 1000 + k, T0 + k];
  const run = async () => {
    const js: number[] = [], all: number[] = [];
    for (let i = 1; i <= 60; i++) {
      const t0 = performance.now();
      setK(i * 200);
      await new Promise(requestAnimationFrame);
      const cv = document.querySelector("canvas")!;
      cv.getContext("2d")!.getImageData(0, 0, 1, 1); // waits for the pixels
      all.push(performance.now() - t0);
      js.push(chartStats.lastMs);
    }
    const med = (l: number[]) => [...l].sort((a, b) => a - b)[l.length >> 1].toFixed(2), p95 = (l: number[]) => [...l].sort((a, b) => a - b)[Math.floor(l.length * 0.95)].toFixed(2);
    setOut(`redraw script: median ${med(js)} ms, p95 ${p95(js)} ms; with frame wait and pixels: median ${med(all)} ms, p95 ${p95(all)} ms; canvas ${document.querySelector("canvas")!.width} px`);
  };
  return <div className="v2"><TimeChart title="Bench" t={data.t} series={data.series} unit="pct" yMax={100} range={range} height={260} /><button id="run" className="v2-btn" onClick={run}>Run</button><p id="out">{out}</p></div>;
}
function Page() {
  const [view, setView] = useState(q.get("view") ?? "now");
  const [id, setId] = useState(q.get("id") ?? apps(T0)[scenario === "tree" ? 2 : 0]?.id ?? "x");
  const [r, setR] = useState<Range>([T0 - 6 * 3_600_000, T0]);
  const [log, setLog] = useState("");
  const open = (x: string) => (setId(x), setView("app"));
  const say = (what: string) => (...a: unknown[]) => setLog(`${what} ${a.join(" ")}`);
  return (
    <div className="shell">
      <nav className="sidebar-stub" id="side">
        {["now", "apps", "app"].map((v) => <div key={v}><button className="v2-link" onClick={() => setView(v)}>{v}</button></div>)}
        <div id="log">{log}</div>
      </nav>
      <main className="content">
        {q.has("bench") ? <Bench /> : view === "now" ? <Now onApp={open} onSession={say("session")} onHistory={say("history")} onConnections={say("connections")} /> : view === "apps" ? <AppsList onApp={open} /> : <AppExplore id={id} fromMs={r[0]} toMs={r[1]} onApp={open} onSession={say("session")} onHistory={say("history")} onAddress={say("address")} onRange={(a, b) => setR([a, b])} />}
      </main>
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<Page />);
const until = (f: () => HTMLElement | null | undefined, go: (e: HTMLElement) => void) => { const i = setInterval(() => { const e = f(); if (e) (clearInterval(i), go(e)); }, 50); setTimeout(() => clearInterval(i), 5000); };
if (q.has("tab")) until(() => [...document.querySelectorAll<HTMLElement>("[role=tab]")].find((b) => b.textContent!.startsWith(q.get("tab")!)), (b) => b.click());
if (q.has("pick")) until(() => document.querySelector<HTMLElement>(".v2-gauge"), () => window.dispatchEvent(new KeyboardEvent("keydown", { key: q.get("pick")!, bubbles: true })));
if (q.has("scroll")) until(() => document.querySelector<HTMLElement>(".v2-table"), () => setTimeout(() => (document.querySelector(".content")!.scrollTop = +q.get("scroll")!), 300));
