// Cockpit instruments for the live surfaces (Now, widget). Borrowed on purpose:
// - warning lamps (aircraft annunciator, "dark cockpit"): every condition has a fixed place and a
//   word; nothing lit means normal; a lit lamp is found without searching;
// - round gauges with caution and warning bands (how close to the limit, by angle), exact digits
//   inside; vertical tapes with a limit mark for temperature and power;
// - two-minute strip charts (MSI Afterburner), a network level meter per app with peak hold (hi-fi),
//   latency as SmokePing "smoke" (spread, not only the average; loss in red).
// Unknown is drawn dashed or hatched with its reason, never as an empty gauge. No animations: each
// reading is one repaint.
import { useRef } from "react";
import { gpuParts, gpuTag, memText, ms, rate } from "./format";
import type { LiveState } from "./useLive";
import "./cockpit.css";

export type Lamp = "off" | "adv" | "caut" | "warn" | "na";
export interface Condition {
  id: string;
  word: string;
  state: Lamp;
  /** What is lit, in words ("4080 88 °C") */
  why: string;
  ai?: boolean;
}

/** Level of a value against caution/warning limits, with hysteresis (a lamp goes out only `hyst` below). */
function level(prev: Lamp | undefined, v: number | null, caut: number, warn: number, hyst: number): Lamp {
  if (v == null) return "na";
  const off = (x: number) => v < x - (prev && prev !== "off" && prev !== "na" ? hyst : 0);
  if (!off(warn) && (v >= warn || prev === "warn")) return "warn";
  if (!off(caut) && (v >= caut || prev === "warn" || prev === "caut")) return "caut";
  return "off";
}

/** The conditions panel, from one live reading; remembers the previous states for hysteresis. */
export function useConditions(s: LiveState): Condition[] {
  const prev = useRef(new Map<string, Lamp>());
  const l = s.live;
  if (!l) return [];
  const p = (id: string) => prev.current.get(id);
  const names = l.gpus.map((g) => g.name);
  const memPct = l.memUsedMb != null && l.memTotalMb ? (l.memUsedMb / l.memTotalMb) * 100 : null;
  const temps = l.gpus.map((g, i) => ({ i, t: g.latest?.temp_c ?? null })).filter((x) => x.t != null) as { i: number; t: number }[];
  const hot = temps.sort((a, b) => b.t - a.t)[0];
  const atLimit = l.gpus.findIndex((g) => g.latest?.power_w != null && g.latest.power_limit_w && g.latest.power_w >= 0.95 * g.latest.power_limit_w);
  const gw = l.health.probes.find((x) => x.kind === "gateway");
  const lossy = l.health.probes.filter((x) => x.lossPct != null);
  const loss = lossy.length ? Math.max(...lossy.map((x) => x.lossPct!)) : null;
  const aiGpu = l.aiProcesses.filter((x) => x.gpu.some((g) => g.util_pct > 5));
  const running = l.ai.tasks.filter((t) => t.endMs == null);
  const list: Condition[] = [
    { id: "cpu", word: "CPU BUSY", state: level(p("cpu"), l.cpuPct, 80, 95, 8), why: l.cpuPct == null ? "processor use unknown" : `processor ${Math.round(l.cpuPct)} %` },
    { id: "cput", word: "CPU TEMP", state: level(p("cput"), l.cpuTempC, 90, 97, 3), why: l.cpuTempC == null ? `unknown: ${l.cpuTempNote ?? "no sensor"}` : `processor ${Math.round(l.cpuTempC)} °C` },
    { id: "mem", word: "MEMORY", state: level(p("mem"), memPct, 88, 96, 3), why: memPct == null ? "unknown" : `memory ${Math.round(memPct)} % in use` },
    { id: "gput", word: "GPU HOT", state: level(p("gput"), hot?.t ?? null, 85, 92, 3), why: hot ? `${gpuTag(names, hot.i)} ${Math.round(hot.t)} °C` : "no GPU temperature" },
    { id: "pwr", word: "PWR LIMIT", state: atLimit >= 0 ? "adv" : l.gpus.some((g) => g.latest?.power_limit_w) ? "off" : "na", why: atLimit >= 0 ? `${gpuTag(names, atLimit)} at its power limit` : "below every known limit" },
    { id: "gw", word: "GATEWAY", state: !gw ? "na" : gw.state === "down" ? "warn" : gw.state === "degraded" ? "caut" : "off", why: !gw ? "gateway check off" : gw.state === "good" || gw.state === "icmpBlocked" ? `answers in ${ms(gw.rttMs)} ms` : `gateway ${gw.state === "down" ? "not responding" : "degraded"}` },
    { id: "loss", word: "PKT LOSS", state: level(p("loss"), loss, 2, 10, 1), why: loss == null ? "no check enabled" : `${loss.toFixed(0)} % lost` },
    { id: "ai", word: "AI ON GPU", state: aiGpu.length ? "adv" : "off", why: aiGpu.length ? aiGpu.map((x) => x.name.replace(/\.exe$/i, "")).join(", ") : "no AI process using a GPU", ai: true },
    { id: "agent", word: "AGENT RUN", state: running.length ? "adv" : l.ai.observing ? "off" : "na", why: running.length ? running.map((t) => t.name ?? t.agent ?? "agent task").join(", ") : l.ai.observing ? "no agent task running" : "AI observability is off", ai: true },
  ];
  for (const c of list) prev.current.set(c.id, c.state);
  return list;
}

export const isLit = (c: Condition) => c.state === "caut" || c.state === "warn";

export function Master({ list }: { list: Condition[] }) {
  const lit = list.filter(isLit);
  const warn = lit.some((a) => a.state === "warn");
  return (
    <div className={`ck-master ${warn ? "warn" : lit.length ? "caut" : ""}`} role="status">
      <b>{warn ? "WARNING" : lit.length ? "CAUTION" : "NORMAL"}</b>
      <span>{lit.length ? lit.map((a) => a.why).join(" · ") : "nothing needs attention"}</span>
    </div>
  );
}

/** The lamp panel: fixed positions, words always visible; unknown hatched. */
export function Lamps({ list, compact = false }: { list: Condition[]; compact?: boolean }) {
  return (
    <ul className={`ck-lamps${compact ? " compact" : ""}`} aria-label="Conditions">
      {list.map((a) => (
        <li key={a.id} className={`ck-lamp ${a.state}${a.ai ? " ai" : ""}`} title={a.why}>
          <span>{a.word}</span>
          {!compact && <small>{a.state === "na" ? "unknown" : a.state === "off" ? "" : a.why}</small>}
          <span className="sr-only">{a.state === "off" ? "normal" : a.state === "na" ? "unknown" : a.state === "adv" ? "advisory" : a.state === "caut" ? "caution" : "warning"}</span>
        </li>
      ))}
    </ul>
  );
}

const A0 = -120;
const A1 = 120;
const polar = (r: number, a: number) => [50 + r * Math.sin((a * Math.PI) / 180), 54 - r * Math.cos((a * Math.PI) / 180)];
function arc(r: number, a: number, b: number) {
  const [x0, y0] = polar(r, a);
  const [x1, y1] = polar(r, b);
  return `M${x0},${y0} A${r},${r} 0 ${b - a > 180 ? 1 : 0} 1 ${x1},${y1}`;
}

/** Round gauge 0..100 with caution and warning bands; null is drawn dashed with "—". */
export function Gauge({ v, label, unit = "%", caut = 80, warn = 95, sub, tone = "load" }: { v: number | null; label: string; unit?: string; caut?: number; warn?: number; sub?: string; tone?: "load" | "ai" | "mem" }) {
  const ang = (x: number) => A0 + (A1 - A0) * Math.max(0, Math.min(1, x / 100));
  const state = v == null ? "na" : v >= warn ? "warn" : v >= caut ? "caut" : "";
  return (
    <figure className={`ck-gauge ${state} t-${tone}`} role="img" aria-label={`${label} ${v == null ? "unknown" : Math.round(v) + unit}`}>
      <svg viewBox="0 0 100 84" aria-hidden="true">
        <path d={arc(40, A0, A1)} className="g-track" />
        <path d={arc(40, ang(caut), ang(warn))} className="g-caut" />
        <path d={arc(40, ang(warn), A1)} className="g-warn" />
        {[0, 25, 50, 75, 100].map((t) => {
          const [x0, y0] = polar(34, ang(t));
          const [x1, y1] = polar(30.5, ang(t));
          return <line key={t} x1={x0} y1={y0} x2={x1} y2={y1} className="g-tick" />;
        })}
        {v == null ? <path d={arc(40, A0, A1)} className="g-unknown" /> : v > 0.5 && <path d={arc(40, A0, ang(v))} className="g-val" />}
        {v != null &&
          (() => {
            const [x, y] = polar(44, ang(v));
            const [x2, y2] = polar(36, ang(v));
            return <line x1={x} y1={y} x2={x2} y2={y2} className="g-needle" />;
          })()}
        <text x="50" y="56" className="g-num">
          {v == null ? "—" : Math.round(v)}
          <tspan className="g-unit">{v == null ? "" : unit}</tspan>
        </text>
        <text x="50" y="74" className="g-label">{label}</text>
      </svg>
      {sub && <figcaption>{sub}</figcaption>}
    </figure>
  );
}

/** Vertical tape: a value against its scale, caution/warning zones, an optional limit mark. */
export function Tape({ v, lo, hi, caut, warn, label, fmt, unknown, why, bug }: { v: number | null; lo: number; hi: number; caut?: number; warn?: number; label: string; fmt: (v: number) => string; unknown?: string; why?: string; bug?: number | null }) {
  const y = (x: number) => 100 - ((Math.max(lo, Math.min(hi, x)) - lo) / (hi - lo)) * 100;
  return (
    <div className={`ck-tape${v == null ? " na" : ""}`} title={v == null ? `${label} unknown: ${why ?? unknown ?? "not reported"}` : bug != null ? `limit ${fmt(bug)} ${label}` : undefined}>
      <div className="t-scale" aria-hidden="true">
        {warn != null && <i className="t-warn" style={{ top: 0, height: `${y(warn)}%` }} />}
        {caut != null && <i className="t-caut" style={{ top: `${warn != null ? y(warn) : 0}%`, height: `${y(caut) - (warn != null ? y(warn) : 0)}%` }} />}
        {v != null && <i className="t-fill" style={{ top: `${y(v)}%` }} />}
        {bug != null && <i className="t-bug" style={{ top: `${y(bug)}%` }} />}
      </div>
      <b className="num">{v == null ? "—" : fmt(v)}</b>
      <span>{label}</span>
      {v == null && unknown && <small>{unknown}</small>}
    </div>
  );
}

/** Strip chart of the last `span` ms (one series, 0..max); gaps over 9 s break the line. */
export function Strip({ pts, now, max = 100, span = 120_000, tone = "load" }: { pts: [number, number | null][]; now: number; max?: number; span?: number; tone?: string }) {
  const segs: string[] = [];
  let cur = "";
  let last = 0;
  for (const [t, v] of pts) {
    if (t < now - span) continue;
    const x = ((t - (now - span)) / span) * 100;
    if (v == null || (last && t - last > 9000)) {
      if (cur) segs.push(cur);
      cur = "";
      if (v == null) continue;
    }
    cur += `${cur ? "L" : "M"}${x.toFixed(2)},${(24 - (Math.min(max, v) / max) * 22).toFixed(2)}`;
    last = t;
  }
  if (cur) segs.push(cur);
  return (
    <svg className={`ck-strip t-${tone}`} viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true">
      {[6, 12, 18].map((y) => <line key={y} x1="0" x2="100" y1={y} y2={y} />)}
      {segs.map((d, i) => <path key={i} d={d} vectorEffect="non-scaling-stroke" />)}
    </svg>
  );
}

/** Network by app as a level meter: download up, upload down, log scale, peak hold per reading. */
export function Analyzer({ s, appName, onApp }: { s: LiveState; appName?: (id: string) => string; onApp?: (id: string) => void }) {
  const peaks = useRef(new Map<string, [number, number]>());
  const at = useRef(0);
  const apps = s.topApps.slice(0, 8);
  if (s.at !== at.current) {
    at.current = s.at;
    const seen = new Set(apps.map((a) => a.id));
    for (const k of peaks.current.keys()) if (!seen.has(k)) peaks.current.delete(k);
    for (const a of apps) {
      const p = peaks.current.get(a.id) ?? [0, 0];
      peaks.current.set(a.id, [Math.max(a.rateIn, p[0] * 0.8), Math.max(a.rateOut, p[1] * 0.8)]);
    }
  }
  const h = (v: number) => (v <= 500 ? 0 : Math.min(100, (Math.log10(v / 500) / Math.log10(2e7 / 500)) * 100));
  const name = (a: (typeof apps)[number]) => appName?.(a.id) || a.name.replace(/\.exe$/i, "");
  return (
    <section className="ck-panel ck-an" aria-label="Network by app">
      <header>
        <span>NETWORK</span>
        <b className="num">↓ {rate(s.rateIn)}</b>
        <b className="num">↑ {rate(s.rateOut)}</b>
      </header>
      <div className="an-bars">
        {apps.length === 0 && <p className="subtle an-quiet">{s.netState === "running" ? "Quiet: nothing moving" : s.netState === "failed" ? "Network monitoring failed" : "Network monitoring paused or starting"}</p>}
        {apps.map((a) => {
          const p = peaks.current.get(a.id) ?? [0, 0];
          return (
            <button type="button" key={a.id} className="an-col" title={`${name(a)}: ↓ ${rate(a.rateIn)} ↑ ${rate(a.rateOut)}`} onClick={() => onApp?.(a.id)}>
              <div className="an-in">
                <i style={{ height: `${h(a.rateIn)}%` }} />
                {h(p[0]) > 0 && <em style={{ bottom: `${h(p[0])}%` }} />}
              </div>
              <div className="an-out">
                <i style={{ height: `${h(a.rateOut)}%` }} />
                {h(p[1]) > 0 && <em style={{ top: `${h(p[1])}%` }} />}
              </div>
              <span>{name(a)}</span>
            </button>
          );
        })}
      </div>
      <footer className="subtle">download above the line, upload below · log scale · caps hold the recent peak</footer>
    </section>
  );
}

/** Latency smoke: per group of readings the spread (min–max) and the median; loss in red. */
export function Smoke({ s }: { s: LiveState }) {
  const p = s.live?.health.probes.find((x) => x.kind === "gateway") ?? s.live?.health.probes[0];
  if (!p)
    return (
      <section className="ck-panel ck-smoke">
        <header><span>LATENCY</span></header>
        <p className="subtle">No network check is on.</p>
      </section>
    );
  const r = p.recent;
  const groups: [number, number, number, number][] = [];
  for (let i = 0; i < r.length; i += 3) {
    const g = r.slice(i, i + 3);
    const vals = g.map((x) => x[1]).filter((x): x is number => x != null).sort((a, b) => a - b);
    groups.push([vals[0] ?? NaN, vals[vals.length - 1] ?? NaN, vals[Math.floor(vals.length / 2)] ?? NaN, (g.length - vals.length) / g.length]);
  }
  const top = Math.max(10, ...groups.map((g) => g[1]).filter((x) => !isNaN(x))) * 1.15;
  const y = (v: number) => 46 - (v / top) * 42;
  const w = 100 / Math.max(1, groups.length);
  return (
    <section className="ck-panel ck-smoke" aria-label={`Latency to ${p.label}`}>
      <header>
        <span>LATENCY · {p.label.toUpperCase()}</span>
        <b className="num">{ms(p.rttMs)} ms</b>
        <b className="num subtle">± {ms(p.jitterMs)}</b>
        <b className="num subtle">{p.lossPct == null ? "—" : p.lossPct.toFixed(0)} % loss</b>
      </header>
      <svg viewBox="0 0 100 50" preserveAspectRatio="none" role="img" aria-label={`Latency ${ms(p.rttMs)} ms, jitter ${ms(p.jitterMs)} ms`}>
        {groups.map((g, i) => (
          <g key={i}>
            {g[3] > 0 && <rect x={i * w} width={w} y={0} height={50} className="lossband" />}
            {!isNaN(g[0]) && <rect x={i * w + w * 0.15} width={w * 0.7} y={y(g[1])} height={Math.max(0.6, y(g[0]) - y(g[1]))} className="smk" />}
            {!isNaN(g[2]) && <rect x={i * w + w * 0.1} width={w * 0.8} y={y(g[2]) - 0.5} height={1} className={g[3] > 0 ? "med lost" : "med"} />}
          </g>
        ))}
      </svg>
      <footer className="subtle">smoke: spread of each three readings · line: median · red: loss · top {Math.round(top / 1.15)} ms</footer>
    </section>
  );
}

function GpuCluster({ s, i, compact }: { s: LiveState; i: number; compact: boolean }) {
  const l = s.live!;
  const g = l.gpus[i];
  const lt = g.latest;
  const names = l.gpus.map((x) => x.name);
  const parts = gpuParts(g.name);
  const memPct = lt?.mem_used_mb != null && g.vramTotalMb ? (lt.mem_used_mb / g.vramTotalMb) * 100 : null;
  const ai = l.aiProcesses.filter((p) => p.gpu.some((x) => x.device === i && (x.util_pct > 1 || (x.dedicated_mb ?? 0) > 256)));
  const pts = s.gpu[i] ?? g.points;
  const tag = gpuTag(names, i);
  return (
    <section className={`ck-cluster${ai.length ? " ai" : ""}`} aria-label={g.name}>
      <header title={g.name}>
        <b>{tag === "GPU" ? parts.model : tag}</b>
        <span>{[parts.vendor, g.vramTotalMb ? "dedicated" : "integrated"].filter(Boolean).join(" · ")}</span>
        {ai.length > 0 && <em>AI · {ai.map((p) => p.name.replace(/\.exe$/i, "")).join(", ")}</em>}
      </header>
      <div className="ck-inst">
        <Gauge v={lt?.util_pct ?? null} label="BUSY" tone={ai.length ? "ai" : "load"} />
        <Tape v={lt?.temp_c ?? null} lo={30} hi={100} caut={85} warn={92} label="°C" fmt={(v) => `${Math.round(v)}`} unknown="not reported" />
        <Tape v={lt?.power_w ?? null} lo={0} hi={lt?.power_limit_w ? lt.power_limit_w * 1.1 : 150} label="W" fmt={(v) => (v < 10 ? v.toFixed(1) : `${Math.round(v)}`)} bug={lt?.power_limit_w} unknown="not exposed" why="this GPU's power is not exposed without administrator rights or a vendor tool" />
        {!compact && <Tape v={lt?.clock_mhz ?? null} lo={0} hi={3000} label="MHz" fmt={(v) => `${Math.round(v)}`} unknown="not exposed" />}
      </div>
      <Strip pts={pts.map((p) => [p[0], p[1]])} now={l.nowMs} tone={ai.length ? "ai" : "load"} />
      <div className="ck-bar" title={memPct == null ? "shares system memory: no fixed capacity" : undefined}>
        <span>{g.vramTotalMb ? "VRAM" : "SHARED"}</span>
        <div><i style={{ width: `${memPct ?? 0}%` }} className={memPct == null ? "na" : ""} /></div>
        <b className="num">{memText(lt?.mem_used_mb)}{g.vramTotalMb ? ` / ${memText(g.vramTotalMb)}` : ""}</b>
      </div>
    </section>
  );
}

/** The whole instrument board for Now's Cockpit layout. */
export function CockpitBoard({ s, list, compact = false, appName, onApp }: { s: LiveState; list: Condition[]; compact?: boolean; appName?: (id: string) => string; onApp?: (id: string) => void }) {
  const l = s.live;
  if (!l) return null;
  const memPct = l.memUsedMb != null && l.memTotalMb ? (l.memUsedMb / l.memTotalMb) * 100 : null;
  return (
    <div className={`ck-board${compact ? " compact" : ""}`}>
      <div className="ck-ann">
        <Master list={list} />
        <Lamps list={list} compact={compact} />
      </div>
      <div className="ck-row">
        <section className="ck-cluster" aria-label="Processor">
          <header>
            <b>CPU</b>
            <span>all cores</span>
            {(l.aiCpuPct ?? 0) >= 1 && <em>AI {Math.round(l.aiCpuPct!)} %</em>}
          </header>
          <div className="ck-inst">
            <Gauge v={l.cpuPct} label="BUSY" caut={80} warn={95} />
            <Tape v={l.cpuTempC} lo={30} hi={105} caut={90} warn={97} label="°C" fmt={(v) => `${Math.round(v)}`} unknown="no sensor access" why={l.cpuTempNote ?? undefined} />
          </div>
          <Strip pts={s.sys.map((p) => [p[0], p[1]])} now={l.nowMs} />
        </section>
        <section className="ck-cluster" aria-label="Memory">
          <header>
            <b>MEMORY</b>
            <span>{memText(l.memTotalMb)}</span>
            {l.aiRssMb >= 100 && <em>AI {memText(l.aiRssMb)}</em>}
          </header>
          <div className="ck-inst">
            <Gauge v={memPct} label="IN USE" caut={88} warn={96} tone="mem" sub={`${memText(l.memUsedMb)} used · ${memText(l.memTotalMb != null && l.memUsedMb != null ? l.memTotalMb - l.memUsedMb : null)} free`} />
          </div>
          <Strip pts={s.sys.map((p) => [p[0], p[2]])} now={l.nowMs} max={l.memTotalMb ?? 1} tone="mem" />
        </section>
        {l.gpus.map((_, i) => <GpuCluster key={i} s={s} i={i} compact={compact} />)}
      </div>
      <div className="ck-row ck-row2">
        <Analyzer s={s} appName={appName} onApp={onApp} />
        <Smoke s={s} />
      </div>
    </div>
  );
}
