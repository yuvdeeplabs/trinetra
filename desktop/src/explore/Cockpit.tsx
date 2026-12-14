// Cockpit (prototype): a dense live instrument panel. Borrowed on purpose:
// - an annunciator panel (aircraft master caution): every condition has a fixed place and a word,
//   so "nothing lit" is itself a reading, and a lit lamp is found without searching;
// - round gauges with coloured bands (tachometer redline) for "how close to the limit", read by
//   angle at a glance; exact digits inside for the second look;
// - vertical tapes with a limit "bug" for temperature and power (aviation airspeed tapes);
// - short strip charts under every gauge (MSI Afterburner): the last two minutes, so a spike is
//   not missed between glances;
// - a spectrum analyser for network by app with peak-hold caps (Hi-Fi): who is loud, and who was
//   loud a moment ago;
// - SmokePing smoke for latency: spread, not only the average, with loss in red.
// Unknown is drawn dashed or hatched with its reason; never as an empty or zero gauge.
import { useMemo, useRef, useState } from "react";
import { useLive, type LiveState } from "../live/useLive";
import { gpuParts, gpuTag, memText, ms, rate } from "../live/format";

type Lamp = "off" | "adv" | "caut" | "warn" | "na";
interface Ann {
  id: string;
  word: string;
  state: Lamp;
  why: string;
}

function annunciators(s: LiveState): Ann[] {
  const l = s.live;
  if (!l) return [];
  const names = l.gpus.map((g) => g.name);
  const memPct = l.memUsedMb != null && l.memTotalMb ? (l.memUsedMb / l.memTotalMb) * 100 : null;
  const hot = Math.max(-1, ...l.gpus.map((g) => g.latest?.temp_c ?? -1));
  const hotGpu = l.gpus.find((g) => g.latest?.temp_c === hot);
  const atLimit = l.gpus.find((g) => g.latest?.power_w != null && g.latest.power_limit_w && g.latest.power_w >= 0.95 * g.latest.power_limit_w);
  const gw = l.health.probes.find((p) => p.kind === "gateway");
  const loss = Math.max(0, ...l.health.probes.map((p) => p.lossPct ?? 0));
  const aiGpu = l.aiProcesses.filter((p) => p.gpu.some((g) => g.util_pct > 5));
  const running = l.ai.tasks.filter((t) => t.endMs == null);
  return [
    { id: "cpu", word: "CPU BUSY", state: l.cpuPct == null ? "na" : l.cpuPct >= 90 ? "warn" : l.cpuPct >= 75 ? "caut" : "off", why: l.cpuPct == null ? "processor use unknown" : `processor ${Math.round(l.cpuPct)} %` },
    { id: "cput", word: "CPU TEMP", state: l.cpuTempC == null ? "na" : l.cpuTempC >= 90 ? "warn" : l.cpuTempC >= 80 ? "caut" : "off", why: l.cpuTempC == null ? `unknown: ${l.cpuTempNote ?? "no sensor"}` : `${Math.round(l.cpuTempC)} °C` },
    { id: "mem", word: "MEMORY", state: memPct == null ? "na" : memPct >= 95 ? "warn" : memPct >= 85 ? "caut" : "off", why: memPct == null ? "unknown" : `${Math.round(memPct)} % in use` },
    { id: "gput", word: "GPU HOT", state: hot < 0 ? "na" : hot >= 90 ? "warn" : hot >= 80 ? "caut" : "off", why: hot < 0 ? "no GPU temperature" : `${hotGpu ? gpuTag(names, l.gpus.indexOf(hotGpu)) : "GPU"} ${Math.round(hot)} °C` },
    { id: "pwr", word: "PWR LIMIT", state: atLimit ? "adv" : l.gpus.some((g) => g.latest?.power_limit_w) ? "off" : "na", why: atLimit ? `${gpuTag(names, l.gpus.indexOf(atLimit))} at its power limit: clocks may be held back` : "below every known limit" },
    { id: "link", word: "GATEWAY", state: !gw ? "na" : gw.state === "down" ? "warn" : gw.state === "degraded" ? "caut" : "off", why: !gw ? "gateway probe off" : gw.state === "good" ? `answers in ${ms(gw.rttMs)} ms` : gw.state },
    { id: "loss", word: "PKT LOSS", state: l.health.probes.length === 0 ? "na" : loss >= 10 ? "warn" : loss > 1 ? "caut" : "off", why: `${loss.toFixed(0)} % lost in the last minute` },
    { id: "ai", word: "AI ON GPU", state: aiGpu.length ? "adv" : "off", why: aiGpu.length ? aiGpu.map((p) => p.name).join(", ") : "no AI process using a GPU" },
    { id: "agent", word: "AGENT RUN", state: running.length ? "adv" : "off", why: running.length ? running.map((t) => t.name ?? t.id).join(", ") : "no agent task running" },
  ];
}

function Annunciator({ list }: { list: Ann[] }) {
  const lit = list.filter((a) => a.state === "warn" || a.state === "caut");
  return (
    <section className="ck-ann" aria-label="Conditions">
      <div className={`ck-master ${lit.some((a) => a.state === "warn") ? "warn" : lit.length ? "caut" : ""}`} role="status">
        <b>{lit.some((a) => a.state === "warn") ? "WARNING" : lit.length ? "CAUTION" : "NORMAL"}</b>
        <span>{lit.length ? lit.map((a) => a.why).join(" · ") : "nothing needs attention"}</span>
      </div>
      <ul className="ck-lamps">
        {list.map((a) => (
          <li key={a.id} className={`ck-lamp ${a.state} l-${a.id}`} title={a.why}>
            <span>{a.word}</span>
            <small>{a.state === "na" ? "unknown" : a.state === "off" ? "" : a.why}</small>
          </li>
        ))}
      </ul>
    </section>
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
function Gauge({ v, label, unit = "%", caut = 80, warn = 95, sub, tone = "load" }: { v: number | null; label: string; unit?: string; caut?: number; warn?: number; sub?: string; tone?: "load" | "ai" | "mem" }) {
  const ang = (x: number) => A0 + (A1 - A0) * Math.max(0, Math.min(1, x / 100));
  const state = v == null ? "na" : v >= warn ? "warn" : v >= caut ? "caut" : "";
  return (
    <figure className={`ck-gauge ${state} t-${tone}`} aria-label={`${label} ${v == null ? "unknown" : Math.round(v) + unit}`}>
      <svg viewBox="0 0 100 84">
        <path d={arc(40, A0, A1)} className="g-track" />
        <path d={arc(40, ang(caut), ang(warn))} className="g-caut" />
        <path d={arc(40, ang(warn), A1)} className="g-warn" />
        {[0, 25, 50, 75, 100].map((t) => {
          const [x0, y0] = polar(34, ang(t));
          const [x1, y1] = polar(30.5, ang(t));
          return <line key={t} x1={x0} y1={y0} x2={x1} y2={y1} className="g-tick" />;
        })}
        {v == null ? <path d={arc(40, A0, A1)} className="g-unknown" /> : <path d={arc(40, A0, ang(v))} className="g-val" />}
        {v != null && (() => {
          const [x, y] = polar(43.5, ang(v));
          const [x2, y2] = polar(36.5, ang(v));
          return <line x1={x} y1={y} x2={x2} y2={y2} className="g-needle" />;
        })()}
        <text x="50" y="56" className="g-num">{v == null ? "—" : Math.round(v)}<tspan className="g-unit">{v == null ? "" : unit}</tspan></text>
        <text x="50" y="74" className="g-label">{label}</text>
      </svg>
      {sub && <figcaption>{sub}</figcaption>}
    </figure>
  );
}

/** Vertical tape: a value against its scale, caution/warning zones, an optional limit bug. */
function Tape({ v, lo, hi, caut, warn, label, fmt, unknown, why, bug }: { v: number | null; lo: number; hi: number; caut?: number; warn?: number; label: string; fmt: (v: number) => string; unknown?: string; why?: string; bug?: number | null }) {
  const y = (x: number) => 100 - ((Math.max(lo, Math.min(hi, x)) - lo) / (hi - lo)) * 100;
  return (
    <div className={`ck-tape${v == null ? " na" : ""}`} title={v == null ? `${label} unknown: ${why ?? unknown}` : undefined}>
      <div className="t-scale">
        {warn != null && <i className="t-warn" style={{ top: 0, height: `${y(warn)}%` }} />}
        {caut != null && <i className="t-caut" style={{ top: `${warn != null ? y(warn) : 0}%`, height: `${y(caut) - (warn != null ? y(warn) : 0)}%` }} />}
        {v != null && <i className="t-fill" style={{ top: `${y(v)}%` }} />}
        {bug != null && <i className="t-bug" style={{ top: `${y(bug)}%` }} title={`limit ${fmt(bug)}`} />}
      </div>
      <b className="num">{v == null ? "—" : fmt(v)}</b>
      <span>{label}</span>
      {v == null && unknown && <small>{unknown}</small>}
    </div>
  );
}

/** Strip chart, last two minutes (one series, its own 0..max). */
function Strip({ pts, now, max = 100, span = 120_000, tone = "load" }: { pts: [number, number | null][]; now: number; max?: number; span?: number; tone?: string }) {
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

function Analyzer({ s }: { s: LiveState }) {
  const peaks = useRef(new Map<string, [number, number]>());
  const at = useRef(0);
  const apps = s.topApps.slice(0, 8);
  // peak hold: decays on each new reading, never animates between readings
  if (s.at !== at.current) {
    at.current = s.at;
    for (const a of apps) {
      const p = peaks.current.get(a.name) ?? [0, 0];
      peaks.current.set(a.name, [Math.max(a.rateIn, p[0] * 0.8), Math.max(a.rateOut, p[1] * 0.8)]);
    }
  }
  const h = (v: number) => (v <= 500 ? 0 : Math.min(100, (Math.log10(v / 500) / Math.log10(2e7 / 500)) * 100));
  return (
    <section className="ck-panel ck-an" aria-label="Network by app">
      <header><span>NETWORK</span><b className="num">↓ {rate(s.rateIn)}</b><b className="num">↑ {rate(s.rateOut)}</b></header>
      <div className="an-bars">
        {apps.length === 0 && <p className="subtle">Quiet: nothing moving</p>}
        {apps.map((a) => {
          const p = peaks.current.get(a.name) ?? [0, 0];
          return (
            <div key={a.id} className="an-col" title={`${a.name}: ↓ ${rate(a.rateIn)} ↑ ${rate(a.rateOut)}`}>
              <div className="an-in"><i style={{ height: `${h(a.rateIn)}%` }} />{h(p[0]) > 0 && <em style={{ bottom: `${h(p[0])}%` }} />}</div>
              <div className="an-out"><i style={{ height: `${h(a.rateOut)}%` }} />{h(p[1]) > 0 && <em style={{ top: `${h(p[1])}%` }} />}</div>
              <span>{a.name}</span>
            </div>
          );
        })}
      </div>
      <footer className="subtle">down above the line, up below; log scale; caps hold the recent peak</footer>
    </section>
  );
}

function Smoke({ s }: { s: LiveState }) {
  const p = s.live?.health.probes.find((x) => x.kind === "gateway") ?? s.live?.health.probes[0];
  if (!p) return <section className="ck-panel ck-smoke"><header><span>LATENCY</span></header><p className="subtle">No probe enabled</p></section>;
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
    <section className="ck-panel ck-smoke" aria-label="Latency">
      <header><span>LATENCY · {p.label.toUpperCase()}</span><b className="num">{ms(p.rttMs)} ms</b><b className="num subtle">± {ms(p.jitterMs)}</b><b className="num subtle">{p.lossPct == null ? "—" : p.lossPct.toFixed(0)} % loss</b></header>
      <svg viewBox="0 0 100 50" preserveAspectRatio="none">
        {groups.map((g, i) => (
          <g key={i}>
            {!isNaN(g[0]) && <rect x={i * w + w * 0.15} width={w * 0.7} y={y(g[1])} height={Math.max(0.6, y(g[0]) - y(g[1]))} className="smk" />}
            {!isNaN(g[2]) && <rect x={i * w + w * 0.1} width={w * 0.8} y={y(g[2]) - 0.5} height={1} className={g[3] > 0 ? "med lost" : "med"} />}
            {g[3] > 0 && <rect x={i * w} width={w} y={0} height={50} className="lossband" />}
          </g>
        ))}
      </svg>
      <footer className="subtle">smoke: spread within each 6 s; line: median; red: loss · max {Math.round(top / 1.15)} ms</footer>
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
  const ai = l.aiProcesses.filter((p) => p.gpu.some((x) => x.device === i && x.util_pct > 1));
  const pts = s.gpu[i] ?? g.points;
  return (
    <section className={`ck-cluster${ai.length ? " ai" : ""}`} aria-label={g.name}>
      <header><b>{gpuTag(names, i) === "GPU" ? parts.model : gpuTag(names, i)}</b><span>{parts.vendor} · {g.vramTotalMb ? "dedicated" : "integrated"}</span>{ai.length > 0 && <em>AI · {ai.map((p) => p.name).join(", ")}</em>}</header>
      <div className="ck-inst">
        <Gauge v={lt?.util_pct ?? null} label="BUSY" tone={ai.length ? "ai" : "load"} />
        <Tape v={lt?.temp_c ?? null} lo={30} hi={100} caut={80} warn={90} label="°C" fmt={(v) => `${Math.round(v)}`} unknown="not exposed" />
        <Tape v={lt?.power_w ?? null} lo={0} hi={lt?.power_limit_w ? lt.power_limit_w * 1.1 : 100} label="W" fmt={(v) => (v < 10 ? v.toFixed(1) : `${Math.round(v)}`)} bug={lt?.power_limit_w} unknown="not exposed" why="this GPU's power is not exposed without administrator rights or a vendor tool" />
        {!compact && <Tape v={lt?.clock_mhz ?? null} lo={0} hi={3000} label="MHz" fmt={(v) => `${Math.round(v)}`} unknown="not exposed" />}
      </div>
      <Strip pts={pts.map((p) => [p[0], p[1]])} now={l.nowMs} tone={ai.length ? "ai" : "load"} />
      <div className="ck-bar" title={memPct == null ? "shared memory: no fixed capacity" : undefined}>
        <span>{g.vramTotalMb ? "VRAM" : "SHARED"}</span>
        <div><i style={{ width: `${memPct ?? 0}%` }} className={memPct == null ? "na" : ""} /></div>
        <b className="num">{memText(lt?.mem_used_mb)}{g.vramTotalMb ? ` / ${memText(g.vramTotalMb)}` : ""}</b>
      </div>
    </section>
  );
}

export default function Cockpit() {
  const [compact, setCompact] = useState(false);
  const s = useLive(2000, 120_000);
  const l = s.live;
  const anns = useMemo(() => annunciators(s), [s]);
  if (!l) return <p className="subtle">Waiting for the first reading…</p>;
  const memPct = l.memUsedMb != null && l.memTotalMb ? (l.memUsedMb / l.memTotalMb) * 100 : null;
  return (
    <div className={`ck${compact ? " compact" : ""}`}>
      <header className="xp-head">
        <div>
          <h2 className="xp-situation">Cockpit</h2>
          <p className="xp-sub">Every condition has a fixed lamp; gauges for how close to the limit, digits for the exact value, strips for the last two minutes.</p>
        </div>
        <div className="xp-ctl">
          <div className="seg" role="group" aria-label="Size">
            <button type="button" aria-pressed={!compact} onClick={() => setCompact(false)}>Main window</button>
            <button type="button" aria-pressed={compact} onClick={() => setCompact(true)}>Glance size</button>
          </div>
        </div>
      </header>
      <div className="ck-board">
        <Annunciator list={anns} />
        <div className="ck-row">
          <section className="ck-cluster" aria-label="Processor">
            <header><b>CPU</b><span>{navigator.hardwareConcurrency || "?"} threads</span>{(l.aiCpuPct ?? 0) > 0.5 && <em>AI {l.aiCpuPct!.toFixed(1)} %</em>}</header>
            <div className="ck-inst">
              <Gauge v={l.cpuPct} label="BUSY" caut={75} warn={90} />
              <Tape v={l.cpuTempC} lo={30} hi={100} caut={80} warn={90} label="°C" fmt={(v) => `${Math.round(v)}`} unknown="no sensor access" why={l.cpuTempNote ?? undefined} />
            </div>
            <Strip pts={s.sys.map((p) => [p[0], p[1]])} now={l.nowMs} />
          </section>
          <section className="ck-cluster" aria-label="Memory">
            <header><b>MEMORY</b><span>{memText(l.memTotalMb)}</span>{l.aiRssMb > 50 && <em>AI {memText(l.aiRssMb)}</em>}</header>
            <div className="ck-inst">
              <Gauge v={memPct} label="IN USE" caut={85} warn={95} tone="mem" sub={`${memText(l.memUsedMb)} used · ${memText(l.memTotalMb != null && l.memUsedMb != null ? l.memTotalMb - l.memUsedMb : null)} free`} />
            </div>
            <Strip pts={s.sys.map((p) => [p[0], p[2]])} now={l.nowMs} max={l.memTotalMb ?? 1} tone="mem" />
          </section>
          {l.gpus.map((_, i) => <GpuCluster key={i} s={s} i={i} compact={compact} />)}
        </div>
        <div className="ck-row ck-row2">
          <Analyzer s={s} />
          <Smoke s={s} />
        </div>
      </div>
    </div>
  );
}
