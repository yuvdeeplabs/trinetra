// Bindu, AI mode: the same eye and light as network Bindu, for the AI on and around this computer.
// A ring is where something runs: this computer at the centre, its apps and agents, its models,
// engines, GPUs and tools, then across its edge the cloud and your network. What runs at a place
// that isn't known sits on the edge itself. Placement is in aiLayout.ts, light in aiDraw.ts.
//
// A thread is a relationship in the engine's AI graph and nothing else; its texture says how it is
// known. What isn't known is written as not reported, never as zero. A task can be replayed.
//
// Rendering follows Bindu: the field is drawn once per data change. A second canvas moves light
// along the relationships active in the last minute (20 fps at most), or plays a replay; with
// nothing active, hidden, reduced motion or lighter drawing, nothing animates.
import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { formatBytes } from "../api";
import { useNav } from "../nav";
import { useFocus } from "../focus";
import { useLivePoll } from "../glance/live";
import { aiGraph, aiReplay, type CostKind, type Evidence, type GEdge, type GNode, type GNodeKind, type Graph, type Replay, type Step } from "../ai/aiApi";
import { budgetWatch, canvasDpr, paced, useLighterDrawing, useMotion } from "../cosmos/perf";
import { drawEye, useClearedElsewhere, usePast, useSize } from "./Bindu";
import { binduAiPast } from "../v2/api";
import { fmtRange, fmtTime } from "../v2/parts/fmt";
import EvidenceLinks from "../ui/EvidenceLinks";
import { colourOf, DASH, drawDevices, drawField, drawPulses, drawReplay, levelOf, pulsesOf, STEP_COLOUR, unknownCost, type Scene } from "./aiDraw";
import { EYE_HALF, eyeSizeOf, fold, layout, placeModels, REGION_NAME, regionOf, type ANode, type Places } from "./aiLayout";
import "./ai.css";

const WINDOWS = [
  { secs: 900, label: "15 min", words: "last 15 minutes" },
  { secs: 3600, label: "1 hour", words: "last hour" },
  { secs: 86400, label: "24 hours", words: "last 24 hours" },
];
const EVIDENCE_WORD: Record<Evidence, string> = {
  observed: "observed here",
  reported: "reported by the AI software",
  inferred: "inferred",
  estimated: "estimated",
  unknown: "unknown",
};
const EVIDENCE_HELP: Record<Evidence, string> = {
  observed: "Seen on this computer: traffic, processes, GPU counters",
  reported: "Stated by the AI software in its telemetry",
  inferred: "Worked out from timing or ports, not seen directly",
  estimated: "Calculated from other figures",
  unknown: "Not reported and not observable here; never counted as zero",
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
const PASSIVE_WORD: Record<string, string> = {
  reaches: "reached by",
  runs_as: "run by",
  spawns: "started by",
  calls: "called by",
  uses: "used by",
  provided_by: "provides",
  served_by: "serves",
  runs_on: "ran",
};

// ---------- component ----------
const fmtInt = (n: number | null | undefined) => (n === null || n === undefined ? "unknown" : n.toLocaleString());
const usd = (n: number) => (n < 0.01 && n > 0 ? "< $0.01" : `$${n.toFixed(2)}`);
function costLine(k: CostKind): string {
  if (k.billing === "local") return `${k.calls} on local models: no API charge`;
  const known = k.usd !== null ? usd(k.usd) : null;
  const unk = k.unknown ? `${k.unknown} unknown` : "";
  return `${k.label}: ${[known && `${known}${k.estimated ? " (estimated)" : ""}`, unk].filter(Boolean).join(", ") || "unknown"}`;
}

const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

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
  const [focusId, setFocusRaw] = useState<string | null>(() => (shared.focus.app && !shared.focus.task ? `app:${shared.focus.app}` : null));
  const setFocusId = (next: string | null | ((x: string | null) => string | null)) => {
    const id = typeof next === "function" ? next(focusId) : next;
    setFocusRaw(id);
    if (id?.startsWith("app:")) shared.set({ app: id.slice(4) });
    else if (focusId?.startsWith("app:")) shared.set({ app: undefined });
  };
  useClearedElsewhere(() => setFocusRaw((x) => (x?.startsWith("app:") ? null : x)));
  const [hoverId, setHoverId] = useState<string | null>(null);
  const [table, setTable] = useState(false);
  const [lighter, setLighter] = useLighterDrawing();
  const { visible, motion } = useMotion();
  const [replay, setReplay] = useState<Replay | null>(null);
  const [replayError, setReplayError] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const [clock, setClock] = useState(0); // ms of task time shown
  // the period that ends at the replayed moment, or the selected one
  const past = usePast(windowSecs);
  const live = useLivePoll(() => (past ? binduAiPast(past.from, past.to) : aiGraph(windowSecs)), [windowSecs, past?.from, past?.to], past ? 3_600_000 : 3000, !replay);
  const graph: Graph | undefined = replay ? replay.graph : live.value;
  const stage = useRef<HTMLDivElement>(null);
  const { w, h } = useSize(stage);
  const field = useRef<HTMLCanvasElement>(null);
  const overlay = useRef<HTMLCanvasElement>(null);
  const eyeCanvas = useRef<HTMLCanvasElement>(null);
  const angles = useRef<{ at: Places; size: string }>({ at: new Map(), size: "" });
  const watch = useMemo(() => budgetWatch(40), []);

  const nodes = useMemo(
    () => placeModels(graph?.nodes ?? [], graph?.edges ?? []).filter((n) => n.kind !== "place").map((n) => (n.kind === "app" ? { ...n, label: appName(n.label) || n.label } : n)),
    [graph, appName],
  );
  const edges = useMemo(() => graph?.edges ?? [], [graph]);
  // what the stage shows: the busiest of each kind, the rest folded, as far as the stage has room
  const room = w && h ? Math.max(0.6, Math.min(1.5, ((w * h) / 840_000) ** 0.8)) : 1;
  const shown = useMemo(() => fold(nodes, edges, room, focusId), [nodes, edges, room, focusId]);
  const byId = useMemo(() => new Map<string, GNode | ANode>([...nodes, ...shown.nodes].map((n) => [n.id, n])), [nodes, shown]);
  const evidence = useMemo(() => {
    const on = new Set<Evidence>(shown.edges.map((e) => e.evidence));
    if (nodes.some((n) => n.kind === "device" && useOf(n) === null)) on.add("unknown");
    return (Object.keys(DASH) as Evidence[]).filter((e) => on.has(e));
  }, [shown, nodes]);
  const G = useMemo(() => {
    if (!graph || !w || !h) return null;
    const size = `${Math.round(w / 40)}x${Math.round(h / 40)}`;
    if (angles.current.size !== size) angles.current = { at: new Map(), size };
    return layout(shown.nodes, shown.edges, w, h, subline, angles.current.at, { bottom: replay ? 132 : 0, legend: 24 + evidence.length * 92 });
  }, [graph, shown, w, h, replay, evidence]);
  const devices = shown.nodes.filter((n) => n.kind === "device");
  const onStage = (id: string | null) => (id && G?.pos.has(id) ? id : null);
  const lit = pathsOf(onStage(focusId) ?? onStage(hoverId), shown.edges);
  const litKey = lit ? [...lit].sort().join("|") : "";
  const liveUtil = (id: string) => useOf(byId.get(id));
  // how lately each light was active, and the relationships whose two ends were both active in
  // the last minute (the graph dates lights, not relationships)
  const life = useMemo(() => {
    const at = graph ? graph.generated_unix * 1000 : 0;
    const last = new Map(shown.nodes.map((n) => [n.id, n.kind === "device" ? null : n.last_unix_ms]));
    const latest = (id: string, t: number | null | undefined) => t && last.set(id, Math.max(last.get(id) ?? 0, t));
    // an agent's own time covers only its model calls; its tools' times count too
    for (const e of shown.edges) if (e.relation === "uses") latest(e.from, last.get(e.to));
    // a GPU is always being sampled: it is as active as the AI seen on it
    for (const e of shown.edges) if (e.relation === "runs_on") latest(e.to, last.get(e.from));
    const level = new Map(shown.nodes.map((n) => [n.id, replay ? 0.5 : n.kind === "device" ? Math.max(levelOf(last.get(n.id) ?? null, at), Math.min(0.7, (useOf(n) ?? 0) / 50)) : levelOf(last.get(n.id) ?? null, at)]));
    const now = (id: string) => at - (last.get(id) ?? 0) < 60_000;
    return { level, active: new Set(replay ? [] : shown.edges.filter((e) => now(e.from) && now(e.to))), recent: shown.nodes.filter((n) => (n.kind === "agent" || n.kind === "app") && now(n.id)).length };
  }, [shown, graph, replay]);
  const scene: Scene | null = G && { G, nodes: shown.nodes, edges: shown.edges, level: life.level, active: life.active, focus: lit, lighter, dpr: canvasDpr() };

  // field
  useEffect(() => {
    const c = field.current;
    if (!G || !scene || !c || !visible || table) return;
    const dpr = scene.dpr;
    c.width = Math.round(G.w * dpr);
    c.height = Math.round(G.h * dpr);
    const ctx = c.getContext("2d");
    if (!ctx) return;
    const t0 = performance.now();
    drawField(ctx, scene);
    if (!replay) drawDevices(ctx, G, devices, liveUtil, lit);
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
    if (!c || !G || !scene || !visible || table) return;
    const dpr = scene.dpr;
    if (c.width !== Math.round(G.w * dpr) || c.height !== Math.round(G.h * dpr)) {
      c.width = Math.round(G.w * dpr);
      c.height = Math.round(G.h * dpr);
    }
    const ctx = c.getContext("2d");
    if (!ctx) return;
    if (replay) {
      drawReplay(ctx, G, replay, shown.alias, clock, rate, dpr, devices);
      return;
    }
    const pulses = motion && !lighter ? pulsesOf(scene) : [];
    drawPulses(ctx, G, pulses, performance.now(), dpr);
    if (pulses.length) return paced(50, (t) => drawPulses(ctx, G, pulses, t, dpr));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [clock, replay, G, litKey, lighter, motion, visible, table]);

  // eye: opens with recent activity (live) or with what is running (replay)
  const active = replay
    ? replay.steps.filter((s) => s.kind !== "turn" && s.kind !== "outcome" && clock >= s.start_ms && clock <= Math.max(s.end_ms, s.start_ms + 500 * rate))
    : [];
  const open = replay ? (active.length ? 0.55 + 0.15 * Math.min(3, active.length) : 0.12) : life.recent ? Math.min(1, 0.2 + 0.25 * life.recent) : 0.06;
  const eyeSize = G ? eyeSizeOf(G.orbits.get(0)!) : 220;
  const still = !motion || lighter || (!replay && life.recent === 0);
  useEffect(() => {
    const c = eyeCanvas.current;
    if (!c || !visible || table) return;
    const dpr = canvasDpr();
    c.width = Math.round(eyeSize * dpr);
    c.height = Math.round(eyeSize * dpr);
    const ctx = c.getContext("2d");
    if (!ctx) return;
    if (still) {
      drawEye(ctx, eyeSize, open, 0, lighter, dpr, false);
      return;
    }
    return paced(100, (t) => drawEye(ctx, eyeSize, open, t / 1000, false, dpr, false));
  }, [eyeSize, open, still, lighter, visible, table]);

  const startReplay = async (id: string) => {
    setReplayError(null);
    try {
      const r = await aiReplay(id);
      angles.current = { at: new Map(), size: "" };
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
    angles.current = { at: new Map(), size: "" };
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

  const focusNode = byId.get(focusId ?? hoverId ?? "");
  const members = focusNode && "members" in focusNode ? focusNode.members : [];
  const partners = focusNode ? (members.length ? shown.edges : edges).filter((e) => e.relation !== "hosts" && (e.from === focusNode.id || e.to === focusNode.id)) : [];
  const label = (id: string) => byId.get(id)?.label ?? id.replace(/^[a-z_]+:/, "");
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
            {G && (
              <span className="ai-here" style={{ left: G.cx, top: G.cy + eyeSize * EYE_HALF + 13 }}>
                This computer
              </span>
            )}
            {G?.regions.map((r) => (
              <span key={r.id} className={`ai-region ${r.id}`} style={{ left: r.x, top: r.y }} aria-hidden="true">
                {REGION_NAME[r.id]}
              </span>
            ))}
            {G &&
              shown.nodes.map((n) => {
                const p = G.pos.get(n.id);
                if (!p) return null;
                const sub = subline(n);
                const cls = [n.kind, p.side, G.hidden.has(n.id) && "crowded", lit && !lit.has(n.id) && "dim", focusId === n.id && "focused", n.members.length > 0 && "more", (life.level.get(n.id) ?? 0) < 0.4 && "idle"];
                return (
                  <button
                    key={n.id}
                    type="button"
                    className={`bindu-node ai-node ${cls.filter(Boolean).join(" ")}`}
                    style={{ left: p.x, top: p.y, ["--r" as string]: `${p.r}px`, ["--c" as string]: colourOf(n, 1) }}
                    aria-pressed={focusId === n.id}
                    aria-label={`${KIND_WORD[n.kind]} ${n.label}${sub ? `, ${sub}` : ""}`}
                    title={p.lines.join("").endsWith("…") || n.members.length ? (n.members.map((m) => m.label).join(", ") || n.label) : undefined}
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
                      {p.lines.map((l, i) => (
                        <span key={i} className="bindu-name">
                          {l}
                        </span>
                      ))}
                      {sub && <span className="bindu-bytes">{sub}</span>}
                    </span>
                  </button>
                );
              })}
            {graph && nodes.length === 0 && (
              <p className="bindu-quiet" role="status">
                When an app or an agent uses AI, it appears here
              </p>
            )}
            {live.error && (!graph || past) && (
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
        {!replay && !table && evidence.length > 0 && (
          <ul className="ai-evidence" aria-label="How each relationship is known">
            {evidence.map((e) => (
              <li key={e} title={EVIDENCE_HELP[e]}>
                <Texture ev={e} />
                {e}
              </li>
            ))}
          </ul>
        )}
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
              <button type="button" className="link" onClick={() => nav.push({ section: "ai" })}>
                Open the AI details
              </button>
            </div>
          </section>
        ) : (
          <>
            <h1 tabIndex={-1}>{life.recent ? "Working" : "Quiet"}</h1>
            {past && (
              <p className="bindu-period">
                <b>{fmtRange(past.from * 1000, past.to * 1000)}</b>
                <span className="subtle">What was seen or reported then. GPU use and traffic amounts of past periods aren't kept per relationship.</span>
              </p>
            )}
            <div className="segmented" role="radiogroup" aria-label="Time window">
              {WINDOWS.map((x) => (
                <button key={x.secs} type="button" role="radio" aria-checked={!shared.focus.range && windowSecs === x.secs} onClick={() => (setWindowSecs(x.secs), shared.focus.range && shared.set({ range: null }))}>
                  {x.label}
                </button>
              ))}
            </div>
            {graph && <Summary nodes={nodes} edges={edges} words={past ? "period shown" : win.words} />}
          </>
        )}

        {focusNode && (
          <section className="bindu-readout" aria-live="polite">
            <p className="caps">
              {focusId ? "Focused" : "Pointing at"} {KIND_WORD[focusNode.kind].toLowerCase()}
            </p>
            <p className="bindu-focus-name">{focusNode.label}</p>
            <NodeFacts n={focusNode} gaps={members.length ? [] : gapsOf(focusNode, edges)} />
            {members.length > 0 && (
              <ul className="ai-members">
                {members.map((m) => (
                  <li key={m.id}>
                    <button type="button" className="link" onClick={() => setFocusId(m.id)}>
                      {m.label}
                    </button>
                    <span className="mono subtle">{subline(m)}</span>
                  </li>
                ))}
              </ul>
            )}
            <ul className="bindu-partners">
              {partners.slice(0, 12).map((e) => {
                const out = e.from === focusNode.id;
                return (
                  <li key={e.from + e.to + e.relation} title={`${EVIDENCE_WORD[e.evidence]}: ${e.basis}`}>
                    <span>
                      <span className="subtle">{out ? RELATION_WORD[e.relation] : PASSIVE_WORD[e.relation]}</span> {label(out ? e.to : e.from)}
                    </span>
                    <span className="ai-how">
                      <Texture ev={e.evidence} />
                      {e.evidence}
                    </span>
                  </li>
                );
              })}
            </ul>
            {partners.length > 12 && <p className="subtle ai-small">and {partners.length - 12} more in the table</p>}
            {focusNode.kind === "app" && members.length === 0 && <EvidenceLinks of={{ kind: "app", key: focusNode.id.slice(4) }} range={past && { from: past.from * 1000, to: past.to * 1000 }} here="bindu" />}
            <div className="bindu-actions">
              {(focusNode.kind === "agent" || focusNode.kind === "subagent" || focusNode.kind === "model") && (
                <button type="button" className="link" onClick={() => nav.push({ section: "tokens" })}>
                  Tokens and sessions
                </button>
              )}
              {focusNode.kind === "device" && (
                <button type="button" className="link" onClick={() => nav.push({ section: "resource", v2: `gpu:${focusNode.label}` })}>
                  GPU over time
                </button>
              )}
              {focusNode.kind === "app" && members.length === 0 && (
                <>
                  <button type="button" className="link" onClick={openPulse}>
                    Show in Pulse
                  </button>
                </>
              )}
              {focusNode.kind !== "app" && (
                <button type="button" className="link" onClick={() => nav.push({ section: "ai" })}>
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
                      {fmtTime(t.start_unix_ms)}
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
          <dt>Rings</dt>
          <dd>
            A ring is where something runs, not how far away or how fast it is. Centre: this computer. First ring: its apps and agents. Second: its models, engines, GPUs and tools. Past the bright line: the cloud and your network.
            {shown.nodes.some((n) => regionOf(n) === "edge") && " On the line: where it runs isn't known."}
          </dd>
          <dt>Light</dt>
          <dd>
            A thread is a known relationship. Light moves along it when both ends were active in the last minute.
            {nodes.some((n) => n.kind === "agent" || n.kind === "app") && " Rays from the centre: each agent's or app's share of activity."}
            {nodes.some((n) => unknownCost(n.metrics.cost)) && " Dotted petal: part of the cost is unknown."}
            {nodes.some((n) => n.metrics.verified) && " Stars: tasks that passed an independent check."}
            {devices.length > 0 && " Ring on a GPU: use of the whole device."}
          </dd>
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

/** A device's reading of its own use, or null when it isn't reported */
function useOf(n: GNode | undefined): number | null {
  const v = n?.facts.find((f) => f.label === "Use")?.value;
  return v ? parseFloat(v) : null;
}

/** The headline, in one of four honest forms: calls reported; telemetry that reports none;
 * AI seen but nothing reporting (unknown, not zero); nothing seen. */
function Summary({ nodes, edges, words }: { nodes: GNode[]; edges: GEdge[]; words: string }) {
  const of = (...k: GNodeKind[]) => nodes.filter((n) => k.includes(n.kind));
  const agents = of("agent", "subagent");
  // subagents' calls are counted apart from their agent's
  const sum = (f: (n: GNode) => number | null) => agents.reduce<number | null>((t, n) => (f(n) === null ? t : (t ?? 0) + f(n)!), null);
  const calls = sum((n) => n.metrics.calls), tin = sum((n) => n.metrics.tokens_in), tout = sum((n) => n.metrics.tokens_out);
  const telemetry = calls !== null || edges.some((e) => e.evidence === "reported");
  const reach = edges.filter((e) => e.relation === "reaches");
  const apps = new Set(reach.map((e) => e.from)), services = new Set(reach.map((e) => e.to));
  const instrumented = new Set(edges.filter((e) => e.relation === "runs_as").map((e) => e.to));
  const silent = [...apps].filter((a) => !instrumented.has(a)).length;
  if (telemetry) {
    const tools = of("tool").reduce((t, n) => t + (n.metrics.calls ?? 0), 0);
    return (
      <div className="ai-summary">
        <p className="bindu-total">{(calls ?? 0).toLocaleString()}</p>
        <p className="subtle">model calls reported</p>
        {calls ? (
          <p className="mono subtle ai-small">
            {tin === null && tout === null ? "tokens not reported" : `${tin === null ? "unknown" : compact(tin)} new tokens in · ${tout === null ? "unknown" : compact(tout)} out`}
          </p>
        ) : (
          <p className="ai-say">Telemetry arrived{tools > 0 && ` with ${plural(tools, "tool call")}`}, and it contains no model call.</p>
        )}
        {mergeCosts(agents.flatMap((n) => n.metrics.cost)).map((c) => (
          <p key={c.billing} className="mono subtle ai-small">
            {costLine(c)}
          </p>
        ))}
        {silent > 0 && <p className="ai-say">{silent === 1 ? "1 more app reaches" : `${silent} more apps reach`} AI services without reporting calls: how many is unknown.</p>}
      </div>
    );
  }
  if (apps.size || of("service", "app", "agent", "model").length) {
    const answers = of("service").reduce((t, n) => t + (n.metrics.answers ?? 0), 0);
    return (
      <div className="ai-summary">
        <p className="ai-state">AI is active</p>
        <p className="ai-say">Model calls: none reported in this window, so the number is unknown, not zero.</p>
        <p className="mono subtle ai-small">
          {plural(apps.size, "app")} reaching {plural(services.size, "AI service")}
          {answers > 0 && ` · ${plural(answers, "answer")} inferred from traffic`}
        </p>
      </div>
    );
  }
  return (
    <div className="ai-summary">
      <p className="ai-state">No AI activity seen</p>
      <p className="subtle">in the {words}</p>
    </div>
  );
}

/** What this light's evidence does not say. Stated, never guessed or drawn. */
function gapsOf(n: GNode, edges: GEdge[]): [string, string][] {
  const out = (r: string) => edges.some((e) => e.relation === r && e.from === n.id);
  const into = (r: string) => edges.some((e) => e.relation === r && e.to === n.id);
  const gaps: [string, string | false][] = [];
  if (n.kind === "agent" || n.kind === "subagent") gaps.push(["Which model", !out("calls") && "not reported"]);
  if (n.kind === "agent") gaps.push(["Its program", !out("runs_as") && "not identified"]);
  if (n.kind === "app") gaps.push(["Model calls", !into("runs_as") && "not reported by this app"]);
  if (n.kind === "service") {
    gaps.push(["Which model", !into("served_by") && "not reported"]);
    gaps.push(["Hardware", !out("runs_on") && !n.facts.some((f) => f.label === "GPU") && (n.location === "local" ? "not seen on a GPU" : "not visible from here")]);
  }
  if (n.kind === "model") {
    gaps.push(["Served by", !out("served_by") && "not known"]);
    gaps.push(["Runs on", !n.location && !n.facts.some((f) => f.label === "Runs") && "not known"]);
  }
  if (n.kind === "mcp_server") gaps.push(["Runs on", "not reported"]);
  if (n.kind === "device") gaps.push(["AI on it", !into("runs_on") && "no AI process seen using it"]);
  return gaps.filter((g): g is [string, string] => !!g[1]);
}

function glyph(n: GNode): string {
  if (n.kind === "device") return "▦";
  if (n.kind === "agent") return "✦";
  return n.label.slice(0, 1).toUpperCase();
}

function subline(n: GNode): string {
  const m = n.metrics;
  if (n.kind === "model" || n.kind === "agent" || n.kind === "subagent") {
    return m.calls ? plural(m.calls, "call") : "";
  }
  if (n.kind === "tool" || n.kind === "mcp_server") return m.calls ? `${m.calls}×${m.failed ? ` · ${m.failed} failed` : ""}` : "";
  if (n.kind === "device") return n.facts.length ? (n.facts.find((f) => f.label === "Use")?.value ?? "use unknown") : "";
  if (m.answers) return plural(m.answers, "answer");
  if (m.bytes_in !== null || m.bytes_out !== null) return formatBytes((m.bytes_in ?? 0) + (m.bytes_out ?? 0));
  return "";
}

const compact = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : `${n}`);

function NodeFacts({ n, gaps }: { n: GNode; gaps: [string, string][] }) {
  const m = n.metrics;
  const rows: [string, string][] = [];
  if (m.calls !== null) rows.push(["Calls", `${m.calls}${m.failed ? ` (${m.failed} failed)` : ""}`]);
  if (m.tokens_in !== null || m.tokens_out !== null) rows.push(["Tokens", `${fmtInt(m.tokens_in)} new in · ${fmtInt(m.tokens_out)} out (reported)`]);
  for (const c of m.cost) rows.push(["Cost", costLine(c)]);
  if (m.busy_ms !== null) rows.push(["Time in calls", `${(m.busy_ms / 1000).toFixed(1)} s (reported)`]);
  if (m.answers !== null) rows.push(["Network answers", `${m.answers} (inferred from packet timing)`]);
  if (m.bytes_in !== null || m.bytes_out !== null) rows.push(["Traffic", `${m.bytes_in === null ? "unknown" : formatBytes(m.bytes_in)} in · ${m.bytes_out === null ? "unknown" : formatBytes(m.bytes_out)} out (observed)`]);
  if (m.tasks !== null) rows.push(["Tasks", `${m.tasks}${m.verified === null ? "" : ` (${m.verified} passed an independent check)`}`]);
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
      {gaps.map(([k, v]) => (
        <div key={k} className="ai-gap">
          <dt>{k}</dt>
          <dd>{v}</dd>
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
