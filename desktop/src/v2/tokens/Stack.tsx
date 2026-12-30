// The two token charts: one stacked bar (what a total is made of) and stacked columns over time or
// over calls. Fixed category order and colours; every value is also in the tooltip and the tables.
import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { Tok } from "../api";
import { count, pct, tokens } from "./format";
import { CATS, known, share, type Cat } from "./model";

const fill = (c: string) => `var(--tk-${c})`;

/** Width of the element, and the size of its text, by which the charts are drawn */
export function useWidth<T extends HTMLElement>(): [React.RefObject<T | null>, number, number] {
  const ref = useRef<T>(null);
  const [{ w, em }, set] = useState({ w: 0, em: 20 });
  useEffect(() => {
    if (!ref.current) return;
    const o = new ResizeObserver(([e]) => set({ w: Math.floor(e.contentRect.width), em: parseFloat(getComputedStyle(e.target).fontSize) || 20 }));
    o.observe(ref.current);
    return () => o.disconnect();
  }, []);
  return [ref, w, em];
}

/** One total split into its categories, with numbers and shares under it. */
export function MixBar({ tok }: { tok: Tok }) {
  const [ref, w, em] = useWidth<HTMLDivElement>();
  if (!known(tok)) return <p className="v2-dim">Not available: none of these {count(tok.calls)} calls stated its token counts.</p>;
  if (!tok.total) return <p className="v2-dim">No tokens recorded in this period.</p>;
  const label = CATS.map((c) => `${c.label} ${tokens(tok[c.id])}, ${pct(share(tok[c.id], tok.total))}`).join("; ");
  return (
    <div className="tk-mix" ref={ref}>
      <div className="tk-mixbar" role="img" aria-label={label}>
        {CATS.filter((c) => tok[c.id] > 0).map((c) => {
          const s = tok[c.id] / tok.total;
          return (
            <span key={c.id} style={{ flexGrow: s, background: fill(c.id) }} title={`${c.label}: ${count(tok[c.id])} (${pct(s)})`}>
              {c.id === "output" && tok.reasoning ? <i style={{ width: `${(tok.reasoning / Math.max(1, tok.output)) * 100}%` }} /> : null}
              {s * w > em * 8.5 ? <b>{c.label} {pct(s)}</b> : null}
            </span>
          );
        })}
      </div>
      <dl className="tk-parts">
        {CATS.map((c) => (
          <div key={c.id} title={c.help}>
            <dt><Key c={c.id} />{c.label}</dt>
            <dd><strong>{tokens(tok[c.id])}</strong> <span>{pct(share(tok[c.id], tok.total))}</span></dd>
            {c.id === "output" && <dd className="tk-of">{tok.reasoning == null ? "Reasoning: not available" : <><i className="tk-key tk-hatch" />of which reasoning {tokens(tok.reasoning)} ({pct(share(tok.reasoning, tok.output))})</>}</dd>}
          </div>
        ))}
      </dl>
    </div>
  );
}
export const Key = ({ c }: { c: string }) => <i className="tk-key" style={{ background: fill(c) }} />;

/** The small bar in a table row: its length is the row's size against the largest one. */
export function RowBar({ tok, max }: { tok: Tok; max: number }) {
  if (!known(tok)) return null;
  return (
    <span className="tk-rowbar" aria-hidden="true">
      <span style={{ width: `${Math.max(0.5, (tok.total / Math.max(1, max)) * 100)}%` }}>
        {CATS.map((c) => (tok[c.id] > 0 ? <i key={c.id} style={{ flexGrow: tok[c.id] / Math.max(1, tok.total), background: fill(c.id) }} /> : null))}
      </span>
    </span>
  );
}

/** Which categories a chart shows: large cached input otherwise hides everything else. */
export function Legend({ hidden, onToggle }: { hidden: ReadonlySet<Cat>; onToggle: (c: Cat) => void }) {
  return (
    <div className="tk-legend" role="group" aria-label="Categories shown">
      {CATS.map((c) => (
        <button key={c.id} aria-pressed={!hidden.has(c.id)} title={`${c.help}. Click to ${hidden.has(c.id) ? "show" : "hide"} it.`} onClick={() => onToggle(c.id)}>
          <Key c={c.id} />{c.label}
        </button>
      ))}
    </div>
  );
}
export function useHidden(): [ReadonlySet<Cat>, (c: Cat) => void] {
  const [hidden, set] = useState<ReadonlySet<Cat>>(new Set());
  return [hidden, (c) => set((h) => {
    const n = new Set(h);
    if (!n.delete(c)) n.add(c);
    return n.size === CATS.length ? h : n;
  })];
}

export interface Column {
  title: string;
  /** one number per series; null: this value is unknown. `null` as a whole: nothing is known here */
  values: (number | null)[] | null;
  extra?: ReactNode;
}
function ticks(max: number) {
  if (!(max > 0)) return [0];
  const raw = max / 4, p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((x) => x * p).find((x) => x >= raw)!;
  return Array.from({ length: Math.floor(max / step + 1e-6) + 1 }, (_, i) => i * step);
}
/** Stacked columns; a stepped area when there are too many to draw apart. */
export function StackChart({ label, series, columns, xTicks, format, height: units = 260, onPick }: {
  label: string;
  series: { name: string; color: string }[];
  columns: Column[];
  xTicks: { i: number; label: string }[];
  format: (n: number | null) => string;
  height?: number;
  onPick?: (i: number) => void;
}) {
  const [ref, width, em] = useWidth<HTMLDivElement>();
  const height = (units / 20) * em;
  const [at, setAt] = useState<number | null>(null);
  const id = useId();
  const n = columns.length, L = em * 4.2, R = em * 0.6, T = em * 0.6, B = em * 1.7;
  const w = Math.max(10, width - L - R), h = height - T - B, slot = w / Math.max(1, n);
  const sum = (c: Column) => (c.values ?? []).reduce<number>((a, v) => a + (v ?? 0), 0);
  const max = Math.max(...columns.map(sum), 0);
  const ys = ticks(max), top = Math.max(max, ys.at(-1)!) || 1;
  const y = (v: number) => T + h - (v / top) * h;
  const dense = slot < 4;
  const cur = at == null || at >= n ? null : columns[at];
  const key = (e: KeyboardEvent) => {
    const d = { ArrowLeft: -1, ArrowRight: 1, PageUp: -Math.ceil(n / 10), PageDown: Math.ceil(n / 10) }[e.key];
    if (e.altKey) return;
    if (d) setAt((a) => Math.min(n - 1, Math.max(0, a == null ? (d > 0 ? 0 : n - 1) : a + d)));
    else if (e.key === "Home") setAt(0);
    else if (e.key === "End") setAt(n - 1);
    else if (e.key === "Enter" && at != null && onPick) onPick(at);
    else return;
    e.preventDefault();
  };
  // stepped outlines, one run for each stretch with values: a gap stays a gap
  const area = (s: number) => {
    let d = "", run: [number, number, number][] = [];
    const flush = () => {
      if (run.length) d += "M" + run.map(([i, , b]) => `${(L + i * slot).toFixed(1)},${y(b).toFixed(1)}H${(L + (i + 1) * slot).toFixed(1)}`).join("L") + "L" + run.reverse().map(([i, a]) => `${(L + (i + 1) * slot).toFixed(1)},${y(a).toFixed(1)}H${(L + i * slot).toFixed(1)}`).join("L") + "Z";
      run = [];
    };
    columns.forEach((c, i) => {
      if (!c.values) return flush();
      const below = c.values.slice(0, s).reduce<number>((a, v) => a + (v ?? 0), 0);
      run.push([i, below, below + (c.values[s] ?? 0)]);
    });
    flush();
    return d;
  };
  return (
    <div className="tk-chart" ref={ref} style={{ height: `${units / 20}em` }}>
      {width > 0 && (
        <svg width={width} height={height} role="img" aria-label={`${label}. Use the arrow keys to read the values.`} aria-describedby={id} tabIndex={0} onKeyDown={key} onBlur={() => setAt(null)}
          style={onPick ? { cursor: "pointer" } : undefined}
          onPointerMove={(e) => {
            const i = Math.floor((e.clientX - e.currentTarget.getBoundingClientRect().left - L) / slot);
            setAt(i >= 0 && i < n ? i : null);
          }}
          onPointerLeave={() => setAt(null)} onClick={() => at != null && onPick?.(at)}>
          {ys.map((v) => (
            <g key={v}>
              <line x1={L} x2={width - R} y1={y(v)} y2={y(v)} className={v ? "tk-grid" : "tk-axis"} />
              <text x={L - em * 0.6} y={y(v) + em * 0.3} textAnchor="end">{v ? format(v) : "0"}</text>
            </g>
          ))}
          {xTicks.map((t) => {
            const x = L + (t.i + (dense ? 0 : 0.5)) * slot;
            return <text key={t.i} x={x} y={height - em * 0.35} textAnchor={x > width - em * 3 ? "end" : x < L + em ? "start" : "middle"}>{t.label}</text>;
          })}
          <line x1={L} x2={L} y1={T} y2={T + h} className="tk-axis" />
          {cur && <rect x={L + at! * slot} width={Math.max(1, slot)} y={T} height={h} className="tk-cursor" />}
          {dense
            ? series.map((s, k) => <path key={s.name} d={area(k)} fill={s.color} />)
            : columns.map((c, i) => {
                let acc = 0;
                const bw = Math.min(em * 2.2, slot - Math.max(2, slot * 0.18)), x = L + i * slot + (slot - bw) / 2, last = (c.values ?? []).reduce<number>((a, v, k) => ((v ?? 0) > 0 ? k : a), -1);
                return (c.values ?? []).map((v, k) => {
                  if (!v) return null;
                  const y1 = y(acc), y2 = y((acc += v)), hh = y1 - y2 - (k === last || y1 - y2 < 4 ? 0 : 1.5);
                  const r = k === last ? Math.min(3, hh, bw / 2) : 0;
                  return <path key={k} fill={series[k].color} d={`M${x},${y1}V${y1 - hh + r}q0,${-r} ${r},${-r}h${bw - 2 * r}q${r},0 ${r},${r}V${y1}Z`} />;
                });
              })}
        </svg>
      )}
      <div id={id} role="status" className="tk-tip" hidden={!cur} style={cur ? { left: Math.min(Math.max(0, width - em * 16), Math.max(0, L + (at! + 0.5) * slot + (L + at! * slot > width / 2 ? -em * 16.7 : em * 0.7))) } : undefined}>
        {cur && (
          <>
            <strong>{cur.title}</strong>
            {cur.values ? series.map((s, k) => <span key={s.name}><i style={{ background: s.color }} /><b>{format(cur.values![k])}</b> {s.name}</span>) : <span>Not available: no token counts stated</span>}
            {cur.values && series.length > 1 && <span className="tk-tipsum"><i /><b>{format(sum(cur))}</b> total</span>}
            {cur.extra}
          </>
        )}
      </div>
    </div>
  );
}
