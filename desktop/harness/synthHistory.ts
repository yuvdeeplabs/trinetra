// SYNTHETIC 14-day per-minute history for the UI harness only (layout and pattern review; never
// shipped, never shown as real). Ported from explore/history.ts and shaped as the backend's
// pulse_overview (OverviewBin) and history (HistorySnapshot) answers. `calm`: an ordinary
// fortnight with no incidents; otherwise workdays with builds, gaming evenings, local AI sessions,
// two nights powered off, a network incident and an overheating episode.
interface Min {
  t: number;
  cpu: number | null;
  aiCpu: number | null;
  mem: number | null;
  gpu: number | null;
  temp: number | null;
  rtt: number | null;
  loss: number | null;
  down: number | null;
  up: number | null;
}

function rng(seed: number) {
  let s = seed >>> 0;
  return () => (s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32;
}

function minutes(now: number, calm: boolean, days = 14): Min[] {
  const r = rng(7);
  const n = (a: number) => (r() - 0.5) * 2 * a;
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  const t0 = start.getTime() - (days - 1) * 86_400_000;
  const end = Math.floor(now / 60_000) * 60_000;
  const out: Min[] = [];
  let temp = 48;
  let burst = 0;
  for (let t = t0; t <= end; t += 60_000) {
    const d = Math.floor((t - t0) / 86_400_000);
    const h = new Date(t).getHours() + new Date(t).getMinutes() / 60;
    const weekend = [5, 6, 12, 13].includes(d);
    // the history starts two days in; two nights powered off
    const off = d < 2 || ((d === 3 || d === 9) && (h < 9.5 || h > 23.5));
    const asleep = h < 7.5 || h > 23.8;
    if (off) {
      out.push({ t, cpu: null, aiCpu: null, mem: null, gpu: null, temp: null, rtt: null, loss: null, down: null, up: null });
      continue;
    }
    const gaming = !calm && ((h >= 20 && h < 23 && [2, 4, 5, 8, 11, 12].includes(d)) || (weekend && h >= 14 && h < 17.5));
    const work = !weekend && h >= 9 && h < 18;
    const aiSession = !calm && ((d % 3 === 1 && h >= 10.5 && h < 11.4) || (d === 7 && h >= 15 && h < 16.6) || (d === days - 1 && h >= 13 && h < 13.6) || (d === 10 && h >= 21 && h < 22));
    const incident = !calm && d === 6 && h >= 14 && h < 14.25;
    const hot = !calm && d === 11 && h >= 21.2 && h < 21.65;
    if (work && r() < (calm ? 0.004 : 0.012)) burst = 4 + Math.floor(r() * 9);
    let cpu = asleep ? 2 + n(1) : work ? 9 + n(4) : 5 + n(2);
    let gpu = asleep ? 0.5 : 2 + n(1.5);
    let mem = asleep ? 7200 : work ? 10_300 + n(500) : 8600 + n(300);
    let down = asleep ? 2e3 : work ? 90e3 + r() * 300e3 : 40e3 + r() * 80e3;
    let up = down * 0.15;
    let aiCpu = 0.2;
    if (burst > 0) {
      burst--;
      cpu = 55 + n(25);
      mem += 1800;
    }
    if (gaming) {
      gpu = 88 + n(8);
      cpu = Math.max(cpu, 30 + n(8));
      mem = Math.max(mem, 11_900 + n(300));
      down = 220e3 + n(60e3);
      up = 70e3 + n(15e3);
    }
    if (aiSession) {
      gpu = 94 + n(4);
      aiCpu = 6 + n(3);
      cpu = Math.max(cpu, 14 + n(4));
      mem += 1500;
    }
    if (hot) gpu = 99;
    const target = 40 + gpu * 0.36 + (gpu > 80 ? 4 : 0) + (hot ? 19 : 0);
    temp += (target - temp) * 0.35 + n(0.4);
    let rtt = 5 + n(1.5) + (gaming ? 2 : 0);
    let loss = r() < 0.004 ? 5 : 0;
    if (incident) {
      rtt = 160 + n(60);
      loss = 25 + n(15);
    }
    out.push({ t, cpu: Math.max(0, Math.min(100, cpu)), aiCpu, mem: Math.min(15_579, mem), gpu: Math.max(0, Math.min(100, gpu)), temp, rtt, loss, down: Math.max(0, down), up: Math.max(0, up) });
  }
  return out;
}

let cache: { calm: boolean; at: number; m: Min[] } | null = null;
function data(calm: boolean): Min[] {
  const now = Date.now();
  if (!cache || cache.calm !== calm || now - cache.at > 60_000) cache = { calm, at: now, m: minutes(now, calm) };
  return cache.m;
}

/** SYNTHETIC: pulse_overview's answer (same binning as backend/ai/pulse.rs `overview`). */
export function synthOverview(hours: number, bins: number, calm: boolean) {
  bins = Math.max(24, Math.min(2000, bins));
  const span = Math.max(1, Math.min(336, hours)) * 3_600_000;
  const to = Date.now();
  const from = to - span;
  const bin_ms = Math.max(60_000, Math.floor(span / bins));
  const n = Math.floor(span / bin_ms) + 1;
  const acc = Array.from({ length: n }, () => ({ cpu: [0, 0], ai: [0, 0], mem: [0, 0], gpu: [0, 0], rtt: [0, 0], loss: [0, 0], temp: null as number | null }));
  for (const m of data(calm)) {
    const k = Math.floor((m.t - from) / bin_ms);
    if (k < 0 || k >= n) continue;
    const a = acc[k];
    const add = (x: number[], v: number | null) => v != null && ((x[0] += v), x[1]++);
    add(a.cpu, m.cpu);
    add(a.ai, m.aiCpu);
    add(a.mem, m.mem);
    add(a.gpu, m.gpu);
    add(a.rtt, m.rtt);
    add(a.loss, m.loss);
    if (m.temp != null) a.temp = Math.max(a.temp ?? -Infinity, m.temp);
  }
  const avg = (x: number[]) => (x[1] ? x[0] / x[1] : null);
  return {
    from_ms: from,
    bin_ms,
    gpu_names: ["AMD Radeon 780M Graphics", "NVIDIA GeForce RTX 4080 Laptop GPU"],
    bins: acc.map((a, k) => ({ t_ms: from + k * bin_ms, cpu_avg: avg(a.cpu), ai_cpu_avg: avg(a.ai), mem_avg_mb: avg(a.mem), gpu_max: avg(a.gpu), /* the integrated chip drives the display */ gpus: [avg(a.cpu) == null ? null : 2 + avg(a.cpu)! * 0.22, avg(a.gpu)], temp_max_c: a.temp, rtt_avg_ms: avg(a.rtt), loss_pct: avg(a.loss) })),
  };
}

/** SYNTHETIC: the network history (5-minute totals, 24 h retention); buckets only where traffic was seen. */
export function synthNetHistory(calm: boolean) {
  const retentionHours = 24;
  const cut = Date.now() - retentionHours * 3_600_000;
  const per = new Map<number, { i: number; o: number }>();
  for (const m of data(calm)) {
    if (m.t < cut || m.down == null || m.up == null) continue;
    const s = Math.floor(m.t / 300_000) * 300;
    const p = per.get(s) ?? { i: 0, o: 0 };
    p.i += m.down * 60;
    p.o += m.up * 60;
    per.set(s, p);
  }
  return {
    retentionHours,
    bucketSeconds: 300,
    periods: [...per.entries()].map(([start, p]) => ({ start, bytesIn: Math.round(p.i), bytesOut: Math.round(p.o), topApps: [], topServices: [] })),
  };
}
