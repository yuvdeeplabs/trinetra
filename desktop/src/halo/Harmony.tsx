// Harmony: Halo with every resource at once. One clock, one ring per resource, each ring growing
// only inside its own band, so what happened together lines up on one radius. The drawn marks are
// coarser than the data (they must read at the radius of the inner rings); the hand reads the fine
// slices. Not measured: the ring is dotted and has no band. Measured and quiet: a solid bare ring.
// The face is drawn once per data change; pointing only moves the hand, on a layer of its own.
import { memo, useMemo, useRef, useState, type ComponentType, type KeyboardEvent, type ReactNode } from "react";
import { shortGpu } from "../live/format";
import { clockLabels, faceAt, HOUR, lin, pctTop, RANGES, timeText, type HaloMetric, type HaloRange, type MetricDef, type Slice } from "./data";

const S = 640;
const C = S / 2;
const OUT = 288; // outer edge of the first ring
const CORE = 116; // the centre stays clear to here
const GAP = 6;
const BAND = 27; // a ring is never thicker, however few there are
const TAU = Math.PI * 2;
/** Marks per face: a multiple of the fine slices */
const DRAWN: Record<HaloRange, number> = { hour: 60, day: 144, week: 168 };
const STEP_WORD: Record<HaloRange, string> = { hour: "one minute", day: "ten minutes", week: "one hour" };
const OFF_KEY = "trinetra.halo.harmony.off";

// Colours follow the resource. The order keeps neighbours apart for every kind of colour vision
// (validated against the void); a computer's third GPU and later share a neutral, told by name.
const HUES = { cpu: "#3f9fe0", gpu: ["#4d8f3a", "#0fa392"], mem: "#9478ee", net: "#cf6f24", ai: "#c0921a", temp: "#e0526a", more: "#8f9bb0" };

interface Ring {
  id: string;
  label: string;
  color: string;
  get: (s: Slice) => number | null;
  scale: (v: number) => number;
  fmt: (v: number) => string;
  /** the ring's scale and unit, from its inner to its outer edge */
  range: string;
}

/** Built-in graphics go after a graphics card, which is the one people mean by "graphics" */
const builtIn = (n: string) => /radeon\s+(\(tm\)\s+)?(\d{3}m|graphics)|\b(uhd|iris|hd graphics)\b/i.test(n);

function ringsOf(defs: MetricDef[], gpuNames: string[], cur: Slice[], memTotalText: string | null): Ring[] {
  const of = (id: HaloMetric, color: string, range: (top: number) => string): Ring => {
    const d = defs.find((x) => x.id === id)!;
    const get = (s: Slice) => s[id];
    const top = d.pct ? pctTop(Math.max(0, ...cur.map((s) => get(s) ?? 0))) : 0;
    return { id, label: d.label, color, get, scale: d.pct ? lin(0, top) : d.scale, fmt: d.fmt, range: range(top) };
  };
  // each chip on its own scale (stated in the key): a quiet one would vanish on a busy one's
  const gtop = (i: number) => pctTop(Math.max(0, ...cur.map((s) => s.gpus[i] ?? 0)));
  const gpus = gpuNames
    .map((name, i) => ({ name, i }))
    .sort((a, b) => Number(builtIn(a.name)) - Number(builtIn(b.name)) || a.i - b.i)
    .map(
      ({ name, i }, k): Ring => ({ id: `gpu:${name}`, label: shortGpu(name).replace(/\s+Laptop$/i, ""), color: HUES.gpu[k] ?? HUES.more, get: (s) => s.gpus[i] ?? null, scale: lin(0, gtop(i)), fmt: (v) => `${Math.round(v)}%`, range: `0–${gtop(i)}%` }),
    );
  return [
    of("cpu", HUES.cpu, (t) => `0–${t}%`),
    ...gpus.slice(0, 1),
    of("mem", HUES.mem, () => (memTotalText ? `0–${memTotalText}` : "in use")),
    of("net", HUES.net, () => "to 5 MB/s, log scale"),
    ...gpus.slice(1),
    of("ai", HUES.ai, (t) => `0–${t}% of CPU`),
    of("temp", HUES.temp, () => "35–95 °C"),
  ];
}

const pt = (a: number, r: number) => [C + r * Math.sin(a), C - r * Math.cos(a)] as const;
const n1 = (v: number) => v.toFixed(1);
const P = (a: number, r: number) => pt(a, r).map(n1).join(",");
const arc = (a0: number, a1: number, r: number) =>
  a1 - a0 > TAU - 1e-6 ? `M${P(0, r)} A${r},${r} 0 1 1 ${P(Math.PI, r)} A${r},${r} 0 1 1 ${P(0, r)}` : `M${P(a0, r)} A${r},${r} 0 ${a1 - a0 > Math.PI ? 1 : 0} 1 ${P(a1, r)}`;

const LEVELS = 5;
const BASE = 1;
interface Drawn {
  ring: Ring;
  r0: number;
  h: number;
  /** marks as one path per brightness */
  bars: string[];
  known: string;
  unknown: string;
  /** the ring's whole band, where measured */
  band: string;
}

function drawRing(ring: Ring, r0: number, h: number, cur: Slice[], range: HaloRange): Drawn {
  const n = DRAWN[range];
  const per = cur.length / n;
  const bars: string[] = Array(LEVELS).fill("");
  const arcs: { a0: number; a1: number; known: boolean }[] = [];
  const base = r0 + BASE; // marks stand on the ring itself, so a short one never looks like a gap
  const w = Math.min(range === "hour" ? 9 : 6.5, ((TAU * r0) / n) * 0.62);
  for (let i = 0; i < n; i++) {
    const part = cur.slice(Math.round(i * per), Math.round((i + 1) * per));
    const vals = part.map(ring.get).filter((v): v is number => v != null);
    const a0 = faceAt(range, part[0].from) * TAU;
    const a1 = a0 + TAU / n;
    const last = arcs[arcs.length - 1];
    const known = vals.length > 0;
    if (last && last.known === known && Math.abs(last.a1 - a0) < 1e-6) last.a1 = a1;
    else arcs.push({ a0, a1, known });
    if (!known) continue;
    const k = ring.scale(vals.reduce((a, b) => a + b, 0) / vals.length);
    if (k < 0.012) continue;
    const top = base + k * (h - BASE);
    const c = (a0 + a1) / 2;
    // an exact height: square at the ring, rounded only as far as the mark is tall
    const rr = Math.min(w / 2, top - base);
    const at = (r: number) => w / 2 / r;
    bars[Math.min(LEVELS - 1, Math.floor(k * LEVELS))] +=
      `M${P(c - at(base), base)}L${P(c - at(base), top - rr)}Q${P(c - at(base), top)} ${P(c, top)}Q${P(c + at(base), top)} ${P(c + at(base), top - rr)}L${P(c + at(base), base)}Z`;
  }
  const join = (known: boolean, r: number) => arcs.filter((x) => x.known === known).map((x) => arc(x.a0, x.a1, r)).join("");
  return { ring, r0, h, bars, known: join(true, r0 + 1), unknown: join(false, r0 + 1), band: join(true, r0 + h / 2) };
}

/** Everything that changes only with the data */
const Face = memo(function Face({ drawn, range, now }: { drawn: Drawn[]; range: HaloRange; now: number }) {
  const inner = drawn.length ? drawn[drawn.length - 1].r0 : CORE;
  const nowA = faceAt(range, now) * TAU;
  const [hx1, hy1] = pt(nowA, inner - 7);
  const [hx2, hy2] = pt(nowA, OUT + 7);
  const labels = clockLabels(range, now);
  return (
    <svg className="halo-svg hm-face" viewBox={`0 0 ${S} ${S}`} aria-hidden="true">
      <defs>
        <filter id="hm-bloom" x="-5%" y="-5%" width="110%" height="110%">
          <feGaussianBlur stdDeviation="4.5" />
        </filter>
      </defs>
      {labels.map((l, i) => {
        const a = l.a * TAU;
        const [x1, y1] = pt(a, OUT + 5);
        const [x2, y2] = pt(a, OUT + (l.strong || range !== "day" ? 10 : 8));
        const [lx, ly] = pt(a, OUT + 21);
        return (
          <g key={i}>
            {range !== "week" && <line x1={x1} y1={y1} x2={x2} y2={y2} className="halo-tick" />}
            {l.text && (
              <text x={lx} y={ly} className={"halo-label" + (l.strong ? " strong" : "")} textAnchor="middle" dominantBaseline="middle">
                {l.text.replace(":00", "")}
              </text>
            )}
          </g>
        );
      })}
      {range === "week" &&
        Array.from({ length: 7 }, (_, d) => {
          const [x1, y1] = pt((d / 7) * TAU, inner - 4);
          const [x2, y2] = pt((d / 7) * TAU, OUT + 10);
          return <line key={d} x1={x1} y1={y1} x2={x2} y2={y2} className="hm-sep" />;
        })}
      <g filter="url(#hm-bloom)" className="hm-bloom">
        {drawn.map((d) => (
          <path key={d.ring.id} d={d.bars.slice(2).join("")} fill={d.ring.color} />
        ))}
      </g>
      {drawn.map((d) => (
        <g key={d.ring.id}>
          <path d={d.band} className="hm-band" stroke={d.ring.color} strokeWidth={d.h} />
          <path d={d.known} className="hm-track" stroke={d.ring.color} />
          <path d={d.unknown} className="hm-gap" />
          {d.bars.map((p, i) => p && <path key={i} d={p} fill={d.ring.color} fillOpacity={0.5 + (0.5 * i) / (LEVELS - 1)} />)}
        </g>
      ))}
      <line x1={hx1} y1={hy1} x2={hx2} y2={hy2} className="halo-hand" />
      <circle cx={hx2} cy={hy2} r={3.5} className="halo-hand-dot" />
    </svg>
  );
});

type Card = ComponentType<{ s: Slice; range: HaloRange; defs: MetricDef[]; gpuNames?: string[]; onDetail?: (r: { from: number; to: number }) => void; onClose: () => void }>;

const loadOff = (): string[] => {
  try {
    const v = JSON.parse(localStorage.getItem(OFF_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
};

export default function Harmony({
  range,
  cur,
  defs,
  gpuNames,
  netHours,
  controls,
  onDetail,
  error,
  card: Card,
}: {
  range: HaloRange;
  cur: Slice[];
  defs: MetricDef[];
  gpuNames: string[];
  /** how far back the network history reaches */
  netHours: number | null;
  controls: ReactNode;
  onDetail?: (r: { from: number; to: number }) => void;
  error?: unknown;
  card: Card;
}) {
  const R = RANGES.find((r) => r.id === range)!;
  // what was switched off is remembered, so a resource met for the first time is shown
  const [off, setOffState] = useState<string[]>(loadOff);
  const toggle = (id: string) => {
    const next = off.includes(id) ? off.filter((x) => x !== id) : [...off, id];
    localStorage.setItem(OFF_KEY, JSON.stringify(next));
    setOffState(next);
  };
  const namesKey = gpuNames.join("\n");
  const memDef = defs.find((d) => d.id === "mem")!;
  const all = useMemo(() => ringsOf(defs, gpuNames, cur, memDef.how.match(/of (.+)$/)?.[1] ?? null), [defs, namesKey, cur]); // eslint-disable-line react-hooks/exhaustive-deps
  const rings = useMemo(() => all.filter((r) => !off.includes(r.id)), [all, off]);
  const drawn = useMemo(() => {
    const n = rings.length;
    const h = Math.min(BAND, (OUT - CORE - GAP * (n - 1)) / Math.max(1, n));
    return rings.map((r, i) => drawRing(r, OUT - h - i * (h + GAP), h, cur, range));
  }, [rings, cur, range]);
  // the real time, taken when the data was (the last bin may end in the future)
  const now = useMemo(() => Math.floor(Date.now() / 60_000) * 60_000, [cur]); // eslint-disable-line react-hooks/exhaustive-deps

  const [hover, setHover] = useState<number | null>(null);
  const [picked, setPick] = useState<{ range: HaloRange; i: number } | null>(null);
  const pick = picked?.range === range ? picked.i : null;
  const shown = hover ?? pick;
  const sel = shown != null ? cur[shown] : null;
  const faceRef = useRef<SVGSVGElement>(null);
  const indexAt = (e: { clientX: number; clientY: number }) => {
    const m = faceRef.current?.getScreenCTM();
    if (!m || !cur.length) return null;
    const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(m.inverse());
    const [x, y] = [p.x - C, p.y - C];
    const r = Math.hypot(x, y);
    if (r < 70 || r > OUT + 28) return null;
    const a = (Math.atan2(x, -y) / TAU + 1) % 1;
    // slices are consecutive: the first one's place on the face gives every other
    return Math.floor((((a - faceAt(range, cur[0].from)) % 1) + 1) % 1 * cur.length) % cur.length;
  };
  const onKey = (e: KeyboardEvent) => {
    const d = e.key === "ArrowRight" || e.key === "ArrowUp" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowDown" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    setHover(null);
    setPick({ range, i: Math.max(0, Math.min(cur.length - 1, (pick ?? cur.length) + d)) });
  };
  const selA = sel ? (faceAt(range, sel.from) + 0.5 / cur.length) * TAU : 0;
  const inner = drawn.length ? drawn[drawn.length - 1].r0 : CORE;
  const text = (r: Ring, s: Slice) => {
    const v = r.get(s);
    return v == null ? null : r.fmt(v);
  };
  const clock = new Date(now);
  const rowH = Math.min(19, 124 / Math.max(1, rings.length));
  const rowsTop = C - (rings.length * rowH) / 2 + 16;

  return (
    <div className="halo hm">
      <div className="halo-controls">
        <div className="ey-seg" role="group" aria-label="Resources shown, from the outer ring inward">
          {all.map((r) => (
            <button key={r.id} aria-pressed={!off.includes(r.id)} onClick={() => toggle(r.id)} title={off.includes(r.id) ? `Show ${r.label}` : `Hide ${r.label}`} style={{ "--c": r.color } as React.CSSProperties}>
              <i aria-hidden="true" />
              {r.label}
            </button>
          ))}
        </div>
        {controls}
      </div>
      <div className="halo-stage">
        <div className="hm-dial">
          <Face drawn={drawn} range={range} now={now} />
          <svg
            ref={faceRef}
            className="halo-svg hm-hand"
            viewBox={`0 0 ${S} ${S}`}
            role="img"
            tabIndex={0}
            aria-label={`${rings.map((r) => r.label).join(", ") || "No resource"} over the last ${R.label.toLowerCase()}, on one clock. Arrow keys move through time.`}
            onKeyDown={onKey}
            onPointerMove={(e) => {
              const i = indexAt(e);
              if (i !== hover) setHover(i);
            }}
            onPointerLeave={() => setHover(null)}
            onClick={(e) => {
              const i = indexAt(e);
              setPick(i == null || i === pick ? null : { range, i });
            }}
          >
            {sel && rings.length > 0 && (
              <>
                <line x1={pt(selA, inner - 4)[0]} y1={pt(selA, inner - 4)[1]} x2={pt(selA, OUT + 5)[0]} y2={pt(selA, OUT + 5)[1]} className="hm-hair" />
                {drawn.map((d) => {
                  const v = d.ring.get(sel);
                  if (v == null) return null;
                  const [x, y] = pt(selA, d.r0 + BASE + d.ring.scale(v) * (d.h - BASE));
                  return <circle key={d.ring.id} cx={x} cy={y} r={3.4} className="hm-dot" style={{ fill: d.ring.color }} />;
                })}
              </>
            )}
            {rings.length === 0 ? (
              <>
                <text x={C} y={C - 6} className="halo-sub" textAnchor="middle">
                  No rings chosen.
                </text>
                <text x={C} y={C + 16} className="halo-sub" textAnchor="middle">
                  Pick a resource above.
                </text>
              </>
            ) : sel ? (
              <>
                <text x={C} y={rowsTop - rowH - 5} className="halo-caps hm-when" textAnchor="middle">
                  {range === "week" ? `${clockDay(sel.from)} ${timeText("day", sel.from, sel.to)}` : timeText(range, sel.from, sel.to)}
                </text>
                {rings.map((r, i) => {
                  const v = text(r, sel);
                  return (
                    <g key={r.id}>
                      <circle cx={C - 82} cy={rowsTop + i * rowH - 4} r={3} fill={r.color} />
                      <text x={C - 73} y={rowsTop + i * rowH} className="hm-name">
                        {r.label}
                      </text>
                      <text x={C + 85} y={rowsTop + i * rowH} className={"hm-val" + (v == null ? " na" : "")} textAnchor="end">
                        {v ?? "No data"}
                      </text>
                    </g>
                  );
                })}
              </>
            ) : (
              <>
                <text x={C} y={C - 34} className="halo-caps" textAnchor="middle">
                  Last {range === "week" ? "7 days" : range === "day" ? "24 hours" : "hour"}
                </text>
                <text x={C} y={C + 18} className="halo-big" textAnchor="middle">
                  {`${String(clock.getHours()).padStart(2, "0")}:${String(clock.getMinutes()).padStart(2, "0")}`}
                </text>
                <text x={C} y={C + 44} className="halo-sub" textAnchor="middle">
                  {clock.toLocaleDateString([], { weekday: "long", day: "numeric", month: "short" })}
                </text>
              </>
            )}
          </svg>
        </div>
        <aside className="halo-side" aria-live="polite">
          {pick != null ? (
            <Card s={cur[pick]} range={range} defs={defs} gpuNames={gpuNames} onDetail={onDetail} onClose={() => setPick(null)} />
          ) : (
            <div className="halo-key">
              <p className="ey-caps">Rings, outside in</p>
              <ul className="hm-scales">
                {rings.map((r) => (
                  <li key={r.id}>
                    <i style={{ background: r.color }} />
                    <span>{r.label}</span>
                    <b>{r.range}</b>
                  </li>
                ))}
              </ul>
              <p>
                Each mark is {STEP_WORD[range]}. Taller and brighter means more. The gold hand is now.
              </p>
              <ul>
                <li>
                  <span className="hm-k-quiet" /> measured, nothing to show
                </li>
                <li>
                  <span className="k-gap" /> not measured
                </li>
              </ul>
              {netHours != null && netHours * HOUR < R.span && rings.some((r) => r.id === "net") && <p className="ey-muted">Network history is kept for {netHours} hours.</p>}
              <p className="ey-muted">Click a moment to see everything in it.</p>
            </div>
          )}
        </aside>
      </div>
      {error != null && <p className="ey-muted">History is not available: {String(error)}</p>}
    </div>
  );
}

const clockDay = (t: number) => new Date(t).toLocaleDateString([], { weekday: "short" });
