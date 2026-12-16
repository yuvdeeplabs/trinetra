// AI Bindu's composition. As in network Bindu, radius is logical distance from you:
//   inner orbit   who asks            agents, their subagents, apps
//   middle orbit  what they use       models and tools
//   outer orbit   where it runs       cloud services above, your network to the right, this
//                                     computer's engines and GPUs below, MCP servers to the left
// An orbit nothing sits on isn't drawn and the others take its room, so four lights compose as
// deliberately as forty. Kinds beyond their orbit's capacity fold into one "+12 tools" light.
// Lights settle by a small deterministic relaxation (near what they relate to, apart from each
// other, labels included). The same lights on the same stage stay exactly where they are; when one
// comes or goes, the others start from where they were.
import type { GEdge, GMetrics, GNode, GNodeKind } from "../ai/aiApi";

export const TAU = Math.PI * 2;
export type Orbit = 0 | 1 | 2;
export type Side = "below" | "above" | "left" | "right";
export type RegionId = "cloud" | "remote" | "local" | "mcp";

const ORBIT: Record<GNodeKind, Orbit> = { place: 2, agent: 0, subagent: 0, app: 0, model: 1, tool: 1, service: 2, device: 2, mcp_server: 2 };
export const REGION_NAME: Record<RegionId, string> = { cloud: "Cloud", remote: "Your network", local: "This computer", mcp: "MCP servers" };
const KIND_PLURAL: Record<GNodeKind, string> = { place: "places", agent: "agents", subagent: "subagents", app: "apps", model: "models", tool: "tools", service: "services", device: "GPUs", mcp_server: "MCP servers" };

/** A light on the stage: a graph node, or several of one kind folded into one */
export interface ANode extends GNode {
  members: GNode[];
  /** 0..1 share of the largest of its kind */
  weight: number;
}

export const weightOf = (n: GNode) =>
  (n.metrics.tokens_in ?? 0) + (n.metrics.tokens_out ?? 0) || (n.metrics.calls ?? 0) * 1000 || (n.metrics.bytes_in ?? 0) + (n.metrics.bytes_out ?? 0) || (n.metrics.answers ?? 0);

const regionOf = (n: GNode): RegionId => (n.kind === "mcp_server" ? "mcp" : n.location === "cloud" ? "cloud" : n.location === "remote" ? "remote" : "local");

const add = (a: number | null, b: number | null) => (a == null ? b : b == null ? a : a + b);
const NO_METRICS: GMetrics = { calls: null, failed: null, tokens_in: null, tokens_out: null, cost: [], bytes_in: null, bytes_out: null, busy_ms: null, answers: null, tasks: null, verified: null };
function sumMetrics(list: GNode[]): GMetrics {
  return list.reduce<GMetrics>(
    (t, { metrics: m }) => ({
      ...NO_METRICS,
      calls: add(t.calls, m.calls), failed: add(t.failed, m.failed), tokens_in: add(t.tokens_in, m.tokens_in), tokens_out: add(t.tokens_out, m.tokens_out),
      bytes_in: add(t.bytes_in, m.bytes_in), bytes_out: add(t.bytes_out, m.bytes_out), busy_ms: add(t.busy_ms, m.busy_ms), answers: add(t.answers, m.answers),
    }),
    NO_METRICS,
  );
}

const RANK = { observed: 0, reported: 1, inferred: 2, estimated: 3, unknown: 4 } as const;
const CAPS: Record<string, number> = { agent: 4, subagent: 2, app: 4, model: 6, tool: 5, "service:cloud": 4, "service:remote": 2, "service:local": 3, "device:local": 3, mcp_server: 3 };

/** The busiest of each kind; the rest of a kind (and region) fold into one light, and their
 * relations with them. A fold states the weakest evidence among what it holds. */
export function fold(nodes: GNode[], edges: GEdge[], room: number, keep: string | null): { nodes: ANode[]; edges: GEdge[]; alias: Map<string, string> } {
  const groups = new Map<string, GNode[]>();
  for (const n of nodes) {
    if (n.kind === "place") continue;
    const k = n.kind === "service" || n.kind === "device" ? `${n.kind}:${regionOf(n)}` : n.kind;
    groups.set(k, [...(groups.get(k) ?? []), n]);
  }
  const alias = new Map<string, string>();
  const out: ANode[] = [];
  for (const [k, list] of groups) {
    const max = Math.max(1, ...list.map(weightOf));
    const sorted = [...list].sort((a, b) => weightOf(b) - weightOf(a) || (a.id < b.id ? -1 : 1));
    const cap = Math.max(2, Math.round((CAPS[k] ?? 3) * room));
    // a fold of one would hide a name and save nothing
    const n = sorted.length > cap + 1 ? cap : sorted.length;
    const kept = sorted.filter((x, i) => i < n || x.id === keep);
    const rest = sorted.filter((x) => !kept.includes(x));
    for (const x of kept) out.push({ ...x, members: [], weight: weightOf(x) / max });
    if (rest.length) {
      const id = `more:${k}`;
      rest.forEach((x) => alias.set(x.id, id));
      const last = rest.reduce<number | null>((t, x) => (x.last_unix_ms == null ? t : Math.max(t ?? 0, x.last_unix_ms)), null);
      const label = rest.length === 1 ? rest[0].label : `+${rest.length} ${KIND_PLURAL[rest[0].kind]}`;
      out.push({ id, kind: rest[0].kind, label, location: rest[0].location, metrics: sumMetrics(rest), facts: [], last_unix_ms: last, members: rest, weight: 0.15 });
    }
  }
  const merged = new Map<string, GEdge>();
  for (const e of edges) {
    if (e.relation === "hosts") continue;
    const from = alias.get(e.from) ?? e.from, to = alias.get(e.to) ?? e.to;
    if (from === to) continue;
    const key = `${from}>${to}>${e.relation}`;
    const x = merged.get(key);
    if (!x) {
      merged.set(key, { ...e, from, to });
      continue;
    }
    x.count += e.count;
    x.failed += e.failed;
    x.tokens = add(x.tokens, e.tokens);
    x.bytes = add(x.bytes, e.bytes);
    x.ms = add(x.ms, e.ms);
    if (RANK[e.evidence] > RANK[x.evidence]) {
      x.evidence = e.evidence;
      x.basis = e.basis;
    }
  }
  return { nodes: out, edges: [...merged.values()], alias };
}

// ---------- label text ----------
let meter: CanvasRenderingContext2D | null = null;
let family = "";
const measured = new Map<string, number>();
export function textWidth(s: string, size = 12.5): number {
  const k = `${size}|${s}`;
  const hit = measured.get(k);
  if (hit !== undefined) return hit;
  meter ??= document.createElement("canvas").getContext("2d");
  family ||= getComputedStyle(document.body).fontFamily || "Segoe UI";
  let w = s.length * size * 0.55;
  if (meter) {
    meter.font = `500 ${size}px ${family}`;
    w = meter.measureText(s).width;
  }
  if (measured.size > 2000) measured.clear();
  measured.set(k, w);
  return w;
}

/** A name on one line, or on the two most even lines that a break at a space or a separator
 * allows; cut with an ellipsis only when even two lines are too wide. */
export function nameLines(name: string, max: number): string[] {
  if (textWidth(name) <= max) return [name];
  let best: string[] = [name], width = Infinity;
  for (let i = 1; i < name.length; i++) {
    // not inside a version number (3.2)
    if (!/[\s\-/:_.]/.test(name[i - 1]) || (name[i - 1] === "." && /\d/.test(name[i]))) continue;
    const pair = [name.slice(0, i).trimEnd(), name.slice(i).trimStart()];
    const w = Math.max(textWidth(pair[0]), textWidth(pair[1]));
    if (pair[1] && w < width) {
      best = pair;
      width = w;
    }
  }
  return best.map((s) => {
    if (textWidth(s) <= max + 34) return s;
    let t = s;
    while (t.length > 4 && textWidth(`${t}…`) > max + 34) t = t.slice(0, -1);
    return `${t}…`;
  });
}

// ---------- layout ----------
export interface Pt {
  x: number;
  y: number;
  a: number;
  r: number;
  orbit: Orbit;
  side: Side;
  lines: string[];
}
export interface Geo {
  w: number;
  h: number;
  cx: number;
  cy: number;
  /** Semi-axes of each orbit in use */
  orbits: Map<Orbit, { rx: number; ry: number }>;
  /** Each region's arc of the outer orbit, and where its name goes */
  regions: { id: RegionId; a0: number; a1: number; x: number; y: number }[];
  pos: Map<string, Pt>;
  /** Labels that found no clear place (shown when pointed at) */
  hidden: Set<string>;
}

type Box = [number, number, number, number];
const overlap = (a: Box, b: Box) => Math.max(0, Math.min(a[2], b[2]) - Math.max(a[0], b[0])) * Math.max(0, Math.min(a[3], b[3]) - Math.max(a[1], b[1]));
const turn = (d: number) => {
  const m = ((d % TAU) + TAU) % TAU;
  return m > Math.PI ? m - TAU : m;
};

function radiusOf(n: ANode, k: number): number {
  const t = Math.sqrt(n.weight);
  const r = { agent: 19 + 7 * t, app: 17 + 4 * t, subagent: 10, model: 10 + 8 * t, tool: 6 + 3 * t, service: 10 + 7 * t, device: 16, mcp_server: 9, place: 0 }[n.kind];
  return r * k;
}

/** Heights the stylesheet gives a name line and the reading under it */
const LINE = 16, SUBLINE = 15;

/** Where each light was last time */
export type Places = Map<string, { a: number; side: Side }>;

export function layout(nodes: ANode[], edges: GEdge[], w: number, h: number, subline: (n: ANode) => string, prev: Places, opts: { bottom: number; legend: number }): Geo {
  const hu = h - opts.bottom;
  const cx = w / 2, cy = hu / 2 + 4;
  // fewer lights are larger
  const k = Math.max(0.86, Math.min(1.3, 1.42 - nodes.length * 0.022)) * (Math.min(w, hu) < 480 ? 0.84 : 1);
  const used = ([0, 1, 2] as Orbit[]).filter((o) => !nodes.length || nodes.some((n) => ORBIT[n.kind] === o));
  const ry0 = Math.max(90, hu / 2 - (nodes.length < 9 ? 92 : 70));
  const rx0 = Math.max(90, w / 2 - Math.min(150, w * 0.2));
  // nearly a circle; a wide stage stretches it a little, more when there is much to place
  const Rx = Math.min(rx0, ry0 * (nodes.length > 18 ? 1.42 : 1.22)), Ry = Math.min(ry0, rx0 * 1.16);
  const share = used.length === 1 ? [0.7] : used.length === 2 ? [0.52, 1] : [0.42, 0.72, 1];
  const orbits = new Map(used.map((o, i) => [o, { rx: Rx * share[i], ry: Ry * share[i] }] as const));
  const pos = new Map<string, Pt>();
  const hidden = new Set<string>();
  const geo: Geo = { w, h, cx, cy, orbits, regions: [], pos, hidden };
  if (!nodes.length) return geo;

  // regions of the outer orbit: the cloud always above, this computer always below
  const outer = nodes.filter((n) => ORBIT[n.kind] === 2);
  const count = (id: RegionId) => outer.filter((n) => regionOf(n) === id).length;
  const size = (id: RegionId) => (count(id) ? count(id) + 0.9 : 0);
  const all = size("cloud") + size("local") + 2 * Math.max(size("remote"), size("mcp")) || 1;
  const half = (id: RegionId) => Math.min((size(id) / all) * TAU, Math.PI * 1.1) / 2;
  const top = half("cloud"), bot = half("local");
  const sector = new Map<RegionId, [number, number]>();
  if (top) sector.set("cloud", [-Math.PI / 2 - top, -Math.PI / 2 + top]);
  if (bot) sector.set("local", [Math.PI / 2 - bot, Math.PI / 2 + bot]);
  if (count("remote")) sector.set("remote", [-Math.PI / 2 + top, Math.PI / 2 - bot]);
  if (count("mcp")) sector.set("mcp", [Math.PI / 2 + bot, (3 * Math.PI) / 2 - top]);

  // what each light needs on the stage
  const info = nodes.map((n) => {
    const lines = nameLines(n.label, w < 700 ? 112 : 134);
    const sub = subline(n);
    const lw = Math.max(...lines.map((l) => textWidth(l)), sub.length * 6.5) + 6;
    return { n, orbit: ORBIT[n.kind], lines, lw, lh: lines.length * LINE + (sub ? SUBLINE : 0), r: radiusOf(n, k), a: 0, side: prev.get(n.id)?.side ?? "below" };
  });
  type I = (typeof info)[number];
  const at = (i: I, a: number) => {
    const o = orbits.get(i.orbit)!;
    return [cx + Math.cos(a) * o.rx, cy + Math.sin(a) * o.ry] as const;
  };
  const body = (i: I, a: number): Box => {
    const [x, y] = at(i, a), r = i.r + 2;
    return [x - r, y - r, x + r, y + r];
  };
  const label = (i: I, a: number, s: Side): Box => {
    const [x, y] = at(i, a), g = i.r + 6;
    if (s === "below") return [x - i.lw / 2, y + g, x + i.lw / 2, y + g + i.lh];
    if (s === "above") return [x - i.lw / 2, y - g - i.lh, x + i.lw / 2, y - g];
    return s === "right" ? [x + g, y - i.lh / 2, x + g + i.lw, y + i.lh / 2] : [x - g - i.lw, y - i.lh / 2, x - g, y + i.lh / 2];
  };
  const eye: Box = [cx - 42, cy - 64, cx + 42, cy + 64];
  // the lens switch floats over the top left corner, the legend sits in the bottom left one
  const walls: Box[] = [[0, 0, Math.min(430, w * 0.46), 52], [0, hu - 44, opts.legend, hu]];
  const byId = new Map(info.map((i) => [i.n.id, i]));
  const links = new Map<string, [I, number][]>();
  const link = (a: I, b: I, s: number) => links.set(a.n.id, [...(links.get(a.n.id) ?? []), [b, s]]);
  for (const e of edges) {
    const a = byId.get(e.from), b = byId.get(e.to);
    if (!a || !b) continue;
    const s = e.relation === "spawns" || e.relation === "runs_as" ? 1.6 : 1;
    link(a, b, s);
    link(b, a, s);
  }

  // starting places: where it was, else spread over its orbit (or its region)
  for (const o of used) {
    const ring = info.filter((i) => i.orbit === o);
    if (o === 2) {
      for (const [id, [a0, a1]] of sector) {
        const list = ring.filter((i) => regionOf(i.n) === id);
        list.forEach((i, j) => (i.a = prev.get(i.n.id)?.a ?? a0 + ((j + 0.5) / list.length) * (a1 - a0)));
      }
    } else {
      const start = ring.length === 2 ? Math.PI : -Math.PI / 2;
      ring.forEach((i, j) => (i.a = prev.get(i.n.id)?.a ?? start + (j / ring.length) * TAU));
    }
  }

  const sidesFor = (i: I, a: number): Side[] => {
    const out: Side = Math.cos(a) >= 0 ? "right" : "left", up: Side = Math.sin(a) < 0 ? "above" : "below";
    if (i.orbit === 2) return Math.abs(Math.cos(a)) > 0.42 ? [out, up] : [up, out];
    return i.orbit === 1 ? ["below", out, "above"] : ["below", "above", out];
  };
  /** How far apart two neighbours of this light's orbit would like to be */
  const ideal = (i: I): number => {
    const range = i.orbit === 2 ? sector.get(regionOf(i.n)) : undefined;
    if (range) return Math.min(0.9, (range[1] - range[0]) / Math.max(2, count(regionOf(i.n))));
    const n = info.filter((j) => j.orbit === i.orbit).length;
    return Math.min(i.orbit === 0 ? 2.6 : 1.2, (TAU / n) * 0.92);
  };
  const inner = info.filter((j) => j.orbit === 0).length;
  const apart = new Map(info.map((i) => [i, ideal(i)]));
  // where every light and its label is now; only the one being moved changes
  const boxes = new Map<I, [Box, Box]>(info.map((i) => [i, [body(i, i.a), label(i, i.a, i.side)]]));
  const cost = (i: I, a: number, side: Side, order: number, limit: number): number => {
    let e = order * 0.35;
    const b = body(i, a), l = label(i, a, side);
    for (const x of [b, l]) e += (Math.max(0, 8 - x[0]) + Math.max(0, x[2] - (w - 8)) + Math.max(0, 8 - x[1]) + Math.max(0, x[3] - (hu - 6))) * 0.5;
    for (const x of walls) e += (overlap(l, x) + overlap(b, x)) * 0.02;
    e += (overlap(l, eye) + overlap(b, eye)) * 0.01;
    const roomy: Box = [l[0] - 5, l[1] - 2, l[2] + 5, l[3] + 2];
    for (const j of info) {
      if (j === i) continue;
      if (e > limit) return e;
      const [jb, jl] = boxes.get(j)!;
      const ov = overlap(roomy, jl) * 0.06 + (overlap(roomy, jb) + overlap(b, jl)) * 0.05 + overlap(b, jb) * 0.08;
      if (ov > 0) e += 2.5 + ov;
      if (j.orbit === i.orbit) {
        const want = apart.get(i)!, d = Math.abs(turn(a - j.a));
        if (d < want) e += 5 * (1 - d / want) ** 2 + (d < 0.05 ? 20 : 0);
      }
    }
    // near what it relates to; the outer orbit has its regions, so it leans less
    let pull = 0, sum = 0;
    for (const [j, s] of links.get(i.n.id) ?? []) {
      pull += s * Math.abs(turn(a - j.a)) ** 1.5;
      sum += s;
    }
    if (sum) e += (pull / sum) * (i.orbit === 1 ? 1.5 : 0.95);
    // a lone agent or app sits above the eye; a lone light of a region on the region's axis
    if (i.orbit === 0 && inner === 1) e += Math.abs(turn(a + Math.PI / 2)) * 3;
    const range = i.orbit === 2 ? sector.get(regionOf(i.n)) : undefined;
    if (range) e += Math.abs(turn(a - (range[0] + range[1]) / 2)) * (count(regionOf(i.n)) === 1 ? 3 : 0.12);
    const was = prev.get(i.n.id)?.a;
    if (was !== undefined) e += Math.min(1.2, Math.abs(turn(a - was)) * 1.5);
    return e;
  };
  const order = [...info].sort((x, y) => y.orbit - x.orbit || y.n.weight - x.n.weight);
  const settled = prev.size === info.length && info.every((i) => prev.has(i.n.id));
  for (let pass = settled ? 9 : 0; pass < 9; pass++) {
    let moved = false;
    for (const i of order) {
      const range = i.orbit === 2 ? sector.get(regionOf(i.n)) : undefined;
      const pad = range ? Math.min(0.12, (range[1] - range[0]) * 0.12) : 0;
      const cand: number[] = [i.a]; // first, so that most others are rejected early
      if (pass < 5) {
        if (range) for (let c = 0; c <= 36; c++) cand.push(range[0] + pad + (c / 36) * (range[1] - range[0] - 2 * pad));
        else for (let c = 0; c < 48; c++) cand.push(-Math.PI / 2 + (c / 48) * TAU);
      }
      for (let c = -8; c <= 8; c++) {
        const a = i.a + c * (pass > 6 ? 0.012 : 0.035);
        if (!range || (a >= range[0] + pad && a <= range[1] - pad)) cand.push(a);
      }
      let best = i.a, side = i.side, score = Infinity;
      for (const a of cand)
        sidesFor(i, a).forEach((s, n) => {
          const e = cost(i, a, s, n, score);
          if (e < score - 1e-6) {
            score = e;
            best = a;
            side = s;
          }
        });
      if (Math.abs(turn(best - i.a)) > 0.005 || side !== i.side) moved = true;
      i.a = best;
      i.side = side;
      boxes.set(i, [body(i, best), label(i, best, side)]);
    }
    if (!moved) break;
  }

  // labels that still touch something wait until pointed at; the ones that matter most stay
  const bodies = info.map((i) => body(i, i.a));
  const taken: Box[] = [];
  const rank = (i: I) => ({ agent: 6, model: 5, service: 4, device: 4, app: 4, mcp_server: 2, subagent: 2, tool: 1, place: 0 })[i.n.kind] + i.n.weight;
  for (const i of [...info].sort((a, b) => rank(b) - rank(a))) {
    const mine = info.indexOf(i);
    const free = (s: Side) => {
      const l = label(i, i.a, s);
      return l[0] >= 2 && l[2] <= w - 2 && l[1] >= 2 && l[3] <= hu - 2 && !taken.some((b) => overlap(l, b) > 0) && !bodies.some((b, j) => j !== mine && overlap(l, b) > 0);
    };
    const s = free(i.side) ? i.side : (["below", "above", "right", "left"] as Side[]).find(free);
    if (s) {
      i.side = s;
      taken.push(label(i, i.a, s));
    } else hidden.add(i.n.id);
  }

  prev.clear();
  for (const i of info) {
    const [x, y] = at(i, i.a);
    prev.set(i.n.id, { a: i.a, side: i.side });
    pos.set(i.n.id, { x, y, a: i.a, r: i.r, orbit: i.orbit, side: i.side, lines: i.lines });
  }
  // a region's name: a clear spot well inside its arc, beside its lights rather than at the border
  const o2 = orbits.get(2);
  for (const [id, [a0, a1]] of o2 ? sector : []) {
    const as = info.filter((i) => i.orbit === 2 && regionOf(i.n) === id).map((i) => i.a);
    const half = (REGION_NAME[id].length * 8.4) / 2 + 4;
    let best: [number, number] | null = null, score = -Infinity;
    for (let c = 0; c <= 40; c++) {
      const f = 0.14 + (c / 40) * 0.72, a = a0 + f * (a1 - a0);
      const near = Math.min(0.4, ...as.map((x) => Math.abs(turn(x - a))));
      for (const out of [0, 24, -24, 44]) {
        const x = cx + Math.cos(a) * (o2!.rx + out), y = cy + Math.sin(a) * (o2!.ry + out);
        const b: Box = [x - half, y - 9, x + half, y + 9];
        if (b[0] < 6 || b[2] > w - 6 || b[1] < 6 || b[3] > hu - 6 || [...taken, ...bodies, ...walls, eye].some((t) => overlap(b, t) > 0)) continue;
        const v = near - Math.abs(out) * 0.012 - (2 * f - 1) ** 2 * 0.3;
        if (v > score) {
          score = v;
          best = [x, y];
        }
      }
    }
    if (best) taken.push([best[0] - half, best[1] - 9, best[0] + half, best[1] + 9]);
    geo.regions.push({ id, a0, a1, x: best?.[0] ?? -999, y: best?.[1] ?? -999 });
  }
  return geo;
}
