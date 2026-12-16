// AI Bindu's light: the field (drawn once per change) and the moving light on active threads.
// Same hand as network Bindu: rays and petals from the eye, bundles of filaments, soft glows.
// A filament bundle exists only for a relationship in the graph; its texture is its evidence.
import type { CostKind, Evidence, GEdge, GNode, Replay, Step } from "../ai/aiApi";
import { hashStr, mulberry } from "../cosmos/flame";
import { appHue } from "./Bindu";
import { TAU, type ANode, type Geo, type Pt, type RegionId } from "./aiLayout";

/** Line texture per evidence kind (canvas dash patterns; [] = solid). */
export const DASH: Record<Evidence, number[]> = {
  observed: [],
  reported: [10, 4],
  inferred: [2, 5],
  estimated: [1, 3, 6, 3],
  unknown: [1, 8],
};

const hsl = (h: number, s: number, l: number, a: number) => `hsl(${Math.round((((h % 1) + 1) % 1) * 360)} ${Math.round(s * 100)}% ${Math.round(l * 100)}% / ${a})`;
const REGION_TINT: Record<RegionId, string> = { apps: "34 60% 70%", compute: "34 85% 68%", tools: "186 60% 68%", edge: "40 20% 75%", cloud: "206 80% 74%", remote: "276 70% 74%" };
export function colourOf(n: GNode, a: number): string {
  switch (n.kind) {
    case "agent":
    case "subagent":
    case "app":
      return hsl(appHue(n.id.replace(/^agent:|^app:/, "").split("/")[0]), n.kind === "app" ? 0.55 : 0.85, n.kind === "subagent" ? 0.72 : 0.62, a);
    case "model":
      return `hsl(44 95% 72% / ${a})`;
    case "tool":
      return `hsl(186 75% 70% / ${a})`;
    case "mcp_server":
      return `hsl(166 70% 62% / ${a})`;
    case "device":
      return `hsl(128 70% 64% / ${a})`;
    case "service":
      return `hsl(${n.location === "local" ? "28 95% 66%" : n.location === "remote" ? "276 80% 72%" : "206 90% 74%"} / ${a})`;
    default:
      return `hsl(220 20% 80% / ${a})`;
  }
}

/** The line a relationship follows: it turns around the eye as it changes orbit, never through it. */
export type Thread = [number, number, number, number, number, number, number, number];
export function thread(G: Geo, p0: Pt, p1: Pt): Thread {
  const outer = [...G.orbits.values()].pop() ?? { rx: 1, ry: 1 };
  const sx = outer.rx, sy = outer.ry;
  const u0 = (p0.x - G.cx) / sx, v0 = (p0.y - G.cy) / sy, u1 = (p1.x - G.cx) / sx, v1 = (p1.y - G.cy) / sy;
  const r0 = Math.hypot(u0, v0), r1 = Math.hypot(u1, v1), a0 = Math.atan2(v0, u0), a1 = Math.atan2(v1, u1);
  let d = (((a1 - a0) % TAU) + TAU) % TAU;
  if (d > Math.PI) d -= TAU;
  const dr = r1 - r0;
  // the two inner control points of the spiral from one light to the other (Hermite to Bézier)
  const c = (r: number, a: number, s: number) => [G.cx + sx * (r * Math.cos(a) + (s * (dr * Math.cos(a) - r * d * Math.sin(a))) / 3), G.cy + sy * (r * Math.sin(a) + (s * (dr * Math.sin(a) + r * d * Math.cos(a))) / 3)];
  const [x1, y1] = c(r0, a0, 1), [x2, y2] = c(r1, a1, -1);
  return [p0.x, p0.y, x1, y1, x2, y2, p1.x, p1.y];
}
const trace = (ctx: CanvasRenderingContext2D, t: Thread) => {
  ctx.beginPath();
  ctx.moveTo(t[0], t[1]);
  ctx.bezierCurveTo(t[2], t[3], t[4], t[5], t[6], t[7]);
  ctx.stroke();
};
export function along(t: Thread, k: number): [number, number] {
  const u = 1 - k, a = u * u * u, b = 3 * u * u * k, c = 3 * u * k * k, d = k * k * k;
  return [a * t[0] + b * t[2] + c * t[4] + d * t[6], a * t[1] + b * t[3] + c * t[5] + d * t[7]];
}

const edgeWeight = (e: GEdge) => e.tokens ?? (e.bytes || e.count || 1);
/** 0..1 among relationships of the same kind: tokens, bytes and counts are never compared */
function shares(edges: GEdge[]): Map<GEdge, number> {
  const max = new Map<string, number>();
  for (const e of edges) max.set(e.relation, Math.max(max.get(e.relation) ?? 1, edgeWeight(e)));
  return new Map(edges.map((e) => [e, Math.sqrt(edgeWeight(e) / max.get(e.relation)!)]));
}

export const unknownCost = (c: CostKind[]) => c.some((k) => k.billing !== "local" && k.unknown > 0);

export interface Scene {
  G: Geo;
  nodes: ANode[];
  edges: GEdge[];
  /** 0..1 how lately each light was active */
  level: Map<string, number>;
  /** Relationships active now */
  active: Set<GEdge>;
  focus: Set<string> | null;
  lighter: boolean;
  dpr: number;
}

export function drawField(ctx: CanvasRenderingContext2D, s: Scene) {
  const { G, nodes, edges, focus, lighter, level } = s;
  ctx.setTransform(s.dpr, 0, 0, s.dpr, 0, 0);
  ctx.clearRect(0, 0, G.w, G.h);
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const dimOf = (id: string, off: number) => (focus && !focus.has(id) ? off : 1);

  // this computer: a warm disc with a bright edge; outside it is elsewhere
  const edge = G.orbits.get(2)!;
  const oval = (rx: number, ry: number, a0 = 0, a1 = TAU) => {
    ctx.beginPath();
    ctx.ellipse(G.cx, G.cy, rx, ry, 0, a0, a1);
  };
  ctx.save();
  ctx.translate(G.cx, G.cy);
  ctx.scale(edge.rx, edge.ry);
  const disc = ctx.createRadialGradient(0, 0, 0, 0, 0, 1);
  disc.addColorStop(0, "rgba(238, 180, 110, 0.075)");
  disc.addColorStop(0.7, "rgba(238, 180, 110, 0.04)");
  disc.addColorStop(1, "rgba(238, 180, 110, 0.085)");
  ctx.fillStyle = disc;
  ctx.beginPath();
  ctx.arc(0, 0, 1, 0, TAU);
  ctx.fill();
  ctx.restore();
  ctx.strokeStyle = "rgba(238, 194, 126, 0.5)";
  ctx.lineWidth = 1.4;
  oval(edge.rx, edge.ry);
  ctx.stroke();
  // the rings, and on them the arc of each region
  ctx.lineWidth = 1;
  ctx.strokeStyle = "rgba(160, 180, 230, 0.08)";
  for (const [o, { rx, ry }] of G.orbits) {
    if (o === 2) continue;
    oval(rx, ry);
    ctx.stroke();
  }
  for (const r of G.regions) {
    const o = r.id === "cloud" || r.id === "remote" ? G.orbits.get(3) : r.id === "compute" || r.id === "tools" ? G.orbits.get(1) : undefined;
    if (!o) continue;
    ctx.strokeStyle = `hsl(${REGION_TINT[r.id]} / 0.2)`;
    oval(o.rx, o.ry, r.a0 + 0.06, r.a1 - 0.06);
    ctx.stroke();
  }

  ctx.globalCompositeOperation = "lighter";
  ctx.lineCap = "round";
  // petals and rays: each agent's and app's share of the window's activity
  for (const n of nodes) {
    if (n.kind !== "agent" && n.kind !== "app") continue;
    const p = G.pos.get(n.id);
    if (!p) continue;
    const t = Math.sqrt(n.weight), lv = 0.35 + 0.65 * (level.get(n.id) ?? 0), dim = dimOf(n.id, 0.1);
    const reach = Math.hypot(p.x - G.cx, p.y - G.cy) || 1;
    const ca = (p.x - G.cx) / reach, sa = (p.y - G.cy) / reach;
    const px = (r: number, q: number) => [G.cx + ca * r - sa * q, G.cy + sa * r + ca * q] as const;
    const r0 = 30, len = 24 + Math.max(0, reach - p.r - 54) * t, r1 = r0 + len, wide = 10 + 14 * t;
    ctx.beginPath();
    ctx.moveTo(...px(r0, 0));
    ctx.quadraticCurveTo(...px(r0 + len * 0.5, wide), ...px(r1, 0));
    ctx.quadraticCurveTo(...px(r0 + len * 0.5, -wide), ...px(r0, 0));
    if (unknownCost(n.metrics.cost)) {
      ctx.strokeStyle = colourOf(n, 0.5 * dim * lv);
      ctx.setLineDash([2, 3]);
      ctx.lineWidth = 1;
      ctx.stroke();
      ctx.setLineDash([]);
    } else {
      const g = ctx.createLinearGradient(...px(r0, 0), ...px(r1, 0));
      g.addColorStop(0, colourOf(n, 0.05 * dim * lv));
      g.addColorStop(0.55, colourOf(n, 0.34 * dim * lv));
      g.addColorStop(1, colourOf(n, 0));
      ctx.fillStyle = g;
      ctx.fill();
    }
    const k = Math.round(lighter ? 2 + 6 * t : 6 + 26 * t);
    const alpha = (0.08 + 0.2 * t) * lv * (focus ? (focus.has(n.id) ? 1.4 : 0.08) : 1);
    const R = mulberry(hashStr("ray>" + n.id));
    const [x0, y0] = px(26, 0);
    const dx = p.x - x0, dy = p.y - y0, dist = Math.hypot(dx, dy) || 1, nx = -dy / dist, ny = dx / dist;
    const g = ctx.createLinearGradient(x0, y0, p.x, p.y);
    g.addColorStop(0, colourOf(n, alpha * 0.5));
    g.addColorStop(1, colourOf(n, alpha));
    ctx.strokeStyle = g;
    ctx.lineWidth = 1;
    for (let i = 0; i < k; i++) {
      const s1 = (R() - 0.5) * dist * 0.5, s2 = (R() - 0.5) * dist * 0.3;
      trace(ctx, [x0, y0, x0 + dx * 0.33 + nx * s1, y0 + dy * 0.33 + ny * s1, x0 + dx * 0.7 + nx * s2, y0 + dy * 0.7 + ny * s2, p.x, p.y]);
    }
  }

  // filaments
  const share = shares(edges);
  for (const e of edges) {
    const a = byId.get(e.from), b = byId.get(e.to), p0 = G.pos.get(e.from), p1 = G.pos.get(e.to);
    if (!a || !b || !p0 || !p1) continue;
    const t = share.get(e)!, on = s.active.has(e);
    const lit = !focus || (focus.has(e.from) && focus.has(e.to));
    const warm = on ? 1 : 0.3 + 0.35 * Math.min(level.get(e.from) ?? 0, level.get(e.to) ?? 0);
    const gain = warm * (focus ? (lit ? 1.5 : 0.07) : 1);
    const base = thread(G, p0, p1);
    const dist = Math.hypot(p1.x - p0.x, p1.y - p0.y) || 1, nx = -(p1.y - p0.y) / dist, ny = (p1.x - p0.x) / dist;
    const tone = (alpha: number) => {
      const g = ctx.createLinearGradient(p0.x, p0.y, p1.x, p1.y);
      g.addColorStop(0, colourOf(a, alpha));
      g.addColorStop(1, colourOf(b, alpha));
      return g;
    };
    // a broken texture has to stay legible, so it gets fewer strands than an observed flow
    const full = e.evidence === "observed" ? 34 : e.evidence === "reported" ? 17 : 7;
    const n = Math.max(lighter ? 1 : 3, Math.round(full * (0.15 + 0.85 * t) * (lighter ? 0.35 : 1)));
    const R = mulberry(hashStr(`${e.from}>${e.to}`));
    ctx.setLineDash(DASH[e.evidence]);
    ctx.strokeStyle = tone(Math.min(0.42, (0.24 + 0.5 * t) / Math.sqrt(n) + 0.1) * gain);
    ctx.lineWidth = e.evidence === "observed" ? 1.1 : 0.9;
    for (let i = 0; i < n; i++) {
      const swirl = (R() - 0.5) * 0.16, s1 = (R() - 0.5) * 0.2 + swirl, s2 = (R() - 0.5) * 0.2 + swirl;
      trace(ctx, [base[0], base[1], base[2] + nx * s1 * dist, base[3] + ny * s1 * dist, base[4] + nx * s2 * dist, base[5] + ny * s2 * dist, base[6], base[7]]);
    }
    // the line itself, in its texture, so even a thin relationship can be read and followed
    ctx.strokeStyle = tone(Math.min(1, (on ? 0.85 : 0.55) * (focus ? (lit ? 1.4 : 0.1) : 1)));
    ctx.lineWidth = (on ? 1.5 : 1.1) + 0.6 * t;
    trace(ctx, base);
  }
  ctx.setLineDash([]);

  // glows: size by share, light by how lately it was active
  for (const n of nodes) {
    const p = G.pos.get(n.id);
    if (!p) continue;
    const lv = 0.3 + 0.7 * (level.get(n.id) ?? 0), dim = dimOf(n.id, 0.2);
    const r = p.r * (n.kind === "tool" || n.kind === "mcp_server" ? 2.1 : 2.5) + 6;
    const g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, r);
    g.addColorStop(0, colourOf(n, 0.85 * dim * lv));
    g.addColorStop(0.32, colourOf(n, 0.36 * dim * lv));
    g.addColorStop(1, colourOf(n, 0));
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.arc(p.x, p.y, r, 0, TAU);
    ctx.fill();
    // tasks that passed an independent check: small stars beyond the agent
    const v = Math.min(6, n.metrics.verified ?? 0);
    for (let i = 0; i < v; i++) {
      const a = p.a + (i - (v - 1) / 2) * 0.42, d = p.r + 11;
      star(ctx, p.x + Math.cos(a) * d, p.y + Math.sin(a) * d, 4.5, `rgba(255, 214, 120, ${0.95 * dim})`);
    }
  }
  ctx.globalCompositeOperation = "source-over";
}

function star(ctx: CanvasRenderingContext2D, x: number, y: number, r: number, fill: string) {
  ctx.fillStyle = fill;
  ctx.beginPath();
  for (let i = 0; i < 8; i++) {
    const a = (i * Math.PI) / 4 - Math.PI / 2, rr = i % 2 ? r * 0.35 : r;
    ctx.lineTo(x + Math.cos(a) * rr, y + Math.sin(a) * rr);
  }
  ctx.closePath();
  ctx.fill();
}

/** GPU use ring on each device: the reading at `t` (replay) or the latest (live). Unknown = dotted. */
export function drawDevices(ctx: CanvasRenderingContext2D, G: Geo, devices: GNode[], util: (id: string) => number | null, focus: Set<string> | null = null) {
  for (const n of devices) {
    const p = G.pos.get(n.id);
    if (!p) continue;
    const u = util(n.id), r = p.r + 5;
    ctx.globalAlpha = focus && !focus.has(n.id) ? 0.25 : 1;
    ctx.lineWidth = 2;
    ctx.strokeStyle = u === null ? "rgba(190, 200, 215, 0.55)" : "rgba(140, 230, 150, 0.2)";
    ctx.setLineDash(u === null ? [2, 5] : []);
    ctx.beginPath();
    ctx.arc(p.x, p.y, r, 0, TAU);
    ctx.stroke();
    ctx.setLineDash([]);
    if (u !== null && u > 0) {
      ctx.strokeStyle = `hsl(128 80% 66% / ${0.5 + 0.5 * Math.min(1, u / 100)})`;
      ctx.lineWidth = 3;
      ctx.beginPath();
      ctx.arc(p.x, p.y, r, -Math.PI / 2, -Math.PI / 2 + TAU * Math.min(1, u / 100));
      ctx.stroke();
    }
  }
  ctx.globalAlpha = 1;
  ctx.lineWidth = 1;
}

// ---------- moving light ----------
const sprites = new Map<string, HTMLCanvasElement>();
function sprite(colour: string): HTMLCanvasElement {
  let c = sprites.get(colour);
  if (c) return c;
  c = document.createElement("canvas");
  c.width = c.height = 32;
  const x = c.getContext("2d");
  if (x) {
    const g = x.createRadialGradient(16, 16, 0, 16, 16, 16);
    g.addColorStop(0, "rgba(255, 255, 248, 1)");
    g.addColorStop(0.22, "rgba(255, 250, 230, 0.75)");
    g.addColorStop(0.4, colour);
    g.addColorStop(1, "rgba(0, 0, 0, 0)");
    x.fillStyle = g;
    x.fillRect(0, 0, 32, 32);
  }
  if (sprites.size > 64) sprites.clear();
  sprites.set(colour, c);
  return c;
}

export interface Pulse {
  t: Thread;
  colour: string;
  period: number;
  phase: number;
  n: number;
}
/** The busiest active relationships, at most 16 */
export function pulsesOf(s: Scene): Pulse[] {
  const byId = new Map(s.nodes.map((n) => [n.id, n])), share = shares(s.edges);
  return [...s.active]
    .filter((e) => !s.focus || (s.focus.has(e.from) && s.focus.has(e.to)))
    .sort((a, b) => (share.get(b) ?? 0) - (share.get(a) ?? 0))
    .slice(0, 16)
    .flatMap((e) => {
      const a = byId.get(e.from), p0 = s.G.pos.get(e.from), p1 = s.G.pos.get(e.to);
      if (!a || !p0 || !p1) return [];
      const R = mulberry(hashStr(`pulse>${e.from}>${e.to}`));
      return [{ t: thread(s.G, p0, p1), colour: colourOf(a, 0.45), period: 3600 + R() * 1800, phase: R(), n: (share.get(e) ?? 0) > 0.6 ? 2 : 1 }];
    });
}
export function drawPulses(ctx: CanvasRenderingContext2D, G: Geo, pulses: Pulse[], now: number, dpr: number) {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, G.w, G.h);
  ctx.globalCompositeOperation = "lighter";
  for (const p of pulses) {
    const img = sprite(p.colour);
    for (let i = 0; i < p.n; i++) {
      const k = (now / p.period + p.phase + i / p.n) % 1;
      for (let j = 0; j < 5; j++) {
        const q = k - j * 0.014;
        if (q < 0) break;
        const [x, y] = along(p.t, q), r = 8 - j * 1.1;
        ctx.globalAlpha = Math.sin(Math.PI * k) * (1 - j * 0.2);
        ctx.drawImage(img, x - r, y - r, r * 2, r * 2);
      }
    }
  }
  ctx.globalAlpha = 1;
  ctx.globalCompositeOperation = "source-over";
}

// ---------- replay ----------
export const STEP_COLOUR: Record<Step["kind"], string> = {
  turn: "rgba(200, 210, 230, 0.5)",
  model_call: "hsl(44 95% 66%)",
  tool: "hsl(186 75% 64%)",
  waiting: "rgba(170, 170, 190, 0.8)",
  answer: "hsl(276 80% 72%)",
  outcome: "hsl(44 100% 70%)",
};

/** Node paths a step lights: its own nodes in order, then what served a model call and where it ran. */
function chainOf(s: Step, edges: GEdge[]): [string, string, Evidence][] {
  const out: [string, string, Evidence][] = [];
  for (let i = 0; i + 1 < s.nodes.length; i++) out.push([s.nodes[i], s.nodes[i + 1], s.evidence]);
  if (s.kind === "model_call" && s.nodes[1]) {
    // served-by and runs-on are drawn with their own (weaker) evidence: they are not per-call facts
    for (const e of edges.filter((e) => e.relation === "served_by" && e.from === s.nodes[1])) {
      out.push([e.from, e.to, e.evidence]);
      for (const r of edges.filter((x) => x.relation === "runs_on" && x.from === e.to)) out.push([r.from, r.to, r.evidence]);
    }
  }
  return out;
}

export function drawReplay(ctx: CanvasRenderingContext2D, G: Geo, rp: Replay, alias: Map<string, string>, t: number, rate: number, dpr: number, devices: GNode[]) {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, G.w, G.h);
  const at = (id: string) => G.pos.get(alias.get(id) ?? id);
  const minShow = 500 * rate;
  ctx.globalCompositeOperation = "lighter";
  for (const s of rp.steps) {
    if (s.kind === "turn" || t < s.start_ms) continue;
    const end = Math.max(s.end_ms, s.start_ms + minShow), done = t > end;
    // nodes a step touched keep a faint memory of it
    for (const id of s.nodes) {
      const p = at(id);
      if (!p) continue;
      const r = p.r * (done ? 2 : 2.6);
      const g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, r);
      g.addColorStop(0, done ? "rgba(255, 240, 200, 0.1)" : "rgba(255, 245, 220, 0.42)");
      g.addColorStop(1, "rgba(255, 240, 200, 0)");
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(p.x, p.y, r, 0, TAU);
      ctx.fill();
    }
    if (done) continue;
    const f = Math.min(1, (t - s.start_ms) / Math.max(1, end - s.start_ms));
    for (const [a, b, ev] of chainOf(s, rp.graph.edges)) {
      const p0 = at(a), p1 = at(b);
      if (!p0 || !p1 || p0 === p1) continue;
      const line = thread(G, p0, p1);
      ctx.strokeStyle = STEP_COLOUR[s.kind];
      ctx.lineWidth = 2;
      ctx.setLineDash(DASH[ev]);
      trace(ctx, line);
      ctx.setLineDash([]);
      // the pulse: out along the thread; a tool or model call returns in its second half
      const [x, y] = along(line, s.kind === "model_call" || s.kind === "tool" ? (f < 0.5 ? f * 2 : 2 - f * 2) : f);
      ctx.drawImage(sprite("rgba(255, 220, 160, 0.5)"), x - 10, y - 10, 20, 20);
    }
    if (s.kind === "outcome") {
      ctx.strokeStyle = s.ok ? `rgba(255, 214, 120, ${1 - f})` : `rgba(240, 90, 90, ${1 - f})`;
      ctx.lineWidth = 3;
      ctx.beginPath();
      ctx.arc(G.cx, G.cy, 40 + 120 * f, 0, TAU);
      ctx.stroke();
    }
  }
  ctx.globalCompositeOperation = "source-over";
  drawDevices(ctx, G, devices, (id) => gpuReading(rp, id, t));
}

/** The last GPU reading at or before `t` for a device node (observed, whole device). */
function gpuReading(rp: Replay, node: string, t: number): number | null {
  let v: number | null = null;
  for (const p of rp.gpu) {
    if (p.node !== node) continue;
    if (p.t_ms > t) break;
    v = p.util_pct;
  }
  return v;
}

/** 0..1: how lately something was active (1 = within the last minute) */
export const levelOf = (last: number | null, now: number) => {
  if (last === null) return 0.15;
  const m = (now - last) / 60_000;
  return m < 1 ? 1 : m < 10 ? 0.72 : m < 60 ? 0.5 : 0.32;
};
