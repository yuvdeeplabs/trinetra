// Halo: the rhythm of the computer as a clock face. Each slice of time is a mark that grows
// outward from the ring in proportion to the chosen measure, so a day leaves a fingerprint. The
// face is a real clock (an hour face, a 24-hour face, a week face) and "now" is its hand; with
// Compare, the period before grows inward from the same ring. A slice with no measurement leaves
// the ring broken (dotted), never a zero mark; a measured zero is a small dot on the ring.
// Data: pulse_overview (per-minute history kept 14 days) and the network history (5-minute totals).
import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { pulseOverview, type OverviewBin } from "../ai/aiApi";
import { fetchHistory } from "../api";
import { useLivePoll } from "../glance/live";
import { fetchLive } from "../live/api";
import { shortGpu } from "../live/format";
import Harmony from "./Harmony";
import { clockLabels, faceAt, HOUR, lin, metricDefs, MIN, pctTop, RANGES, slices, timeText, valueOf, type HaloMetric, type HaloRange, type MetricDef, type Slice } from "./data";
import "../simple/eye.css";
import "./halo.css";

export default function Halo({ onDetail, initialMetric = "cpu" }: { onDetail?: (r: { from: number; to: number }) => void; initialMetric?: HaloMetric }) {
  const [range, setRange] = useState<HaloRange>("day");
  const [metric, setMetric] = useState<HaloMetric>(initialMetric);
  const [comparing, setCompare] = useState(false);
  // Harmony: every resource at once, a ring each (Compare belongs to the single measure)
  const [harmony, setHarmonyState] = useState(() => localStorage.getItem("trinetra.halo.mode") === "harmony");
  const setHarmony = (v: boolean) => {
    localStorage.setItem("trinetra.halo.mode", v ? "harmony" : "one");
    setHarmonyState(v);
  };
  const compare = comparing && !harmony;
  const [hover, setHover] = useState<number | null>(null);
  const [pick, setPick] = useState<number | null>(null);
  const R = RANGES.find((r) => r.id === range)!;
  const hours = (R.span / HOUR) * (compare ? 2 : 1);
  const ov = useLivePoll(() => pulseOverview(hours, Math.min(2000, R.bins * (compare ? 2 : 1) * (range === "hour" ? 1 : 2))), [range, compare], 60_000);
  const hist = useLivePoll(() => fetchHistory(), [], 60_000);
  const [memTotal, setMemTotal] = useState<number | null>(null);
  useEffect(() => {
    fetchLive(Date.now(), 0)
      .then((l) => setMemTotal(l.memTotalMb))
      .catch(() => {});
  }, []);
  const now = ov.value ? ov.value.from_ms + ov.value.bins.length * ov.value.bin_ms : Date.now();
  // the face shows the last span, aligned to slice boundaries; the inner ring the span before
  const step = R.span / R.bins;
  const end = Math.ceil(now / step) * step;
  const cur = useMemo(() => slices(ov.value, hist.value, end - R.span, R.span, R.bins), [ov.value, hist.value, end, R.span, R.bins]);
  const prev = useMemo(() => (compare ? slices(ov.value, hist.value, end - 2 * R.span, R.span, R.bins) : null), [compare, ov.value, hist.value, end, R.span, R.bins]);
  const defs = useMemo(() => metricDefs(memTotal), [memTotal]);
  const M0 = defs.find((d) => d.id === metric)!;
  // percentages: the outer ring is the period's peak rounded up (at least 10 %), stated on the face
  const top = useMemo(() => {
    if (!M0.pct) return null;
    const peak = Math.max(0, ...[...cur, ...(prev ?? [])].map((x) => valueOf(x, metric) ?? 0));
    return pctTop(peak);
  }, [M0, cur, prev, metric]);
  const M = top ? { ...M0, scale: lin(0, top) } : M0;
  useEffect(() => setPick(null), [range, metric]);

  // geometry (viewBox units)
  const S = 640;
  const C = S / 2;
  const R0 = 164; // the ring
  const OUT = 112; // longest outward mark
  const IN = 84; // longest inward mark (compare)
  const angleOf = (s: Slice) => faceAt(range, (s.from + s.to) / 2) * 2 * Math.PI;
  const pt = (a: number, r: number) => [C + r * Math.sin(a), C - r * Math.cos(a)] as const;
  const width = Math.max(1.2, ((2 * Math.PI * R0) / R.bins) * 0.62);

  const marks = (list: Slice[], dir: 1 | -1) =>
    list.map((s, i) => {
      const v = valueOf(s, metric);
      const a = angleOf(s);
      if (v == null) return null;
      const k = M.scale(v);
      if (k < 0.012) {
        const [x, y] = pt(a, R0 + dir * 4);
        return <circle key={i} cx={x} cy={y} r={1.1} className="halo-zero" />;
      }
      const [x1, y1] = pt(a, R0 + dir * 5);
      const [x2, y2] = pt(a, R0 + dir * (5 + k * (dir > 0 ? OUT : IN)));
      return <line key={i} x1={x1} y1={y1} x2={x2} y2={y2} strokeWidth={width} strokeOpacity={dir > 0 ? 0.38 + 0.62 * k : 0.22 + 0.3 * k} />;
    });

  // the ring itself: solid where measured, dotted where not
  const ringArcs = useMemo(() => {
    const arcs: { a0: number; a1: number; known: boolean }[] = [];
    cur.forEach((s) => {
      const known = valueOf(s, metric) != null;
      const a0 = faceAt(range, s.from) * 2 * Math.PI;
      const a1 = a0 + (2 * Math.PI) / R.bins;
      const last = arcs[arcs.length - 1];
      if (last && last.known === known && Math.abs(last.a1 - a0) < 1e-6) last.a1 = a1;
      else arcs.push({ a0, a1, known });
    });
    return arcs;
  }, [cur, metric, range, R.bins]);
  const arcPath = (a0: number, a1: number, r: number) => {
    const [x0, y0] = pt(a0, r);
    const [x1, y1] = pt(a1, r);
    return `M${x0},${y0} A${r},${r} 0 ${a1 - a0 > Math.PI ? 1 : 0} 1 ${x1},${y1}`;
  };

  const svgRef = useRef<SVGSVGElement>(null);
  const indexAt = (e: { clientX: number; clientY: number }) => {
    // through the SVG's own transform: the square face may sit letterboxed inside a wider box
    const svg = svgRef.current!;
    const m = svg.getScreenCTM();
    if (!m) return null;
    const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(m.inverse());
    const x = p.x - C;
    const y = p.y - C;
    const r = Math.hypot(x, y);
    if (r < R0 - IN - 20 || r > R0 + OUT + 24) return null;
    let a = Math.atan2(x, -y) / (2 * Math.PI);
    if (a < 0) a += 1;
    // the slice whose face position is nearest
    let best = 0;
    let bd = Infinity;
    cur.forEach((s, i) => {
      let d = Math.abs(faceAt(range, (s.from + s.to) / 2) - a);
      d = Math.min(d, 1 - d);
      if (d < bd) ((bd = d), (best = i));
    });
    return best;
  };
  const shown = hover ?? pick;
  const sel = shown != null ? cur[shown] : null;
  const vals = cur.map((s) => valueOf(s, metric)).filter((v): v is number => v != null);
  const avg = vals.length ? vals.reduce((a, b) => a + b, 0) / vals.length : null;
  const peakI = cur.reduce((bi, s, i) => ((valueOf(s, metric) ?? -Infinity) > (bi >= 0 ? (valueOf(cur[bi], metric) ?? -Infinity) : -Infinity) ? i : bi), -1);
  const covered = cur.filter((s) => valueOf(s, metric) != null).length / cur.length;
  const nowA = faceAt(range, now) * 2 * Math.PI;
  const [hx1, hy1] = pt(nowA, R0 - (compare ? IN + 14 : 24));
  const [hx2, hy2] = pt(nowA, R0 + OUT + 6);

  const onKey = (e: KeyboardEvent) => {
    const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    setPick((p) => Math.max(0, Math.min(cur.length - 1, (p ?? cur.length) + d)));
  };

  const right = (
      <div className="halo-right">
        <div className="ey-seg" role="group" aria-label="Mode">
          <button aria-pressed={!harmony} onClick={() => setHarmony(false)}>
            One measure
          </button>
          <button aria-pressed={harmony} onClick={() => setHarmony(true)}>
            Harmony
          </button>
        </div>
        <div className="ey-seg" role="group" aria-label="Period">
          {RANGES.map((r) => (
            <button key={r.id} aria-pressed={range === r.id} onClick={() => setRange(r.id)}>
              {r.label}
            </button>
          ))}
        </div>
        {!harmony && <label className="ey-check">
          <input type="checkbox" checked={compare} onChange={(e) => setCompare(e.target.checked)} />
          Compare with the {range === "hour" ? "hour" : range === "day" ? "day" : "week"} before
        </label>}
      </div>
  );
  if (harmony)
    return <Harmony range={range} cur={cur} defs={defs} gpuNames={ov.value?.gpu_names ?? []} netHours={hist.value?.retentionHours ?? null} controls={right} onDetail={onDetail} error={ov.error} card={SliceCard} />;

  return (
    <div className="halo">
      <div className="halo-controls">
        <div className="ey-seg" role="group" aria-label="Measure">
          {defs.map((d) => (
            <button key={d.id} aria-pressed={metric === d.id} onClick={() => setMetric(d.id)} style={{ "--c": d.color } as React.CSSProperties}>
              <i aria-hidden="true" />
              {d.label}
            </button>
          ))}
        </div>
        {right}
      </div>

      <div className="halo-stage">
        <svg
          ref={svgRef}
          className="halo-svg"
          viewBox={`0 0 ${S} ${S}`}
          role="img"
          aria-label={`${M.label} over the last ${R.label.toLowerCase()}: average ${avg == null ? "unknown" : M.fmt(avg)}${covered < 1 ? `, ${Math.round((1 - covered) * 100)} % not measured` : ""}`}
          tabIndex={0}
          onKeyDown={onKey}
          onPointerMove={(e) => setHover(indexAt(e))}
          onPointerLeave={() => setHover(null)}
          onClick={(e) => {
            const i = indexAt(e);
            setPick(i === pick ? null : i);
          }}
          style={{ "--c": M.color } as React.CSSProperties}
        >
          <defs>
            <radialGradient id="halo-glow">
              <stop offset="0%" stopColor={M.color} stopOpacity="0.10" />
              <stop offset="55%" stopColor={M.color} stopOpacity="0.035" />
              <stop offset="100%" stopColor={M.color} stopOpacity="0" />
            </radialGradient>
            <filter id="halo-bloom" x="-20%" y="-20%" width="140%" height="140%">
              <feGaussianBlur stdDeviation="5" />
            </filter>
          </defs>
          <circle cx={C} cy={C} r={R0 + OUT + 10} fill="url(#halo-glow)" />
          {/* faint scale rings: a quarter, a half and all of the scale */}
          {[0.5, 1].map((k) => (
            <circle key={k} cx={C} cy={C} r={R0 + 5 + k * OUT} className="halo-scale" />
          ))}
          {top != null && (
            <text x={C + (R0 + 5 + OUT) * Math.SQRT1_2 + 6} y={C - (R0 + 5 + OUT) * Math.SQRT1_2 - 6} className="halo-label">
              {top}%
            </text>
          )}
          {clockLabels(range, now).map((l, i) => {
            const a = l.a * 2 * Math.PI;
            const [tx1, ty1] = pt(a, R0 - 6);
            const [tx2, ty2] = pt(a, R0 + 6);
            const [lx, ly] = pt(a, R0 + OUT + 24);
            return (
              <g key={i}>
                <line x1={tx1} y1={ty1} x2={tx2} y2={ty2} className="halo-tick" />
                {l.text && (
                  <text x={lx} y={ly} className={"halo-label" + (l.strong ? " strong" : "")} textAnchor="middle" dominantBaseline="middle">
                    {l.text}
                  </text>
                )}
              </g>
            );
          })}
          {range === "week" &&
            Array.from({ length: 7 }, (_, d) => {
              const a = (d / 7) * 2 * Math.PI;
              const [x1, y1] = pt(a, R0 - (compare ? IN : 10));
              const [x2, y2] = pt(a, R0 + OUT + 8);
              return <line key={d} x1={x1} y1={y1} x2={x2} y2={y2} className="halo-sep" />;
            })}
          {ringArcs.map((r, i) => (
            <path key={i} d={arcPath(r.a0, r.a1, R0)} className={r.known ? "halo-ring" : "halo-ring gap"} />
          ))}
          <g className="halo-marks bloom" filter="url(#halo-bloom)" aria-hidden="true">
            {marks(cur, 1)}
          </g>
          <g className="halo-marks" aria-hidden="true">
            {marks(cur, 1)}
          </g>
          {prev && (
            <g className="halo-marks prev" aria-hidden="true">
              {marks(prev, -1)}
            </g>
          )}
          {sel && (
            <path
              d={arcPath(faceAt(range, sel.from) * 2 * Math.PI, faceAt(range, sel.from) * 2 * Math.PI + (2 * Math.PI) / R.bins, R0 + OUT + 4)}
              className="halo-sel"
            />
          )}
          <line x1={hx1} y1={hy1} x2={hx2} y2={hy2} className="halo-hand" />
          <circle cx={hx2} cy={hy2} r={3.5} className="halo-hand-dot" />
          {/* centre */}
          <text x={C} y={C - 46} className="halo-caps" textAnchor="middle">
            {sel ? timeText(range, sel.from, sel.to) : `${M.label} · last ${R.label.toLowerCase()}`}
          </text>
          <text x={C} y={C + 10} className="halo-big" textAnchor="middle">
            {sel ? (valueOf(sel, metric) == null ? "No data" : M.fmt(valueOf(sel, metric)!)) : avg == null ? "No data" : M.fmt(avg)}
          </text>
          <text x={C} y={C + 40} className="halo-sub" textAnchor="middle">
            {sel
              ? prev && shown != null && valueOf(prev[shown], metric) != null
                ? `${range === "week" ? "a week" : range === "day" ? "a day" : "an hour"} before: ${M.fmt(valueOf(prev[shown], metric)!)}`
                : valueOf(sel, metric) == null
                  ? "not measured then"
                  : M.how
              : avg == null
                ? "nothing measured in this period"
                : `average${peakI >= 0 ? ` · peak ${M.fmt(valueOf(cur[peakI], metric)!)} at ${new Date(cur[peakI].from).toLocaleString([], range === "week" ? { weekday: "short", hour: "2-digit", minute: "2-digit" } : { hour: "2-digit", minute: "2-digit" })}` : ""}`}
          </text>
        </svg>

        <aside className="halo-side" aria-live="polite">
          {pick != null ? (
            <SliceCard s={cur[pick]} range={range} defs={defs} onDetail={onDetail} onClose={() => setPick(null)} />
          ) : (
            <div className="halo-key">
              <p className="ey-caps">Reading the halo</p>
              <p>Each mark is {range === "hour" ? "one minute" : range === "day" ? "five minutes" : "thirty minutes"}. Longer and brighter means more. The gold hand is now.</p>
              <ul>
                <li>
                  <span className="k-mark" style={{ background: M.color }} /> measured
                </li>
                <li>
                  <span className="k-zero" /> measured, nothing
                </li>
                <li>
                  <span className="k-gap" /> not measured (Trinetra was off)
                </li>
                {compare && (
                  <li>
                    <span className="k-prev" style={{ background: M.color }} /> inside the ring: the {range} before
                  </li>
                )}
              </ul>
              <p className="ey-muted">Click a mark to see everything at that moment.</p>
            </div>
          )}
        </aside>
      </div>
      {ov.error && <p className="ey-muted">History is not available: {String(ov.error)}</p>}
    </div>
  );
}

function SliceCard({ s, range, defs, gpuNames, onDetail, onClose }: { s: Slice; range: HaloRange; defs: MetricDef[]; gpuNames?: string[]; onDetail?: (r: { from: number; to: number }) => void; onClose: () => void }) {
  const row = (label: string, v: string | null) => (
    <div className="halo-row" key={label}>
      <span>{label}</span>
      <b className={v == null ? "na" : ""}>{v ?? "No data"}</b>
    </div>
  );
  const f = (id: HaloMetric) => {
    const v = s[id];
    return v == null ? null : defs.find((d) => d.id === id)!.fmt(v);
  };
  return (
    <div className="halo-card">
      <header>
        <p className="ey-caps">{timeText(range, s.from, s.to)}</p>
        <button className="ey-x" onClick={onClose} aria-label="Close">
          ×
        </button>
      </header>
      {row("CPU", f("cpu"))}
      {gpuNames?.length ? gpuNames.map((n, i) => row(shortGpu(n), s.gpus[i] == null ? null : `${Math.round(s.gpus[i]!)}%`)) : row("Graphics", f("gpu"))}
      {row("Memory", f("mem"))}
      {row("Temperature", f("temp"))}
      {row("Network", f("net"))}
      {row("Ping to router", s.ping == null ? null : `${s.ping < 10 ? s.ping.toFixed(1) : Math.round(s.ping)} ms`)}
      {row("Packet loss", s.loss == null ? null : `${s.loss < 10 ? s.loss.toFixed(1) : Math.round(s.loss)}%`)}
      {row("AI programs", f("ai"))}
      {onDetail && (
        <button className="ey-link" onClick={() => onDetail({ from: s.from - Math.max(0, 30 * MIN - (s.to - s.from)) / 2, to: s.to + Math.max(0, 30 * MIN - (s.to - s.from)) / 2 })}>
          Open this moment in the timeline →
        </button>
      )}
    </div>
  );
}

export type { OverviewBin };
