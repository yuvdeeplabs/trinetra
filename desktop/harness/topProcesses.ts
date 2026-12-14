// SYNTHETIC fixture (layout only): live_snapshot.topProcesses for the Mosaic page in the harness.
// The shape is the backend's hw::TopProc; names are generic, executable paths are placeholders
// (the harness's network apps use their names as ids, so `exe` equals those names to link them).
const w = (t: number, k: number) => 1 + 0.12 * Math.sin(t / 7000 + k);
export function topProcesses(t: number, busy: boolean) {
  const g = busy;
  const p = (name: string, exe: string | null, processes: number, cpu: number, rss: number, gpu: [number, number, number | null][] = []) => ({
    name,
    exe,
    processes,
    cpu_pct: cpu,
    rss_mb: rss,
    gpu: gpu.map(([device, util_pct, dedicated_mb]) => ({ device, util_pct, dedicated_mb })),
  });
  return [
    ...(g ? [p("cs2", "cs2", 1, 31 * w(t, 1), 3300, [[0, 78 * w(t, 2), 6400]])] : []),
    p("msedge", "Browser", 23, 4.2 * w(t, 3), 2900 * w(t, 4), [[1, 6 * w(t, 5), 380]]),
    p("Code", "VS Code", 11, 2.4 * w(t, 8), 1500),
    p("steamwebhelper", "Steam Client WebHelper", 6, 1.1 * w(t, 6), 640, [[1, 1.5, 90]]),
    p("Discord", "Discord", 5, 1.6 * w(t, 7), 720, [[1, 2.1, 140]]),
    p("trinetra", "C:/Apps/Trinetra/trinetra.exe", 6, 0.4 * w(t, 9), 310, [[1, 0.6, 60]]),
    p("MsMpEng", null, 1, 0.9 * w(t, 10), 260),
    p("claude", "Claude Code", 1, 2.7, 168),
    p("explorer", null, 1, 0.3, 140, [[1, 0.4, 40]]),
    p("dwm", null, 1, 1.2, 120, [[1, 3.5, 150], [0, 0.5, 20]]),
    p("ollama", null, 2, 0.1, 38, [[0, 0, 0.02]]),
    p("svchost", null, 74, 1.4, 980),
    p("SearchHost", null, 1, 0.1, 95),
  ];
}
