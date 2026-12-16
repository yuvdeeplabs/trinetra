// Halo's data: the overview and network history cut into the slices of the clock face, the
// measures with their scales, and where a time sits on the face. Shared by Halo and Harmony.
import type { PulseOverview } from "../ai/aiApi";
import type { HistorySnapshot } from "../api";
import { memText, rate } from "../live/format";

export const MIN = 60_000;
export const HOUR = 60 * MIN;
export const DAY = 24 * HOUR;

export type HaloRange = "hour" | "day" | "week";
export const RANGES: { id: HaloRange; label: string; span: number; bins: number }[] = [
  { id: "hour", label: "Hour", span: HOUR, bins: 60 },
  { id: "day", label: "Day", span: DAY, bins: 288 },
  { id: "week", label: "Week", span: 7 * DAY, bins: 336 },
];

export type HaloMetric = "cpu" | "gpu" | "mem" | "net" | "ai" | "temp";
export interface MetricDef {
  id: HaloMetric;
  label: string;
  color: string;
  /** value -> 0..1 */
  scale: (v: number) => number;
  fmt: (v: number) => string;
  /** how one slice summarises its minutes */
  how: string;
  /** a percentage: the outer ring is the period's rounded peak (labelled), so quiet days stay readable */
  pct?: boolean;
}

export const lin = (a: number, b: number) => (v: number) => Math.max(0, Math.min(1, (v - a) / (b - a)));
export const logs = (a: number, b: number) => (v: number) => (v <= 0 ? 0 : Math.max(0, Math.min(1, Math.log(v / a) / Math.log(b / a))));

export function metricDefs(memTotal: number | null): MetricDef[] {
  return [
    { id: "cpu", label: "CPU", color: "#6cc3e6", scale: lin(0, 100), fmt: (v) => `${Math.round(v)}%`, how: "average use", pct: true },
    { id: "gpu", label: "Graphics", color: "#6fd3b4", scale: lin(0, 100), fmt: (v) => `${Math.round(v)}%`, how: "busiest graphics chip, average", pct: true },
    { id: "mem", label: "Memory", color: "#b39cf5", scale: memTotal ? lin(0, memTotal) : lin(0, 1), fmt: (v) => memText(v), how: memTotal ? `in use, of ${memText(memTotal)}` : "in use" },
    { id: "net", label: "Network", color: "#f0b07c", scale: logs(500, 5e6), fmt: (v) => rate(v), how: "download and upload, average (log scale)" },
    { id: "ai", label: "AI", color: "#e7c15d", scale: lin(0, 100), fmt: (v) => `${v.toFixed(v < 10 ? 1 : 0)}% CPU`, how: "CPU used by AI programs", pct: true },
    { id: "temp", label: "Temperature", color: "#f08e74", scale: lin(35, 95), fmt: (v) => `${Math.round(v)} °C`, how: "hottest sensor, maximum" },
  ];
}

/** One slice of the face: every measure, null where not measured */
export interface Slice {
  from: number;
  to: number;
  cpu: number | null;
  gpu: number | null;
  mem: number | null;
  net: number | null;
  ai: number | null;
  temp: number | null;
  ping: number | null;
  loss: number | null;
  /** Each GPU's average use, in the order of the overview's gpu_names */
  gpus: (number | null)[];
}

export function slices(ov: PulseOverview | undefined, hist: HistorySnapshot | undefined, from: number, span: number, n: number): Slice[] {
  const step = span / n;
  const out: Slice[] = Array.from({ length: n }, (_, i) => ({ from: from + i * step, to: from + (i + 1) * step, cpu: null, gpu: null, mem: null, net: null, ai: null, temp: null, ping: null, loss: null, gpus: [] }));
  if (ov) {
    // average (or maximum) of the overview bins inside each slice
    const acc = out.map(() => ({ n: 0, cpu: [0, 0], gpu: [0, 0], mem: [0, 0], ai: [0, 0], ping: [0, 0], temp: -Infinity, loss: -Infinity, gpus: (ov.gpu_names ?? []).map(() => [0, 0]) }));
    for (const b of ov.bins) {
      const i = Math.floor((b.t_ms - from) / step);
      if (i < 0 || i >= n) continue;
      const a = acc[i];
      const add = (k: "cpu" | "gpu" | "mem" | "ai" | "ping", v: number | null) => v != null && ((a[k][0] += v), (a[k][1] += 1));
      add("cpu", b.cpu_avg);
      add("gpu", b.gpu_max);
      add("mem", b.mem_avg_mb);
      add("ai", b.ai_cpu_avg);
      add("ping", b.rtt_avg_ms);
      b.gpus?.forEach((v, g) => v != null && a.gpus[g] && ((a.gpus[g][0] += v), (a.gpus[g][1] += 1)));
      if (b.temp_max_c != null) a.temp = Math.max(a.temp, b.temp_max_c);
      if (b.loss_pct != null) a.loss = Math.max(a.loss, b.loss_pct);
    }
    acc.forEach((a, i) => {
      const avg = (p: number[]) => (p[1] ? p[0] / p[1] : null);
      Object.assign(out[i], { cpu: avg(a.cpu), gpu: avg(a.gpu), mem: avg(a.mem), ai: avg(a.ai), ping: avg(a.ping), gpus: a.gpus.map(avg), temp: Number.isFinite(a.temp) ? a.temp : null, loss: Number.isFinite(a.loss) ? a.loss : null });
    });
  }
  if (hist) {
    // network: 5-minute totals; a slice takes the buckets that start inside it, or the one that covers it
    const bstep = hist.bucketSeconds * 1000;
    const by = new Map(hist.periods.map((p) => [p.start * 1000, (p.bytesIn + p.bytesOut) / hist.bucketSeconds]));
    const kept = Date.now() - hist.retentionHours * HOUR;
    for (const s of out) {
      if (s.to < kept) continue;
      const vals: number[] = [];
      for (let t = Math.floor(s.from / bstep) * bstep; t < s.to; t += bstep) if (t + bstep > s.from) vals.push(by.get(t) ?? 0);
      // buckets with no traffic are stored as absent: inside retention and while measured they mean zero
      s.net = s.cpu == null && s.gpu == null ? null : vals.length ? vals.reduce((a, b) => a + b, 0) / vals.length : null;
    }
  }
  return out;
}

export const valueOf = (s: Slice, m: HaloMetric) => s[m];

export function clockLabels(range: HaloRange, now: number): { a: number; text: string; strong?: boolean }[] {
  if (range === "hour") return [0, 15, 30, 45].map((m) => ({ a: m / 60, text: `:${String(m).padStart(2, "0")}` }));
  if (range === "day") return [0, 3, 6, 9, 12, 15, 18, 21].map((h) => ({ a: h / 24, text: h % 6 === 0 ? `${String(h).padStart(2, "0")}:00` : "", strong: h % 6 === 0 }));
  // week: Monday at the top; label each day at its middle
  const names = Array.from({ length: 7 }, (_, d) => new Date(2024, 0, 1 + d).toLocaleDateString([], { weekday: "short" }));
  void now;
  return names.map((t, d) => ({ a: (d + 0.5) / 7, text: t }));
}

/** Position on the face (0..1 clockwise from the top) of a time */
export function faceAt(range: HaloRange, t: number): number {
  const d = new Date(t);
  if (range === "hour") return (d.getMinutes() * 60 + d.getSeconds()) / 3600;
  if (range === "day") return (d.getHours() * 3600 + d.getMinutes() * 60 + d.getSeconds()) / 86400;
  const dow = (d.getDay() + 6) % 7; // Monday = 0
  return (dow * 86400 + d.getHours() * 3600 + d.getMinutes() * 60) / (7 * 86400);
}

export const timeText = (range: HaloRange, a: number, b: number) => {
  const f = (t: number) => new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  if (range === "week") return `${new Date(a).toLocaleDateString([], { weekday: "long", day: "numeric", month: "short" })}, ${f(a)}–${f(b)}`;
  return `${f(a)}–${f(b)}`;
};

/** A percentage ring's full scale: the period's peak rounded up (at least 10 %), so quiet days stay readable */
export const pctTop = (peak: number) => [10, 20, 25, 40, 50, 60, 80, 100].find((v) => v >= peak) ?? 100;
