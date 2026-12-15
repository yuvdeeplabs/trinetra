// Now: how the computer is doing, in one sentence; a row of dials (CPU, Memory, each graphics chip
// by name, Network, AI) to pick from; the chosen one large: its value, its last two minutes, the
// few numbers that matter and the programs using it. Unknown values say so; never drawn as 0.
import { useMemo, useState, type ReactNode } from "react";
import Chart from "../live/Chart";
import type { LiveState } from "../live/useLive";
import type { Condition } from "../live/Instruments";
import { gpuParts, memText, rate } from "../live/format";

export type ResId = "cpu" | "mem" | `gpu${number}` | "net" | "ai";

const SPAN = 120_000;
const COLOR = { cpu: "#5fb4d9", mem: "#a48cf0", gpu: "#62c4a8", net: "#e0a072", up: "#c97a8f", ai: "#d6b04c" };

interface Res {
  id: ResId;
  name: string;
  sub: string;
  value: string;
  color: string;
  spark: [number, number | null][];
  sparkMax?: number;
  /** how full the dial is (0..1); null: no dial (unknown, or not a level) */
  frac: number | null;
}

/** A GPU's everyday name ("RTX 4080", "Radeon 780M"); a second identical card gets "(2)" */
export function gpuName(names: string[], i: number): { name: string; vendor: string; kind: string; laptop: boolean } {
  const parts = names.map(gpuParts);
  const { model, vendor, form } = parts[i];
  const twin = parts.filter((p) => p.model === model).length > 1;
  return { name: twin ? `${model} (${parts.slice(0, i + 1).filter((p) => p.model === model).length})` : model, vendor, kind: "", laptop: form === "laptop" };
}
const gpuKind = (g: { vramTotalMb: number | null; latest: { mem_total_mb: number | null } | null }) => (g.vramTotalMb ?? g.latest?.mem_total_mb ? "dedicated" : "integrated");

/** Network monitoring as the app knows it: running, paused by the user, or not available */
export type NetMode = { state: "on" } | { state: "paused"; resume: () => void } | { state: "off"; why: string };

const pctText = (v: number | null | undefined) => (v == null ? "—" : `${Math.round(v)}%`);

function Spark({ points, color, max, now }: { points: [number, number | null][]; color: string; max?: number; now: number }) {
  const t0 = now - SPAN;
  const m = max ?? Math.max(1, ...points.map((p) => p[1] ?? 0));
  let d = "";
  let pen = false;
  for (const [t, v] of points) {
    if (t < t0) continue;
    if (v == null) {
      pen = false;
      continue;
    }
    const x = ((t - t0) / SPAN) * 64;
    const y = 22 - (Math.min(v, m) / m) * 20;
    d += `${pen ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`;
    pen = true;
  }
  return (
    <svg className="sm-spark" viewBox="0 0 64 24" preserveAspectRatio="none" aria-hidden="true">
      <path d={d} fill="none" stroke={color} strokeWidth="1.5" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

function useResources(s: LiveState, net: NetMode): Res[] {
  const l = s.live;
  return useMemo(() => {
    if (!l) return [];
    const out: Res[] = [];
    out.push({ id: "cpu", name: "CPU", sub: l.cpuTempC != null ? `${Math.round(l.cpuTempC)} °C` : "", value: pctText(l.cpuPct), color: COLOR.cpu, spark: s.sys.map((p) => [p[0], p[1]]), sparkMax: 100, frac: l.cpuPct == null ? null : l.cpuPct / 100 });
    const memPct = (mb: number | null) => (mb == null || !l.memTotalMb ? null : (mb / l.memTotalMb) * 100);
    out.push({
      id: "mem",
      name: "Memory",
      sub: l.memUsedMb != null && l.memTotalMb ? `${memText(l.memUsedMb)} of ${memText(l.memTotalMb)}` : "",
      value: pctText(memPct(l.memUsedMb)),
      color: COLOR.mem,
      spark: s.sys.map((p) => [p[0], memPct(p[2])]),
      sparkMax: 100,
      frac: memPct(l.memUsedMb) == null ? null : memPct(l.memUsedMb)! / 100,
    });
    const names = l.gpus.map((g) => g.name);
    l.gpus.forEach((g, i) => {
      const n = gpuName(names, i);
      out.push({ id: `gpu${i}`, name: n.name, sub: `${n.vendor ? n.vendor + " · " : ""}${gpuKind(g)}`, value: pctText(g.latest?.util_pct), color: COLOR.gpu, spark: (s.gpu[i] ?? []).map((p) => [p[0], p[1]]), sparkMax: 100, frac: g.latest?.util_pct == null ? null : g.latest.util_pct / 100 });
    });
    out.push({
      id: "net",
      name: "Network",
      sub: net.state === "paused" ? "Paused" : net.state === "off" ? "Not available" : s.rateIn == null ? "" : `↓ ${rate(s.rateIn)}  ↑ ${rate(s.rateOut)}`,
      value: net.state === "paused" ? "Paused" : net.state === "off" || s.rateIn == null ? "—" : rate(s.rateIn + (s.rateOut ?? 0)),
      frac: net.state !== "on" || s.rateIn == null ? null : Math.max(0, Math.min(1, Math.log(Math.max(1, s.rateIn + (s.rateOut ?? 0)) / 500) / Math.log(1e4))),
      color: COLOR.net,
      spark: net.state === "on" ? s.net.map((p) => [p[0], p[1] + p[2]]) : [],
    });
    const n = new Set(l.aiProcesses.map((p) => p.name.replace(/\.exe$/i, ""))).size;
    out.push({ id: "ai", name: "AI", sub: n ? `${n} program${n === 1 ? "" : "s"} running` : "Nothing running", value: String(n), color: COLOR.ai, spark: [], frac: null });
    return out;
  }, [l, s.sys, s.gpu, s.net, s.rateIn, s.rateOut, net.state]);
}

/** One line of "Using the most" */
interface Row {
  /** set when the row opens a page of its own (network apps) */
  id?: string;
  name: string;
  value: number;
  text: string;
}

function Users({ rows, max, color, note, onPick }: { rows: Row[]; max: number; color: string; note?: string; onPick?: (id: string) => void }) {
  const [all, setAll] = useState(false);
  const shown = all ? rows : rows.slice(0, 5);
  return (
    <section className="sm-users" aria-label="Programs using it">
      <h3>Using the most</h3>
      {rows.length === 0 ? (
        <p className="sm-muted">{note ?? "Nothing is using it right now."}</p>
      ) : (
        <ul>
          {shown.map((r) => (
            <li key={r.id ?? r.name}>
              {r.id && onPick ? (
                <button className="sm-uname sm-upick" onClick={() => onPick(r.id!)} title={`Open ${r.name}`}>
                  {r.name}
                </button>
              ) : (
                <span className="sm-uname">{r.name}</span>
              )}
              <span className="sm-ubar" aria-hidden="true">
                <i style={{ width: `${Math.max(1.5, (r.value / max) * 100)}%`, background: color }} />
              </span>
              <span className="sm-uval">{r.text}</span>
            </li>
          ))}
        </ul>
      )}
      {rows.length > 5 && (
        <button className="sm-link" onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `Show all ${rows.length}`}
        </button>
      )}
      {note && rows.length > 0 && <p className="sm-muted sm-small">{note}</p>}
    </section>
  );
}

function Stat({ label, value, hint }: { label: string; value: ReactNode; hint?: string }) {
  return (
    <div className="sm-stat" title={hint}>
      <span className="sm-slabel">{label}</span>
      <span className="sm-svalue">{value}</span>
    </div>
  );
}

const unknown = (why: string) => (
  <span className="sm-unknown" title={why}>
    Not available
  </span>
);

function Detail({ id, s, appName, onOpen, net }: { id: ResId; s: LiveState; appName: (id: string) => string; onOpen: (where: string) => void; net: NetMode }) {
  const l = s.live!;
  const now = l.nowMs;
  const scan = l.topWindowMs > 0 ? "" : "Measuring… CPU per program appears after the next scan (15 s).";
  if (id === "cpu") {
    const rows = l.topProcesses.filter((p) => p.cpu_pct != null && p.cpu_pct >= 0.1).map((p) => ({ name: p.name, value: p.cpu_pct!, text: `${p.cpu_pct!.toFixed(1)}%` })).sort((a, b) => b.value - a.value);
    return (
      <>
        <Head title="CPU" sub="All cores" value={pctText(l.cpuPct)} caption="utilization" />
        <Chart series={[{ points: s.sys.map((p) => [p[0], p[1]]), color: COLOR.cpu, label: "CPU", area: true }]} now={now} spanMs={SPAN} max={100} height={220} format={(v) => `${Math.round(v)}%`} label="CPU use, last 2 minutes" times />
        <div className="sm-stats">
          <Stat label="Temperature" value={l.cpuTempC != null ? `${Math.round(l.cpuTempC)} °C` : unknown(l.cpuTempNote ?? "No sensor access")} />
          <Stat label="Used by AI" value={pctText(l.aiCpuPct)} />
        </div>
        <Users rows={rows} max={100} color={COLOR.cpu} note={scan || undefined} />
      </>
    );
  }
  if (id === "mem") {
    const total = l.memTotalMb;
    const rows = [...l.topProcesses].sort((a, b) => b.rss_mb - a.rss_mb).map((p) => ({ name: p.name, value: p.rss_mb, text: memText(p.rss_mb) }));
    return (
      <>
        <Head title="Memory" sub="Physical memory" value={l.memUsedMb != null ? memText(l.memUsedMb) : "—"} caption="in use" />
        <Chart series={[{ points: s.sys.map((p) => [p[0], p[2] == null ? null : p[2] / 1024]), color: COLOR.mem, label: "In use", area: true }]} now={now} spanMs={SPAN} max={total ? total / 1024 : undefined} height={220} format={(v) => `${v.toFixed(0)} GB`} label="Memory in use, last 2 minutes" times />
        <div className="sm-stats">
          <Stat label="Installed" value={memText(total)} />
          <Stat label="Available" value={l.memUsedMb != null && total ? memText(total - l.memUsedMb) : "—"} />
          <Stat label="Used by AI" value={memText(l.aiRssMb)} />
        </div>
        <Users rows={rows} max={total ?? rows[0]?.value ?? 1} color={COLOR.mem} />
      </>
    );
  }
  if (id.startsWith("gpu")) {
    const i = Number(id.slice(3));
    const g = l.gpus[i];
    const x = g?.latest;
    const n = gpuName(l.gpus.map((d) => d.name), i);
    const kind = gpuKind(g);
    const rows = l.topProcesses
      .map((p) => ({ p, d: p.gpu.find((q) => q.device === i) }))
      .filter((r) => r.d && (r.d.util_pct >= 0.5 || (r.d.dedicated_mb ?? 0) >= 50))
      .map(({ p, d }) => ({ name: p.name, value: d!.util_pct, text: `${d!.util_pct.toFixed(0)}%${d!.dedicated_mb != null ? ` · ${memText(d!.dedicated_mb)}` : ""}` }))
      .sort((a, b) => b.value - a.value);
    const memTot = x?.mem_total_mb ?? g.vramTotalMb;
    return (
      <>
        <Head title={`${n.vendor} ${n.name}`.trim()} sub={`${n.laptop ? "Laptop graphics" : "Graphics"}, ${kind === "dedicated" ? "with its own memory" : "sharing system memory"}`} value={pctText(x?.util_pct)} caption="utilization" />
        <Chart series={[{ points: (s.gpu[i] ?? []).map((p) => [p[0], p[1]]), color: COLOR.gpu, label: "Utilization", area: true }]} now={now} spanMs={SPAN} max={100} height={220} format={(v) => `${Math.round(v)}%`} label={`${n.name} use, last 2 minutes`} times />
        <div className="sm-stats">
          <Stat label={memTot ? "Graphics memory" : "Shared memory in use"} value={x?.mem_used_mb != null ? `${memText(x.mem_used_mb)}${memTot ? ` of ${memText(memTot)}` : ""}` : unknown("Not reported by this GPU")} />
          <Stat label="Temperature" value={x?.temp_c != null ? `${Math.round(x.temp_c)} °C` : unknown("Not reported by this GPU")} />
          <Stat label="Power" value={x?.power_w != null ? `${x.power_w.toFixed(0)} W${x.power_limit_w ? ` of ${x.power_limit_w.toFixed(0)}` : ""}` : unknown("Not reported by this GPU")} />
        </div>
        <Users rows={rows} max={100} color={COLOR.gpu} note="How busy each program keeps this graphics chip, and the memory it holds there." />
      </>
    );
  }
  if (id === "net" && net.state !== "on") {
    return (
      <>
        <Head title="Network" sub="Wi-Fi and Ethernet" value={net.state === "paused" ? "Paused" : "—"} />
        <div className="sm-notice">
          {net.state === "paused" ? (
            <>
              <p>Network monitoring is paused. CPU, memory and graphics are still monitored.</p>
              <button className="sm-btn" onClick={net.resume}>
                Resume
              </button>
            </>
          ) : (
            <p>Network monitoring is not available: {net.why}</p>
          )}
        </div>
      </>
    );
  }
  if (id === "net") {
    const probe = l.health.probes.find((p) => p.kind === "gateway") ?? l.health.probes[0];
    const rows = s.topApps.map((a) => ({ id: a.id, name: appName(a.id) || a.name, value: a.rateIn + a.rateOut, text: rate(a.rateIn + a.rateOut) })).filter((r) => r.value > 0);
    return (
      <>
        <Head title="Network" sub="Wi-Fi and Ethernet" value={s.rateIn == null ? "—" : rate(s.rateIn + (s.rateOut ?? 0))} caption="download + upload" />
        <Chart
          series={[
            { points: s.net.map((p) => [p[0], p[1]]), color: COLOR.net, label: "Download", area: true },
            { points: s.net.map((p) => [p[0], p[2]]), color: COLOR.up, label: "Upload" },
          ]}
          now={now}
          spanMs={SPAN}
          height={220}
          format={(v) => rate(v)}
          label="Download and upload, last 2 minutes"
          times
        />
        <div className="sm-legend" aria-hidden="true">
          <span><i style={{ background: COLOR.net }} />Download</span>
          <span><i style={{ background: COLOR.up }} />Upload</span>
        </div>
        <div className="sm-stats">
          <Stat label="Download" value={rate(s.rateIn)} />
          <Stat label="Upload" value={rate(s.rateOut)} />
          <Stat label="Ping to router" value={probe?.rttMs != null ? `${probe.rttMs.toFixed(0)} ms` : unknown(probe?.note ?? "No reply")} />
          <Stat label="Packet loss" value={probe?.lossPct != null ? `${probe.lossPct.toFixed(probe.lossPct < 1 ? 1 : 0)}%` : "—"} />
        </div>
        <Users rows={rows} max={rows[0]?.value ?? 1} color={COLOR.net} onPick={(id) => onOpen(`app:${id}`)} />
        <More onOpen={onOpen} items={[["connections", "All connections"], ["river", "Watch traffic flow"], ["lab", "Inspect packets"]]} />
      </>
    );
  }
  // AI: no history of its own to graph, so no graph; the programs are the content
  const by = new Map<string, { cpu: number; mb: number; gpu: boolean }>();
  for (const p of l.aiProcesses) {
    const k = p.name.replace(/\.exe$/i, "");
    const e = by.get(k) ?? { cpu: 0, mb: 0, gpu: false };
    by.set(k, { cpu: e.cpu + p.cpu_pct, mb: e.mb + p.rss_mb, gpu: e.gpu || p.on_gpu === true });
  }
  const rows = [...by].map(([name, e]) => ({ name, value: e.cpu, text: `${e.cpu.toFixed(1)}% · ${memText(e.mb)}${e.gpu ? " · GPU" : ""}` })).sort((a, b) => b.value - a.value);
  const running = l.ai.tasks.filter((t) => t.endMs == null).length;
  return (
    <>
      <Head title="AI" sub="Local models, assistants and agents on this computer" value={String(by.size)} caption={by.size === 1 ? "program running" : "programs running"} />
      <div className="sm-stats">
        <Stat label="CPU" value={pctText(l.aiCpuPct)} />
        <Stat label="Memory" value={memText(l.aiRssMb)} />
        <Stat label="Using a GPU" value={String([...by.values()].filter((e) => e.gpu).length)} />
        <Stat label="Agent tasks running" value={l.ai.observing ? String(running) : <span className="sm-unknown" title="Agent tracking is off. Turn it on in Settings.">Off</span>} />
      </div>
      <Users rows={rows} max={Math.max(10, rows[0]?.value ?? 0)} color={COLOR.ai} note={rows.length ? undefined : "No AI program is running."} />
      <More onOpen={onOpen} items={[["traces", "Agent runs"], ["ai", "AI details"]]} />
    </>
  );
}

function More({ items, onOpen }: { items: [string, string][]; onOpen: (where: string) => void }) {
  return (
    <nav className="sm-more" aria-label="More">
      {items.map(([k, t]) => (
        <button key={k} className="sm-link" onClick={() => onOpen(k)}>
          {t} →
        </button>
      ))}
    </nav>
  );
}

function Head({ title, sub, value, caption }: { title: string; sub: string; value: string; caption?: string }) {
  return (
    <header className="sm-head">
      <div>
        <h2>{title}</h2>
        {sub && <p>{sub}</p>}
      </div>
      <span className="sm-bigwrap">
        <span className="sm-big">{value}</span>
        {caption && <span className="sm-cap">{caption}</span>}
      </span>
    </header>
  );
}

/** A lit warning lamp in everyday words */
function plainWords(c: Condition, s: LiveState): string {
  const l = s.live!;
  const hot = l.gpus.map((g, i) => [i, g.latest?.temp_c ?? -1] as const).sort((a, b) => b[1] - a[1])[0];
  switch (c.id) {
    case "cpu": return `CPU is busy (${pctText(l.cpuPct)})`;
    case "cput": return `CPU is hot (${Math.round(l.cpuTempC ?? 0)} °C)`;
    case "mem": return "Memory is nearly full";
    case "gput": return hot ? `${gpuName(l.gpus.map((g) => g.name), hot[0]).name} is hot (${Math.round(hot[1])} °C)` : "Graphics are hot";
    case "gw": return "Your router is not responding";
    case "loss": return "Network is losing packets";
    default: return c.why;
  }
}

/** One dial: a ring that fills with the value, lit only when chosen */
function Dial({ r, on, onPick, onKey }: { r: Res; on: boolean; onPick: () => void; onKey: (e: React.KeyboardEvent) => void }) {
  const R = 30;
  const L = 2 * Math.PI * R * 0.8; // the dial is 80 % of a circle, open at the bottom
  const k = r.frac == null ? 0 : Math.max(0, Math.min(1, r.frac));
  return (
    <button role="tab" aria-selected={on} tabIndex={on ? 0 : -1} className={"ey-dial" + (on ? " on" : "")} onClick={onPick} onKeyDown={onKey} style={{ "--c": r.color } as React.CSSProperties} title={`${r.name}${r.sub ? ` · ${r.sub}` : ""}`}>
      <svg viewBox="0 0 80 80" aria-hidden="true">
        <circle cx="40" cy="40" r={R} className="ey-dial-track" strokeDasharray={`${L} 999`} transform="rotate(126 40 40)" />
        {r.frac != null && <circle cx="40" cy="40" r={R} className="ey-dial-fill" strokeDasharray={`${Math.max(0.001, k * L)} 999`} transform="rotate(126 40 40)" />}
        {r.id === "ai" && <path d="M40 27l2.6 7.4L50 37l-7.4 2.6L40 47l-2.6-7.4L30 37l7.4-2.6z" className="ey-dial-ai" />}
      </svg>
      <span className={"ey-dial-val" + (r.value.length > 5 ? " long" : "")}>{r.id === "ai" ? "" : r.value}</span>
      <span className="ey-dial-name">{r.name}</span>
      <span className="ey-dial-sub">{r.id === "ai" ? r.sub : r.id === "net" ? r.sub || "\u00a0" : r.sub || "\u00a0"}</span>
    </button>
  );
}

export default function Monitor({ s, conditions, appName, onOpen, sel, setSel, net = { state: "on" } }: { s: LiveState; conditions: Condition[]; appName: (id: string) => string; onOpen: (where: string) => void; sel: ResId; setSel: (r: ResId) => void; net?: NetMode }) {
  const list = useResources(s, net);
  const lit = conditions.filter((c) => c.state === "caut" || c.state === "warn");
  if (!s.live) return <div className="sm-empty">Starting…</div>;
  const move = (e: React.KeyboardEvent, i: number) => {
    const j = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : -1;
    if (j < 0 || j >= list.length) return;
    e.preventDefault();
    setSel(list[j].id);
    (e.currentTarget.parentElement?.children[j] as HTMLElement | undefined)?.focus();
  };
  const level = lit.some((c) => c.state === "warn") ? "warn" : lit.length ? "caut" : "";
  const headline = lit.length ? lit.map((c) => plainWords(c, s)).join(" · ") : quietLine(s);
  return (
    <div className="ey-now">
      <header className="ey-hero">
        <p className="ey-caps">
          <span className={"ey-state " + level} aria-hidden="true" />
          {lit.length ? "Needs a look" : "Right now"}
        </p>
        <h2 className="ey-headline" role="status">
          {headline}
        </h2>
      </header>
      <div className="ey-dials" role="tablist" aria-label="Resources">
        {list.map((r, i) => (
          <Dial key={r.id} r={r} on={sel === r.id} onPick={() => setSel(r.id)} onKey={(e) => move(e, i)} />
        ))}
      </div>
      <section className="ey-detail sm-detail" role="tabpanel">
        <Detail id={list.some((r) => r.id === sel) ? sel : "cpu"} s={s} appName={appName} onOpen={onOpen} net={net} />
      </section>
    </div>
  );
}

/** When nothing is lit: what the computer is mostly doing, in plain words */
function quietLine(s: LiveState): string {
  const l = s.live!;
  const busiestGpu = l.gpus.map((g, i) => [i, g.latest?.util_pct ?? 0] as const).sort((a, b) => b[1] - a[1])[0];
  if (busiestGpu && busiestGpu[1] >= 50) return `${gpuName(l.gpus.map((g) => g.name), busiestGpu[0]).name} is working hard`;
  if ((l.cpuPct ?? 0) >= 50) return "The CPU is busy";
  if ((s.rateIn ?? 0) + (s.rateOut ?? 0) >= 2e6) return "A lot of network traffic";
  return "Your computer is calm";
}
