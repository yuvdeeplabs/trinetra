// Stacked columns over time. A period that was not recorded is drawn as a dotted base, never as a
// zero; pointing at a period reads it out, clicking one looks closer.
import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { fmt, nameOf, periodText, type Gran, type Measure } from "./model";

export interface Series {
  key: string;
  color: string;
  bins: (number | null)[];
  value: number | null;
}

/** A round axis top and its ticks; bytes step within their unit (kB, MB, GB) */
export function ticks(max: number, unit: Measure["unit"]): number[] {
  if (!(max > 0)) return [];
  const base = unit === "bytes" ? 1000 ** Math.floor(Math.log10(max) / 3) : 1;
  const raw = max / base / 3;
  const p = 10 ** Math.floor(Math.log10(raw));
  let step = [1, 2, 2.5, 5, 10].map((k) => k * p).find((s) => s >= raw * 0.999)! * base;
  if (unit === "count") step = Math.max(1, Math.round(step));
  return Array.from({ length: Math.ceil(max / step) }, (_, i) => (i + 1) * step);
}

interface Props {
  series: Series[];
  bounds: number[];
  covered: number[];
  gran: Gran;
  unit: Measure["unit"];
  height?: number;
  onPick?: (bin: number) => void;
  label: string;
}

const L = 64;
const T = 10;
const B = 26;

export default function Chart({ series, bounds, covered, gran, unit, height = 270, onPick, label }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(900);
  const [at, setAt] = useState<number | null>(null);
  useEffect(() => {
    const o = new ResizeObserver(([e]) => setW(Math.max(280, Math.round(e.contentRect.width))));
    if (box.current) o.observe(box.current);
    return () => o.disconnect();
  }, []);
  const n = bounds.length - 1;
  useEffect(() => setAt(null), [n, bounds[0]]);
  const totals = useMemo(() => Array.from({ length: n }, (_, i) => series.reduce((a, s) => a + (s.bins[i] ?? 0), 0)), [series, n]);
  const marks = ticks(Math.max(0, ...totals), unit);
  const top = marks[marks.length - 1] ?? 1;
  const ph = height - T - B;
  const slot = (w - L) / Math.max(1, n);
  const bw = Math.max(1, Math.min(24, slot - Math.min(2, slot * 0.3)));
  const x = (i: number) => L + i * slot + (slot - bw) / 2;
  const y = (v: number) => T + ph - (v / top) * ph;

  // one label per so many periods, so they never touch
  const days = bounds[n] - bounds[0] > 86_400 * 2.5 && (gran === "hour" || gran === "5min");
  const step = Math.max(1, Math.ceil(66 / slot));
  const midnights = days ? bounds.slice(0, n).flatMap((b, i) => (new Date(b * 1000).getHours() === 0 && new Date(b * 1000).getMinutes() === 0 ? [i] : [])) : [];
  const skip = midnights.length > 1 ? Math.ceil(66 / ((midnights[1] - midnights[0]) * slot)) : 1;
  // over several days the midnights are named, otherwise the hours
  const labelled = (i: number) => (days ? midnights.indexOf(i) % skip === 0 : i % step === 0);
  const tickText = (i: number) => {
    const d = new Date(bounds[i] * 1000);
    const midnight = bounds[n] - bounds[0] > 86_400 * 1.5 && d.getHours() === 0 && d.getMinutes() === 0;
    if (gran === "day" || gran === "week" || midnight) return d.toLocaleDateString([], { month: "short", day: "numeric" });
    return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  };
  const drawn = useMemo(() => {
    const out = [];
    for (let i = 0; i < n; i++) {
      let acc = 0;
      const parts = series.filter((s) => (s.bins[i] ?? 0) > 0);
      for (const [k, s] of parts.entries()) {
        const y0 = y(acc);
        acc += s.bins[i]!;
        const tall = y0 - y(acc);
        const last = k === parts.length - 1;
        // a gap separates the parts, not a stroke
        const h = Math.max(0.75, tall - (last || tall < 4 ? 0 : 2));
        const r = last ? Math.min(4, bw / 2, h) : 0;
        const left = x(i);
        const d = r
          ? `M${left} ${y0}V${y0 - h + r}a${r} ${r} 0 0 1 ${r} ${-r}h${bw - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}V${y0}z`
          : `M${left} ${y0}v${-h}h${bw}v${h}z`;
        out.push(<path key={`${i}-${s.key}`} fill={s.color} d={d} />);
      }
    }
    return out;
  }, [series, w, height, n, top]);

  const move = (cx: number) => {
    const i = Math.floor((cx - box.current!.getBoundingClientRect().left - L) / slot);
    setAt(i >= 0 && i < n ? i : null);
  };
  const key = (e: KeyboardEvent) => {
    const d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (d) {
      e.preventDefault();
      setAt((v) => Math.max(0, Math.min(n - 1, v == null ? (d > 0 ? 0 : n - 1) : v + d)));
    } else if (e.key === "Enter" && at != null) onPick?.(at);
    else if (e.key === "Escape" && at != null) {
      e.stopPropagation();
      setAt(null);
    }
  };
  const here = at == null ? [] : series.map((s) => ({ ...s, v: s.bins[at] })).filter((s) => s.v != null && s.v > 0);
  const blank = (i: number) => covered[i] === 0 && totals[i] === 0;
  return (
    <div className="ux-chart" ref={box} onPointerMove={(e) => move(e.clientX)} onPointerLeave={() => setAt(null)}>
      <svg width={w} height={height} role="img" aria-label={label} tabIndex={0} onKeyDown={key} onClick={() => at != null && onPick?.(at)} className={onPick ? "pick" : ""}>
        {marks.map((t) => (
          <g key={t}>
            <line x1={L} x2={w} y1={y(t)} y2={y(t)} className="ux-grid" />
            <text x={L - 10} y={y(t) + 4} textAnchor="end">
              {fmt(unit, t)}
            </text>
          </g>
        ))}
        {at != null && <rect x={L + at * slot} y={T} width={slot} height={ph} className="ux-band" />}
        {drawn}
        {totals.map((_, i) => (
          <line key={i} x1={L + i * slot} x2={L + (i + 1) * slot} y1={T + ph} y2={T + ph} className={blank(i) ? "ux-missing" : "ux-base"} />
        ))}
        {totals.map((_, i) =>
          labelled(i) && L + i * slot + slot / 2 < w - 26 ? (
            <text key={i} x={L + i * slot + slot / 2} y={height - 7} textAnchor="middle">
              {tickText(i)}
            </text>
          ) : null,
        )}
      </svg>
      {at != null && (
        <div className="ux-tip" role="status" style={L + at * slot > w * 0.6 ? { right: w - (L + at * slot) + 10 } : { left: L + (at + 1) * slot + 10 }}>
          <p>{periodText(bounds[at], bounds[at + 1], gran)}</p>
          {blank(at) ? (
            <span className="ux-tipnone">Not recorded</span>
          ) : here.length === 0 ? (
            <span className="ux-tipnone">Nothing recorded in this period</span>
          ) : (
            <>
              {[...here].reverse().map((s) => (
                <span key={s.key}>
                  <i style={{ background: s.color }} />
                  <em>{nameOf(s.key)}</em>
                  <b>{fmt(unit, s.v)}</b>
                </span>
              ))}
              {here.length > 1 && (
                <span className="sum">
                  <i />
                  <em>Total</em>
                  <b>{fmt(unit, totals[at])}</b>
                </span>
              )}
              {covered[at] < 0.95 && <span className="ux-tipnone">Recorded for {Math.max(1, Math.round(covered[at] * 100))}% of this period</span>}
            </>
          )}
        </div>
      )}
    </div>
  );
}
