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
import { useLivePoll } from "../glance/live";
import { squarify } from "./treemap";
import "../live/live.css";
import "../simple/eye.css";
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
  /** the resource's own colour (the same as its dial on Now) */
  accent: string;
  /** how full it is (0..1); null: no fixed capacity or unknown */
  frac: number | null;
  /** the selector's short name and value */
  short: string;
  value: string;
}

/** Resource identities, shared with Now's dials */
const ACCENT = { cpu: "#5fb4d9", mem: "#a48cf0", gpu: "#62c4a8", vram: "#e0a072", net: "#d8789a", tok: "#d6b04c" };
/** Program colours: distinct, mid-light hues that read on the void; a program keeps its colour everywhere */
const PALETTE = ["#4f8fd6", "#d9775a", "#4fae86", "#a77ad6", "#d3a54a", "#43aebf", "#d0628c", "#8fa04c", "#7480d8", "#c58552", "#5fbf6a", "#c46fc4"];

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
    // (Windows counts shared surfaces for dwm: more than the whole card has in use)
    const cap = (d: number) => l.gpus[d]?.latest?.mem_used_mb ?? l.gpus[d]?.vramTotalMb ?? l.memTotalMb ?? Infinity;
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
    accent: ACCENT.cpu,
    short: "CPU",
    value: l.cpuPct == null ? "—" : `${Math.round(l.cpuPct)}%`,
    frac: l.cpuPct == null ? null : l.cpuPct / 100,
    tiles: cpuKnown ? tilesFor(os.filter((o) => (o.cpu ?? 0) > 0).map((o) => ({ o, v: o.cpu! })), l.cpuPct, l.cpuPct == null ? null : 100, pctText) : [],
    note: cpuKnown ? undefined : "Measuring: per-program processor use needs two process scans (about 15 s)",
  });
  out.push({
    id: "mem",
    title: "Memory",
    sub: l.memTotalMb == null ? "installed size unknown" : `${memText(l.memUsedMb)} of ${memText(l.memTotalMb)} in use`,
    accent: ACCENT.mem,
    short: "Memory",
    value: l.memUsedMb == null ? "—" : memText(l.memUsedMb),
    frac: l.memTotalMb && l.memUsedMb != null ? l.memUsedMb / l.memTotalMb : null,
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
      accent: ACCENT.vram,
      short: `${tag === "GPU" ? "GPU" : tag} memory`,
      value: used == null ? "—" : memText(used),
      frac: g.vramTotalMb && used != null ? used / g.vramTotalMb : null,
      tiles: tilesFor(os.filter((o) => (o.gpu[d]?.[1] ?? 0) > 1).map((o) => ({ o, v: o.gpu[d][1]! })), used, g.vramTotalMb, memText),
      note: perProc ? undefined : "This system doesn't report GPU use per program",
    });
    const util = g.latest?.util_pct ?? null;
    out.push({
      id: `gpu${d}`,
      title: `${tag === "GPU" ? "GPU" : tag} compute`,
      sub: util == null ? "use unknown" : `${Math.round(util)} % busy (busiest engine)`,
      accent: ACCENT.gpu,
      short: `${tag === "GPU" ? "GPU" : tag} compute`,
      value: util == null ? "—" : `${Math.round(util)}%`,
      frac: util == null ? null : util / 100,
      tiles: tilesFor(os.filter((o) => (o.gpu[d]?.[0] ?? 0) > 0.2).map((o) => ({ o, v: o.gpu[d][0] })), util, util == null ? null : 100, pctText),
      note: perProc ? undefined : "This system doesn't report GPU use per program",
    });
  });
  const total = s.rateIn == null ? null : s.rateIn + (s.rateOut ?? 0);
  out.push({
    id: "net",
    title: "Network",
    sub: total == null ? (s.netState === "failed" ? "monitoring failed" : "monitoring paused or starting") : `${rate(total)} now, download and upload`,
    accent: ACCENT.net,
    short: "Network",
    value: total == null ? "—" : rate(total),
    frac: null,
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
      accent: ACCENT.tok,
      short: "AI tokens, 24 h",
      value: tiles.length ? `${Math.round(tiles.reduce((a, t) => a + t.v, 0) / 1000)}k` : "—",
      frac: null,
      sub: tiles.length ? `by model, reported by agents${bases.length ? ` · cost: ${bases.join("; ")}` : ""}` : "no agent telemetry in the last 24 h",
      tiles,
      note: tiles.length ? undefined : "Agent tasks report tokens when AI observability is on",
    });
  }
  return out;
}

/** Capacity as one bar: each holder in its colour, not attributed hatched, free neutral. Widths are exact shares. */
function CapBar({ dim, colorOf, hover, thin }: { dim: Dim; colorOf: (t: Tile) => string | undefined; hover: string | null; thin?: boolean }) {
  const sum = dim.tiles.reduce((a, t) => a + t.v, 0);
  if (!sum) return <div className={"mz-cap" + (thin ? " thin" : "")} />;
  return (
    <div className={"mz-cap" + (thin ? " thin" : "")} aria-hidden="true">
      {dim.tiles.map((t) => (
        <i key={t.key} className={`k-${t.kind}${hover && hover === t.key ? " on" : ""}`} style={{ flexGrow: t.v, flexBasis: 0, background: colorOf(t) }} />
      ))}
    </div>
  );
}

function Map2({ dim, w, h, hover, setHover, color, prev, onPick, colorOf }: { dim: Dim; w: number; h: number; hover: string | null; setHover: (k: string | null) => void; color: "kind" | "change"; prev?: Map<string, number>; onPick?: (k: string) => void; colorOf: (t: Tile) => string | undefined }) {
  // the map is what is in use: free capacity is shown by the bar above, not as empty area
  const inUse = dim.tiles.filter((t) => t.kind !== "free");
  const sum = inUse.reduce((a, t) => a + t.v, 0);
  const all = dim.tiles.reduce((a, t) => a + t.v, 0);
  const placed = squarify(inUse, { x: 0, y: 0, w, h });
  return (
    <div className="mz-map" style={{ width: w, height: h }} role="list" aria-label={`${dim.title}: ${dim.sub}`}>
      {placed.map((t) => {
        const share = t.v / sum;
        const ofCap = t.v / all;
        const d = prev?.get(t.key);
        const change = d == null ? 0 : ofCap - d;
        const small = t.w < 58 || t.h < 34;
        const tiny = t.w < 26 || t.h < 18;
        const owner = t.kind === "ai" || t.kind === "app" || t.kind === "self";
        const c = colorOf(t);
        const style: React.CSSProperties = { left: t.x, top: t.y, width: Math.max(0, t.w - 3), height: Math.max(0, t.h - 3) };
        if (c) (style as Record<string, string>)["--c"] = c;
        if (color === "change" && owner) {
          const a = Math.min(1, Math.abs(change) * 25);
          (style as Record<string, string>)["--c"] = `color-mix(in oklab, #3a4560, ${change > 0 ? "#e0703f" : "#38a3d1"} ${Math.round(a * 100)}%)`;
        }
        const label = `${t.name}: ${t.text} (${Math.round(ofCap * 100)} % of ${dim.frac != null ? "capacity" : "the total"})${t.members ? ` — ${t.members.slice(0, 12).join(", ")}${t.members.length > 12 ? "…" : ""}` : ""}`;
        return (
          <div
            key={t.key}
            role="listitem"
            tabIndex={owner ? 0 : undefined}
            className={`mz-tile k-${t.kind}${hover === t.key ? " on" : ""}${hover && hover !== t.key ? " dim" : ""}${tiny ? " tiny" : ""}`}
            style={style}
            onMouseEnter={() => setHover(owner ? t.key : null)}
            onMouseLeave={() => setHover(null)}
            onFocus={() => owner && setHover(t.key)}
            onBlur={() => setHover(null)}
            onClick={() => owner && onPick?.(t.key)}
            onKeyDown={(e) => e.key === "Enter" && owner && onPick?.(t.key)}
            title={label}
            aria-label={label}
          >
            {!small && (
              <>
                <span className="mz-name">
                  {t.kind === "ai" && <span className="mz-ai" aria-label="AI">✦ </span>}
                  {t.name}
                </span>
                <span className="mz-val num">{t.text}</span>
                {t.h >= 96 && t.w >= 120 && share >= 0.06 && (
                  <span className="mz-share num">
                    {Math.round(ofCap * 100)}
                    <small>%</small>
                  </span>
                )}
              </>
            )}
          </div>
        );
      })}
      {!placed.length && <p className="mz-empty">{dim.note ?? (dim.frac === 0 ? "Idle: nothing in use" : "Nothing to show")}</p>}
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

/** AI telemetry of the last 24 h, once a minute, only while the window is shown */
function usePulse24(): Pulse | null {
  return useLivePoll(() => {
    const now = Date.now();
    return aiPulse(now - 24 * 3600_000, now);
  }, [], 60_000).value ?? null;
}

export default function Mosaic({ appName }: { appName: (id: string) => string }) {
  const s = useLive(2000, 60_000, true);
  const os = useMemo(() => owners(s, appName), [s, appName]);
  const pulse = usePulse24();
  const all = dims(s, os, pulse);
  const [chosen, setChosen] = useState<string | null>(() => sessionStorage.getItem("trinetra.mosaic.dim"));
  const [color, setColor] = useState<"kind" | "change">("kind");
  const [hover, setHover] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const nav = useNav();
  const focus = useFocus();
  // until the user picks one, open on the busiest resource with a capacity
  const busiest = [...all].filter((d) => d.frac != null && d.tiles.length).sort((a, b) => b.frac! - a.frac!)[0];
  const main = all.find((d) => d.id === chosen) ?? busiest ?? all.find((d) => d.id === "mem") ?? all[0];
  const [ref, w, h] = useSize();
  // each program keeps one colour for the session, in every map: the next least-used colour when first seen
  const colours = useRef(new Map<string, string>());
  const colourOfKey = (key: string) => {
    let c = colours.current.get(key);
    if (!c) {
      const used = new Map(PALETTE.map((p) => [p, 0]));
      for (const v of colours.current.values()) used.set(v, (used.get(v) ?? 0) + 1);
      c = [...used].sort((a, b) => a[1] - b[1] || PALETTE.indexOf(a[0]) - PALETTE.indexOf(b[0]))[0][0];
      colours.current.set(key, c);
    }
    return c;
  };
  // the biggest holders get the first colours
  [...os].sort((a, b) => (b.memMb ?? 0) - (a.memMb ?? 0)).forEach((o) => o.kind !== "self" && colourOfKey(o.key));
  const colorOf = (t: Tile) => (t.kind === "app" || t.kind === "ai" ? colourOfKey(t.key) : t.kind === "self" ? "#8cc4d4" : undefined);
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
    setChosen(id);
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
    ["CPU", o.cpu == null ? (o.processes ? "measuring" : "not among the top programs") : pctText(o.cpu)],
    ["Memory", o.memMb == null ? "not among the top programs" : memText(o.memMb)],
    ...l.gpus.map((_, d) => [gpuTag(names, d), o.gpu[d] ? `${pctText(o.gpu[d][0])} · ${memText(o.gpu[d][1])}` : "—"]),
    ["Network", o.net == null ? "no traffic seen" : rate(o.net)],
  ];
  const onKey = (e: React.KeyboardEvent, i: number) => {
    const j = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : -1;
    if (j < 0 || j >= all.length) return;
    e.preventDefault();
    pick(all[j].id);
    (e.currentTarget.parentElement?.children[j] as HTMLElement | undefined)?.focus();
  };
  const used = main.tiles.filter((t) => t.kind !== "free").reduce((a, t) => a + t.v, 0);
  return (
    <div className="mz" style={{ "--acc": main.accent } as React.CSSProperties}>
      <header className="mz-head">
        <p className="ey-caps">Who holds this computer</p>
        <h1 tabIndex={-1}>
          {top && shareOf(top) > 0.05 ? (
            <>
              <b style={{ color: colourOfKey(top.key) }}>{top.name}</b> holds the most:{" "}
              {[top.cpu != null && top.cpu >= 1 ? `${pctText(top.cpu)} of the CPU` : null, top.memMb && top.memMb >= 100 ? `${memText(top.memMb)} of memory` : null, ...Object.entries(top.gpu).filter(([, v]) => (v[1] ?? 0) >= 100).map(([d, v]) => `${memText(v[1])} of ${gpuTag(names, +d)} memory`)].filter(Boolean).join(", ")}
            </>
          ) : (
            "No program is holding much right now"
          )}
        </h1>
      </header>

      <div className="mz-chips" role="tablist" aria-label="Resource">
        {all.map((d, i) => (
          <button
            type="button"
            role="tab"
            key={d.id}
            aria-selected={d.id === main.id}
            tabIndex={d.id === main.id ? 0 : -1}
            className={"mz-chip" + (d.id === main.id ? " on" : "")}
            style={{ "--acc": d.accent } as React.CSSProperties}
            onClick={() => pick(d.id)}
            onKeyDown={(e) => onKey(e, i)}
            title={`${d.title}: ${d.sub}`}
          >
            <span className="mz-chip-name">{d.short}</span>
            <span className="mz-chip-val num">
              {d.value}
              {(d.id === "mem" || d.id.startsWith("vram")) && d.frac != null && <small> · {Math.round(d.frac * 100)}%</small>}
            </span>
            <CapBar dim={d} colorOf={colorOf} hover={hover ?? pinned} thin />
          </button>
        ))}
      </div>

      <section className="mz-stage">
        <div className="mz-stagehead">
          <h2 className="mz-title">
            {main.title}
            <span>{main.sub}</span>
          </h2>
          <div className="ey-seg" role="radiogroup" aria-label="Colour">
            <button type="button" role="radio" aria-pressed={color === "kind"} aria-checked={color === "kind"} onClick={() => setColor("kind")}>Programs</button>
            <button type="button" role="radio" aria-pressed={color === "change"} aria-checked={color === "change"} onClick={() => setColor("change")}>Change, 30 s</button>
          </div>
        </div>
        {main.frac != null && <CapBar dim={main} colorOf={colorOf} hover={hover ?? pinned} />}
        <div className="mz-mainmap" ref={ref}>
          {w > 0 && h > 0 && <Map2 dim={main} w={w} h={h} hover={hover} setHover={setHover} color={color} prev={ago?.get(main.id)} onPick={(k) => setPinned(pinned === k ? null : k)} colorOf={colorOf} />}
        </div>
        <div className="mz-legend">
          <span>{main.frac != null ? `The map is the ${used > 0 ? "part in use" : "use"}; the bar above is the whole capacity.` : "The map is the total right now."} Areas are exact shares.</span>
          <span><i className="k-other" /> small programs together</span>
          <span><i className="k-rest" /> in use, not attributed</span>
          {main.frac != null && <span><i className="k-free" /> free</span>}
          <span><i className="k-self" /> Trinetra</span>
          {color === "change" && <span>orange: share grew in 30 s · blue: shrank</span>}
          {scanAgo != null && <span className="mz-scan">Programs from a scan {scanAgo} s ago{l.topWindowMs ? `, CPU averaged over ${Math.round(l.topWindowMs / 1000)} s` : ""}</span>}
        </div>
      </section>

      <footer className="mz-ledger" aria-live="polite">
        {focusOwner ? (
          <>
            <i className="mz-dot" style={{ background: focusOwner.kind === "self" ? "#8cc4d4" : colourOfKey(focusOwner.key) }} />
            <b className="mz-ledger-name">{focusOwner.name}</b>
            {focusOwner.processes > 1 && <span>{focusOwner.processes} processes</span>}
            {footprint(focusOwner).map(([k, v]) => (
              <span key={k}>{k} <b className="num">{v}</b></span>
            ))}
            <span className="mz-actions">
              {focusOwner.appId && (
                <button type="button" className="ey-link" onClick={() => nav.openApp(focusOwner.appId!)}>Network details →</button>
              )}
              {focusOwner.appId && (
                <button type="button" className="ey-link" onClick={() => (focus.set({ app: focusOwner.appId!, range: { from: Date.now() - 60 * 60_000, to: Date.now() } }), nav.go("pulse"))}>Last hour →</button>
              )}
              {pinned && <button type="button" className="ey-link" onClick={() => setPinned(null)}>Unpin</button>}
            </span>
          </>
        ) : (
          <span className="subtle">Point at a program: it lights up in every resource bar above, and its whole footprint shows here. Click to keep it.</span>
        )}
      </footer>
    </div>
  );
}
