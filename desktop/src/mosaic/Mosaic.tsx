// Mosaic: who holds this computer, in every resource at once. One map per resource (WinDirStat,
// SpaceSniffer: area is a share of a capacity), the same program lit in all of them on hover, and
// its whole footprint in one ledger row (a portfolio view, as in market maps).
// Data, all observed: the programs holding the most CPU, memory or GPU at the last full process
// scan (live_snapshot topProcesses, grouped by executable; CPU averaged since the previous scan),
// whole-machine totals (2 s), network per app (capture attribution, matched to a program by its
// executable path), AI tokens of the last 24 h (agent telemetry). In use but held by no listed
// program: a hatched "not attributed" tile. Free capacity: an empty band. Unknown capacity: said.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useFocus } from "../focus";
import { useNav } from "../nav";
import { aiPulse, type Pulse } from "../ai/aiApi";
import type { TopProc } from "../live/api";
import { gpuTag, memText, rate } from "../live/format";
import { useLive, type LiveState } from "../live/useLive";
import { squarify } from "./treemap";
import "../live/live.css";
import "./mosaic.css";

type Kind = "ai" | "app" | "self" | "other" | "rest" | "free";
interface Owner {
  key: string;
  name: string;
  kind: "ai" | "app" | "self";
  processes: number;
  exe: string | null;
  /** network app id (executable path) when this program has traffic */
  appId: string | null;
  cpu: number | null;
  memMb: number | null;
  /** per GPU device: [utilization %, dedicated memory MB] */
  gpu: Record<number, [number, number | null]>;
  /** bytes/s, down + up; null = no traffic seen */
  net: number | null;
}
interface Tile {
  key: string;
  name: string;
  kind: Kind;
  v: number;
  text: string;
  /** programs folded into "Other programs" */
  members?: string[];
}
interface Dim {
  id: string;
  title: string;
  sub: string;
  tiles: Tile[];
  note?: string;
}

const pctText = (v: number) => (v < 1 ? v.toFixed(1) : String(Math.round(v))) + " %";
const stem = (s: string) => s.replace(/\.exe$/i, "");
/** A tile smaller than this share of the map folds into "Other programs" */
const FOLD = 0.012;

function owners(s: LiveState, appName: (id: string) => string): Owner[] {
  const l = s.live;
  if (!l) return [];
  const ai = new Set(l.aiProcesses.map((p) => stem(p.name).toLowerCase()));
  const byExe = new Map(s.topApps.map((a) => [a.id.toLowerCase(), a]));
  const out: Owner[] = l.topProcesses.map((p: TopProc) => {
    const app = p.exe ? byExe.get(p.exe.toLowerCase()) : undefined;
    if (app) byExe.delete(app.id.toLowerCase());
    const n = stem(p.name);
    const gpu: Owner["gpu"] = {};
    // a reading above the device's capacity is not a reading (unknown)
    const cap = (d: number) => l.gpus[d]?.vramTotalMb ?? l.memTotalMb ?? Infinity;
    for (const g of p.gpu) gpu[g.device] = [g.util_pct, g.dedicated_mb != null && g.dedicated_mb > cap(g.device) * 1.05 ? null : g.dedicated_mb];
    return {
      key: (p.exe ?? n).toLowerCase(),
      name: app ? appName(app.id) || stem(app.name) : n,
      kind: /(^|[\\/])trinetra[^\\/]*$/i.test(p.exe ?? n) ? "self" : ai.has(n.toLowerCase()) ? "ai" : "app",
      processes: p.processes,
      exe: p.exe,
      appId: app?.id ?? null,
      cpu: p.cpu_pct,
      memMb: p.rss_mb,
      gpu,
      net: app ? app.rateIn + app.rateOut : null,
    };
  });
  // apps with traffic that are not among the top programs: network only
  for (const a of byExe.values())
    out.push({ key: a.id.toLowerCase(), name: appName(a.id) || stem(a.name), kind: "app", processes: 0, exe: null, appId: a.id, cpu: null, memMb: null, gpu: {}, net: a.rateIn + a.rateOut });
  return out;
}

/** Owner tiles, small ones folded into one "Other programs" tile; then not attributed and free. */
function tilesFor(list: { o: Owner; v: number }[], total: number | null, capacity: number | null, text: (v: number) => string): Tile[] {
  const scale = capacity ?? total ?? list.reduce((a, x) => a + x.v, 0);
  const big = list.filter((x) => x.v >= FOLD * scale).sort((a, b) => b.v - a.v);
  const small = list.filter((x) => x.v > 0 && x.v < FOLD * scale);
  const tiles: Tile[] = big.map(({ o, v }) => ({ key: o.key, name: o.name, kind: o.kind, v, text: text(v) }));
  const sv = small.reduce((a, x) => a + x.v, 0);
  if (sv > 0) tiles.push({ key: "~other", name: `${small.length} more`, kind: "other", v: sv, text: text(sv), members: small.map((x) => x.o.name) });
  const known = list.reduce((a, x) => a + x.v, 0);
  if (total != null && total - known > 0.01 * Math.max(total, 1)) tiles.push({ key: "~rest", name: "Not attributed", kind: "rest", v: total - known, text: text(total - known) });
  if (capacity != null && total != null && capacity - Math.max(total, known) > 0) tiles.push({ key: "~free", name: "Free", kind: "free", v: capacity - Math.max(total, known), text: text(capacity - Math.max(total, known)) });
  return tiles;
}

function dims(s: LiveState, os: Owner[], pulse: Pulse | null): Dim[] {
  const l = s.live;
  if (!l) return [];
  const out: Dim[] = [];
  const cpuKnown = os.some((o) => o.cpu != null);
  out.push({
    id: "cpu",
    title: "Processor",
    sub: l.cpuPct == null ? "use unknown" : `${Math.round(l.cpuPct)} % of all cores in use`,
    tiles: cpuKnown ? tilesFor(os.filter((o) => (o.cpu ?? 0) > 0).map((o) => ({ o, v: o.cpu! })), l.cpuPct, l.cpuPct == null ? null : 100, pctText) : [],
    note: cpuKnown ? undefined : "Measuring: per-program processor use needs two process scans (about 15 s)",
  });
  out.push({
    id: "mem",
    title: "Memory",
    sub: l.memTotalMb == null ? "installed size unknown" : `${memText(l.memUsedMb)} of ${memText(l.memTotalMb)} in use`,
    tiles: tilesFor(os.filter((o) => (o.memMb ?? 0) > 0).map((o) => ({ o, v: o.memMb! })), l.memUsedMb, l.memTotalMb, memText),
  });
  const names = l.gpus.map((g) => g.name);
  l.gpus.forEach((g, d) => {
    const tag = gpuTag(names, d);
    const used = g.latest?.mem_used_mb ?? null;
    const perProc = os.some((o) => o.gpu[d]);
    out.push({
      id: `vram${d}`,
      title: `${tag === "GPU" ? "GPU" : tag} memory`,
      sub: g.vramTotalMb == null ? `${memText(used)} in use · shares system memory, no fixed capacity` : `${memText(used)} of ${memText(g.vramTotalMb)}`,
      tiles: tilesFor(os.filter((o) => (o.gpu[d]?.[1] ?? 0) > 1).map((o) => ({ o, v: o.gpu[d][1]! })), used, g.vramTotalMb, memText),
      note: perProc ? undefined : "This system doesn't report GPU use per program",
    });
    const util = g.latest?.util_pct ?? null;
    out.push({
      id: `gpu${d}`,
      title: `${tag === "GPU" ? "GPU" : tag} compute`,
      sub: util == null ? "use unknown" : `${Math.round(util)} % busy (busiest engine)`,
      tiles: tilesFor(os.filter((o) => (o.gpu[d]?.[0] ?? 0) > 0.2).map((o) => ({ o, v: o.gpu[d][0] })), util, util == null ? null : 100, pctText),
      note: perProc ? undefined : "This system doesn't report GPU use per program",
    });
  });
  const total = s.rateIn == null ? null : s.rateIn + (s.rateOut ?? 0);
  out.push({
    id: "net",
    title: "Network",
    sub: total == null ? (s.netState === "failed" ? "monitoring failed" : "monitoring paused or starting") : `${rate(total)} now, download and upload`,
    tiles: tilesFor(os.filter((o) => (o.net ?? 0) > 0).map((o) => ({ o, v: o.net! })), total, null, rate),
    note: total === 0 ? "Quiet: nothing moving" : undefined,
  });
  if (pulse) {
    const by = new Map<string, number>();
    for (const st of pulse.steps) if (st.kind === "model_call" && (st.tokens_in != null || st.tokens_out != null)) by.set(st.label, (by.get(st.label) ?? 0) + (st.tokens_in ?? 0) + (st.tokens_out ?? 0));
    const tiles: Tile[] = [...by].map(([k, v]) => ({ key: "model:" + k, name: k, kind: "ai", v, text: `${v >= 10_000 ? Math.round(v / 1000) : (v / 1000).toFixed(1)}k tokens` }));
    const bases = [...new Set(pulse.tasks.flatMap((t) => t.cost.map((c) => c.label)))];
    out.push({
      id: "tok",
      title: "AI tokens, 24 h",
      sub: tiles.length ? `by model, reported by agents${bases.length ? ` · cost: ${bases.join("; ")}` : ""}` : "no agent telemetry in the last 24 h",
      tiles,
      note: tiles.length ? undefined : "Agent tasks report tokens when AI observability is on",
    });
  }
  return out;
}

function Map2({ dim, w, h, hover, setHover, color, prev, onPick, mini = false }: { dim: Dim; w: number; h: number; hover: string | null; setHover: (k: string | null) => void; color: "kind" | "change"; prev?: Map<string, number>; onPick?: (k: string) => void; mini?: boolean }) {
  const sum = dim.tiles.reduce((a, t) => a + t.v, 0);
  const free = dim.tiles.find((t) => t.kind === "free" && t.v > 0);
  const fw = free && sum ? Math.round((w * free.v) / sum) : 0;
  const placed = [...squarify(dim.tiles.filter((t) => t !== free), { x: 0, y: 0, w: w - fw, h }), ...(free && fw >= 1 ? [{ ...free, x: w - fw, y: 0, w: fw, h }] : [])];
  return (
    <div className="mz-map" style={{ width: w, height: h }} role={mini ? undefined : "list"} aria-label={mini ? undefined : `${dim.title}: ${dim.sub}`}>
      {placed.map((t) => {
        const share = t.v / sum;
        const d = prev?.get(t.key);
        const change = d == null ? 0 : share - d;
        const small = t.w < 54 || t.h < 30;
        const owner = t.kind === "ai" || t.kind === "app" || t.kind === "self";
        const style: React.CSSProperties = { left: t.x, top: t.y, width: Math.max(0, t.w - 2), height: Math.max(0, t.h - 2) };
        if (color === "change" && owner) {
          const a = Math.min(1, Math.abs(change) * 25);
          style.background = `color-mix(in oklab, #34405a, ${change > 0 ? "#e0703f" : "#38a3d1"} ${Math.round(a * 100)}%)`;
        }
        const label = `${t.name}: ${t.text} (${Math.round(share * 100)} %)${t.members ? ` — ${t.members.slice(0, 12).join(", ")}${t.members.length > 12 ? "…" : ""}` : ""}`;
        return (
          <div
            key={t.key}
            role={mini ? undefined : "listitem"}
            tabIndex={!mini && owner ? 0 : undefined}
            className={`mz-tile k-${t.kind}${hover === t.key ? " on" : ""}${hover && hover !== t.key ? " dim" : ""}`}
            style={style}
            onMouseEnter={() => setHover(owner ? t.key : null)}
            onMouseLeave={() => setHover(null)}
            onFocus={() => owner && setHover(t.key)}
            onBlur={() => setHover(null)}
            onClick={() => owner && onPick?.(t.key)}
            onKeyDown={(e) => e.key === "Enter" && owner && onPick?.(t.key)}
            title={label}
            aria-label={mini ? undefined : label}
          >
            {!small && (
              <>
                <span className="mz-name">{t.name}</span>
                <span className="mz-val num">{t.text}</span>
                {!mini && t.h >= 90 && t.w >= 110 && <span className="mz-share num">{Math.round(share * 100)}<small>%</small></span>}
              </>
            )}
          </div>
        );
      })}
      {!placed.length && <p className="mz-empty">{dim.note ?? "Nothing to show"}</p>}
    </div>
  );
}

/** Size of an element that may mount later (a callback ref, so a late mount is still observed). */
function useSize(): [(el: HTMLDivElement | null) => void, number, number] {
  const [sz, setSz] = useState<[number, number]>([0, 0]);
  const ro = useRef<ResizeObserver | null>(null);
  const ref = useCallback((el: HTMLDivElement | null) => {
    ro.current?.disconnect();
    ro.current = null;
    if (!el) return;
    ro.current = new ResizeObserver(() => setSz([el.clientWidth, el.clientHeight]));
    ro.current.observe(el);
  }, []);
  return [ref, sz[0], sz[1]];
}

function usePulse24(): Pulse | null {
  const [p, setP] = useState<Pulse | null>(null);
  useEffect(() => {
    let live = true;
    const load = () => {
      const now = Date.now();
      aiPulse(now - 24 * 3600_000, now).then((x) => live && setP(x), () => live && setP(null));
    };
    load();
    const t = setInterval(load, 60_000);
    return () => {
      live = false;
      clearInterval(t);
    };
  }, []);
  return p;
}

export default function Mosaic({ appName }: { appName: (id: string) => string }) {
  const s = useLive(2000, 60_000, true);
  const os = useMemo(() => owners(s, appName), [s, appName]);
  const pulse = usePulse24();
  const all = dims(s, os, pulse);
  const [sel, setSel] = useState(() => sessionStorage.getItem("trinetra.mosaic.dim") ?? "mem");
  const [color, setColor] = useState<"kind" | "change">("kind");
  const [hover, setHover] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const nav = useNav();
  const focus = useFocus();
  const main = all.find((d) => d.id === sel) ?? all.find((d) => d.id === "mem") ?? all[0];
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
  const pick = (id: string) => {
    setSel(id);
    sessionStorage.setItem("trinetra.mosaic.dim", id);
  };
  const shown = hover ?? pinned;
  const focusOwner = os.find((o) => o.key === shown);
  const l = s.live;
  const names = l?.gpus.map((g) => g.name) ?? [];
  // the program holding the most, by its largest share of any capacity
  const shareOf = (o: Owner) => Math.max((o.cpu ?? 0) / 100, (o.memMb ?? 0) / (l?.memTotalMb ?? Infinity), ...(l?.gpus ?? []).map((g, d) => (o.gpu[d]?.[1] ?? 0) / (g.vramTotalMb ?? Infinity)), ...(l?.gpus ?? []).map((_, d) => (o.gpu[d]?.[0] ?? 0) / 100));
  const top = [...os].filter((o) => o.kind !== "self").sort((a, b) => shareOf(b) - shareOf(a))[0];
  const scanAgo = l?.topAtMs != null ? Math.max(0, Math.round((l.nowMs - l.topAtMs) / 1000)) : null;
  if (!l) return <p className="subtle">{s.error ? `Live readings stopped: ${s.error}` : "Reading your computer…"}</p>;
  const footprint = (o: Owner) => [
    ["Processor", o.cpu == null ? (o.processes ? "measuring" : "not among the top programs") : pctText(o.cpu)],
    ["Memory", o.memMb == null ? "not among the top programs" : memText(o.memMb)],
    ...l.gpus.map((_, d) => [gpuTag(names, d), o.gpu[d] ? `${pctText(o.gpu[d][0])} · ${memText(o.gpu[d][1])}` : "—"]),
    ["Network", o.net == null ? "no traffic seen" : rate(o.net)],
  ];
  return (
    <div className="mz">
      <header className="mz-head">
        <div>
          <p className="kicker">Mosaic · who holds this computer</p>
          <h1 tabIndex={-1}>
            {top && shareOf(top) > 0.05 ? (
              <>
                <b>{top.name}</b> holds the most:{" "}
                {[top.cpu != null && top.cpu >= 1 ? `${pctText(top.cpu)} of the processor` : null, top.memMb && top.memMb >= 100 ? `${memText(top.memMb)} of memory` : null, ...Object.entries(top.gpu).filter(([, v]) => (v[1] ?? 0) >= 100).map(([d, v]) => `${memText(v[1])} of ${gpuTag(names, +d)} memory`)].filter(Boolean).join(", ")}
              </>
            ) : (
              "No program is holding much right now"
            )}
          </h1>
          <p className="now-sub">
            Area is a share of the capacity. Hatched: in use, but not by a listed program. Empty band: free.
            {scanAgo != null && ` Programs from a process scan ${scanAgo} s ago${l.topWindowMs ? `; processor averaged over ${Math.round(l.topWindowMs / 1000)} s` : ""}.`}
          </p>
        </div>
        <div className="mz-ctl" role="radiogroup" aria-label="Colour">
          <button type="button" role="radio" className="seg" aria-checked={color === "kind"} onClick={() => setColor("kind")}>By kind</button>
          <button type="button" role="radio" className="seg" aria-checked={color === "change"} onClick={() => setColor("change")}>By change, 30 s</button>
        </div>
      </header>
      <div className="mz-body">
        <section className="mz-main">
          <h2 className="mz-title">{main.title} <span className="subtle">{main.sub}</span></h2>
          <div className="mz-mainmap" ref={ref}>
            {w > 0 && <Map2 dim={main} w={w} h={h} hover={hover} setHover={setHover} color={color} prev={ago?.get(main.id)} onPick={(k) => setPinned(pinned === k ? null : k)} />}
          </div>
          <div className="mz-legend" aria-hidden="true">
            <span><i className="k-app" /> program</span>
            <span><i className="k-ai" /> AI process</span>
            <span><i className="k-self" /> Trinetra itself</span>
            <span><i className="k-other" /> small programs together</span>
            <span><i className="k-rest" /> not attributed</span>
            <span><i className="k-free" /> free</span>
            {color === "change" && <span>orange: share grew in the last 30 s · blue: shrank</span>}
          </div>
        </section>
        <aside className="mz-side" aria-label="Other resources">
          {all.filter((d) => d.id !== main.id).map((d) => (
            <button type="button" key={d.id} className="mz-mini" onClick={() => pick(d.id)} aria-label={`Show ${d.title}: ${d.sub}`}>
              <span className="mz-mini-t">{d.title}<span className="subtle"> {d.sub.split(" · ")[0]}</span></span>
              <Map2 dim={d} w={222} h={88} hover={hover ?? pinned} setHover={setHover} color={color} prev={ago?.get(d.id)} mini />
            </button>
          ))}
        </aside>
      </div>
      <footer className="mz-ledger" aria-live="polite">
        {focusOwner ? (
          <>
            <b className="mz-ledger-name">{focusOwner.name}</b>
            {focusOwner.processes > 1 && <span>{focusOwner.processes} processes</span>}
            {footprint(focusOwner).map(([k, v]) => (
              <span key={k}>{k} <b className="num">{v}</b></span>
            ))}
            <span className="mz-actions">
              {focusOwner.appId && (
                <button type="button" className="lbutton ghost" onClick={() => nav.openApp(focusOwner.appId!)}>Network details</button>
              )}
              {focusOwner.appId && (
                <button type="button" className="lbutton ghost" onClick={() => (focus.set({ app: focusOwner.appId!, range: { from: Date.now() - 60 * 60_000, to: Date.now() } }), nav.go("pulse"))}>Last hour in Pulse</button>
              )}
              {pinned && <button type="button" className="link" onClick={() => setPinned(null)}>Unpin</button>}
            </span>
          </>
        ) : (
          <span className="subtle">Point at a program: it lights up in every resource, and its whole footprint shows here. Click to keep it.</span>
        )}
      </footer>
    </div>
  );
}
