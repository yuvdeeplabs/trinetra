// Mosaic (prototype): who owns this machine, in every resource at once. One treemap per resource
// (WinDirStat / SpaceSniffer: area = share of a capacity), the same owner in the same place of
// attention across all of them (hover links them), and one ledger row per owner (a portfolio view
// from financial treemaps). Evidence stays visible: what no process accounts for is a hatched
// "not attributed" tile, free capacity is an empty tile, and an unknown capacity is said, not drawn.
import { useEffect, useMemo, useRef, useState } from "react";
import { useLive } from "../live/useLive";
import { gpuTag, memText, rate } from "../live/format";
import { aiPulse, type Pulse } from "../ai/aiApi";
import { squarify } from "./treemap";

type Kind = "ai" | "app" | "self" | "rest" | "free";
interface Owner {
  key: string;
  name: string;
  kind: "ai" | "app" | "self";
  /** share of the whole machine, % */
  cpu: number | null;
  memMb: number | null;
  /** per GPU device: [utilization %, dedicated memory MB] */
  gpu: Record<number, [number | null, number | null]>;
  /** bytes/s down + up */
  net: number | null;
  synthetic?: boolean;
}
interface Tile {
  key: string;
  name: string;
  kind: Kind;
  v: number;
  text: string;
  delta?: number | null;
}
interface Dim {
  id: string;
  title: string;
  /** capacity line under the title */
  sub: string;
  tiles: Tile[];
  note?: string;
}

const CORES = navigator.hardwareConcurrency || 8;
const norm = (s: string) => s.toLowerCase().replace(/\.exe$/, "").split(/[\s-]/)[0];

// A SYNTHETIC process list: the backend's process scan reads every process but keeps only AI
// processes. Shown only with the preview switch on, and labelled on the page.
function synthetic(t: number, busy: boolean): Owner[] {
  const w = (k: number) => 1 + 0.12 * Math.sin(t / 7000 + k);
  const g = busy;
  return [
    { key: "cs2", name: "cs2", kind: "app", cpu: (g ? 31 : 0.4) * w(1), memMb: g ? 3300 : 0, gpu: { 0: [g ? 78 * w(2) : 0, g ? 6400 : 0] }, net: null, synthetic: true },
    { key: "browser", name: "Browser", kind: "app", cpu: 4.2 * w(3), memMb: 2900 * w(4), gpu: { 1: [6 * w(5), 380] }, net: null, synthetic: true },
    { key: "steam", name: "Steam", kind: "app", cpu: 1.1 * w(6), memMb: 640, gpu: { 1: [1.5, 90] }, net: null, synthetic: true },
    { key: "discord", name: "Discord", kind: "app", cpu: 1.6 * w(7), memMb: 720, gpu: { 1: [2.1, 140] }, net: null, synthetic: true },
    { key: "code", name: "VS Code", kind: "app", cpu: 2.4 * w(8), memMb: 1500, gpu: {}, net: null, synthetic: true },
    { key: "trinetra", name: "Trinetra", kind: "self", cpu: 0.4 * w(9), memMb: 310, gpu: { 1: [0.6, 60] }, net: null, synthetic: true },
    { key: "defender", name: "Antivirus", kind: "app", cpu: 0.9 * w(10), memMb: 260, gpu: {}, net: null, synthetic: true },
  ];
}

function useOwners(preview: boolean) {
  const s = useLive(2000, 120_000);
  const l = s.live;
  const owners = useMemo(() => {
    const m = new Map<string, Owner>();
    const busy = (s.rateIn ?? 0) > 1_000_000;
    if (preview && l) for (const o of synthetic(l.nowMs, busy)) m.set(o.key, o);
    // observed: AI processes (CPU, memory, per-GPU use) grouped by program name
    for (const p of l?.aiProcesses ?? []) {
      const k = norm(p.name);
      const o = m.get(k) ?? { key: k, name: p.name, kind: "ai" as const, cpu: 0, memMb: 0, gpu: {}, net: null };
      o.kind = "ai";
      o.cpu = (o.cpu ?? 0) + p.cpu_pct / CORES;
      o.memMb = (o.memMb ?? 0) + p.rss_mb;
      for (const g of p.gpu) {
        const cur = o.gpu[g.device] ?? [0, 0];
        o.gpu[g.device] = [(cur[0] ?? 0) + g.util_pct, g.dedicated_mb == null ? cur[1] : (cur[1] ?? 0) + g.dedicated_mb];
      }
      m.set(k, o);
    }
    // observed: network by app (capture attribution)
    for (const a of s.topApps) {
      const k = norm(a.name);
      const o = m.get(k) ?? { key: k, name: a.name, kind: "app" as const, cpu: null, memMb: null, gpu: {}, net: 0 };
      o.net = (o.net ?? 0) + a.rateIn + a.rateOut;
      m.set(k, o);
    }
    return [...m.values()];
  }, [l, s.topApps, s.rateIn, preview]);
  return { s, owners };
}

function useTokens(): Pulse | null {
  const [p, setP] = useState<Pulse | null>(null);
  useEffect(() => {
    const now = Date.now();
    aiPulse(now - 24 * 3600_000, now).then(setP, () => setP(null));
  }, []);
  return p;
}

const pctText = (v: number) => (v < 1 ? v.toFixed(1) : Math.round(v)) + " %";

function dims(s: ReturnType<typeof useLive>, owners: Owner[], pulse: Pulse | null): Dim[] {
  const l = s.live;
  const out: Dim[] = [];
  const rest = (used: number | null, known: number, text: (v: number) => string): Tile[] =>
    used != null && used - known > 0.005 * Math.max(used, 1) ? [{ key: "~rest", name: "Not attributed", kind: "rest", v: used - known, text: text(used - known) }] : [];
  // CPU: capacity 100 % of the machine
  if (l) {
    const own = owners.filter((o) => o.cpu != null && o.cpu > 0).map((o) => ({ key: o.key, name: o.name, kind: o.kind, v: o.cpu!, text: pctText(o.cpu!) }));
    const known = own.reduce((a, t) => a + t.v, 0);
    const used = l.cpuPct;
    out.push({
      id: "cpu",
      title: "Processor",
      sub: used == null ? "use unknown" : `${Math.round(used)} % of ${CORES} threads in use`,
      tiles: [...own, ...rest(used, known, pctText), ...(used != null ? [{ key: "~free", name: "Idle", kind: "free" as const, v: Math.max(0, 100 - Math.max(used, known)), text: pctText(100 - used) }] : [])],
    });
    const own2 = owners.filter((o) => o.memMb).map((o) => ({ key: o.key, name: o.name, kind: o.kind, v: o.memMb!, text: memText(o.memMb!) }));
    const k2 = own2.reduce((a, t) => a + t.v, 0);
    out.push({
      id: "mem",
      title: "Memory",
      sub: l.memTotalMb == null ? "capacity unknown" : `${memText(l.memUsedMb)} of ${memText(l.memTotalMb)}`,
      tiles: [...own2, ...rest(l.memUsedMb, k2, memText), ...(l.memTotalMb != null && l.memUsedMb != null ? [{ key: "~free", name: "Free", kind: "free" as const, v: l.memTotalMb - l.memUsedMb, text: memText(l.memTotalMb - l.memUsedMb) }] : [])],
    });
    const names = l.gpus.map((g) => g.name);
    l.gpus.forEach((g, d) => {
      const tag = gpuTag(names, d);
      const used = g.latest?.mem_used_mb ?? null;
      const cap = g.vramTotalMb;
      const o = owners.filter((x) => (x.gpu[d]?.[1] ?? 0) > 1).map((x) => ({ key: x.key, name: x.name, kind: x.kind, v: x.gpu[d][1]!, text: memText(x.gpu[d][1]) }));
      const k = o.reduce((a, t) => a + t.v, 0);
      out.push({
        id: `vram${d}`,
        title: `${tag} memory`,
        sub: cap == null ? `${memText(used)} in use · shared with the system, no fixed capacity` : `${memText(used)} of ${memText(cap)}`,
        tiles: [...o, ...rest(used, k, memText), ...(cap != null && used != null ? [{ key: "~free", name: "Free", kind: "free" as const, v: cap - used, text: memText(cap - used) }] : [])],
      });
      const util = g.latest?.util_pct ?? null;
      const ou = owners.filter((x) => (x.gpu[d]?.[0] ?? 0) > 0.2).map((x) => ({ key: x.key, name: x.name, kind: x.kind, v: x.gpu[d][0]!, text: pctText(x.gpu[d][0]!) }));
      const ku = ou.reduce((a, t) => a + t.v, 0);
      out.push({
        id: `gpu${d}`,
        title: `${tag} compute`,
        sub: util == null ? "use unknown" : `${Math.round(util)} % busy (busiest engine)`,
        tiles: [...ou, ...rest(util, ku, pctText), ...(util != null ? [{ key: "~free", name: "Idle", kind: "free" as const, v: Math.max(0, 100 - Math.max(util, ku)), text: pctText(100 - util) }] : [])],
      });
    });
  }
  const net = owners.filter((o) => (o.net ?? 0) > 0).map((o) => ({ key: o.key, name: o.name, kind: o.kind, v: o.net!, text: rate(o.net) }));
  const total = s.rateIn == null ? null : s.rateIn + (s.rateOut ?? 0);
  out.push({ id: "net", title: "Network", sub: total == null ? "throughput unknown" : `${rate(total)} now, down and up`, tiles: [...net, ...rest(total, net.reduce((a, t) => a + t.v, 0), rate)], note: net.length ? undefined : "Quiet: nothing moving" });
  // AI economics: tokens of the last 24 h by model (reported by agents); cost stays by its basis
  if (pulse) {
    const by = new Map<string, number>();
    for (const st of pulse.steps) if (st.kind === "model_call") by.set(st.label, (by.get(st.label) ?? 0) + (st.tokens_in ?? 0) + (st.tokens_out ?? 0));
    const tiles = [...by].map(([k, v]) => ({ key: "model:" + k, name: k, kind: "ai" as const, v, text: `${(v / 1000).toFixed(1)}k tokens` }));
    const costs = pulse.tasks.flatMap((t) => t.cost.map((c) => c.label));
    out.push({ id: "tok", title: "AI tokens, 24 h", sub: tiles.length ? `by model · ${[...new Set(costs)].join("; ") || "cost unknown"}` : "no agent telemetry", tiles });
  }
  return out;
}

function Map2({ dim, w, h, hover, setHover, color, prev }: { dim: Dim; w: number; h: number; hover: string | null; setHover: (k: string | null) => void; color: "kind" | "change"; prev?: Map<string, number> }) {
  // free capacity is a band at the right edge (a capacity bar's empty end), owners fill the rest
  const sum = dim.tiles.reduce((a, t) => a + t.v, 0);
  const free = dim.tiles.find((t) => t.kind === "free" && t.v > 0);
  const fw = free && sum ? Math.round((w * free.v) / sum) : 0;
  const placed = [...squarify(dim.tiles.filter((t) => t !== free), { x: 0, y: 0, w: w - fw, h }), ...(free && fw >= 1 ? [{ ...free, x: w - fw, y: 0, w: fw, h }] : [])];
  return (
    <div className="mz-map" style={{ width: w, height: h }} role="list" aria-label={`${dim.title}: ${dim.sub}`}>
      {placed.map((t) => {
        const share = t.v / sum;
        const d = prev?.get(t.key);
        const change = d == null ? 0 : share - d;
        const small = t.w < 54 || t.h < 30;
        const style: React.CSSProperties = { left: t.x, top: t.y, width: Math.max(0, t.w - 2), height: Math.max(0, t.h - 2) };
        if (color === "change" && t.kind !== "free" && t.kind !== "rest") {
          const a = Math.min(1, Math.abs(change) * 25);
          style.background = change > 0 ? `color-mix(in oklab, #3a4458, #e0703f ${a * 100}%)` : `color-mix(in oklab, #3a4458, #38a3d1 ${a * 100}%)`;
        }
        return (
          <div
            key={t.key}
            role="listitem"
            className={`mz-tile k-${t.kind}${hover === t.key ? " on" : ""}${hover && hover !== t.key ? " dim" : ""}`}
            style={style}
            onMouseEnter={() => setHover(t.key.startsWith("~") ? null : t.key)}
            onMouseLeave={() => setHover(null)}
            title={`${t.name}: ${t.text} (${Math.round(share * 100)} %)`}
          >
            {!small && (
              <>
                <span className="mz-name">{t.name}</span>
                <span className="mz-val num">{t.text}</span>
                {t.h >= 90 && t.w >= 110 && <span className="mz-share num">{Math.round(share * 100)}<small>%</small></span>}
              </>
            )}
          </div>
        );
      })}
      {!placed.length && <p className="mz-empty">{dim.note ?? "Nothing to show"}</p>}
    </div>
  );
}

function useSize(): [React.RefObject<HTMLDivElement | null>, number, number] {
  const ref = useRef<HTMLDivElement>(null);
  const [sz, setSz] = useState<[number, number]>([0, 0]);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setSz([el.clientWidth, el.clientHeight]));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, sz[0], sz[1]];
}

export default function Mosaic() {
  const [preview, setPreview] = useState(true);
  const [color, setColor] = useState<"kind" | "change">("kind");
  const { s, owners } = useOwners(preview);
  const pulse = useTokens();
  const all = dims(s, owners, pulse);
  const [sel, setSel] = useState("mem");
  const [hover, setHover] = useState<string | null>(null);
  const main = all.find((d) => d.id === sel) ?? all[0];
  const [ref, w, h] = useSize();
  // shares 30 s ago, for "colour by change"
  const hist = useRef<{ t: number; m: Map<string, Map<string, number>> }[]>([]);
  const now = s.live?.nowMs ?? 0;
  useEffect(() => {
    if (!now) return;
    const m = new Map(all.map((d) => { const sum = d.tiles.reduce((a, t) => a + t.v, 0) || 1; return [d.id, new Map(d.tiles.map((t) => [t.key, t.v / sum]))]; }));
    hist.current = [...hist.current.filter((x) => now - x.t < 60_000), { t: now, m }];
  }, [now]); // eslint-disable-line react-hooks/exhaustive-deps
  const ago = hist.current.find((x) => now - x.t <= 32_000)?.m;
  const focus = owners.find((o) => o.key === hover);
  const top = [...owners].sort((a, b) => (b.cpu ?? 0) / 100 + (b.memMb ?? 0) / (s.live?.memTotalMb ?? 1e9) - ((a.cpu ?? 0) / 100 + (a.memMb ?? 0) / (s.live?.memTotalMb ?? 1e9)))[0];
  const names = s.live?.gpus.map((g) => g.name) ?? [];
  if (!main) return <p className="subtle">Waiting for the first reading…</p>;
  return (
    <div className="mz">
      <header className="xp-head">
        <div>
          <h2 className="xp-situation">
            {top ? (
              <>
                <b>{top.name}</b> holds the most of this machine: {top.cpu != null ? pctText(top.cpu) + " of the processor, " : ""}
                {top.memMb ? memText(top.memMb) + " of memory" : ""}
                {Object.entries(top.gpu).filter(([, v]) => (v[1] ?? 0) > 100).map(([d, v]) => `, ${memText(v[1])} of ${gpuTag(names, +d)} memory`)}
              </>
            ) : (
              "No owner identified yet"
            )}
          </h2>
          <p className="xp-sub">Area is share of a capacity. Hatched: in use but no process accounts for it. Empty: free.</p>
        </div>
        <div className="xp-ctl">
          <label className="xp-check"><input type="checkbox" checked={preview} onChange={(e) => setPreview(e.target.checked)} /> Preview with every process</label>
          <div className="seg" role="group" aria-label="Colour">
            <button type="button" aria-pressed={color === "kind"} onClick={() => setColor("kind")}>By kind</button>
            <button type="button" aria-pressed={color === "change"} onClick={() => setColor("change")}>By change, 30 s</button>
          </div>
        </div>
      </header>
      {preview && <p className="xp-synthetic">Synthetic process list: today the process scan keeps only AI processes. Network per app and AI processes are real fixture data.</p>}
      <div className="mz-body">
        <section className="mz-main">
          <h3 className="mz-title">{main.title} <span className="subtle">{main.sub}</span></h3>
          <div className="mz-mainmap" ref={ref}>
            {w > 0 && <Map2 dim={main} w={w} h={h} hover={hover} setHover={setHover} color={color} prev={ago?.get(main.id)} />}
          </div>
          <div className="mz-legend">
            <span><i className="k-ai" /> AI process</span><span><i className="k-app" /> application</span><span><i className="k-self" /> Trinetra itself</span><span><i className="k-rest" /> not attributed</span><span><i className="k-free" /> free</span>
            {color === "change" && <span className="subtle">orange: share grew in the last 30 s, blue: shrank</span>}
          </div>
        </section>
        <aside className="mz-side">
          {all.filter((d) => d.id !== main.id).map((d) => (
            <button type="button" key={d.id} className="mz-mini" onClick={() => setSel(d.id)} aria-label={`Show ${d.title}`}>
              <span className="mz-mini-t">{d.title}<span className="subtle"> {d.sub.split(" · ")[0]}</span></span>
              <Map2 dim={d} w={222} h={92} hover={hover} setHover={setHover} color={color} prev={ago?.get(d.id)} />
            </button>
          ))}
        </aside>
      </div>
      <footer className="mz-ledger" aria-live="polite">
        {focus ? (
          <>
            <b>{focus.name}</b>
            <span className={`tag ${focus.synthetic ? "syn" : "obs"}`}>{focus.synthetic ? "synthetic" : "observed"}</span>
            <span>Processor <b className="num">{focus.cpu == null ? "not measured" : pctText(focus.cpu)}</b></span>
            <span>Memory <b className="num">{focus.memMb == null ? "not measured" : memText(focus.memMb)}</b></span>
            {Object.entries(focus.gpu).map(([d, v]) => (
              <span key={d}>{gpuTag(names, +d)} <b className="num">{v[0] == null ? "—" : pctText(v[0])}</b> · <b className="num">{memText(v[1])}</b></span>
            ))}
            <span>Network <b className="num">{focus.net == null ? "none seen" : rate(focus.net)}</b></span>
          </>
        ) : (
          <span className="subtle">Point at a tile: the same owner lights up in every resource, and its whole footprint shows here.</span>
        )}
      </footer>
    </div>
  );
}
