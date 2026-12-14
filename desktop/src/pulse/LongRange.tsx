// Pulse at long ranges (beyond 6 hours, up to the 14 days the per-minute history keeps): one heat
// strip per signal on the shared clock (brightness = intensity, hatched = no data, never dark as
// zero), so days fit on one screen and coincidences line up vertically. "Rhythm" folds one signal
// into days x time of day. Drag selects a range (summary, zoom: at 6 hours or less Pulse's detailed
// tracks take over); the wheel zooms at the pointer. Data: pulse_overview (per-minute history),
// the network history (5-minute totals, its own retention) and, up to 24 hours, reported agent calls.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { aiPulse, pulseOverview, type OverviewBin, type PulseOverview } from "../ai/aiApi";
import { fetchHistory, type HistorySnapshot } from "../api";
import { useLivePoll } from "../glance/live";
import { fetchLive } from "../live/api";
import { memText, rate } from "../live/format";
import { formatDuration, niceTicks } from "./time";

const HOUR = 3_600_000;
const DAY = 24 * HOUR;
export const MAX_LONG = 14 * DAY;
/** Ranges at or below this open in the detailed tracks */
export const DETAIL_MAX = 6 * HOUR;
const MIN_ZOOM = 15 * 60_000;
const LABEL_W = 150;
const ROW_H = 22;
const GAP = 2;
const GROUP_GAP = 9;
const DAY_H = 24;
const EP_H = 10;

type Win = { from: number; to: number };
type Ramp = "load" | "mem" | "heat" | "net" | "ai" | "loss" | "none";
/** v[i] covers [from + i*step, from + (i+1)*step); null = not sampled */
interface Series {
  from: number;
  step: number;
  v: (number | null)[];
}
interface Row {
  id: string;
  label: string;
  group: string;
  ramp: Ramp;
  agg: "mean" | "max";
  scale: (v: number) => number;
  fmt: (v: number) => string;
  /** what a cell is; shown as the label's tooltip */
  basis: string;
  series: Series | null;
  /** why the whole row has no data (series null) */
  why?: string;
  /** why a time before the series starts has no data */
  before?: string;
}

const lin = (lo: number, hi: number) => (v: number) => Math.max(0, Math.min(1, (v - lo) / (hi - lo)));
const log = (lo: number, hi: number) => (v: number) => (v <= lo ? 0 : Math.min(1, Math.log(v / lo) / Math.log(hi / lo)));
const pct = (v: number) => `${Math.round(v)} %`;

// Sequential ramps on the dark data surface: surface → hue → light tint, one hue per job (the live
// surfaces' chart palette). Loss uses the reserved critical red.
const RAMPS: Record<Ramp, [number, number, number][]> = {
  load: [[17, 26, 41], [28, 92, 128], [56, 163, 209], [205, 236, 247]],
  mem: [[17, 26, 41], [70, 52, 128], [157, 127, 240], [228, 220, 255]],
  heat: [[17, 26, 41], [110, 52, 30], [224, 112, 63], [255, 220, 180]],
  net: [[17, 26, 41], [32, 80, 92], [140, 196, 212], [226, 244, 248]],
  ai: [[17, 26, 41], [98, 74, 10], [196, 150, 15], [250, 228, 160]],
  loss: [[17, 26, 41], [120, 28, 36], [229, 72, 77], [255, 200, 200]],
  none: [[17, 26, 41], [17, 26, 41]],
};
function color(r: Ramp, x: number): string {
  const st = RAMPS[r];
  const p = Math.max(0, Math.min(0.999, x)) * (st.length - 1);
  const i = Math.floor(p);
  const f = p - i;
  const c = st[i].map((v, k) => Math.round(v + (st[i + 1][k] - v) * f));
  return `rgb(${c[0]},${c[1]},${c[2]})`;
}
const rampCss = (r: Ramp) => `linear-gradient(90deg, ${RAMPS[r].map((c) => `rgb(${c.join(",")})`).join(", ")})`;

/** Mean or max of the series over [t0, t1); a range narrower than one cell reads the cell at its middle. */
function agg(s: Series, t0: number, t1: number, how: "mean" | "max"): number | null {
  let i0: number, i1: number;
  if (t1 - t0 < s.step) {
    i0 = Math.floor(((t0 + t1) / 2 - s.from) / s.step);
    i1 = i0 + 1;
  } else {
    i0 = Math.floor((t0 - s.from) / s.step);
    i1 = Math.max(i0 + 1, Math.ceil((t1 - s.from) / s.step));
  }
  let sum = 0,
    n = 0,
    m = -Infinity;
  for (let i = Math.max(0, i0); i < Math.min(s.v.length, i1); i++) {
    const v = s.v[i];
    if (v == null) continue;
    sum += v;
    n++;
    if (v > m) m = v;
  }
  return n === 0 ? null : how === "max" ? m : sum / n;
}

function hatch(ctx: CanvasRenderingContext2D, dpr: number): CanvasPattern | string {
  const c = document.createElement("canvas");
  c.width = c.height = Math.round(6 * dpr);
  const x = c.getContext("2d");
  if (!x) return "#0d1420";
  x.fillStyle = "#0d1420";
  x.fillRect(0, 0, c.width, c.height);
  x.strokeStyle = "rgba(154,166,184,0.28)";
  x.lineWidth = dpr;
  x.beginPath();
  x.moveTo(0, c.height);
  x.lineTo(c.width, 0);
  x.stroke();
  return ctx.createPattern(c, "repeat") ?? "#0d1420";
}

const ovSeries = (ov: PulseOverview, f: (b: OverviewBin) => number | null): Series => ({ from: ov.from_ms, step: ov.bin_ms, v: ov.bins.map(f) });

function histSeries(h: HistorySnapshot, now: number, dir: "in" | "out"): Series {
  const step = h.bucketSeconds * 1000;
  const from = Math.floor((now - h.retentionHours * HOUR) / step) * step;
  const v: (number | null)[] = new Array(Math.max(0, Math.ceil((now - from) / step))).fill(null);
  for (const p of h.periods) {
    const i = Math.floor((p.start * 1000 - from) / step);
    if (i >= 0 && i < v.length) v[i] = (dir === "in" ? p.bytesIn : p.bytesOut) / h.bucketSeconds;
  }
  return { from, step, v };
}

// ---------- moments worth a look ----------
interface Moment {
  kind: "heat" | "loss" | "ai" | "off";
  text: string;
  from: number;
  to: number;
}
function moments(ov: PulseOverview | undefined, win: Win): Moment[] {
  if (!ov) return [];
  const out: Moment[] = [];
  const b = ov.bins;
  const first = b.findIndex((x) => x.cpu_avg != null);
  if (first < 0) return [];
  const scan = (kind: Moment["kind"], on: (x: OverviewBin) => boolean, minMs: number, text: (seg: OverviewBin[], ms: number) => string, start = 0) => {
    let s = -1;
    for (let i = start; i <= b.length; i++) {
      const hit = i < b.length && on(b[i]);
      if (hit && s < 0) s = i;
      if (!hit && s >= 0) {
        const ms = (i - s) * ov.bin_ms;
        const from = b[s].t_ms,
          to = b[i - 1].t_ms + ov.bin_ms;
        if (ms >= minMs && to > win.from && from < win.to) out.push({ kind, text: text(b.slice(s, i), ms), from, to });
        s = -1;
      }
    }
  };
  const mx = (seg: OverviewBin[], f: (x: OverviewBin) => number | null) => Math.max(...seg.map((x) => f(x) ?? -Infinity));
  const dur = (ms: number) => (ms >= HOUR ? `${(ms / HOUR).toFixed(ms >= 10 * HOUR ? 0 : 1)} h` : `${Math.round(ms / 60_000)} min`);
  scan("heat", (x) => (x.temp_max_c ?? 0) >= 90, 3 * 60_000, (g, ms) => `Hottest sensor at ${Math.round(mx(g, (x) => x.temp_max_c))} °C, ${dur(ms)}`);
  scan("loss", (x) => (x.loss_pct ?? 0) >= 10, 3 * 60_000, (g, ms) => {
    const r = mx(g, (x) => x.rtt_avg_ms);
    return `${Math.round(mx(g, (x) => x.loss_pct))} % probe loss${Number.isFinite(r) ? `, gateway up to ${Math.round(r)} ms` : ""}, ${dur(ms)}`;
  });
  scan("ai", (x) => (x.ai_cpu_avg ?? 0) >= 2, 10 * 60_000, (g, ms) => `AI processes busy (up to ${mx(g, (x) => x.ai_cpu_avg).toFixed(0)} % CPU), ${dur(ms)}`);
  // gaps after the first sample only: before it, the history simply had not started
  scan("off", (x) => x.cpu_avg == null, HOUR, (_g, ms) => `No data for ${dur(ms)} (computer off or Trinetra closed)`, first);
  return out.sort((p, q) => q.from - p.from);
}

/** "14 days", "3.5 days", "18 h", else formatDuration */
export const spanText = (ms: number) => (ms >= 2 * DAY - 60_000 ? `${+(ms / DAY).toFixed(ms % DAY < 60_000 || ms % DAY > DAY - 60_000 ? 0 : 1)} days` : ms >= 6 * HOUR ? `${+(ms / HOUR).toFixed(ms % HOUR < 60_000 ? 0 : 1)} h` : formatDuration(ms));
const fmtT = (t: number, day = true) =>
  new Date(t).toLocaleString([], day ? { weekday: "short", day: "numeric", hour: "2-digit", minute: "2-digit" } : { hour: "2-digit", minute: "2-digit" });
const sameDay = (a: number, b: number) => new Date(a).toDateString() === new Date(b).toDateString();
const fmtRange = (a: number, b: number) => `${fmtT(a)} – ${fmtT(b, !sameDay(a, b) || b - a >= 20 * HOUR)}`;
const startOfDay = (t: number) => {
  const d = new Date(t);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
};
const addDays = (t: number, n: number) => {
  const d = new Date(t);
  d.setDate(d.getDate() + n);
  return d.getTime();
};

function useBoxWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setW(el.clientWidth));
    ro.observe(el);
    setW(el.clientWidth);
    return () => ro.disconnect();
  }, []);
  return [ref, w];
}

export default function LongRange({ win: settled, onRange, plain = false }: { win: Win; onRange: (w: Win) => void; plain?: boolean }) {
  const [mode, setMode] = useState<"strips" | "rhythm">("strips");
  const [metric, setMetric] = useState("cpu");
  // wheel zoom moves the view at once; the shared range follows 250 ms after the last step
  const [draft, setDraft] = useState<Win | null>(null);
  const win = draft ?? settled;
  const span = win.to - win.from;
  useEffect(() => setDraft(null), [settled.from, settled.to]);

  // ---------- data (refreshed once a minute at most) ----------
  const hours = Math.min(336, Math.max(1, Math.ceil((Date.now() - settled.from) / HOUR)));
  const ov = useLivePoll(() => pulseOverview(hours, Math.min(2000, hours * 60)), [hours], 60_000);
  const rh = useLivePoll(() => pulseOverview(336, 2000), [], 60_000, mode === "rhythm");
  const hist = useLivePoll(() => fetchHistory(), [], 60_000);
  const callsOn = settled.to - settled.from <= DAY;
  const calls = useLivePoll(() => aiPulse(Math.floor(settled.from), Math.ceil(settled.to)), [settled.from, settled.to], 60_000, callsOn);
  const [memTotal, setMemTotal] = useState<number | null>(null);
  useEffect(() => {
    let alive = true;
    fetchLive(Date.now(), 0)
      .then((l) => alive && setMemTotal(l.memTotalMb))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const rows: Row[] = useMemo(() => {
    const o = ov.value;
    const now = Date.now();
    const notSampled = "not sampled";
    const s = (f: (b: OverviewBin) => number | null) => (o ? ovSeries(o, f) : null);
    const memMax = memTotal ?? Math.max(1, ...(o?.bins ?? []).map((b) => b.mem_avg_mb ?? 0));
    const h = hist.value;
    const histWhy = hist.error ? `network history unavailable: ${hist.error}` : "loading";
    const histBefore = h ? `not kept (history keeps ${h.retentionHours} h)` : undefined;
    let callSeries: Series | null = null;
    let callWhy = "shown for ranges up to 24 h";
    if (callsOn && calls.value) {
      const off = calls.value.unavailable.find((u) => u.startsWith("agent telemetry"));
      if (off) callWhy = off.includes("turned off") ? "AI observability is off" : off;
      else {
        const step = Math.max(60_000, Math.ceil((settled.to - settled.from) / 480 / 60_000) * 60_000);
        const v: (number | null)[] = new Array(Math.ceil((settled.to - settled.from) / step)).fill(0);
        for (const st of calls.value.steps) {
          if (st.kind !== "model_call") continue;
          const i = Math.floor((st.start_ms - settled.from) / step);
          if (i >= 0 && i < v.length) v[i] = (v[i] ?? 0) + 60_000 / step;
        }
        callSeries = { from: settled.from, step, v };
      }
    } else if (callsOn) callWhy = calls.error ?? "loading";
    return [
      { id: "cpu", label: "CPU", group: "res", ramp: "load", agg: "mean", scale: lin(0, 100), fmt: pct, basis: "whole computer, average", series: s((b) => b.cpu_avg), why: "loading", before: notSampled },
      { id: "mem", label: "Memory", group: "res", ramp: "mem", agg: "mean", scale: lin(memMax * 0.25, memMax), fmt: (v) => memText(v), basis: memTotal ? `in use, average, of ${memText(memTotal)}; brightness from a quarter to all of it` : "in use, average (total unknown: brightness relative to the highest)", series: s((b) => b.mem_avg_mb), why: "loading", before: notSampled },
      { id: "gpu", label: "GPU", group: "res", ramp: "load", agg: "mean", scale: lin(0, 100), fmt: pct, basis: "busiest GPU's load, average", series: s((b) => b.gpu_max), why: "loading", before: notSampled },
      { id: "temp", label: "Temperature", group: "res", ramp: "heat", agg: "max", scale: lin(40, 95), fmt: (v) => `${Math.round(v)} °C`, basis: "hottest CPU or GPU sensor as the drivers report it, maximum; 40 → 95 °C", series: s((b) => b.temp_max_c), why: "loading", before: notSampled },
      { id: "down", label: "Download", group: "net", ramp: "net", agg: "mean", scale: log(1e3, 5e6), fmt: (v) => rate(v), basis: "all monitored interfaces, 5-minute totals; 1 KB/s → 5 MB/s (log)", series: h ? histSeries(h, now, "in") : null, why: histWhy, before: histBefore },
      { id: "up", label: "Upload", group: "net", ramp: "net", agg: "mean", scale: log(1e3, 5e6), fmt: (v) => rate(v), basis: "all monitored interfaces, 5-minute totals; 1 KB/s → 5 MB/s (log)", series: h ? histSeries(h, now, "out") : null, why: histWhy, before: histBefore },
      { id: "rtt", label: "Latency to router", group: "net", ramp: "heat", agg: "max", scale: log(3, 300), fmt: (v) => `${v < 10 ? v.toFixed(1) : Math.round(v)} ms`, basis: "health probe round trip to the gateway; 3 → 300 ms (log)", series: s((b) => b.rtt_avg_ms), why: "loading", before: notSampled },
      { id: "loss", label: "Packet loss", group: "net", ramp: "loss", agg: "max", scale: lin(0, 30), fmt: (v) => `${v < 10 && v > 0 ? v.toFixed(1) : Math.round(v)} %`, basis: "health probes lost, all probes; 0 → 30 %", series: s((b) => b.loss_pct), why: "loading", before: notSampled },
      { id: "aicpu", label: "AI programs", group: "ai", ramp: "ai", agg: "mean", scale: lin(0, 15), fmt: (v) => `${v.toFixed(1)} % CPU`, basis: "CPU of recognised AI processes, average; 0 → 15 %", series: s((b) => b.ai_cpu_avg), why: "loading", before: notSampled },
      { id: "calls", label: "AI model calls", group: "ai", ramp: "ai", agg: "mean", scale: (v) => (v > 0 ? 0.45 + Math.min(0.55, v / 8) : 0), fmt: (v) => (v > 0 ? `${v < 1 ? v.toFixed(1) : Math.round(v)} a minute` : "none reported"), basis: "reported by agent telemetry", series: callSeries, why: callWhy },
      ...(!plain ? [{ id: "sec", label: "Security", group: "sec", ramp: "none" as const, agg: "max" as const, scale: () => 0, fmt: () => "", basis: "reserved", series: null, why: "not collected yet" }] : []),
    ];
  }, [ov.value, hist.value, hist.error, calls.value, calls.error, callsOn, memTotal, settled.from, settled.to, plain]);

  const layout = useMemo(() => {
    let y = EP_H;
    let g = "";
    return rows.map((r) => {
      if (g && r.group !== g) y += GROUP_GAP;
      g = r.group;
      const at = y;
      y += ROW_H + GAP;
      return { r, y: at };
    });
  }, [rows]);

  // Rhythm: rows are days, from the first day with data (at most 14)
  const rhRow = rows.find((r) => r.id === metric) ?? rows[0];
  const rhData = rh.value;
  const rhSeries = useMemo(() => {
    if (!rhData) return null;
    const f: Record<string, (b: OverviewBin) => number | null> = { cpu: (b) => b.cpu_avg, mem: (b) => b.mem_avg_mb, gpu: (b) => b.gpu_max, temp: (b) => b.temp_max_c, rtt: (b) => b.rtt_avg_ms, loss: (b) => b.loss_pct, aicpu: (b) => b.ai_cpu_avg };
    return f[metric] ? ovSeries(rhData, f[metric]) : null;
  }, [rhData, metric]);
  const days = useMemo(() => {
    if (!rhData) return [];
    const first = rhData.bins.find((b) => b.cpu_avg != null || b.gpu_max != null || b.rtt_avg_ms != null);
    const today = startOfDay(Date.now());
    // a bin is labelled by its start, which may fall just before the first sampled day
    const start = Math.max(first ? startOfDay(first.t_ms + rhData.bin_ms - 1) : today, addDays(today, -13));
    const out: number[] = [];
    for (let d = start; d <= today && out.length < 14; d = addDays(d, 1)) out.push(d);
    return out;
  }, [rhData]);

  const [boxRef, width] = useBoxWidth();
  const W = Math.max(100, width - LABEL_W);
  const H = mode === "strips" ? (layout.length ? layout[layout.length - 1].y + ROW_H : 0) : Math.max(1, days.length) * DAY_H;
  const xToT = useCallback((x: number) => (mode === "strips" ? win.from + (x / W) * span : (x / W) * DAY), [mode, win.from, span, W]);
  const tToX = (t: number) => ((t - win.from) / span) * W;

  // ---------- canvas: redrawn only when data, size, window or signal change ----------
  const cv = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = cv.current;
    if (!c || !width) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = Math.round(W * dpr);
    c.height = Math.round(H * dpr);
    const ctx = c.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, W, H);
    const hp = hatch(ctx, dpr);
    const now = Date.now();
    if (mode === "strips") {
      for (const { r, y } of layout) {
        for (let x = 0; x < W; x++) {
          const t0 = win.from + (x / W) * span,
            t1 = win.from + ((x + 1) / W) * span;
          const v = r.series ? agg(r.series, t0, t1, r.agg) : null;
          ctx.fillStyle = t0 > now ? "#0b1018" : v == null ? hp : color(r.ramp, r.scale(v));
          ctx.fillRect(x, y, 1.02, ROW_H);
        }
      }
    } else {
      days.forEach((d0, k) => {
        const d1 = addDays(d0, 1);
        for (let x = 0; x < W; x++) {
          const t0 = d0 + (x / W) * (d1 - d0),
            t1 = d0 + ((x + 1) / W) * (d1 - d0);
          const v = rhSeries ? agg(rhSeries, t0, t1, rhRow.agg) : null;
          ctx.fillStyle = t0 > now ? "#0b1018" : v == null ? hp : color(rhRow.ramp, rhRow.scale(v));
          ctx.fillRect(x, k * DAY_H, 1.02, DAY_H - 3);
        }
      });
    }
  }, [W, H, width, mode, win.from, span, layout, days, rhSeries, rhRow]);

  // ---------- pointer: readout, brush, wheel ----------
  const [hoverX, setHoverX] = useState<number | null>(null);
  const [hoverY, setHoverY] = useState(0);
  const [sel, setSel] = useState<{ a: number; b: number } | null>(null);
  const drag = useRef<number | null>(null);
  const plotRef = useRef<HTMLDivElement>(null);
  const local = (e: { clientX: number; clientY: number }) => {
    const r = plotRef.current!.getBoundingClientRect();
    return { x: Math.max(0, Math.min(W, e.clientX - r.left)), y: e.clientY - r.top };
  };
  useEffect(() => setSel(null), [settled.from, settled.to, mode]);
  const commit = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(commit.current), []);
  const go = useCallback(
    (w: Win, at = false) => {
      const now = Date.now();
      let s = Math.min(MAX_LONG, Math.max(MIN_ZOOM, w.to - w.from));
      let from = (w.from + w.to) / 2 - s / 2;
      if (from + s > now) from = now - s;
      if (from < now - MAX_LONG) from = now - MAX_LONG;
      s = Math.min(s, now - from);
      const r = { from: Math.round(from), to: Math.round(from + s) };
      clearTimeout(commit.current);
      if (at) {
        setDraft(null);
        onRange(r);
      } else {
        setDraft(r);
        commit.current = setTimeout(() => onRange(r), 250);
      }
    },
    [onRange],
  );
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e: WheelEvent) => {
    if (mode !== "strips" || !plotRef.current) return;
    e.preventDefault();
    const at = xToT(local(e).x);
    const f = e.deltaY > 0 ? 1.25 : 0.8;
    go({ from: at - (at - win.from) * f, to: at + (win.to - at) * f });
  };
  useEffect(() => {
    const el = plotRef.current;
    if (!el) return;
    const on = (e: WheelEvent) => wheel.current(e);
    el.addEventListener("wheel", on, { passive: false });
    return () => el.removeEventListener("wheel", on);
  }, []);

  const zoomTo = (from: number, to: number, pad = 0) => {
    let a = from - (to - from) * pad,
      b = to + (to - from) * pad;
    if (b - a < MIN_ZOOM) {
      const m = (a + b) / 2;
      a = m - MIN_ZOOM / 2;
      b = m + MIN_ZOOM / 2;
    }
    setMode("strips");
    go({ from: a, to: b }, true);
  };

  const openDay = (d: number) => {
    setMode("strips");
    go({ from: d, to: Math.min(Date.now(), addDays(d, 1)) }, true);
  };

  const hoverT = hoverX == null ? null : xToT(hoverX);
  const cell = span / W;
  const why = (r: Row, t: number) => (!r.series ? r.why ?? "no data" : t < r.series.from ? r.before ?? "no data" : t > Date.now() ? "not yet" : "not sampled");
  const readout =
    hoverT != null && mode === "strips" && drag.current == null
      ? rows.map((r) => {
          const v = r.series ? agg(r.series, hoverT, hoverT + cell, r.agg) : null;
          return { r, v, text: v == null ? why(r, hoverT) : r.id === "mem" && memTotal ? `${r.fmt(v)} of ${memText(memTotal)}` : r.fmt(v) };
        })
      : null;
  const rhDay = hoverX != null && mode === "rhythm" ? days[Math.floor(hoverY / DAY_H)] : undefined;
  const rhCell = (() => {
    if (rhDay == null || hoverX == null) return null;
    const d1 = addDays(rhDay, 1);
    const t0 = rhDay + (hoverX / W) * (d1 - rhDay);
    const v = rhSeries ? agg(rhSeries, t0, t0 + (d1 - rhDay) / W, rhRow.agg) : null;
    return { t: t0, text: t0 > Date.now() ? "not yet" : v == null ? "not sampled" : rhRow.fmt(v) };
  })();

  const selT = sel && Math.abs(sel.a - sel.b) >= 3 && mode === "strips" ? { from: xToT(Math.min(sel.a, sel.b)), to: xToT(Math.max(sel.a, sel.b)) } : null;
  const summary = selT
    ? rows
        .filter((r) => r.ramp !== "none")
        .map((r) => {
          const mean = r.series ? agg(r.series, selT.from, selT.to, "mean") : null;
          const max = r.series ? agg(r.series, selT.from, selT.to, "max") : null;
          return { r, text: mean == null || max == null ? why(r, selT.from) : r.agg === "max" ? `max ${r.fmt(max)}` : `${r.fmt(mean)} · max ${r.fmt(max)}`, none: mean == null };
        })
    : null;

  const eps = useMemo(() => moments(ov.value, win), [ov.value, win]);
  const ticks = useMemo(() => {
    if (mode === "rhythm") return [0, 3, 6, 9, 12, 15, 18, 21].map((h) => ({ x: (h / 24) * W, text: `${String(h).padStart(2, "0")}:00` }));
    // no label too close to an edge to fit
    const ts = niceTicks(win.from, win.to, W, 76).filter((t) => tToX(t) > 26 && tToX(t) < W - 34);
    const all = ts.map((t) => {
      const mid = new Date(t).getHours() === 0 && new Date(t).getMinutes() === 0;
      return { x: tToX(t), text: mid ? new Date(t).toLocaleDateString([], { weekday: "short", day: "numeric" }) : new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }), strong: mid };
    });
    // labels never touch: keep every k-th so neighbours are at least 64 px apart
    const gap = all.length > 1 ? all[1].x - all[0].x : Infinity;
    const k = Math.max(1, Math.ceil(64 / gap));
    return all.filter((_, i) => i % k === 0);
  }, [mode, win.from, win.to, W]); // eslint-disable-line react-hooks/exhaustive-deps

  const cellText = (ms: number) => (ms >= HOUR ? `${(ms / HOUR).toFixed(1)} h` : ms >= 60_000 ? `${Math.round(ms / 60_000)} min` : `${Math.round(ms / 1000)} s`);
  const resolution = ov.value ? Math.max(ov.value.bin_ms, cell) : null;
  const err = ov.error;

  return (
    <div className="spx">
      <div className="spx-bar">
        <h2 className="spx-title">
          {mode === "strips" ? (
            <>
              {fmtRange(win.from, win.to)} <small>· {spanText(span)}</small>
            </>
          ) : (
            <>
              {rhRow.label} <small>· {days.length} day{days.length === 1 ? "" : "s"} by time of day</small>
            </>
          )}
        </h2>
        <div className="spx-ctl">
          {mode === "rhythm" && (
            <select className="spx-select" value={metric} onChange={(e) => setMetric(e.target.value)} aria-label="Signal">
              {rows
                .filter((r) => ["cpu", "mem", "gpu", "temp", "rtt", "loss", "aicpu"].includes(r.id))
                .map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.label}
                  </option>
                ))}
            </select>
          )}
          <div className="spx-seg" role="group" aria-label="View">
            <button type="button" aria-pressed={mode === "strips"} onClick={() => setMode("strips")} title="One strip per signal on one clock">
              Strips
            </button>
            <button type="button" aria-pressed={mode === "rhythm"} onClick={() => setMode("rhythm")} title="One signal, days by time of day: recurring patterns line up">
              Rhythm
            </button>
          </div>
        </div>
      </div>

      <div className="spx-body">
        <div className="spx-surface" ref={boxRef}>
          <div className="spx-grid">
            <div className="spx-labels" style={{ width: LABEL_W, height: H }}>
              {mode === "strips"
                ? layout.map(({ r, y }) => (
                    <span key={r.id} className={`spx-label${r.series ? "" : " na"}`} style={{ top: y, height: ROW_H }} title={`${r.label}: ${r.series ? r.basis : r.why}`}>
                      <i style={{ background: r.ramp === "none" ? undefined : rampCss(r.ramp) }} className={r.ramp === "none" ? "na" : ""} aria-hidden="true" />
                      {r.label}
                    </span>
                  ))
                : days.map((d, k) => (
                    <button key={d} type="button" className="spx-label day" style={{ top: k * DAY_H, height: DAY_H - 3 }} onClick={() => openDay(d)} title="Open this day">
                      {new Date(d).toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" })}
                    </button>
                  ))}
            </div>
            <div
              className={`spx-plot ${mode}`}
              ref={plotRef}
              style={{ height: H }}
              tabIndex={0}
              aria-label={mode === "strips" ? "Heat strips. Drag to select a range, wheel to zoom, Escape clears the selection." : "Days by time of day. Click a day to open it."}
              onKeyDown={(e) => {
                if (e.key === "Escape" && sel) {
                  setSel(null);
                  e.stopPropagation();
                }
              }}
              onPointerMove={(e) => {
                const p = local(e);
                setHoverX(p.x);
                setHoverY(p.y);
                if (drag.current != null) setSel({ a: drag.current, b: p.x });
              }}
              onPointerLeave={() => setHoverX(null)}
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                const p = local(e);
                if (mode === "rhythm") {
                  const d = days[Math.floor(p.y / DAY_H)];
                  if (d != null) openDay(d);
                  return;
                }
                e.currentTarget.setPointerCapture(e.pointerId);
                drag.current = p.x;
                setSel(null);
              }}
              onPointerUp={() => {
                if (sel && Math.abs(sel.a - sel.b) < 3) setSel(null);
                drag.current = null;
              }}
            >
              <canvas ref={cv} style={{ width: W, height: H }} role="img" aria-label={mode === "strips" ? "Heat strips of system activity over time" : `${rhRow.label} by day and time of day`} />
              {mode === "strips" &&
                eps
                  .filter((m) => m.kind !== "off")
                  .map((m, i) => (
                    <div key={i} className={`spx-ep k-${m.kind}`} style={{ left: Math.max(0, tToX(m.from)), width: Math.max(3, tToX(Math.min(m.to, win.to)) - Math.max(0, tToX(m.from))) }} title={m.text} />
                  ))}
              {hoverX != null && <div className="spx-cursor" style={{ left: hoverX, top: mode === "strips" ? EP_H - 2 : 0 }} />}
              {mode === "rhythm" && rhDay != null && <div className="spx-dayhl" style={{ top: days.indexOf(rhDay) * DAY_H - 1, height: DAY_H - 1 }} />}
              {sel && Math.abs(sel.a - sel.b) >= 3 && <div className="spx-sel" style={{ left: Math.min(sel.a, sel.b), width: Math.abs(sel.a - sel.b), top: EP_H - 2 }} />}
              {hoverT != null && mode === "strips" && (
                <span className={`spx-at mono ${hoverX! > W - 120 ? "left" : ""}`} style={{ left: hoverX! }}>
                  {fmtT(hoverT)}
                </span>
              )}
            </div>
          </div>
          <div className="spx-axis mono" style={{ marginLeft: LABEL_W, width: W }} aria-hidden="true">
            {ticks.map((t, i) => (
              <span key={i} className={"strong" in t && t.strong ? "strong" : ""} style={{ left: t.x }}>
                {t.text}
              </span>
            ))}
          </div>
          <p className="spx-note">
            Brighter is more. <span className="spx-hatch" aria-hidden="true" /> hatched: no data, never zero.
            {mode === "strips" ? (
              <>
                {!plain && resolution ? ` One column ≈ ${cellText(resolution)}.` : ""} Drag to select, wheel to zoom{plain ? "." : "; at 6 h or less the detailed tracks open."}{" "}
                <span className="spx-key k-heat" />
                <span className="spx-key k-loss" />
                <span className="spx-key k-ai" /> marks above the strips: moments worth a look.
              </>
            ) : (
              " Each row is a day; habits and recurring work line up vertically. Click a day to open it."
            )}
            {err ? <span className="spx-err"> History unavailable: {err}</span> : null}
          </p>
        </div>

        <aside className="spx-side" aria-live="polite">
          {summary && selT ? (
            <div className="spx-panel">
              <p className="caps">Selection</p>
              <h3 className="mono">
                {fmtRange(selT.from, selT.to)} <small>· {spanText(selT.to - selT.from)}</small>
              </h3>
              <dl className="spx-read">
                {summary.map(({ r, text, none }) => (
                  <div key={r.id}>
                    <dt>{r.label}</dt>
                    <dd className={`mono${none ? " subtle" : ""}`}>{text}</dd>
                  </div>
                ))}
              </dl>
              <div className="spx-actions">
                <button type="button" className="on" onClick={() => zoomTo(selT.from, selT.to)} title="Sets the shared range: Pulse, River and Bindu open on it">
                  Zoom in{selT.to - selT.from <= DETAIL_MAX ? " · detailed tracks" : ""}
                </button>
                <button type="button" onClick={() => setSel(null)}>
                  Clear
                </button>
              </div>
            </div>
          ) : readout && hoverT != null ? (
            <div className="spx-panel">
              <p className="caps">At the pointer</p>
              <h3 className="mono">{fmtT(hoverT)}</h3>
              <dl className="spx-read">
                {readout.map(({ r, v, text }) => (
                  <div key={r.id}>
                    <dt>{r.label}</dt>
                    <dd className={`mono${v == null ? " subtle" : ""}`}>{text}</dd>
                  </div>
                ))}
              </dl>
            </div>
          ) : mode === "rhythm" ? (
            <div className="spx-panel">
              <p className="caps">Rhythm</p>
              {rhCell && rhDay != null ? (
                <>
                  <h3 className="mono">{fmtT(rhCell.t)}</h3>
                  <dl className="spx-read">
                    <div>
                      <dt>{rhRow.label}</dt>
                      <dd className="mono">{rhCell.text}</dd>
                    </div>
                  </dl>
                </>
              ) : (
                <p className="subtle">{rh.error ? `History unavailable: ${rh.error}` : !rhData ? "Loading…" : `${rhRow.label}: ${rhRow.basis}. Point at a cell for its value; click a day to open it.`}</p>
              )}
            </div>
          ) : (
            <div className="spx-panel">
              <p className="caps">Moments worth a look</p>
              {!ov.value ? (
                <p className="subtle">{err ? `History unavailable: ${err}` : "Loading…"}</p>
              ) : eps.length === 0 ? (
                <p className="subtle">Nothing stood out in this range: no sensor at 90 °C or more, no probe loss of 10 % or more, no busy AI processes, no gap of an hour or more.</p>
              ) : (
                <ul className="spx-eps">
                  {eps.slice(0, 9).map((m, i) => (
                    <li key={i}>
                      <button type="button" onClick={() => zoomTo(m.from, m.to, 0.5)} title="Zoom to this moment">
                        <i className={`k-${m.kind}`} aria-hidden="true" />
                        <span>{m.text}</span>
                        <span className="subtle mono">{fmtRange(m.from, m.to)}</span>
                      </button>
                    </li>
                  ))}
                  {eps.length > 9 && <li className="subtle">and {eps.length - 9} more; zoom in to see them.</li>}
                </ul>
              )}
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}
