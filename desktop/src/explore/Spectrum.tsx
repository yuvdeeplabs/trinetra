// Spectrum (prototype): the whole machine's history as one heat strip per signal on a shared clock
// (performance heatmaps, Perfetto's dense tracks, a spectrum analyser's waterfall). One pixel column
// is a time bucket, brightness is intensity, so a fortnight fits on one screen and coincidences line
// up vertically. "Rhythm" folds one signal into days x time of day (habits, recurring heat, the
// nightly job). Unknown is hatched, never dark-as-zero. Brush a range to summarise it or open Pulse.
import { useEffect, useMemo, useRef, useState } from "react";
import { useFocus } from "../focus";
import { memText, rate } from "../live/format";
import { synthHistory, MEM_TOTAL, POWER_LIMIT, type Bin } from "./history";

type Ramp = "load" | "mem" | "heat" | "net" | "ai" | "loss" | "none";
interface Row {
  id: string;
  label: string;
  get: (b: Bin) => number | null;
  agg: "mean" | "max";
  /** value → 0..1 */
  scale: (v: number) => number;
  ramp: Ramp;
  fmt: (v: number) => string;
  group: string;
}
const lin = (lo: number, hi: number) => (v: number) => Math.max(0, Math.min(1, (v - lo) / (hi - lo)));
const log = (lo: number, hi: number) => (v: number) => (v <= lo ? 0 : Math.min(1, Math.log(v / lo) / Math.log(hi / lo)));
const p0 = (v: number) => `${Math.round(v)} %`;
const ROWS: Row[] = [
  { id: "cpu", label: "Processor", get: (b) => b.cpu, agg: "mean", scale: lin(0, 100), ramp: "load", fmt: p0, group: "Resources" },
  { id: "mem", label: "Memory", get: (b) => b.mem, agg: "max", scale: lin(MEM_TOTAL * 0.35, MEM_TOTAL), ramp: "mem", fmt: (v) => memText(v), group: "Resources" },
  { id: "gpu", label: "GPU busy", get: (b) => b.gpu, agg: "mean", scale: lin(0, 100), ramp: "load", fmt: p0, group: "Resources" },
  { id: "temp", label: "GPU temperature", get: (b) => b.temp, agg: "max", scale: lin(40, 95), ramp: "heat", fmt: (v) => `${Math.round(v)} °C`, group: "Resources" },
  { id: "power", label: "GPU power", get: (b) => b.power, agg: "mean", scale: lin(0, POWER_LIMIT), ramp: "heat", fmt: (v) => `${v.toFixed(0)} W of ${POWER_LIMIT}`, group: "Resources" },
  { id: "down", label: "Download", get: (b) => b.down, agg: "mean", scale: log(1e3, 5e6), ramp: "net", fmt: (v) => rate(v), group: "Network" },
  { id: "up", label: "Upload", get: (b) => b.up, agg: "mean", scale: log(1e3, 5e6), ramp: "net", fmt: (v) => rate(v), group: "Network" },
  { id: "rtt", label: "Gateway latency", get: (b) => b.rtt, agg: "max", scale: log(3, 300), ramp: "heat", fmt: (v) => `${v.toFixed(v < 10 ? 1 : 0)} ms`, group: "Network" },
  { id: "loss", label: "Packet loss", get: (b) => b.loss, agg: "max", scale: lin(0, 30), ramp: "loss", fmt: (v) => `${Math.round(v)} %`, group: "Network" },
  { id: "ai", label: "AI model calls", get: (b) => b.ai, agg: "max", scale: (v) => (v > 0 ? 0.55 + Math.min(0.45, v / 8) : 0), ramp: "ai", fmt: (v) => (v > 0 ? `${Math.round(v)} a minute` : "none"), group: "AI" },
  { id: "aicpu", label: "AI processes CPU", get: (b) => b.aiCpu, agg: "mean", scale: lin(0, 15), ramp: "ai", fmt: (v) => `${v.toFixed(1)} %`, group: "AI" },
  { id: "sec", label: "Security", get: () => null, agg: "max", scale: () => 0, ramp: "none", fmt: () => "not collected yet", group: "Security" },
];

// Sequential ramps on the dark data surface: surface → hue → light tint (one hue per job; the
// chart palette of the live surfaces). Loss uses the reserved critical red.
const RAMPS: Record<Ramp, [number, number, number][]> = {
  load: [[17, 26, 41], [28, 92, 128], [56, 163, 209], [205, 236, 247]],
  mem: [[17, 26, 41], [70, 52, 128], [157, 127, 240], [228, 220, 255]],
  heat: [[17, 26, 41], [110, 52, 30], [224, 112, 63], [255, 220, 180]],
  net: [[17, 26, 41], [32, 80, 92], [140, 196, 212], [226, 244, 248]],
  ai: [[17, 26, 41], [98, 74, 10], [196, 150, 15], [250, 228, 160]],
  loss: [[17, 26, 41], [120, 28, 36], [229, 72, 77], [255, 200, 200]],
  none: [[17, 26, 41], [17, 26, 41], [17, 26, 41], [17, 26, 41]],
};
function color(r: Ramp, x: number): string {
  const st = RAMPS[r];
  const p = Math.max(0, Math.min(0.999, x)) * (st.length - 1);
  const i = Math.floor(p);
  const f = p - i;
  const c = st[i].map((v, k) => Math.round(v + (st[i + 1][k] - v) * f));
  return `rgb(${c[0]},${c[1]},${c[2]})`;
}

function aggregate(bins: Bin[], i0: number, i1: number, row: Row): number | null {
  let s = 0;
  let n = 0;
  let m = -Infinity;
  for (let i = Math.max(0, i0); i < Math.min(bins.length, i1); i++) {
    const v = row.get(bins[i]);
    if (v == null) continue;
    s += v;
    n++;
    if (v > m) m = v;
  }
  return n === 0 ? null : row.agg === "max" ? m : s / n;
}

function hatch(ctx: CanvasRenderingContext2D, dpr: number): CanvasPattern | null {
  const c = document.createElement("canvas");
  c.width = c.height = 6 * dpr;
  const x = c.getContext("2d")!;
  x.fillStyle = "#0d1420";
  x.fillRect(0, 0, c.width, c.height);
  x.strokeStyle = "rgba(154,166,184,0.28)";
  x.lineWidth = dpr;
  x.beginPath();
  x.moveTo(0, c.height);
  x.lineTo(c.width, 0);
  x.stroke();
  return ctx.createPattern(c, "repeat");
}

interface Episode {
  kind: string;
  text: string;
  from: number;
  to: number;
}
function episodes(bins: Bin[]): Episode[] {
  const out: Episode[] = [];
  const scan = (kind: string, test: (b: Bin) => boolean, minMin: number, text: (seg: Bin[]) => string) => {
    let s = -1;
    for (let i = 0; i <= bins.length; i++) {
      const on = i < bins.length && test(bins[i]);
      if (on && s < 0) s = i;
      if (!on && s >= 0) {
        if (i - s >= minMin) out.push({ kind, text: text(bins.slice(s, i)), from: bins[s].t, to: bins[i - 1].t + 60_000 });
        s = -1;
      }
    }
  };
  const mx = (seg: Bin[], f: (b: Bin) => number | null) => Math.max(...seg.map((b) => f(b) ?? -Infinity));
  scan("heat", (b) => (b.temp ?? 0) >= 88, 4, (g) => `GPU at ${Math.round(mx(g, (b) => b.temp))} °C for ${g.length} min`);
  scan("loss", (b) => (b.loss ?? 0) >= 10, 3, (g) => `${Math.round(mx(g, (b) => b.loss))} % loss, latency up to ${Math.round(mx(g, (b) => b.rtt))} ms`);
  scan("ai", (b) => (b.aiCpu ?? 0) > 2, 10, (g) => `AI on the GPU, ${g.length} min`);
  scan("off", (b) => b.cpu == null, 60, (g) => `No data for ${Math.round(g.length / 60)} h (machine off or app closed)`);
  return out.sort((a, b) => b.from - a.from);
}

const RANGES = [
  { id: "6h", ms: 6 * 3600_000 },
  { id: "24h", ms: 24 * 3600_000 },
  { id: "3d", ms: 3 * 86_400_000 },
  { id: "14d", ms: 14 * 86_400_000 },
];
const fmtT = (t: number, withDay: boolean) => new Date(t).toLocaleString(undefined, withDay ? { weekday: "short", day: "numeric", hour: "2-digit", minute: "2-digit" } : { hour: "2-digit", minute: "2-digit" });

function useWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setW(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, w];
}

const ROW_H = 24;
const GAP = 2;
const DAY_H = 26;
const GROUP_GAP = 10;

export default function Spectrum() {
  const now = useMemo(() => Date.now(), []);
  const bins = useMemo(() => synthHistory(now), [now]);
  const t0 = bins[0].t;
  const eps = useMemo(() => episodes(bins), [bins]);
  const [mode, setMode] = useState<"correlate" | "rhythm">("correlate");
  const [win, setWin] = useState<{ from: number; to: number }>({ from: now - 24 * 3600_000, to: now });
  const [metric, setMetric] = useState("gpu");
  const [hoverX, setHoverX] = useState<number | null>(null);
  const [sel, setSel] = useState<{ a: number; b: number } | null>(null);
  const drag = useRef<number | null>(null);
  const [ref, W] = useWidth();
  const cv = useRef<HTMLCanvasElement>(null);
  const { set: setFocus } = useFocus();

  // layout: rows with a gap between groups
  const layout = useMemo(() => {
    let y = 0;
    let g = "";
    return ROWS.map((r) => {
      if (g && r.group !== g) y += GROUP_GAP;
      g = r.group;
      const at = y;
      y += ROW_H + GAP;
      return { r, y: at };
    });
  }, []);
  const days = Math.ceil((now - t0) / 86_400_000);
  const H = mode === "correlate" ? layout[layout.length - 1].y + ROW_H : days * DAY_H;
  const idx = (t: number) => Math.floor((t - t0) / 60_000);
  const span = win.to - win.from;
  const xToT = (x: number) => (mode === "correlate" ? win.from + (x / W) * span : (x / W) * 86_400_000);

  useEffect(() => {
    const c = cv.current;
    if (!c || !W) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = W * dpr;
    c.height = H * dpr;
    const ctx = c.getContext("2d")!;
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, W, H);
    const hp = hatch(ctx, dpr);
    if (mode === "correlate") {
      for (const { r, y } of layout) {
        for (let x = 0; x < W; x++) {
          const a = idx(win.from + (x / W) * span);
          const b = Math.max(a + 1, idx(win.from + ((x + 1) / W) * span));
          const v = r.ramp === "none" ? null : aggregate(bins, a, b, r);
          ctx.fillStyle = v == null ? hp ?? "#0d1420" : color(r.ramp, r.scale(v));
          ctx.fillRect(x, y, 1.02, ROW_H);
        }
      }
    } else {
      const row = ROWS.find((r) => r.id === metric)!;
      for (let d = 0; d < days; d++) {
        for (let x = 0; x < W; x++) {
          const a = d * 1440 + Math.floor((x / W) * 1440);
          const b = d * 1440 + Math.max(Math.floor((x / W) * 1440) + 1, Math.floor(((x + 1) / W) * 1440));
          const future = t0 + a * 60_000 > now;
          const v = future ? null : aggregate(bins, a, b, row);
          ctx.fillStyle = future ? "#0b1018" : v == null ? hp ?? "#0d1420" : color(row.ramp, row.scale(v));
          ctx.fillRect(x, d * DAY_H, 1.02, DAY_H - 3);
        }
      }
    }
  }, [W, H, mode, win, metric, bins, layout]); // eslint-disable-line react-hooks/exhaustive-deps

  // readout at the pointer (correlate: every row at one moment; rhythm: one cell)
  const hoverT = hoverX == null ? null : xToT(hoverX);
  const bucket = W ? span / W : 60_000;
  const readout =
    hoverT == null || mode !== "correlate"
      ? null
      : ROWS.map((r) => {
          const a = idx(hoverT);
          const v = r.ramp === "none" ? null : aggregate(bins, a, Math.max(a + 1, idx(hoverT + bucket)), r);
          return { r, v };
        });
  const selT = sel && mode === "correlate" ? { from: xToT(Math.min(sel.a, sel.b)), to: xToT(Math.max(sel.a, sel.b)) } : null;
  const summary = selT ? ROWS.filter((r) => r.ramp !== "none").map((r) => ({ r, mean: aggregate(bins, idx(selT.from), idx(selT.to), { ...r, agg: "mean" }), max: aggregate(bins, idx(selT.from), idx(selT.to), { ...r, agg: "max" }) })) : null;

  const pointer = (e: React.PointerEvent) => {
    const x = e.clientX - (e.currentTarget as HTMLElement).getBoundingClientRect().left;
    return Math.max(0, Math.min(W, x));
  };
  const ticks = useMemo(() => {
    if (mode === "rhythm") return [0, 3, 6, 9, 12, 15, 18, 21].map((h) => ({ x: (h / 24) * W, text: `${String(h).padStart(2, "0")}:00` }));
    const step = span <= 6 * 3600_000 ? 3600_000 : span <= 86_400_000 ? 3 * 3600_000 : span <= 3 * 86_400_000 ? 12 * 3600_000 : 86_400_000;
    const out: { x: number; text: string }[] = [];
    // local clock boundaries (midnight, whole hours divisible by the step)
    const d = new Date(win.from);
    d.setMinutes(0, 0, 0);
    if (step >= 86_400_000) d.setHours(0);
    const hours = step / 3600_000;
    while (d.getTime() < win.from || (hours < 24 && d.getHours() % hours !== 0)) d.setHours(d.getHours() + 1);
    for (let t = d.getTime(); t < win.to; t += step) out.push({ x: ((t - win.from) / span) * W, text: step >= 86_400_000 ? new Date(t).toLocaleDateString(undefined, { weekday: "short", day: "numeric" }) : fmtT(t, false) });
    return out;
  }, [mode, win, span, W]);

  const zoom = (from: number, to: number) => {
    const pad = (to - from) * 0.25;
    setWin({ from: Math.max(t0, from - pad), to: Math.min(now, to + pad) });
    setSel(null);
    setMode("correlate");
  };

  return (
    <div className="sp">
      <header className="xp-head">
        <div>
          <h2 className="xp-situation">
            {mode === "correlate" ? `${fmtT(win.from, true)} – ${fmtT(win.to, true)}` : `${ROWS.find((r) => r.id === metric)!.label}, ${days} days by time of day`}
          </h2>
          <p className="xp-sub">{mode === "correlate" ? "One strip per signal on one clock. Brighter is more. Hatched: no data. Drag to select a range." : "Each row is a day. Recurring patterns line up vertically. Click a day to open it."}</p>
        </div>
        <div className="xp-ctl">
          <div className="seg" role="group" aria-label="View">
            <button type="button" aria-pressed={mode === "correlate"} onClick={() => setMode("correlate")}>Correlate</button>
            <button type="button" aria-pressed={mode === "rhythm"} onClick={() => setMode("rhythm")}>Rhythm</button>
          </div>
          {mode === "correlate" ? (
            <div className="seg" role="group" aria-label="Range">
              {RANGES.map((r) => (
                <button key={r.id} type="button" aria-pressed={Math.abs(span - r.ms) < 60_000 && win.to === now} onClick={() => (setWin({ from: Math.max(t0, now - r.ms), to: now }), setSel(null))}>{r.id}</button>
              ))}
            </div>
          ) : (
            <select className="xp-select" value={metric} onChange={(e) => setMetric(e.target.value)} aria-label="Signal">
              {ROWS.filter((r) => r.ramp !== "none").map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
            </select>
          )}
        </div>
      </header>
      <p className="xp-synthetic">Synthetic 14-day history (same shape as the per-minute history Trinetra keeps). For layout and pattern review only.</p>
      <div className="sp-body">
        <div className="sp-labels" style={{ height: H }}>
          {mode === "correlate"
            ? layout.map(({ r, y }) => (
                <span key={r.id} className={`sp-label${r.ramp === "none" ? " subtle" : ""}`} style={{ top: y, height: ROW_H }}>
                  {r.label}
                </span>
              ))
            : Array.from({ length: days }, (_, d) => (
                <span key={d} className="sp-label" style={{ top: d * DAY_H, height: DAY_H - 3 }}>{new Date(t0 + d * 86_400_000).toLocaleDateString(undefined, { weekday: "short", day: "numeric" })}</span>
              ))}
        </div>
        <div className="sp-plotwrap">
          <div
            className="sp-plot"
            ref={ref}
            style={{ height: H }}
            onPointerMove={(e) => {
              const x = pointer(e);
              setHoverX(x);
              if (drag.current != null) setSel({ a: drag.current, b: x });
            }}
            onPointerLeave={() => setHoverX(null)}
            onPointerDown={(e) => {
              if (mode === "rhythm") {
                const d = Math.floor((e.clientY - (e.currentTarget as HTMLElement).getBoundingClientRect().top) / DAY_H);
                const from = t0 + d * 86_400_000;
                setWin({ from, to: Math.min(now, from + 86_400_000) });
                setMode("correlate");
                return;
              }
              (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
              drag.current = pointer(e);
              setSel(null);
            }}
            onPointerUp={() => {
              if (sel && Math.abs(sel.a - sel.b) < 3) setSel(null);
              drag.current = null;
            }}
          >
            <canvas ref={cv} style={{ width: W, height: H }} role="img" aria-label="Heat strips of system activity over time" />
            {hoverX != null && <div className="sp-cursor" style={{ left: hoverX }} />}
            {sel && Math.abs(sel.a - sel.b) >= 3 && <div className="sp-sel" style={{ left: Math.min(sel.a, sel.b), width: Math.abs(sel.a - sel.b) }} />}
            {mode === "correlate" &&
              eps.filter((e) => e.to > win.from && e.from < win.to && e.kind !== "off").map((e, i) => (
                <div key={i} className={`sp-ep k-${e.kind}`} style={{ left: ((Math.max(e.from, win.from) - win.from) / span) * W, width: Math.max(2, ((Math.min(e.to, win.to) - Math.max(e.from, win.from)) / span) * W) }} title={e.text} />
              ))}
          </div>
          <div className="sp-axis">
            {ticks.map((t, i) => <span key={i} style={{ left: t.x }}>{t.text}</span>)}
          </div>
        </div>
        <aside className="sp-side">
          {summary && selT ? (
            <div className="sp-panel">
              <h4>{fmtT(selT.from, true)} – {fmtT(selT.to, false)}</h4>
              <dl className="sp-read">
                {summary.map(({ r, mean, max }) => (
                  <div key={r.id}><dt>{r.label}</dt><dd className="num">{mean == null ? "no data" : r.agg === "max" ? `max ${r.fmt(max!)}` : `${r.fmt(mean)} · max ${r.fmt(max!)}`}</dd></div>
                ))}
              </dl>
              <div className="sp-actions">
                <button type="button" className="lbutton" onClick={() => zoom(selT.from, selT.to)}>Zoom in</button>
                <button type="button" className="lbutton ghost" onClick={() => setFocus({ range: { from: Math.round(selT.from), to: Math.round(selT.to) } })} title="Sets the shared range; Pulse, River and Bindu open on it">Open in Pulse</button>
              </div>
            </div>
          ) : readout && hoverT != null ? (
            <div className="sp-panel">
              <h4>{fmtT(hoverT, true)}</h4>
              <dl className="sp-read">
                {readout.map(({ r, v }) => (
                  <div key={r.id}><dt>{r.label}</dt><dd className={`num${v == null ? " subtle" : ""}`}>{r.ramp === "none" ? r.fmt(0) : v == null ? "no data" : r.fmt(v)}</dd></div>
                ))}
              </dl>
            </div>
          ) : (
            <div className="sp-panel">
              <h4>Moments worth a look</h4>
              <ul className="sp-eps">
                {eps.slice(0, 9).map((e, i) => (
                  <li key={i}>
                    <button type="button" onClick={() => zoom(e.from, e.to)}>
                      <i className={`k-${e.kind}`} />
                      <span>{e.text}</span>
                      <span className="subtle num">{fmtT(e.from, true)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}
