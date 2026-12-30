// The deck's instruments. Each takes a value and draws it to scale; null is "not available".
import { memo, useEffect, useLayoutEffect, useRef, type ReactNode } from "react";
import { NA, NA_LONG } from "../parts/fmt";
import { bits } from "./units";
import "./deck.css";

/** Three open eyes, one above two */
export const Eyes = () => (
  <svg viewBox="0 0 82 46" aria-hidden="true" fill="none" stroke="var(--sun, #fece02)" strokeWidth="3">
    {[[41, 11.5], [20, 34], [62, 34]].map(([x, y]) => (
      <g key={x} transform={`translate(${x} ${y})`}>
        <path d="M-18.5 0C-11-9.5-5-10 0-10S11-9.5 18.5 0C11 9.5 5 10 0 10S-11 9.5-18.5 0Z" />
        <circle r="5.6" />
        <path d="M-2-1.5A2.5 2.5 0 0 1 .5-3" strokeWidth="1.4" />
      </g>
    ))}
  </svg>
);

const CX = 118, CY = 118, R = 113;
/** 0 is on the left, 50 at the top, 100 on the right */
const at = (pct: number, r: number): [number, number] => {
  const a = Math.PI * (1 - pct / 100);
  return [CX + r * Math.cos(a), CY - r * Math.sin(a)];
};
const f = (n: number) => n.toFixed(2);
const TICKS = Array.from({ length: 41 }, (_, i) => i * 2.5).map((p) => {
  const len = p % 20 === 0 ? 17 : p % 10 === 0 ? 13 : 8;
  const [a, b] = [at(p, R), at(p, R - len)];
  return { d: `M${f(a[0])} ${f(a[1])}L${f(b[0])} ${f(b[1])}`, w: p % 20 === 0 ? 4 : p % 10 === 0 ? 3 : 2 };
});
const LABELS = [[0, 86], [20, 79], [40, 79], [60, 79], [80, 79], [100, 80]].map(([p, r]) => ({ p, x: at(p, r)[0], y: at(p, r)[1] }));

export const AnalogGauge = memo(function AnalogGauge({ name, pct, detail, onClick }: { name: string; pct: number | null; detail?: string; onClick?: () => void }) {
  const v = pct == null ? null : Math.max(0, Math.min(100, pct));
  const text = pct == null ? NA : `${Math.round(pct)}%`;
  // only a clear change sweeps: while the needle moves, the browser draws the whole page again
  // sixty times a second, with a layer for everything painted after it
  const was = useRef(v);
  const sweeps = v != null && was.current != null && Math.abs(v - was.current) >= 5;
  useEffect(() => void (was.current = v), [v]);
  return (
    <button type="button" className="dk-gauge" onClick={onClick} title={[detail, pct == null ? NA_LONG : null, "Open the graph"].filter(Boolean).join(". ")} aria-label={`${name}: ${pct == null ? NA_LONG : text}${detail ? `, ${detail}` : ""}`}>
      <svg viewBox="0 3 236 168" aria-hidden="true">
        <path d={`M${CX - R} ${CY}A${R} ${R} 0 0 1 ${CX + R} ${CY}`} className="dk-arc" />
        {TICKS.map((t) => (
          <path key={t.d} d={t.d} strokeWidth={t.w} className="dk-tick" />
        ))}
        {v != null && (
          <g className={sweeps ? "dk-needle sweeps" : "dk-needle"} style={{ transform: `rotate(${v * 1.8}deg)` }}>
            <path d={`M${CX - 99} ${CY}L${CX - 25} ${CY - 6}L${CX - 23} ${CY + 6}Z`} />
          </g>
        )}
        {LABELS.map((l) => (
          <text key={l.p} x={l.x} y={l.y + (l.p % 100 ? 6 : 5)} className="dk-scale">
            {l.p}
          </text>
        ))}
        <text x={CX} y={CY + 6} className="dk-gname">
          {name}
        </text>
        <text x={CX} y={CY + 35} className="dk-gval">
          {text}
        </text>
      </svg>
    </button>
  );
});

const SEGMENTS = 19;
export const SegmentMeter = memo(function SegmentMeter({ name, pct, detail, onClick }: { name: string; pct: number | null; detail?: string; onClick?: () => void }) {
  const lit = pct == null ? 0 : pct > 0 ? Math.max(1, Math.round((Math.min(100, pct) / 100) * SEGMENTS)) : 0;
  return (
    <button type="button" className="dk-meter" onClick={onClick} title={[detail ?? NA_LONG, "Open the graph"].join(". ")} aria-label={`${name}: ${pct == null ? NA_LONG : `${Math.round(pct)}%`}${detail ? `, ${detail}` : ""}`}>
      <span className="dk-mname">{name}</span>
      <span className="dk-segs" data-na={pct == null || undefined} aria-hidden="true">
        {Array.from({ length: SEGMENTS }, (_, i) => (
          <i key={i} className={i < lit ? "on" : undefined} />
        ))}
      </span>
      <span className="dk-mval">{pct == null ? NA : `${Math.round(pct)}%`}</span>
    </button>
  );
});

/** Sizes a canvas to its box in device pixels, now and whenever the box or the scaling changes */
export function useCanvas(draw: (c: CanvasRenderingContext2D, w: number, h: number, u: number) => void, deps: unknown[]) {
  const ref = useRef<HTMLCanvasElement>(null);
  const fn = useRef(draw);
  fn.current = draw;
  const paint = useRef(() => {});
  paint.current = () => {
    const cv = ref.current;
    const w = cv?.clientWidth ?? 0, h = cv?.clientHeight ?? 0;
    if (!cv || !w || !h) return;
    const dpr = window.devicePixelRatio || 1;
    const W = Math.round(w * dpr), H = Math.round(h * dpr);
    if (cv.width !== W) cv.width = W;
    if (cv.height !== H) cv.height = H;
    const c = cv.getContext("2d")!;
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.clearRect(0, 0, w, h);
    fn.current(c, w, h, parseFloat(getComputedStyle(cv).fontSize) / 10);
  };
  useLayoutEffect(() => {
    const ro = new ResizeObserver(() => paint.current());
    ro.observe(ref.current!);
    let on = true;
    document.fonts?.ready.then(() => on && paint.current());
    return () => {
      on = false;
      ro.disconnect();
    };
  }, []);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(() => paint.current(), deps);
  return ref;
}

/** Bars of recent traffic, the highest of them at full height; a step without a recording is empty */
export const Equalizer = memo(function Equalizer({ values }: { values: (number | null)[] }) {
  const ref = useCanvas(
    (c, w, h) => {
      const n = Math.max(values.length, 1), step = w / n;
      const top = Math.max(12_500, ...values.map((v) => v ?? 0));
      c.fillStyle = "#12f7c8";
      values.forEach((v, i) => {
        if (v == null) return;
        const x = Math.round(i * step), y = Math.max(1, (v / top) * h);
        c.fillRect(x, h - y, Math.max(1, Math.round((i + 1) * step) - x - 1), y);
      });
    },
    [values],
  );
  const none = values.length > 0 && values.every((v) => v == null);
  return (
    <span className="dk-eqbox">
      <canvas ref={ref} className="dk-eq" aria-hidden="true" />
      {none && <span className="dk-none">No traffic recorded</span>}
    </span>
  );
});

export const Arrow = ({ dir }: { dir: "in" | "out" }) => (
  <svg className="dk-arrow" viewBox="0 0 26 32" fill="none" stroke="currentColor" strokeWidth="3.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={dir === "in" ? "M13 2v27M2.5 18 13 29.5 23.5 18" : "M13 30V3M2.5 14 13 2.5 23.5 14"} />
  </svg>
);

export function Throughput({ label, bytes, dir }: { label: string; bytes: number | null; dir: "in" | "out" }) {
  const [n, unit] = bits(bytes);
  return (
    <span className={`dk-tp ${dir}`} title={bytes == null ? NA_LONG : label} aria-label={`${label}: ${bytes == null ? NA_LONG : `${n} ${unit}`}`}>
      <Arrow dir={dir} />
      <strong>{n}</strong>
      <small>{unit}</small>
    </span>
  );
}

/** Name, bar, amount */
export function ShareBar({ name, share, text, onClick }: { name: ReactNode; share: number; text: string; onClick?: () => void }) {
  return (
    <button type="button" className="dk-share" onClick={onClick}>
      <span>{name}</span>
      <i aria-hidden="true">
        <i style={{ width: `${Math.max(share > 0 ? 0.6 : 0, Math.min(100, share * 100))}%` }} />
      </i>
      <span>{text}</span>
    </button>
  );
}
