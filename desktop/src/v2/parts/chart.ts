// Scales and canvas drawing of TimeChart, without React (measured by the fixtures page).
import { fmtDate, fmtTime, fmtUnit, type Unit } from "./fmt";

export interface Series {
  key: string;
  name: string;
  /** a CSS colour or `var(--v2-c1)` */
  color: string;
  /** same length as the chart's `t`; null = nothing recorded: drawn as a gap */
  values: (number | null)[];
  /** fill under the line; default: only when it is the single series */
  area?: boolean;
}
export type Range = [number, number];
/** Room around the plot, from the size of the chart's text */
export const padOf = (em: number) => ({ l: Math.round(em * 5), r: Math.round(em * 0.7), t: Math.round(em * 0.6), b: Math.round(em * 1.7) });

export interface Scale {
  w: number;
  h: number;
  em: number;
  pad: ReturnType<typeof padOf>;
  range: Range;
  top: number;
  yTicks: { v: number; label: string }[];
  xTicks: { t: number; label: string }[];
  x: (t: number) => number;
  y: (v: number) => number;
  time: (x: number) => number;
}

export function niceTicks(max: number, unit: Unit, fixed: boolean): { top: number; ticks: number[] } {
  let k = unit === "bits" ? 1 / 8 : 1;
  if (unit === "mb" || unit === "bytes") while (max / k >= 1024) k *= 1024;
  const m = Math.max(max / k, unit === "count" || unit === "tokens" || unit === "bytes" || unit === "rate" ? 4 : unit === "bits" ? 1e4 : 1e-6);
  const raw = m / 4;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((s) => s * mag).find((s) => s >= raw * 0.999)!;
  const top = fixed ? m : Math.ceil(m / step - 1e-9) * step;
  const ticks: number[] = [];
  for (let i = 0; i * step <= top * 1.0001; i++) ticks.push(i * step * k);
  return { top: top * k, ticks };
}

const S = 1000, M = 60 * S, H = 60 * M, D = 24 * H;
const STEPS = [1 * S, 2 * S, 5 * S, 10 * S, 15 * S, 30 * S, M, 2 * M, 5 * M, 10 * M, 15 * M, 30 * M, H, 2 * H, 3 * H, 6 * H, 12 * H, D, 2 * D, 7 * D, 14 * D, 28 * D];
export function timeTicks([from, to]: Range, max: number): { t: number; label: string }[] {
  const step = STEPS.find((s) => (to - from) / s <= max) ?? Math.ceil((to - from) / max / D) * D;
  const out: { t: number; label: string }[] = [];
  const off = (t: number) => new Date(t).getTimezoneOffset() * M;
  const z = off(from);
  for (let t = Math.ceil((from - z) / step) * step + z; t <= to; t += step) {
    // keeps whole hours and midnights across a clock change
    const u = step >= H ? t + off(t) - z : t;
    if (u < from || u > to) continue;
    const midnight = step >= H && new Date(u).getHours() === 0 && new Date(u).getMinutes() === 0;
    out.push({ t: u, label: midnight || step >= D ? fmtDate(u) : fmtTime(u, step < M) });
  }
  return out;
}

/** First index with t[i] >= v */
export function lower(t: number[], v: number): number {
  let a = 0, b = t.length;
  while (a < b) {
    const m = (a + b) >> 1;
    if (t[m] < v) a = m + 1;
    else b = m;
  }
  return a;
}
/** Whether sample `i` continues the line from the one before. Readings are slower in the background
 * (10 s) and after a restart (stored minutes): there the spacing of the neighbours counts */
export function joined(t: number[], i: number, gap: number): boolean {
  const d = t[i] - t[i - 1];
  if (d <= gap) return true;
  if (d > 100_000) return false;
  const near = Math.max(i > 1 ? t[i - 1] - t[i - 2] : 0, i + 1 < t.length ? t[i + 1] - t[i] : 0);
  return d <= near * (near < 30_000 ? 2.5 : 1.5);
}
/** Index of the sample nearest to `v`, or -1 when none is within `gap` */
export function nearest(t: number[], v: number, gap: number): number {
  const i = lower(t, v);
  const j = i > 0 && (i >= t.length || v - t[i - 1] <= t[i] - v) ? i - 1 : i;
  if (j >= t.length) return -1;
  return Math.abs(t[j] - v) <= gap || (i > 0 && i < t.length && joined(t, i, gap)) ? j : -1;
}
/** A pause between samples longer than this is a gap: three typical periods */
export function typicalGap(t: number[]): number {
  if (t.length < 3) return Infinity;
  const n = Math.min(200, t.length - 1);
  const d = Array.from({ length: n }, (_, i) => t[t.length - 1 - i] - t[t.length - 2 - i]).sort((a, b) => a - b);
  return Math.max(d[n >> 1] * 3, 1000);
}

export function makeScale(w: number, h: number, em: number, t: number[], series: Series[], range: Range, unit: Unit, yMax?: number | null, minTop = 0): Scale {
  let max = yMax ?? 0;
  if (yMax == null) {
    const a = lower(t, range[0]), b = lower(t, range[1] + 1);
    for (const s of series) for (let i = a; i < b; i++) if (s.values[i] != null && s.values[i]! > max) max = s.values[i]!;
    max = Math.max(max, minTop);
  }
  const { top, ticks } = niceTicks(max, unit, yMax != null);
  const PAD = padOf(em);
  const pw = Math.max(1, w - PAD.l - PAD.r), ph = Math.max(1, h - PAD.t - PAD.b), span = Math.max(1, range[1] - range[0]);
  return {
    w, h, em, pad: PAD, range, top,
    yTicks: ticks.map((v) => ({ v, label: fmtUnit[unit](v).replace(/\.0(?= )/, "") })),
    xTicks: timeTicks(range, Math.max(2, Math.floor(pw / (em * 5.4)))),
    x: (v) => PAD.l + ((v - range[0]) / span) * pw,
    y: (v) => PAD.t + ph - (Math.min(v, top) / top) * ph,
    time: (x) => range[0] + ((x - PAD.l) / pw) * span,
  };
}

/** `stamp`: x of the replayed moment's time stamp; axis words beneath it are left out */
export interface Ink { stamp?: number; text: string; axis: string; grid: string; font: string; colors: string[] }

export function drawChart(c: CanvasRenderingContext2D, dpr: number, s: Scale, t: number[], series: Series[], gap: number, ink: Ink) {
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  c.clearRect(0, 0, s.w, s.h);
  const PAD = s.pad, u = s.em / 20, base = s.h - PAD.b, right = s.w - PAD.r;
  // the dotted grid
  const xs = s.xTicks.map((k) => ({ label: k.label, x: Math.round(s.x(k.t)) + 0.5 }));
  c.lineWidth = Math.max(1, u);
  c.strokeStyle = ink.grid;
  c.setLineDash([Math.max(1, 2 * u), Math.max(2, 4 * u)]);
  c.beginPath();
  for (const k of s.yTicks) {
    const y = Math.round(s.y(k.v)) + 0.5;
    c.moveTo(PAD.l, y);
    c.lineTo(right, y);
  }
  for (const k of xs) {
    c.moveTo(k.x, PAD.t);
    c.lineTo(k.x, base);
  }
  c.stroke();
  c.setLineDash([]);
  c.save();
  c.beginPath();
  c.rect(PAD.l, 0, right - PAD.l, s.h);
  c.clip();
  const a = Math.max(0, lower(t, s.range[0]) - 1), b = Math.min(t.length, lower(t, s.range[1]) + 1);
  // more than one sample per pixel: keep each pixel column's lowest and highest, so peaks stay exact
  const dense = b - a > right - PAD.l;
  c.lineJoin = dense ? "bevel" : "round";
  c.lineCap = dense ? "butt" : "round";
  series.forEach((ser, n) => {
    const line = new Path2D();
    const fill = ser.area ?? series.length === 1 ? new Path2D() : null;
    const dots: [number, number][] = [];
    let pen = 0, x0 = 0, lx = 0, ly = 0, lt = 0;
    const lift = () => {
      if (pen === 1) dots.push([lx, ly]);
      if (pen > 1 && fill) {
        fill.lineTo(lx, base);
        fill.lineTo(x0, base);
        fill.closePath();
      }
      pen = 0;
    };
    const put = (x: number, y: number) => {
      if (pen === 0) {
        line.moveTo(x, y);
        fill?.moveTo(x, y);
        x0 = x;
      } else {
        line.lineTo(x, y);
        fill?.lineTo(x, y);
      }
      pen++;
      lx = x;
      ly = y;
    };
    for (let i = a; i < b; i++) {
      const v = ser.values[i];
      if (v == null || (pen > 0 && t[i] - lt > gap && !(t[i - 1] === lt && joined(t, i, gap)))) lift();
      if (v == null) continue;
      lt = t[i];
      const x = s.x(t[i]);
      if (!dense) {
        put(x, s.y(v));
        continue;
      }
      const px = Math.floor(x);
      let lo = v, hi = v, last = v;
      while (i + 1 < b && ser.values[i + 1] != null && Math.floor(s.x(t[i + 1])) === px) {
        last = ser.values[++i]!;
        if (last < lo) lo = last;
        if (last > hi) hi = last;
      }
      lt = t[i];
      put(x, s.y(v));
      if (hi !== lo) {
        put(x, s.y(lo));
        put(x, s.y(hi));
        put(x, s.y(last));
      }
    }
    lift();
    if (fill) {
      const g = c.createLinearGradient(0, PAD.t, 0, base);
      g.addColorStop(0, ink.colors[n]);
      g.addColorStop(1, "transparent");
      c.fillStyle = ink.colors[n];
      c.globalAlpha = 0.14;
      c.fill(fill);
      c.globalAlpha = 0.35;
      c.fillStyle = g;
      c.fill(fill);
      c.globalAlpha = 1;
    }
    c.strokeStyle = c.fillStyle = ink.colors[n];
    c.lineWidth = (dense ? 1.5 : 2.2) * Math.max(0.8, u);
    c.stroke(line);
    for (const [x, y] of dots) {
      c.beginPath();
      c.arc(x, y, Math.max(1.6, 2.4 * u), 0, 7);
      c.fill();
    }
  });
  c.restore();

  // the axes, over the series
  c.strokeStyle = ink.axis;
  c.fillStyle = ink.text;
  c.font = ink.font;
  c.lineWidth = Math.max(1, 1.5 * u);
  c.beginPath();
  c.moveTo(PAD.l, PAD.t);
  c.lineTo(PAD.l, base);
  c.lineTo(right, base);
  c.textBaseline = "middle";
  c.textAlign = "right";
  for (const k of s.yTicks) {
    const y = Math.round(s.y(k.v)) + 0.5;
    c.moveTo(PAD.l - 6 * u, y);
    c.lineTo(PAD.l, y);
    c.fillText(k.label, PAD.l - 13 * u, y);
  }
  c.textAlign = "center";
  for (const k of xs) {
    c.moveTo(k.x, base);
    c.lineTo(k.x, base + 5 * u);
    const half = c.measureText(k.label).width / 2;
    if (k.x - half > PAD.l - 30 * u && !(ink.stamp != null && Math.abs(k.x - ink.stamp) < half + 38 * u)) c.fillText(k.label, Math.min(k.x, s.w - half), base + 20 * u);
  }
  c.stroke();
}
