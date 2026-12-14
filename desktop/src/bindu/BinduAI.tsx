// Bindu, AI mode: the constellation of AI on and around this computer. The eye is this computer;
// subagents sit just outside it, then agents and the apps they run as, then the tools they used,
// then models, and on the outer orbit the infrastructure in three regions (this computer, your
// network, the cloud) plus MCP servers. Threads are real relationships from the engine's AI graph;
// their texture says how each is known. A task can be replayed step by step.
//
// Rendering follows Bindu: the field is drawn once per data change; a second canvas animates only
// during a replay (≤30 fps, never when hidden or with reduced motion). Nodes are DOM buttons.
import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { formatBytes } from "../api";
import { useNav } from "../nav";
import { useFocus } from "../focus";
import { useLivePoll } from "../glance/live";
import { aiGraph, aiReplay, type CostKind, type Evidence, type GEdge, type GNode, type GNodeKind, type Graph, type Replay, type Step } from "../ai/aiApi";
import { budgetWatch, canvasDpr, paced, useLighterDrawing, useMotion } from "../cosmos/perf";
import { hashStr, mulberry } from "../cosmos/flame";
import { appHue, circMean, drawEye, useSize } from "./Bindu";
import "./ai.css";

const TAU = Math.PI * 2;
const WINDOWS = [
  { secs: 900, label: "15 min" },
  { secs: 3600, label: "1 hour" },
  { secs: 86400, label: "24 hours" },
];
/** Line texture per evidence kind (canvas dash patterns; [] = solid). */
export const DASH: Record<Evidence, number[]> = {
  observed: [],
  reported: [9, 3],
  inferred: [3, 4],
  estimated: [1, 3, 6, 3],
  unknown: [1, 6],
};
const EVIDENCE_WORD: Record<Evidence, string> = {
  observed: "observed here",
  reported: "reported by the AI software",
  inferred: "inferred",
  estimated: "estimated",
  unknown: "unknown",
};
const KIND_WORD: Record<GNodeKind, string> = {
  place: "Place",
  app: "App",
  agent: "Agent",
  subagent: "Subagent",
  model: "Model",
  tool: "Tool",
  mcp_server: "MCP server",
  service: "Service",
  device: "GPU",
};
const RELATION_WORD: Record<string, string> = {
  reaches: "reaches",
  hosts: "hosts",
  runs_as: "runs as",
  spawns: "started",
  calls: "called",
  uses: "used",
  provided_by: "provided by",
  served_by: "served by",
  runs_on: "ran on",
};

type Ring = "sub" | "actor" | "tool" | "model" | "infra";
const RING_OF: Record<GNodeKind, Ring | null> = {
  place: null,
  subagent: "sub",
  agent: "actor",
  app: "actor",
  tool: "tool",
  model: "model",
  service: "infra",
  device: "infra",
  mcp_server: "infra",
};
const RING_R: Record<Ring, number> = { sub: 0.2, actor: 0.37, tool: 0.53, model: 0.71, infra: 0.97 };

// ---------- colour ----------
const hsl = (h: number, s: number, l: number, a: number) => `hsl(${Math.round(((h % 1) + 1) % 1 * 360)} ${Math.round(s * 100)}% ${Math.round(l * 100)}% / ${a})`;
function colourOf(n: GNode, a: number): string {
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
      return n.location === "local" ? `hsl(28 95% 66% / ${a})` : n.location === "remote" ? `hsl(276 80% 72% / ${a})` : `hsl(206 90% 74% / ${a})`;
    default:
      return `hsl(220 20% 80% / ${a})`;
  }
}

// ---------- layout ----------
interface P {
  x: number;
  y: number;
  a: number;
  r: number;
}
interface Region {
  label: string;
  a0: number;
  a1: number;
  /** Where its label goes: the empty gap before its first node */
  la: number;
}
interface Geo {
  w: number;
  h: number;
  cx: number;
  cy: number;
  /** Orbit scale: horizontal and vertical radius of the outer orbit (orbits are ellipses that fill the stage) */
  rx: number;
  ry: number;
  pos: Map<string, P>;
  regions: Region[];
}

const weightOf = (n: GNode) =>
  (n.metrics.tokens_in ?? 0) + (n.metrics.tokens_out ?? 0) || (n.metrics.calls ?? 0) * 1000 || (n.metrics.bytes_in ?? 0) + (n.metrics.bytes_out ?? 0) || (n.metrics.answers ?? 0);

function orbR(n: GNode, max: Map<GNodeKind, number>): number {
  const t = Math.sqrt(weightOf(n) / (max.get(n.kind) || 1));
  switch (n.kind) {
    case "agent":
    case "app":
      return 17;
    case "subagent":
      return 9;
    case "model":
      return 8 + 12 * t;
    case "tool":
      return 5 + 4 * t;
    case "device":
      return 15;
    default:
      return 7 + 8 * t;
  }
}

/** Infrastructure regions, clockwise from the right: this computer, your network, cloud, MCP servers. */
function regionsOf(nodes: GNode[]): { groups: [string, GNode[]][] } {
  const infra = nodes.filter((n) => RING_OF[n.kind] === "infra");
  const groups: [string, GNode[]][] = [
    ["This computer", infra.filter((n) => n.kind === "device" || (n.kind === "service" && n.location === "local"))],
    ["Your network", infra.filter((n) => n.kind === "service" && n.location === "remote")],
    ["Cloud", infra.filter((n) => n.kind === "service" && n.location === "cloud")],
    ["MCP servers", infra.filter((n) => n.kind === "mcp_server")],
  ];
  return { groups: groups.filter(([, v]) => v.length) };
}

/** `reserve`: pixels at the bottom kept clear (the replay timeline) */
function layout(g: Graph, w: number, h: number, prev: Map<Ring, Map<string, number>>, reserve = 0): Geo {
  // ellipses fill the stage; labels on the outer orbit need about 110 px beside it
  // (labels at the top and bottom of the outer orbit go below their node, so the sides need less)
  const hu = h - reserve;
  const rx = Math.max(120, w / 2 - 84), ry = Math.max(100, Math.min(hu / 2 - 48, rx * 1.4));
  const cx = w / 2, cy = hu / 2;
  const pos = new Map<string, P>();
  const max = new Map<GNodeKind, number>();
  for (const n of g.nodes) max.set(n.kind, Math.max(max.get(n.kind) ?? 0, weightOf(n)));
  const put = (n: GNode, a: number, ring: Ring) => {
    pos.set(n.id, { x: cx + Math.cos(a) * RING_R[ring] * rx, y: cy + Math.sin(a) * RING_R[ring] * ry, a, r: orbR(n, max) });
  };
  const byId = new Map(g.nodes.map((n) => [n.id, n]));
  const partnersAngle = (id: string) =>
    circMean(
      g.edges
        .filter((e) => e.relation !== "hosts" && (e.from === id || e.to === id))
        .map((e) => [pos.get(e.from === id ? e.to : e.from)?.a ?? NaN, Math.max(1, e.count)] as [number, number])
        .filter(([a]) => !Number.isNaN(a)),
    );

  // infrastructure first: fixed regions, so "this computer" is always on the right
  const { groups } = regionsOf(g.nodes);
  const regions: Region[] = [];
  const slots = groups.reduce((t, [, v]) => t + v.length + 0.8, 0);
  // centre the first region (this computer) where the stage is deepest: right on a wide stage,
  // bottom on a tall one, so chains toward it run where the orbits are furthest apart
  let a = (ry > rx * 1.15 ? Math.PI / 2 : 0) - (((groups[0]?.[1].length ?? 0) + 0.8) / slots) * Math.PI;
  for (const [label, v] of groups) {
    const span = ((v.length + 0.8) / slots) * TAU;
    regions.push({ label, a0: a + 0.04, a1: a + span - 0.04, la: a + (0.45 / (v.length + 0.8)) * span });
    v.sort((x, y) => (x.kind === y.kind ? weightOf(y) - weightOf(x) : x.kind === "device" ? -1 : 1));
    v.forEach((n, i) => put(n, a + ((i + 0.9) / (v.length + 0.8)) * span, "infra"));
    a += span;
  }
  // models near what serves them and who called them; actors and tools near their partners
  const ring = (r: Ring) => g.nodes.filter((n) => RING_OF[n.kind] === r).sort((x, y) => weightOf(y) - weightOf(x));
  // Each node keeps its angle from the last layout when that spot is still clear; otherwise the
  // clear spot (on screen, against every node already placed, labels included) nearest its partners.
  const place = (r: Ring) => {
    const old = prev.get(r) ?? new Map<string, number>();
    const next = new Map<string, number>();
    const at = (a: number) => [cx + Math.cos(a) * RING_R[r] * rx, cy + Math.sin(a) * RING_R[r] * ry] as const;
    const clear = (a: number, minPx: number) => {
      const [x, y] = at(a);
      let d = Math.hypot(cx - x, cy - y) - 22; // the eye
      for (const q of pos.values()) d = Math.min(d, Math.hypot(q.x - x, (q.y - y) * 2.2)); // labels sit below: keep more room vertically
      return d >= minPx ? d : -d;
    };
    for (const n of ring(r)) {
      const minPx = r === "tool" || r === "sub" ? 50 : 72;
      const want = old.get(n.id) ?? partnersAngle(n.id) ?? -Math.PI / 2;
      let best = want, bestScore = -Infinity;
      for (let k = 0; k < 96; k++) {
        const c = want + ((k % 2 ? 1 : -1) * Math.ceil(k / 2) * TAU) / 96;
        const room = clear(c, minPx);
        // any clear spot beats a crowded one; among clear spots the nearest to `want` wins
        const score = room > 0 ? 1000 - Math.abs(Math.ceil(k / 2)) : room;
        if (score > bestScore) (bestScore = score), (best = c);
      }
      next.set(n.id, best);
      put(n, best, r);
    }
    prev.set(r, next);
  };
  place("model");
  place("actor");
  place("tool");
  place("sub");
  return { w, h, cx, cy, rx, ry, pos, regions };
}

// ---------- drawing ----------
interface Draw {
  ctx: CanvasRenderingContext2D;
  G: Geo;
  byId: Map<string, GNode>;
  lighter: boolean;
}

function curve(G: Geo, p0: P, p1: P, bend: number) {
  const mx = (p0.x + p1.x) / 2, my = (p0.y + p1.y) / 2;
  // bend toward the centre for long hops, so threads flow around the eye like currents
  const vx = G.cx - mx, vy = G.cy - my;
  const d = Math.hypot(vx, vy) || 1;
  return { cx: mx + (vx / d) * bend, cy: my + (vy / d) * bend };
}

function strand(ctx: CanvasRenderingContext2D, p0: P, p1: P, c: { cx: number; cy: number }) {
  ctx.beginPath();
  ctx.moveTo(p0.x, p0.y);
  ctx.quadraticCurveTo(c.cx, c.cy, p1.x, p1.y);
  ctx.stroke();
}

function pointOn(p0: P, p1: P, c: { cx: number; cy: number }, t: number) {
  const u = 1 - t;
  return { x: u * u * p0.x + 2 * u * t * c.cx + t * t * p1.x, y: u * u * p0.y + 2 * u * t * c.cy + t * t * p1.y };
}

const edgeWeight = (e: GEdge) => e.tokens ?? (e.count ? e.count * 1000 : e.bytes ?? 1);

function drawField({ ctx, G, byId, lighter }: Draw, edges: GEdge[], focus: Set<string> | null, dpr: number) {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, G.w, G.h);
  ctx.lineWidth = 1;
  // orbits, and the outer regions as arcs
  for (const r of ["sub", "actor", "tool", "model"] as Ring[]) {
    ctx.strokeStyle = "rgba(160, 180, 230, 0.06)";
    ctx.setLineDash(r === "tool" || r === "sub" ? [2, 5] : []);
    ctx.beginPath();
    ctx.ellipse(G.cx, G.cy, RING_R[r] * G.rx, RING_R[r] * G.ry, 0, 0, TAU);
    ctx.stroke();
  }
  ctx.setLineDash([]);
  for (const reg of G.regions) {
    ctx.strokeStyle = "rgba(220, 200, 160, 0.16)";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.ellipse(G.cx, G.cy, RING_R.infra * G.rx + 26, RING_R.infra * G.ry + 26, 0, reg.a0, reg.a1);
    ctx.stroke();
  }
  ctx.lineWidth = 1;
  ctx.globalCompositeOperation = "lighter";
  // petals: each agent's share of tokens; hollow when part of its cost is unknown
  const agents = [...byId.values()].filter((n) => n.kind === "agent");
  const maxTok = Math.max(1, ...agents.map(weightOf));
  for (const n of agents) {
    const p = G.pos.get(n.id);
    if (!p) continue;
    const dim = focus && !focus.has(n.id) ? 0.15 : 1;
    const t = Math.sqrt(weightOf(n) / maxTok);
    const reach = Math.hypot(p.x - G.cx, p.y - G.cy);
    const r0 = 24, len = 16 + Math.max(0, reach - p.r - 44) * t, wdt = 8 + 12 * t;
    const ca = (p.x - G.cx) / (reach || 1), sa = (p.y - G.cy) / (reach || 1);
    const px = (r: number, s: number) => [G.cx + ca * r - sa * s, G.cy + sa * r + ca * s] as const;
    ctx.beginPath();
    ctx.moveTo(...px(r0, 0));
    ctx.quadraticCurveTo(...px(r0 + len * 0.5, wdt), ...px(r0 + len, 0));
    ctx.quadraticCurveTo(...px(r0 + len * 0.5, -wdt), ...px(r0, 0));
    if (unknownCost(n.metrics.cost)) {
      ctx.strokeStyle = colourOf(n, 0.55 * dim);
      ctx.setLineDash([2, 3]);
      ctx.stroke();
      ctx.setLineDash([]);
    } else {
      const gx = ctx.createLinearGradient(...px(r0, 0), ...px(r0 + len, 0));
      gx.addColorStop(0, colourOf(n, 0.05 * dim));
      gx.addColorStop(0.6, colourOf(n, 0.35 * dim));
      gx.addColorStop(1, colourOf(n, 0));
      ctx.fillStyle = gx;
      ctx.fill();
    }
    // verified outcomes: small stars beyond the agent
    const v = Math.min(6, n.metrics.verified ?? 0);
    for (let i = 0; i < v; i++) {
      // a short arc of stars just outside the agent, away from the eye
      const off = (i - (v - 1) / 2) * 11, d = p.r + 12;
      star(ctx, p.x + ca * d - sa * off, p.y + sa * d + ca * off, 4, `rgba(255, 214, 120, ${0.9 * dim})`);
    }
  }
  // threads
  const visible = edges.filter((e) => e.relation !== "hosts");
  const maxW = Math.max(1, ...visible.map(edgeWeight));
  for (const e of visible) {
    const a = byId.get(e.from), b = byId.get(e.to);
    const p0 = G.pos.get(e.from), p1 = G.pos.get(e.to);
    if (!a || !b || !p0 || !p1) continue;
    const lit = !focus || (focus.has(e.from) && focus.has(e.to));
    const share = Math.sqrt(edgeWeight(e) / maxW);
    const n = Math.round(lighter ? 1 + 4 * share : 3 + 18 * share);
    const alpha = Math.min(0.55, 0.16 + 0.3 * share) * (focus ? (lit ? 1.7 : 0.07) : 1);
    const R = mulberry(hashStr(e.from + ">" + e.to));
    const dist = Math.hypot(p1.x - p0.x, p1.y - p0.y);
    const grad = ctx.createLinearGradient(p0.x, p0.y, p1.x, p1.y);
    grad.addColorStop(0, colourOf(a, alpha));
    grad.addColorStop(1, colourOf(b, alpha * 0.85));
    ctx.strokeStyle = grad;
    ctx.setLineDash(DASH[e.evidence]);
    ctx.lineWidth = e.evidence === "observed" ? 1.2 : 1;
    for (let i = 0; i < n; i++) strand(ctx, p0, p1, curve(G, p0, p1, (R() - 0.3) * dist * 0.35));
  }
  ctx.setLineDash([]);
  // glows
  const max = new Map<GNodeKind, number>();
  for (const n of byId.values()) max.set(n.kind, Math.max(max.get(n.kind) ?? 0, weightOf(n)));
  for (const n of byId.values()) {
    const p = G.pos.get(n.id);
    if (!p) continue;
    const dim = focus && !focus.has(n.id) ? 0.2 : 1;
    const r = p.r * 1.9;
    const gl = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, r);
    gl.addColorStop(0, colourOf(n, 0.75 * dim));
    gl.addColorStop(0.35, colourOf(n, 0.3 * dim));
    gl.addColorStop(1, colourOf(n, 0));
    ctx.fillStyle = gl;
    ctx.beginPath();
    ctx.arc(p.x, p.y, r, 0, TAU);
    ctx.fill();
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

const unknownCost = (c: CostKind[]) => c.some((k) => k.billing !== "local" && k.unknown > 0);

/** GPU use ring on each device: the reading at `t` (replay) or the latest (live). Unknown = dashed. */
function drawDevices(ctx: CanvasRenderingContext2D, G: Geo, devices: GNode[], util: (id: string) => number | null) {
  for (const n of devices) {
    const p = G.pos.get(n.id);
    if (!p) continue;
    const u = util(n.id);
    const r = p.r + 5;
    ctx.lineWidth = 2;
    ctx.strokeStyle = "rgba(140, 230, 150, 0.22)";
    ctx.setLineDash(u === null ? [2, 4] : []);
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
  ctx.lineWidth = 1;
}

// ---------- replay ----------
const STEP_COLOUR: Record<Step["kind"], string> = {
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

function drawReplay(ctx: CanvasRenderingContext2D, G: Geo, rp: Replay, t: number, rate: number, dpr: number, gpuAt: (id: string) => number | null, devices: GNode[]) {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, G.w, G.h);
  const minShow = 500 * rate;
  ctx.globalCompositeOperation = "lighter";
  for (const s of rp.steps) {
    if (s.kind === "turn") continue;
    const end = Math.max(s.end_ms, s.start_ms + minShow);
    const done = t > end;
    if (t < s.start_ms) continue;
    // nodes a step touched keep a faint memory of it
    for (const id of s.nodes) {
      const p = G.pos.get(id);
      if (!p) continue;
      const g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, p.r * (done ? 2 : 2.6));
      g.addColorStop(0, done ? "rgba(255, 240, 200, 0.1)" : "rgba(255, 245, 220, 0.42)");
      g.addColorStop(1, "rgba(255, 240, 200, 0)");
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(p.x, p.y, p.r * (done ? 2 : 2.6), 0, TAU);
      ctx.fill();
    }
    if (done) continue;
    const f = Math.min(1, (t - s.start_ms) / Math.max(1, end - s.start_ms));
    for (const [a, b, ev] of chainOf(s, rp.graph.edges)) {
      const p0 = G.pos.get(a), p1 = G.pos.get(b);
      if (!p0 || !p1) continue;
      const c = curve(G, p0, p1, Math.hypot(p1.x - p0.x, p1.y - p0.y) * 0.08);
      ctx.strokeStyle = STEP_COLOUR[s.kind];
      ctx.lineWidth = 2;
      ctx.setLineDash(DASH[ev]);
      strand(ctx, p0, p1, c);
      ctx.setLineDash([]);
      // the pulse: out along the thread; a tool or model call returns in its second half
      const k = s.kind === "model_call" || s.kind === "tool" ? (f < 0.5 ? f * 2 : 2 - f * 2) : f;
      const q = pointOn(p0, p1, c, k);
      const g = ctx.createRadialGradient(q.x, q.y, 0, q.x, q.y, 9);
      g.addColorStop(0, "rgba(255, 255, 240, 0.95)");
      g.addColorStop(1, "rgba(255, 220, 160, 0)");
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(q.x, q.y, 9, 0, TAU);
      ctx.fill();
    }
    if (s.kind === "outcome") {
      const r = 40 + 120 * f;
      ctx.strokeStyle = s.ok ? `rgba(255, 214, 120, ${1 - f})` : `rgba(240, 90, 90, ${1 - f})`;
      ctx.lineWidth = 3;
      ctx.beginPath();
      ctx.arc(G.cx, G.cy, r, 0, TAU);
      ctx.stroke();
    }
  }
  ctx.globalCompositeOperation = "source-over";
  drawDevices(ctx, G, devices, gpuAt);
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

// ---------- component ----------
const fmtInt = (n: number | null | undefined) => (n === null || n === undefined ? "unknown" : n.toLocaleString());
const usd = (n: number) => (n < 0.01 && n > 0 ? "< $0.01" : `$${n.toFixed(2)}`);
function costLine(k: CostKind): string {
  if (k.billing === "local") return `${k.calls} on local models: no API charge`;
  const known = k.usd !== null ? usd(k.usd) : null;
  const unk = k.unknown ? `${k.unknown} unknown` : "";
  return `${k.label}: ${[known && `${known}${k.estimated ? " (estimated)" : ""}`, unk].filter(Boolean).join(", ") || "unknown"}`;
}

/** Nodes on the paths of `id` (both directions, without passing through places), or null. */
function pathsOf(id: string | null, edges: GEdge[]): Set<string> | null {
  if (!id) return null;
  const real = edges.filter((e) => e.relation !== "hosts");
  const walk = (fwd: boolean) => {
    const s = new Set([id]);
    let grow = true;
    while (grow) {
      grow = false;
      for (const e of real) {
        const [a, b] = fwd ? [e.from, e.to] : [e.to, e.from];
        if (s.has(a) && !s.has(b)) (s.add(b), (grow = true));
      }
    }
    return s;
  };
  return new Set([...walk(true), ...walk(false)]);
}

export default function BinduAI({ appName, switcher }: { appName: (id: string) => string; switcher: ReactNode }) {
  const nav = useNav();
  const shared = useFocus();
  // the shared focus decides the starting window: the smallest that covers its range
  const [windowSecs, setWindowSecs] = useState(() => {
    const from = shared.focus.range?.from ?? Date.now() - shared.focus.liveSpan;
    const need = (Date.now() - from) / 1000;
    return (WINDOWS.find((x) => x.secs >= need) ?? WINDOWS[WINDOWS.length - 1]).secs;
  });
  // an app in the shared focus starts focused (when it is in this graph; otherwise nothing is)
  const [focusId, setFocusId] = useState<string | null>(() => (shared.focus.app && !shared.focus.task ? `app:${shared.focus.app}` : null));
  const [hoverId, setHoverId] = useState<string | null>(null);
  const [table, setTable] = useState(false);
  const [lighter, setLighter] = useLighterDrawing();
  const { visible, motion } = useMotion();
  const [replay, setReplay] = useState<Replay | null>(null);
  const [replayError, setReplayError] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const [clock, setClock] = useState(0); // ms of task time shown
  const live = useLivePoll(() => aiGraph(windowSecs), [windowSecs], 3000, !replay);
  const graph: Graph | undefined = replay ? replay.graph : live.value;
  const stage = useRef<HTMLDivElement>(null);
  const { w, h } = useSize(stage);
  const field = useRef<HTMLCanvasElement>(null);
  const overlay = useRef<HTMLCanvasElement>(null);
  const eyeCanvas = useRef<HTMLCanvasElement>(null);
  const angles = useRef(new Map<Ring, Map<string, number>>());
  const watch = useMemo(() => budgetWatch(40), []);

  const nodes = useMemo(
    () => (graph?.nodes ?? []).filter((n) => n.kind !== "place").map((n) => (n.kind === "app" ? { ...n, label: appName(n.label) || n.label } : n)),
    [graph, appName],
  );
  const byId = useMemo(() => new Map(nodes.map((n) => [n.id, n])), [nodes]);
  const edges = useMemo(() => graph?.edges ?? [], [graph]);
  const G = useMemo(() => (graph && w && h ? layout({ ...graph, nodes }, w, h, angles.current, replay ? 132 : 0) : null), [graph, nodes, w, h, replay]);
  const devices = nodes.filter((n) => n.kind === "device");
  const lit = pathsOf(focusId ?? hoverId, edges);
  const litKey = lit ? [...lit].sort().join("|") : "";
  const liveUtil = (id: string) => {
    const f = byId.get(id)?.facts.find((x) => x.label === "Use");
    return f?.value ? parseFloat(f.value) : null;
  };

  // field
  useEffect(() => {
    const c = field.current;
    if (!G || !c || !visible || table) return;
    const dpr = canvasDpr();
    c.width = Math.round(G.w * dpr);
    c.height = Math.round(G.h * dpr);
    const ctx = c.getContext("2d");
    if (!ctx) return;
    const t0 = performance.now();
    drawField({ ctx, G, byId, lighter }, edges, lit, dpr);
    if (!replay) drawDevices(ctx, G, devices, liveUtil);
    watch(performance.now() - t0);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [G, litKey, lighter, visible, table, replay]);

  // replay clock: real time, compressed so a task plays in at most about 30 s
  const span = replay ? Math.max(1, replay.end_ms - replay.start_ms) : 1;
  const rate = Math.max(1, span / 30_000);
  useEffect(() => {
    if (!replay || !playing || !visible || !motion) return;
    let last = performance.now();
    return paced(33, (now) => {
      const dt = (now - last) * rate;
      last = now;
      let stop = false;
      setClock((c) => {
        const n = c + dt;
        if (n >= replay.end_ms + 1500 * rate) {
          stop = true;
          return replay.end_ms + 1500 * rate;
        }
        return n;
      });
      if (stop) setPlaying(false);
      return !stop;
    });
  }, [replay, playing, visible, motion, rate]);
  useEffect(() => {
    const c = overlay.current;
    if (!c || !G) return;
    const dpr = canvasDpr();
    if (c.width !== Math.round(G.w * dpr)) {
      c.width = Math.round(G.w * dpr);
      c.height = Math.round(G.h * dpr);
    }
    const ctx = c.getContext("2d");
    if (!ctx) return;
    if (!replay) {
      ctx.clearRect(0, 0, c.width, c.height);
      return;
    }
    drawReplay(ctx, G, replay, clock, rate, dpr, (id) => gpuReading(replay, id, clock), devices);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [clock, replay, G]);

  // eye: opens with recent activity (live) or with what is running (replay)
  const now = Date.now();
  const active = replay
    ? replay.steps.filter((s) => s.kind !== "turn" && s.kind !== "outcome" && clock >= s.start_ms && clock <= Math.max(s.end_ms, s.start_ms + 500 * rate))
    : [];
  const recent = nodes.filter((n) => (n.kind === "agent" || n.kind === "app") && n.last_unix_ms && now - n.last_unix_ms < 60_000).length;
  const open = replay ? (active.length ? 0.55 + 0.15 * Math.min(3, active.length) : 0.12) : Math.min(1, 0.06 + 0.25 * recent);
  const eyeSize = G ? Math.min(300, RING_R.actor * Math.min(G.rx, G.ry) * 1.5) : 220;
  useEffect(() => {
    const c = eyeCanvas.current;
    if (!c || !visible || table) return;
    const dpr = canvasDpr();
    c.width = Math.round(eyeSize * dpr);
    c.height = Math.round(eyeSize * dpr);
    const ctx = c.getContext("2d");
    if (!ctx) return;
    if (!motion || lighter) {
      drawEye(ctx, eyeSize, open, 0, lighter, dpr, false);
      return;
    }
    return paced(100, (t) => drawEye(ctx, eyeSize, open, t / 1000, false, dpr, false));
  }, [eyeSize, open, motion, lighter, visible, table]);

  const startReplay = async (id: string) => {
    setReplayError(null);
    try {
      const r = await aiReplay(id);
      angles.current = new Map();
      setFocusId(null);
      setReplay(r);
      setClock(r.start_ms);
      setPlaying(motion);
    } catch (e) {
      setReplayError(String(e));
    }
  };
  const autoReplayed = useRef(false);
  useEffect(() => {
    if (autoReplayed.current || !shared.focus.task) return;
    autoReplayed.current = true;
    void startReplay(shared.focus.task);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const openPulse = () => {
    // keep the moment: the replayed task, or the focused app
    if (replay) {
      const pad = Math.max(2_000, (replay.end_ms - replay.start_ms) * 0.06);
      shared.set({ task: replay.task.id, taskName: replay.task.name ?? undefined, app: replay.task.program ?? undefined, step: current?.id, range: { from: replay.start_ms - pad, to: Math.min(Date.now(), replay.end_ms + pad) } });
    } else if (focusNode?.kind === "app") shared.set({ app: focusNode.id.slice(4) });
    nav.push({ section: "pulse" });
  };
  const leaveReplay = () => {
    angles.current = new Map();
    setReplay(null);
    setPlaying(false);
  };
  const stepsShown = replay ? replay.steps.filter((s) => s.kind !== "turn") : [];
  const currentIdx = replay ? stepsShown.reduce((k, s, i) => (s.start_ms <= clock ? i : k), -1) : -1;
  const current = currentIdx >= 0 ? stepsShown[currentIdx] : null;
  const seekStep = (d: number) => {
    const i = Math.max(0, Math.min(stepsShown.length - 1, currentIdx + d));
    if (stepsShown[i]) setClock(stepsShown[i].start_ms + 1);
    setPlaying(false);
  };

  const onKey = (e: ReactKeyboardEvent) => {
    if (e.key === "Escape") {
      if (focusId) setFocusId(null);
      else if (replay) leaveReplay();
      else return;
      e.preventDefault();
      e.stopPropagation();
    } else if (replay && e.key === " ") {
      e.preventDefault();
      setPlaying((p) => !p);
    } else if (replay && e.key === "ArrowRight") seekStep(1);
    else if (replay && e.key === "ArrowLeft") seekStep(-1);
    else if (e.key.toLowerCase() === "t" && !e.ctrlKey && !e.altKey) setTable((v) => !v);
  };

  // labels: outer ring outward, others below; a label that would overprint a busier one waits for hover
  const hidden = new Set<string>();
  if (G) {
    type Box = [number, number, number, number];
    const taken: Box[] = [];
    const hit = (a: Box, b: Box) => a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    // agents and models first: they are what this view is about
    const pri = (n: GNode) => (n.kind === "agent" ? 2 : n.kind === "model" ? 1 : 0);
    for (const n of [...nodes].sort((a, b) => pri(b) - pri(a) || weightOf(b) - weightOf(a))) {
      const p = G.pos.get(n.id);
      if (!p) continue;
      const tw = Math.min(n.label.length * 6.6, 130) + 4;
      const outer = RING_OF[n.kind] === "infra" && Math.abs(Math.cos(p.a)) >= 0.45;
      const box: Box = outer
        ? Math.cos(p.a) >= 0
          ? [p.x + p.r + 6, p.y - 14, p.x + p.r + 6 + tw, p.y + 14]
          : [p.x - p.r - 6 - tw, p.y - 14, p.x - p.r - 6, p.y + 14]
        : [p.x - tw / 2, p.y + p.r + 2, p.x + tw / 2, p.y + p.r + 30];
      if (taken.some((b) => hit(b, box))) hidden.add(n.id);
      else taken.push(box);
    }
  }

  const focusNode = byId.get(focusId ?? hoverId ?? "");
  const partners = focusNode ? edges.filter((e) => e.relation !== "hosts" && (e.from === focusNode.id || e.to === focusNode.id)) : [];
  const label = (id: string) => byId.get(id)?.label ?? id.replace(/^[a-z_]+:/, "");
  const calls = nodes.filter((n) => n.kind === "agent").reduce((t, n) => t + (n.metrics.calls ?? 0), 0);
  const tokIn = nodes.filter((n) => n.kind === "agent").reduce((t, n) => t + (n.metrics.tokens_in ?? 0), 0);
  const tokOut = nodes.filter((n) => n.kind === "agent").reduce((t, n) => t + (n.metrics.tokens_out ?? 0), 0);
  const costs = mergeCosts(nodes.filter((n) => n.kind === "agent").flatMap((n) => n.metrics.cost));
  const win = WINDOWS.find((x) => x.secs === windowSecs)!;
  const t0 = replay?.start_ms ?? 0;
  const secs = (ms: number) => `${((ms - t0) / 1000).toFixed(1)} s`;

  return (
    <div className="bindu bindu-ai" onKeyDown={onKey}>
      <div className="bindu-stage" ref={stage} onClick={(e) => e.target === e.currentTarget && setFocusId(null)}>
        {!table && (
          <>
            <canvas ref={field} className="bindu-field on" aria-hidden="true" />
            <canvas ref={overlay} className="bindu-field on" aria-hidden="true" />
            {G && (
              <canvas ref={eyeCanvas} className="bindu-eye" aria-hidden="true" style={{ width: eyeSize, height: eyeSize, left: G.cx - eyeSize / 2, top: G.cy - eyeSize / 2 }} />
            )}
            {G &&
              G.regions.map((r) => {
                const a = r.la;
                return (
                  <span key={r.label} className="ai-region" style={{ left: G.cx + Math.cos(a) * (RING_R.infra * G.rx + 42), top: Math.min(G.h - 52, Math.max(14, G.cy + Math.sin(a) * (RING_R.infra * G.ry + 40))) }} aria-hidden="true">
                    {r.label}
                  </span>
                );
              })}
            {G &&
              nodes.map((n) => {
                const p = G.pos.get(n.id);
                if (!p) return null;
                const outer = RING_OF[n.kind] === "infra" && Math.abs(Math.cos(p.a)) >= 0.45;
                const side = outer ? (Math.cos(p.a) >= 0 ? "right" : "left") : "below";
                const dim = lit && !lit.has(n.id);
                return (
                  <button
                    key={n.id}
                    type="button"
                    className={`bindu-node ai-node ${n.kind} ${side}${hidden.has(n.id) ? " crowded" : ""}${dim ? " dim" : ""}${focusId === n.id ? " focused" : ""}`}
                    style={{ left: p.x, top: p.y, ["--r" as string]: `${p.r}px`, ["--c" as string]: colourOf(n, 1) }}
                    aria-pressed={focusId === n.id}
                    aria-label={`${KIND_WORD[n.kind]} ${n.label}${n.metrics.calls !== null ? `, ${n.metrics.calls} calls` : ""}`}
                    onMouseEnter={() => setHoverId(n.id)}
                    onMouseLeave={() => setHoverId(null)}
                    onFocus={() => setHoverId(n.id)}
                    onBlur={() => setHoverId(null)}
                    onClick={() => setFocusId((f) => (f === n.id ? null : n.id))}
                  >
                    <span className="bindu-orb" aria-hidden="true">
                      {(n.kind === "agent" || n.kind === "app" || n.kind === "device") && <span className="ai-glyph">{glyph(n)}</span>}
                    </span>
                    <span className="bindu-label" aria-hidden="true">
                      <span className="bindu-name">{n.label}</span>
                      <span className="bindu-bytes">{subline(n)}</span>
                    </span>
                  </button>
                );
              })}
            {graph && nodes.length === 0 && (
              <p className="bindu-quiet" role="status">
                No AI activity in the last {win.label}.
              </p>
            )}
            {live.error && !graph && (
              <p className="bindu-quiet" role="status">
                {live.error}
              </p>
            )}
          </>
        )}
        {table && (
          <div className="bindu-table">
            <h2 className="list-title">Relationships</h2>
            <RelTable edges={edges} label={label} />
          </div>
        )}
        {replay && (
          <Timeline
            rp={replay}
            clock={clock}
            playing={playing}
            motion={motion}
            onSeek={(t) => (setClock(t), setPlaying(false))}
            onPlay={() => {
              if (clock >= replay.end_ms) setClock(replay.start_ms);
              setPlaying((p) => !p);
            }}
            onStep={seekStep}
            rate={rate}
          />
        )}
        {!replay && <p className="bindu-note">Threads are real relationships; their texture says how each is known</p>}
      </div>

      <aside className="bindu-panel" aria-label="Bindu AI">
        <p className="caps">Trinetra · Bindu</p>
        {switcher}
        {replay ? (
          <section className="ai-replay-panel" aria-live="polite">
            <h1 tabIndex={-1}>Replay</h1>
            <p className="bindu-focus-name">{replay.task.name ?? replay.task.id}</p>
            <p className="mono subtle">
              {replay.task.agent ?? "agent"} · {((replay.end_ms - replay.start_ms) / 1000).toFixed(1)} s · {replay.task.model_calls} model calls
            </p>
            <p className={replay.task.verdict.value?.startsWith("VERIFIED") ? "ai-verdict ok" : replay.task.verdict.value ? "ai-verdict bad" : "ai-verdict"}>
              {replay.task.verdict.value ?? "No independent check"}
              <span className="subtle"> · {EVIDENCE_WORD[replay.task.verdict.evidence]}</span>
            </p>
            <p className="subtle">Accepted by you: {replay.task.accepted === null ? "pending" : replay.task.accepted ? "yes" : "no"}</p>
            {current ? (
              <div className="ai-step">
                <p className="caps">
                  Step {currentIdx + 1} of {stepsShown.length} · {secs(current.start_ms)}
                </p>
                <p className="bindu-focus-name">{stepTitle(current)}</p>
                <p className="mono subtle">{stepDetail(current)}</p>
              </div>
            ) : (
              <p className="subtle">Press play, or step with ← →.</p>
            )}
            <p className="subtle ai-small">GPU: {replay.gpu_basis}</p>
            <div className="bindu-actions">
              <button type="button" className="link" onClick={leaveReplay}>
                Leave replay <kbd>Esc</kbd>
              </button>
              <button type="button" className="link" onClick={openPulse}>
                Open in Pulse
              </button>
              <button type="button" className="link" onClick={() => nav.go("ai")}>
                Open the AI details
              </button>
            </div>
          </section>
        ) : (
          <>
            <h1 tabIndex={-1}>{open > 0.3 ? "Working" : "Quiet"}</h1>
            <div className="segmented" role="radiogroup" aria-label="Time window">
              {WINDOWS.map((x) => (
                <button key={x.secs} type="button" role="radio" aria-checked={windowSecs === x.secs} onClick={() => setWindowSecs(x.secs)}>
                  {x.label}
                </button>
              ))}
            </div>
            <p className="bindu-total">{calls.toLocaleString()}</p>
            <p className="subtle">model calls reported by agents</p>
            {calls > 0 && (
              <p className="mono subtle">
                {tokIn.toLocaleString()} tokens in · {tokOut.toLocaleString()} out (reported)
              </p>
            )}
            {costs.map((c) => (
              <p key={c.billing} className="mono subtle ai-small">
                {costLine(c)}
              </p>
            ))}
          </>
        )}

        {focusNode && (
          <section className="bindu-readout" aria-live="polite">
            <p className="caps">
              {focusId ? "Focused" : "Pointing at"} {KIND_WORD[focusNode.kind].toLowerCase()}
            </p>
            <p className="bindu-focus-name">{focusNode.label}</p>
            <NodeFacts n={focusNode} />
            <ul className="bindu-partners">
              {partners.slice(0, 8).map((e) => {
                const out = e.from === focusNode.id;
                return (
                  <li key={e.from + e.to + e.relation} title={e.basis}>
                    <span>
                      {out ? RELATION_WORD[e.relation] : `← ${RELATION_WORD[e.relation]}`} {label(out ? e.to : e.from)}
                    </span>
                    <span className="mono subtle">{e.evidence}</span>
                  </li>
                );
              })}
            </ul>
            <div className="bindu-actions">
              {focusNode.kind === "app" && (
                <>
                  <button type="button" className="link" onClick={() => nav.openApp(focusNode.id.slice(4))}>
                    Open the app
                  </button>
                  <button type="button" className="link" onClick={() => nav.filterRiver({ app: focusNode.id.slice(4) })}>
                    Show in River
                  </button>
                  <button type="button" className="link" onClick={openPulse}>
                    Show in Pulse
                  </button>
                </>
              )}
              {focusNode.kind !== "app" && (
                <button type="button" className="link" onClick={() => nav.go("ai")}>
                  Open the AI details
                </button>
              )}
            </div>
          </section>
        )}

        {!replay && graph && graph.tasks.length > 0 && (
          <section className="ai-tasks">
            <p className="caps">Agent tasks</p>
            <ul>
              {graph.tasks.slice(0, 6).map((t) => (
                <li key={t.id}>
                  <span className={t.verdict.value?.startsWith("VERIFIED") ? "ai-dot ok" : t.verdict.value ? "ai-dot bad" : "ai-dot"} aria-hidden="true" />
                  <span className="ai-task-name" title={t.verdict.value ?? "no independent check"}>
                    <span className="subtle mono">
                      {new Date(t.start_unix_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                      {t.end_unix_ms ? ` · ${Math.round((t.end_unix_ms - t.start_unix_ms) / 1000)} s` : " · running"}
                    </span>{" "}
                    {t.name ?? t.id}
                  </span>
                  <button type="button" className="link" onClick={() => startReplay(t.id)}>
                    Replay
                  </button>
                </li>
              ))}
            </ul>
            {replayError && <p className="error ai-small">{replayError}</p>}
          </section>
        )}

        <dl className="bindu-legend">
          <dt>Orbits</dt>
          <dd>Subagents · agents and apps · tools · models · where it ran (this computer, your network, cloud) and GPUs</dd>
          <dt>Threads</dt>
          <dd>
            <Texture ev="observed" /> observed here <Texture ev="reported" /> reported by the AI software <Texture ev="inferred" /> inferred from timing
          </dd>
          <dt>Petals</dt>
          <dd>An agent's share of tokens. Dotted outline: part of its cost is unknown. Stars: tasks that passed an independent check.</dd>
          <dt>GPU rings</dt>
          <dd>Whole-device use. A GPU is linked only to a process seen using it.</dd>
        </dl>
        {graph && graph.unavailable.length > 0 && (
          <details className="ai-unavailable">
            <summary>Not known here ({graph.unavailable.length})</summary>
            <ul>
              {graph.unavailable.map((u) => (
                <li key={u}>{u}</li>
              ))}
            </ul>
          </details>
        )}
        <div className="bindu-tools">
          <button type="button" className="link" onClick={() => setTable((v) => !v)} aria-pressed={table}>
            {table ? "Show the constellation" : "Show as a table"} <kbd>T</kbd>
          </button>
          <label className="check">
            <input type="checkbox" checked={lighter} onChange={(e) => setLighter(e.target.checked)} /> Lighter drawing
          </label>
        </div>
      </aside>
    </div>
  );
}

function mergeCosts(list: CostKind[]): CostKind[] {
  const m = new Map<string, CostKind>();
  for (const c of list) {
    const x = m.get(c.billing);
    if (!x) m.set(c.billing, { ...c, details: [] });
    else {
      x.calls += c.calls;
      x.unknown += c.unknown;
      x.usd = x.usd === null ? c.usd : c.usd === null ? x.usd : x.usd + c.usd;
      x.estimated ||= c.estimated;
    }
  }
  return [...m.values()];
}

function glyph(n: GNode): string {
  if (n.kind === "device") return "▦";
  if (n.kind === "agent") return "✦";
  return n.label.slice(0, 1).toUpperCase();
}

function subline(n: GNode): string {
  const m = n.metrics;
  if (n.kind === "model" || n.kind === "agent" || n.kind === "subagent") {
    const t = (m.tokens_in ?? 0) + (m.tokens_out ?? 0);
    return m.calls ? `${m.calls} calls · ${compact(t)} tok` : "";
  }
  if (n.kind === "tool" || n.kind === "mcp_server") return m.calls ? `${m.calls}× ${m.failed ? `· ${m.failed} failed` : ""}` : "";
  if (n.kind === "device") return n.facts.find((f) => f.label === "Use")?.value ?? "use unknown";
  if (m.answers) return `${m.answers} answers`;
  if (m.bytes_in !== null || m.bytes_out !== null) return formatBytes((m.bytes_in ?? 0) + (m.bytes_out ?? 0));
  return "";
}

const compact = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : `${n}`);

function NodeFacts({ n }: { n: GNode }) {
  const m = n.metrics;
  const rows: [string, string][] = [];
  if (m.calls !== null) rows.push(["Calls", `${m.calls}${m.failed ? ` (${m.failed} failed)` : ""}`]);
  if (m.tokens_in !== null) rows.push(["Tokens", `${fmtInt(m.tokens_in)} in · ${fmtInt(m.tokens_out)} out (reported)`]);
  for (const c of m.cost) rows.push(["Cost", costLine(c)]);
  if (m.busy_ms !== null) rows.push(["Time in calls", `${(m.busy_ms / 1000).toFixed(1)} s (reported)`]);
  if (m.answers !== null) rows.push(["Network answers", `${m.answers} (inferred from packet timing)`]);
  if (m.bytes_in !== null) rows.push(["Traffic", `${formatBytes(m.bytes_in ?? 0)} in · ${formatBytes(m.bytes_out ?? 0)} out (observed)`]);
  if (m.tasks !== null) rows.push(["Tasks", `${m.tasks}, ${m.verified ?? 0} passed an independent check`]);
  return (
    <dl className="ai-facts">
      {rows.map(([k, v], i) => (
        <div key={k + i}>
          <dt>{k}</dt>
          <dd>{v}</dd>
        </div>
      ))}
      {n.facts.map((f) => (
        <div key={f.label} title={f.basis}>
          <dt>{f.label}</dt>
          <dd>
            {f.value ?? "unknown"} <span className="subtle">({f.value === null ? f.basis : EVIDENCE_WORD[f.evidence]})</span>
          </dd>
        </div>
      ))}
    </dl>
  );
}

function stepTitle(s: Step): string {
  switch (s.kind) {
    case "model_call":
      return `Asks ${s.label}`;
    case "tool":
      return `Runs tool ${s.label}`;
    case "waiting":
      return s.label;
    case "answer":
      return s.label;
    case "outcome":
      return s.ok ? "Outcome: passed the independent check" : "Outcome: did not pass";
    default:
      return s.label;
  }
}

function stepDetail(s: Step): string {
  const d = `${Math.max(0, s.end_ms - s.start_ms).toLocaleString()} ms`;
  if (s.kind === "model_call") {
    const cost = s.cost_basis?.startsWith("local") ? "local model, no API charge" : s.cost_usd !== null ? usd(s.cost_usd) : "cost unknown";
    return `${d} · ${fmtInt(s.tokens_in)} in · ${fmtInt(s.tokens_out)} out · ${cost} · reported${s.ok === false ? " · failed" : ""}`;
  }
  if (s.kind === "answer") return `${d} · inferred from packet timing on this computer`;
  if (s.kind === "outcome") return `${s.label} · ${EVIDENCE_WORD[s.evidence]}`;
  return `${d} · ${EVIDENCE_WORD[s.evidence]}${s.ok === false ? " · failed" : ""}`;
}

function Texture({ ev }: { ev: Evidence }) {
  return (
    <svg className="ai-texture" width="26" height="6" aria-hidden="true">
      <line x1="1" y1="3" x2="25" y2="3" strokeDasharray={DASH[ev].join(" ")} />
    </svg>
  );
}

function Timeline(props: { rp: Replay; clock: number; playing: boolean; motion: boolean; rate: number; onSeek: (t: number) => void; onPlay: () => void; onStep: (d: number) => void }) {
  const { rp, clock } = props;
  const span = Math.max(1, rp.end_ms - rp.start_ms);
  const x = (t: number) => `${Math.max(0, Math.min(100, ((t - rp.start_ms) / span) * 100))}%`;
  const util = rp.gpu.filter((p) => p.util_pct !== null && p.t_ms >= rp.start_ms - 2000 && p.t_ms <= rp.end_ms + 2000);
  const byDev = new Map<string, typeof util>();
  for (const p of util) byDev.set(p.name, [...(byDev.get(p.name) ?? []), p]);
  const track = useRef<HTMLDivElement>(null);
  return (
    <div className="ai-timeline" aria-label="Task replay">
      <div className="ai-tl-controls">
        <button type="button" className="link" onClick={() => props.onStep(-1)} aria-label="Previous step">
          ◂
        </button>
        <button type="button" className="ai-play" onClick={props.onPlay} aria-label={props.playing ? "Pause" : "Play"} disabled={!props.motion && !props.playing}>
          {props.playing ? "❚❚" : "▶"}
        </button>
        <button type="button" className="link" onClick={() => props.onStep(1)} aria-label="Next step">
          ▸
        </button>
        <span className="mono subtle">
          {((Math.min(clock, rp.end_ms) - rp.start_ms) / 1000).toFixed(1)} / {(span / 1000).toFixed(1)} s{props.rate > 1 ? ` · ×${props.rate.toFixed(0)}` : ""}
        </span>
      </div>
      <div
        className="ai-tl-track"
        ref={track}
        onClick={(e) => {
          const r = track.current?.getBoundingClientRect();
          if (r) props.onSeek(rp.start_ms + ((e.clientX - r.left) / r.width) * span);
        }}
      >
        {[...byDev.entries()].map(([name, pts]) => (
          <svg key={name} className="ai-tl-gpu" viewBox="0 0 100 20" preserveAspectRatio="none" aria-label={`${name} use, whole device`}>
            <polyline
              points={pts.map((p) => `${((p.t_ms - rp.start_ms) / span) * 100},${20 - ((p.util_pct ?? 0) / 100) * 18}`).join(" ")}
              fill="none"
              vectorEffect="non-scaling-stroke"
            />
          </svg>
        ))}
        {rp.steps
          .filter((s) => s.kind !== "turn")
          .map((s) => (
            <span
              key={s.id + s.start_ms}
              className={`ai-tl-step ${s.kind}${s.ok === false ? " failed" : ""}`}
              style={{ left: x(s.start_ms), width: `max(3px, calc(${x(s.end_ms)} - ${x(s.start_ms)}))`, background: STEP_COLOUR[s.kind] }}
              title={`${stepTitle(s)} · ${stepDetail(s)}`}
            />
          ))}
        <span className="ai-tl-head" style={{ left: x(clock) }} />
      </div>
      <p className="ai-tl-legend subtle">
        <span style={{ color: STEP_COLOUR.model_call }}>■</span> model call <span style={{ color: STEP_COLOUR.tool }}>■</span> tool{" "}
        <span style={{ color: STEP_COLOUR.answer }}>■</span> network answer (inferred) <span style={{ color: STEP_COLOUR.waiting }}>■</span> permission · line: GPU use
      </p>
    </div>
  );
}

function RelTable({ edges, label }: { edges: GEdge[]; label: (id: string) => string }) {
  const rows = edges.filter((e) => e.relation !== "hosts");
  if (!rows.length) return <p className="subtle">Nothing in this window.</p>;
  return (
    <table className="data-table">
      <thead>
        <tr>
          <th scope="col">From</th>
          <th scope="col">Relation</th>
          <th scope="col">To</th>
          <th scope="col" className="num">Count</th>
          <th scope="col" className="num">Tokens</th>
          <th scope="col">How it is known</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((e) => (
          <tr key={e.from + e.to + e.relation}>
            <td>{label(e.from)}</td>
            <td>{RELATION_WORD[e.relation]}</td>
            <td>{label(e.to)}</td>
            <td className="num">{e.count || ""}</td>
            <td className="num">{e.tokens?.toLocaleString() ?? ""}</td>
            <td>
              {EVIDENCE_WORD[e.evidence]}: {e.basis}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
