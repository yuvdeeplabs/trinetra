// Time-axis area chart for the live surfaces. One unit per chart (never two y-scales): a second
// series is drawn only when it shares the unit (download and upload; total CPU and its AI share).
// Missing samples break the line; a long silence is drawn as a hatched "no data" band, never as 0.
import { useMemo, useRef, useState } from "react";

export interface Series {
  /** [time ms, value | null] */
  points: [number, number | null][];
  /** CSS colour of the mark (chart palette) */
  color: string;
  label: string;
  area?: boolean;
}

interface Props {
  series: Series[];
  now: number;
  spanMs: number;
  /** y maximum; auto (nice) when omitted */
  max?: number;
  height: number;
  format: (v: number) => string;
  /** Text for the screen reader summary */
  label: string;
  /** Samples further apart than this are a gap */
  gapMs?: number;
  /** Scale label (top left, inside the plot) */
  axis?: boolean;
  /** Time labels under the plot ("2 min ago", "now") */
  times?: boolean;
}

const W = 1000;

function niceMax(v: number): number {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 1.5, 2, 3, 4, 5, 6, 8, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}

function ago(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s ago`;
  const m = Math.floor(s / 60);
  return s % 60 ? `${m} min ${s % 60} s ago` : `${m} min ago`;
}

export function spanLabel(ms: number): string {
  return ms >= 60_000 ? `${Math.round(ms / 60_000)} min` : `${Math.round(ms / 1000)} s`;
}

export default function Chart({ series, now, spanMs, max, height, format, label, gapMs = 25_000, axis = true, times = false }: Props) {
  const t0 = now - spanMs;
  const yMax = useMemo(() => max ?? niceMax(Math.max(0, ...series.flatMap((s) => s.points.filter((p) => p[0] >= t0).map((p) => p[1] ?? 0)))), [max, series, t0]);
  const x = (t: number) => ((t - t0) / spanMs) * W;
  const y = (v: number) => height - (Math.min(v, yMax) / yMax) * (height - 2) - 1;
  const { paths, gaps } = useMemo(() => {
    const gaps: [number, number][] = [];
    const paths = series.map((s) => {
      // the sample just before the window lets the line enter from the left edge; it is cut at
      // the edge (interpolated), never drawn outside the chart
      const first = s.points.findIndex((p) => p[0] >= t0);
      const pts = first < 0 ? [] : s.points.slice(Math.max(0, first - 1));
      let line = "";
      let area = "";
      let run: [number, number][] = [];
      const close = () => {
        if (run.length) {
          line += run.map(([a, b], k) => `${k ? "L" : "M"}${a.toFixed(1)},${b.toFixed(1)}`).join("");
          if (s.area) area += `M${run[0][0].toFixed(1)},${height}` + run.map(([a, b]) => `L${a.toFixed(1)},${b.toFixed(1)}`).join("") + `L${run[run.length - 1][0].toFixed(1)},${height}Z`;
        }
        run = [];
      };
      let prev: number | null = null;
      for (const [t, v] of pts) {
        if (prev !== null && t - prev > gapMs) {
          close();
          if (s === series[0]) gaps.push([Math.max(prev, t0), t]);
        }
        if (v === null) close();
        else if (t < t0) {
          const nx = pts.find((p) => p[0] >= t0);
          if (nx && nx[1] !== null && nx[0] - t <= gapMs) run.push([0, y(v + ((nx[1] - v) * (t0 - t)) / (nx[0] - t))]);
        } else run.push([x(t), y(v)]);
        prev = t;
      }
      close();
      const firstT = pts.find((p) => p[0] >= t0)?.[0];
      if (s === series[0] && firstT !== undefined && firstT - t0 > gapMs && !(pts[0] && pts[0][0] < t0 && firstT - pts[0][0] <= gapMs)) gaps.unshift([t0, firstT]);
      return { line, area };
    });
    return { paths, gaps };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [series, t0, spanMs, yMax, height, gapMs]);

  const box = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<number | null>(null);
  const at = hover === null ? null : t0 + hover * spanMs;
  const readout =
    at === null
      ? null
      : series.map((s) => {
          let best: [number, number | null] | null = null;
          for (const p of s.points) if (!best || Math.abs(p[0] - at) < Math.abs(best[0] - at)) best = p;
          return { s, v: best && Math.abs(best[0] - at) <= gapMs ? best[1] : null, t: best?.[0] ?? at };
        });

  const latest = series.map((s) => [...s.points].reverse().find((p) => p[1] !== null)?.[1] ?? null);
  return (
    <div
      className="lchart"
      ref={box}
      style={{ height, ["--h" as string]: `${height}px` }}
      onPointerMove={(e) => {
        const r = box.current?.getBoundingClientRect();
        if (r) setHover(Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)));
      }}
      onPointerLeave={() => setHover(null)}
    >
      <svg viewBox={`0 0 ${W} ${height}`} preserveAspectRatio="none" role="img" aria-label={`${label}: ${series.map((s, i) => `${s.label} now ${latest[i] === null ? "unknown" : format(latest[i]!)}`).join(", ")}; scale up to ${format(yMax)}`}>
        <path className="grid" d={`M0,${(height / 2).toFixed(1)}H${W}M0,1H${W}`} vectorEffect="non-scaling-stroke" />
        {gaps.map(([a, b], k) => (
          <rect key={k} className="nodata" x={x(a)} width={Math.max(2, x(b) - x(a))} y={0} height={height} />
        ))}
        {paths.map((p, k) => (
          <g key={k}>
            {p.area && <path d={p.area} fill={series[k].color} fillOpacity={k === 0 ? 0.18 : 0.3} />}
            <path d={p.line} fill="none" stroke={series[k].color} strokeWidth={k === 0 ? 2 : 1.5} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
          </g>
        ))}
        {hover !== null && <path className="cross" d={`M${(hover * W).toFixed(1)},0V${height}`} vectorEffect="non-scaling-stroke" />}
      </svg>
      {axis && <span className="lchart-max">{format(yMax)}</span>}
      {times && (
        <>
          <span className="lchart-t0">{spanLabel(spanMs)} ago</span>
          <span className="lchart-t1">now</span>
        </>
      )}
      {readout && at !== null && (
        <div className="lchart-tip" style={{ left: `${(hover! * 100).toFixed(1)}%` }} data-right={hover! > 0.6 || undefined}>
          <span className="tip-time">{ago(now - at)}</span>
          {readout.map(({ s, v }) => (
            <span key={s.label}>
              <i style={{ background: s.color }} aria-hidden="true" />
              {s.label} <b>{v === null ? "no data" : format(v)}</b>
            </span>
          ))}
        </div>
      )}
    </div>
  );
}
