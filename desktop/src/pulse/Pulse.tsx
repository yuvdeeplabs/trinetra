// Pulse (experimental, AI builds): what the computer did, on one time axis. Agent tasks and steps
// (reported), network per app (observed) with AI answers (inferred), CPU, memory and each GPU
// (observed), and a reserved security track. One shared time range and focus (app, task, step)
// that Bindu, River and the AI page also read, so moving between them keeps the selection.
//
// Interaction (Perfetto-like): wheel or W/S zoom at the pointer, drag or A/D pan, Shift+drag
// selects a range, double-click or L returns to live, Esc clears the selection. A crosshair runs
// through every track; the readout gives each track's value at that moment.
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { aiPulse, type Pulse as PulseData, type Step, type Task } from "../ai/aiApi";
import { formatBytes } from "../api";
import { focusRange, LIVE_SPANS, useFocus } from "../focus";
import { useLivePoll } from "../glance/live";
import { useNav } from "../nav";
import { fetchActivityWindow, type ActivityWindow } from "../river/api";
import { appHue } from "../bindu/Bindu";
import { formatDuration, niceTicks, packRows, tickLabel } from "./time";
import Waterfall, { KIND_LABEL } from "./Waterfall";
import "./pulse.css";

const LABEL_W = 168;
const MIN_SPAN = 2_000;
const MAX_SPAN = 24 * 3_600_000;
const MAX_AGENT_ROWS = 5;
const NET_LANES = 6;

type View = { from: number; to: number };

/** Steps of one agent lane, packed into rows */
interface AgentLane {
  agent: string;
  rows: { item: Step; row: number }[];
  nrows: number;
  turns: Step[];
}

const agentLabel = (id: string) => {
  const [svc, sub] = id.replace(/^agent:/, "").split("/");
  const base = svc === "claude-code" ? "Claude Code" : svc.startsWith("codex") ? "Codex" : svc;
  return sub ? `${base} · ${sub}` : base;
};

export function useWidth(ref: React.RefObject<HTMLElement | null>) {
  const [w, setW] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setW(el.clientWidth));
    ro.observe(el);
    setW(el.clientWidth);
    return () => ro.disconnect();
  }, [ref]);
  return w;
}

export default function Pulse({ appName }: { appName: (id: string) => string }) {
  const nav = useNav();
  const { focus, set } = useFocus();
  const live = !focus.range;
  const [now, setNow] = useState(Date.now());
  // while zooming or panning the view moves at once (draft); the shared range, and the fetches
  // that follow it, settle 250 ms after the last move
  const [draft, setDraft] = useState<View | null>(null);
  const settled: View = useMemo(() => {
    const r = focusRange(focus, now);
    return { from: r.from, to: r.to };
  }, [focus, now]);
  const view = draft ?? settled;
  // live: the window follows the clock (every 2 s; stops while hidden with the poll)
  const pulse = useLivePoll(
    async () => {
      const t = Date.now();
      if (live) setNow(t);
      const r = live ? { from: t - focus.liveSpan, to: t } : settled;
      return aiPulse(Math.floor(r.from), Math.ceil(r.to));
    },
    [live, live ? focus.liveSpan : settled.from, live ? 0 : settled.to],
    live ? 2_000 : 60_000,
  );
  const net = useLivePoll(
    () => (live ? fetchActivityWindow(Math.floor((Date.now() - focus.liveSpan) / 1000), Math.ceil(Date.now() / 1000)) : fetchActivityWindow(Math.floor(settled.from / 1000), Math.ceil(settled.to / 1000))),
    [live, live ? focus.liveSpan : settled.from, live ? 0 : settled.to],
    live ? 2_000 : 60_000,
  );
  const data = pulse.value;
  const tracksRef = useRef<HTMLDivElement>(null);
  const width = useWidth(tracksRef);
  const W = Math.max(100, width - LABEL_W);
  const x = useCallback((t: number) => ((t - view.from) / (view.to - view.from)) * W, [view, W]);
  const tAt = useCallback((px: number) => view.from + (px / W) * (view.to - view.from), [view, W]);

  // ---------- view changes (all pin the range) ----------
  const commit = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(commit.current), []);
  const setView = useCallback(
    (v: View, now = false) => {
      const span = Math.min(MAX_SPAN, Math.max(MIN_SPAN, v.to - v.from));
      const mid = (v.from + v.to) / 2;
      let from = mid - span / 2,
        to = mid + span / 2;
      const t = Date.now();
      if (to > t) (to = t), (from = t - span);
      const r = { from: Math.round(from), to: Math.round(to) };
      clearTimeout(commit.current);
      if (now) {
        setDraft(null);
        set({ range: r });
        return;
      }
      setDraft(r);
      commit.current = setTimeout(() => {
        set({ range: r });
        setDraft(null);
      }, 250);
    },
    [set],
  );
  const zoom = (factor: number, at: number) => setView({ from: at - (at - view.from) * factor, to: at + (view.to - at) * factor });
  const pan = (frac: number) => {
    const d = (view.to - view.from) * frac;
    setView({ from: view.from + d, to: view.to + d });
  };
  const goLive = () => {
    clearTimeout(commit.current);
    setDraft(null);
    set({ range: null });
  };

  // ---------- pointer: crosshair, pan, brush ----------
  const [hover, setHover] = useState<number | null>(null);
  const [brush, setBrush] = useState<{ a: number; b: number } | null>(null);
  const drag = useRef<{ x0: number; v: View; brush: boolean; moved: boolean } | null>(null);
  const localX = (e: { clientX: number }) => {
    const r = tracksRef.current!.getBoundingClientRect();
    return e.clientX - r.left - LABEL_W;
  };
  // React's wheel listeners are passive (preventDefault is ignored): listen natively
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e: WheelEvent) => {
    const r = tracksRef.current?.getBoundingClientRect();
    if (!r) return;
    const px = e.clientX - r.left - LABEL_W;
    if (px < 0) return;
    e.preventDefault();
    zoom(e.deltaY > 0 ? 1.25 : 0.8, tAt(px));
  };
  useEffect(() => {
    const el = tracksRef.current;
    if (!el) return;
    const on = (e: WheelEvent) => wheel.current(e);
    el.addEventListener("wheel", on, { passive: false });
    return () => el.removeEventListener("wheel", on);
  }, []);
  const onDown = (e: React.PointerEvent) => {
    const px = localX(e);
    if (px < 0 || e.button !== 0) return;
    drag.current = { x0: px, v: view, brush: e.shiftKey, moved: false };
    e.currentTarget.setPointerCapture(e.pointerId);
  };
  const onMove = (e: React.PointerEvent) => {
    const px = localX(e);
    setHover(px >= 0 && px <= W ? tAt(px) : null);
    const d = drag.current;
    if (!d) return;
    if (Math.abs(px - d.x0) > 3) d.moved = true;
    if (!d.moved) return;
    if (d.brush) setBrush({ a: tAt(Math.min(d.x0, px)), b: tAt(Math.max(d.x0, px)) });
    else {
      const dt = ((px - d.x0) / W) * (d.v.to - d.v.from);
      setView({ from: d.v.from - dt, to: d.v.to - dt });
    }
  };
  const onUp = () => {
    const d = drag.current;
    drag.current = null;
    if (d?.brush && brush) {
      if (brush.b - brush.a >= MIN_SPAN) setView({ from: brush.a, to: brush.b }, true);
      setBrush(null);
    }
  };

  // keyboard (the track area is focusable)
  const onKey = (e: React.KeyboardEvent) => {
    const at = hover ?? (view.from + view.to) / 2;
    const k = e.key.toLowerCase();
    if (k === "w") zoom(0.8, at);
    else if (k === "s") zoom(1.25, at);
    else if (k === "a" || e.key === "ArrowLeft") pan(-0.15);
    else if (k === "d" || e.key === "ArrowRight") pan(0.15);
    else if (k === "l") goLive();
    else if (e.key === "Escape" && (focus.step || focus.task || focus.app)) set({ step: undefined, task: undefined, app: undefined });
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  // ---------- derived tracks ----------
  const steps = data?.steps ?? [];
  const byId = useMemo(() => new Map(steps.map((s) => [s.id, s])), [steps]);
  const selected = focus.step ? byId.get(focus.step) : undefined;
  const lanes: AgentLane[] = useMemo(() => {
    const m = new Map<string, Step[]>();
    for (const s of steps) {
      if (s.kind === "answer" || s.kind === "outcome") continue;
      const a = s.nodes[0] ?? "agent:unknown";
      if (!m.has(a)) m.set(a, []);
      m.get(a)!.push(s);
    }
    return [...m.entries()].map(([agent, list]) => {
      const turns = list.filter((s) => s.kind === "turn");
      const rows = packRows(
        list.filter((s) => s.kind !== "turn").map((s) => ({ ...s, start: s.start_ms, end: Math.max(s.end_ms, s.start_ms + 1) })),
        // keep a little air between bars at this zoom
        ((view.to - view.from) / W) * 2,
      ).map((r) => ({ item: r.item as Step, row: r.row }));
      return { agent, rows, nrows: Math.min(MAX_AGENT_ROWS, rows.reduce((n, r) => Math.max(n, r.row + 1), 0)), turns };
    });
  }, [steps, view, W]);
  const answers = steps.filter((s) => s.kind === "answer");
  const tasks = data?.tasks ?? [];
  const focusTask = focus.task ? tasks.find((t) => t.id === focus.task) : undefined;
  const taskProgram = focusTask?.program ?? undefined;
  const focusApp = focus.app ?? taskProgram;

  const pick = (s: Step) => set({ step: s.id, task: s.task ?? focus.task });
  const pickTask = (t: Task) => {
    const end = t.end_unix_ms ?? Date.now();
    const pad = Math.max(2_000, (end - t.start_unix_ms) * 0.06);
    setDraft(null);
    set({ task: t.id, taskName: t.name ?? undefined, step: undefined, app: t.program ?? undefined, range: { from: t.start_unix_ms - pad, to: Math.min(Date.now(), end + pad) } });
  };

  // ---------- lens changes keep the focus ----------
  const toRiver = () => nav.filterRiver({ app: focusApp, from: Math.floor(view.from / 1000), to: Math.ceil(view.to / 1000) });
  const toBindu = () => {
    sessionStorage.setItem("trinetra.bindu.mode", "ai");
    nav.push({ section: "bindu" });
  };
  const toAi = () => nav.push({ section: "ai" });

  const ticks = niceTicks(view.from, view.to, W);
  const step = ticks.length > 1 ? ticks[1] - ticks[0] : 60_000;
  const span = view.to - view.from;

  return (
    <div className="pulse-view">
      <svg width={0} height={0} style={{ position: "absolute" }} aria-hidden="true">
        <defs>
          <pattern id="pulse-hatch" width={5} height={5} patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
            <line x1={0} y1={0} x2={0} y2={5} stroke="rgba(232,236,242,0.09)" strokeWidth={1.2} />
          </pattern>
        </defs>
      </svg>
      <header className="pulse-head">
        <div>
          <p className="caps">Trinetra · Pulse</p>
          <h1 tabIndex={-1}>Pulse</h1>
        </div>
        <div className="pulse-range" role="group" aria-label="Time range">
          {LIVE_SPANS.map((s) => (
            <button key={s} className={live && focus.liveSpan === s ? "on" : ""} aria-pressed={live && focus.liveSpan === s} onClick={() => set({ range: null, liveSpan: s })}>
              {s < 3_600_000 ? `${s / 60_000} min` : "1 hour"}
            </button>
          ))}
          <span className={`pulse-when mono ${live ? "live" : ""}`}>
            {live ? "live" : `${new Date(view.from).toLocaleTimeString()} – ${new Date(view.to).toLocaleTimeString()} · ${formatDuration(span)}`}
          </span>
          {!live && (
            <button onClick={goLive} title="Back to live (L)">
              Live
            </button>
          )}
        </div>
        <FocusChips appName={appName} tasks={tasks} selected={selected} />
        <div className="pulse-lenses" role="group" aria-label="Open the focus in">
          <button onClick={toBindu} title="Relationships of the focus (Bindu · AI)">
            Relationships
          </button>
          <button onClick={toRiver} title="Network traffic of the focus over this range (River)">
            Traffic
          </button>
          <button onClick={() => nav.push({ section: "traces" })} title="Agent execution, step by step">
            Waterfall
          </button>
          <button onClick={toAi}>AI details</button>
        </div>
      </header>

      <div className="pulse-body">
        <div
          className="pulse-tracks"
          ref={tracksRef}
          tabIndex={0}
          aria-label="Timeline. W and S zoom, A and D pan, Shift and drag selects a range, L returns to live."
          onPointerDown={onDown}
          onPointerMove={onMove}
          onPointerUp={onUp}
          onPointerLeave={() => setHover(null)}
          onDoubleClick={goLive}
          onKeyDown={onKey}
        >
          <Row label="" cls="axis">
            <svg width={W} height={22}>
              {ticks.map((t) => (
                <g key={t} transform={`translate(${x(t)},0)`}>
                  <line y1={16} y2={22} className="tick" />
                  <text y={12} textAnchor="middle" className="tick-label">
                    {tickLabel(t, step)}
                  </text>
                </g>
              ))}
            </svg>
          </Row>

          <Row label="Tasks" hint="run by Trinetra" cls="tasks">
            <svg width={W} height={26}>
              {tasks.map((t) => {
                const a = x(t.start_unix_ms),
                  b = x(t.end_unix_ms ?? view.to);
                const ok = t.verdict.value?.startsWith("VERIFIED");
                return (
                  <g key={t.id} className={`task ${focus.task === t.id ? "on" : ""} ${t.end_unix_ms ? "" : "running"}`} onClick={() => pickTask(t)}>
                    <title>{`${t.name ?? t.id} · ${t.verdict.value ?? "no independent check"}`}</title>
                    <rect x={a} y={4} width={Math.max(3, b - a)} height={18} rx={4} />
                    {b - a > 60 && (
                      <text x={Math.max(a, 0) + 6} y={17}>
                        {ok ? "★ " : ""}
                        {t.name ?? t.id}
                      </text>
                    )}
                  </g>
                );
              })}
            </svg>
          </Row>

          {lanes.length === 0 && (
            <Row label="Agents" cls="agents">
              <p className="pulse-empty">{data ? "No agent telemetry in this range." : pulse.error ?? "Loading…"}</p>
            </Row>
          )}
          {lanes.map((l) => (
            <Row key={l.agent} label={agentLabel(l.agent)} hint="reported by the agent" cls="agents">
              <svg width={W} height={8 + l.nrows * 14 + 4}>
                {l.turns.map((t) => (
                  <rect key={t.id} className="turn" x={x(t.start_ms)} y={1} width={Math.max(2, x(t.end_ms) - x(t.start_ms))} height={4 + l.nrows * 14 + 6} rx={3} onClick={() => pick(t)}>
                    <title>{`${t.label} · ${formatDuration(t.end_ms - t.start_ms)}`}</title>
                  </rect>
                ))}
                {l.rows
                  .filter((r) => r.row < MAX_AGENT_ROWS)
                  .map(({ item: s, row }) => (
                    <rect
                      key={s.id}
                      className={`step k-${s.kind} ${s.ok === false ? "failed" : ""} ${focus.step === s.id ? "on" : ""} ${focus.task && s.task && s.task !== focus.task ? "dim" : ""}`}
                      x={x(s.start_ms)}
                      y={6 + row * 14}
                      width={Math.max(2, x(s.end_ms) - x(s.start_ms))}
                      height={10}
                      rx={2}
                      onClick={() => pick(s)}
                    >
                      <title>{`${KIND_LABEL[s.kind]}: ${s.label} · ${formatDuration(s.end_ms - s.start_ms)}`}</title>
                    </rect>
                  ))}
              </svg>
            </Row>
          ))}

          <NetworkTrack win={net.value} error={net.error} view={view} W={W} x={x} focusApp={focusApp} appName={appName} answers={answers} onPickApp={(a) => set({ app: a === focus.app ? undefined : a })} onPickStep={pick} selected={focus.step} />

          <SeriesTrack
            label="CPU"
            hint="whole computer · AI share"
            W={W}
            x={x}
            max={100}
            unit="%"
            pts={(data?.sys ?? []).map((p) => ({ t: p.t_ms, a: p.cpu_pct, b: p.ai_cpu_pct }))}
          />
          <SeriesTrack
            label="Memory"
            hint="in use · AI processes"
            W={W}
            x={x}
            max={Math.max(1, ...(data?.sys ?? []).map((p) => p.mem_total_mb ?? 0))}
            unit="MB"
            pts={(data?.sys ?? []).map((p) => ({ t: p.t_ms, a: p.mem_used_mb, b: p.ai_rss_mb }))}
          />
          {(data?.devices ?? []).map((name, k) => (
            <SeriesTrack
              key={name + k}
              label={shortGpu(name)}
              hint="GPU · whole device"
              W={W}
              x={x}
              max={100}
              unit="%"
              hue={k}
              pts={(data?.gpu ?? []).filter((g) => g.node === `gpu:${k}`).map((g) => ({ t: g.t_ms, a: g.util_pct, b: null }))}
            />
          ))}
          <Row label="Security" hint="not collected yet" cls="security">
            <svg width={W} height={18}>
              <rect x={0} y={3} width={W} height={12} className="unknown-band" />
            </svg>
          </Row>

          {hover !== null && <div className="pulse-cross" style={{ left: LABEL_W + x(hover) }} aria-hidden="true" />}
          {hover !== null && !drag.current && (
            <div className={`pulse-tip ${x(hover) > W * 0.62 ? "left" : ""}`} style={{ left: LABEL_W + x(hover) }}>
              <Readout t={hover} data={data} net={net.value} steps={steps} appName={appName} />
            </div>
          )}
          {brush && <div className="pulse-brush" style={{ left: LABEL_W + x(brush.a), width: x(brush.b) - x(brush.a) }} aria-hidden="true" />}
        </div>

        <aside className="pulse-side" aria-live="polite">
          {selected ? (
            <StepDetail s={selected} task={tasks.find((t) => t.id === selected.task)} onZoom={() => setView({ from: selected.start_ms - (selected.end_ms - selected.start_ms) * 0.2 - 500, to: selected.end_ms + (selected.end_ms - selected.start_ms) * 0.2 + 500 }, true)} onRelations={toBindu} onTraffic={toRiver} />
          ) : (
            <Guide data={data} />
          )}
        </aside>
      </div>

      <Waterfall
        steps={focus.task ? steps.filter((s) => s.task === focus.task || (s.kind === "answer" && s.nodes[0] === `app:${taskProgram}`)) : steps}
        title={focusTask ? `Execution of “${focusTask.name ?? focusTask.id}”` : "Execution in this range"}
        x={x}
        W={W}
        labelW={LABEL_W}
        selected={focus.step}
        onPick={pick}
        onHover={(t) => setHover(t)}
      />
    </div>
  );
}

function Row({ label, hint, cls, children }: { label: string; hint?: string; cls: string; children: ReactNode }) {
  return (
    <div className={`pulse-row ${cls}`}>
      <div className="pulse-label" style={{ width: LABEL_W }}>
        <span>{label}</span>
        {hint && <small>{hint}</small>}
      </div>
      <div className="pulse-plot">{children}</div>
    </div>
  );
}

const shortGpu = (n: string) => n.replace(/^(NVIDIA|AMD|Intel\(R\)|Apple)\s+/i, "").replace(/\s*(Laptop GPU|Graphics)$/i, "");

/** A sampled series: `a` a line (whole), `b` a filled area (the AI share). Gaps (> 3 samples
 * apart, or nothing sampled) are drawn as "not sampled", never as zero. */
function SeriesTrack({ label, hint, W, x, max, unit, pts, hue }: { label: string; hint: string; W: number; x: (t: number) => number; max: number; unit: string; pts: { t: number; a: number | null; b: number | null }[]; hue?: number }) {
  const H = 34;
  const y = (v: number) => H - 2 - (Math.min(v, max) / max) * (H - 6);
  const segs: (typeof pts)[] = [];
  let cur: typeof pts = [];
  pts.forEach((p, i) => {
    if (i > 0 && p.t - pts[i - 1].t > 6_500) {
      segs.push(cur);
      cur = [];
    }
    cur.push(p);
  });
  if (cur.length) segs.push(cur);
  const line = (s: typeof pts, k: "a" | "b") =>
    s
      .filter((p) => p[k] !== null)
      .map((p, i) => `${i ? "L" : "M"}${x(p.t).toFixed(1)},${y(p[k] as number).toFixed(1)}`)
      .join("");
  const area = (s: typeof pts) => {
    const v = s.filter((p) => p.b !== null);
    if (v.length < 2) return "";
    return `M${x(v[0].t)},${H - 2}` + v.map((p) => `L${x(p.t).toFixed(1)},${y(p.b as number).toFixed(1)}`).join("") + `L${x(v[v.length - 1].t)},${H - 2}Z`;
  };
  const last = pts.length ? pts[pts.length - 1] : undefined;
  return (
    <Row label={label} hint={hint} cls={`series ${hue !== undefined ? `gpu gpu-${hue % 4}` : ""}`}>
      <svg width={W} height={H}>
        {/* not sampled: everything outside the sampled segments */}
        <rect x={0} y={2} width={W} height={H - 4} className="unknown-band" />
        {segs.map((s, i) => (
          <rect key={`c${i}`} x={x(s[0].t)} y={0} width={Math.max(2, x(s[s.length - 1].t) - x(s[0].t))} height={H} className="sampled" />
        ))}
        {segs.map((s, i) => (
          <g key={i}>
            <path d={area(s)} className="ai-area" />
            <path d={line(s, "a")} className="whole" />
          </g>
        ))}
      </svg>
      {last && last.a !== null && (
        <span className="pulse-now mono">
          {unit === "MB" ? formatBytes(last.a * 1_048_576) : `${Math.round(last.a)} ${unit}`}
        </span>
      )}
    </Row>
  );
}

function NetworkTrack({ win, error, view, W, x, focusApp, appName, answers, onPickApp, onPickStep, selected }: {
  win: ActivityWindow | undefined;
  error: string | null;
  view: View;
  W: number;
  x: (t: number) => number;
  focusApp: string | undefined;
  appName: (id: string) => string;
  answers: Step[];
  onPickApp: (app: string) => void;
  onPickStep: (s: Step) => void;
  selected: string | undefined;
}) {
  const H = 64;
  if (!win) return <Row label="Network" cls="net"><p className="pulse-empty">{error ?? "Loading…"}</p></Row>;
  const res = win.resolution * 1000;
  const t0 = win.from * 1000;
  const all = [...win.lanes].sort((a, b) => b.bytesIn + b.bytesOut - (a.bytesIn + a.bytesOut));
  // the focused app always gets a lane when it has traffic; otherwise nothing is dimmed
  const lanes = focusApp && all.some((l) => l.app === focusApp) ? [...all.filter((l) => l.app === focusApp), ...all.filter((l) => l.app !== focusApp).slice(0, NET_LANES - 1)] : all.slice(0, NET_LANES);
  const absent = focusApp && !lanes.some((l) => l.app === focusApp) ? focusApp : undefined;
  if (absent) focusApp = undefined;
  const n = win.total.length;
  const tot = win.total.map(([i, o]) => i + o);
  const max = Math.max(1, ...tot);
  const y = (v: number) => H - 2 - (v / max) * (H - 8);
  const xs = (k: number) => x(t0 + k * res);
  // stacked areas, focus app at the bottom
  const order = focusApp ? [...lanes.filter((l) => l.app === focusApp), ...lanes.filter((l) => l.app !== focusApp)] : lanes;
  const base = new Array(n).fill(0);
  const paths = order.map((l) => {
    const lo = [...base];
    l.series.forEach(([i, o], k) => (base[k] += i + o));
    const hi = [...base];
    let d = "";
    for (let k = 0; k < n; k++) d += `${k ? "L" : "M"}${xs(k).toFixed(1)},${y(hi[k]).toFixed(1)}`;
    for (let k = n - 1; k >= 0; k--) d += `L${xs(k).toFixed(1)},${y(lo[k]).toFixed(1)}`;
    return { l, d: d + "Z" };
  });
  const gaps: [number, number][] = [];
  win.covered.forEach((c, k) => {
    if (c) return;
    const last = gaps[gaps.length - 1];
    if (last && last[1] === k) last[1] = k + 1;
    else gaps.push([k, k + 1]);
  });
  return (
    <Row label="Network" hint={`per app · ${win.source === "live" ? "1 s" : `${win.resolution} s`} · observed`} cls="net">
      <svg width={W} height={H + 12}>
        {gaps.map(([a, b]) => (
          <rect key={a} x={xs(a)} y={0} width={Math.max(1, xs(b) - xs(a))} height={H} className="unknown-band" />
        ))}
        {paths.map(({ l, d }) => (
          <path
            key={l.app}
            d={d}
            className={`lane ${focusApp && l.app !== focusApp ? "dim" : ""}`}
            style={{ fill: `hsl(${Math.round(appHue(l.app) * 360)} 60% 62% / 0.55)`, stroke: `hsl(${Math.round(appHue(l.app) * 360)} 60% 70%)` }}
            onClick={() => onPickApp(l.app)}
          >
            <title>{`${appName(l.app)} · ${formatBytes(l.bytesIn + l.bytesOut)}${l.split ? "" : " (download only in history)"}`}</title>
          </path>
        ))}
        {/* AI answers: inferred from packet timing, drawn dashed under the area */}
        {answers.map((a) => (
          <rect key={a.id} x={x(a.start_ms)} y={H + 3} width={Math.max(2, x(a.end_ms) - x(a.start_ms))} height={7} rx={2} className={`answer ${selected === a.id ? "on" : ""}`} onClick={() => onPickStep(a)}>
            <title>{`${a.label} · ${formatDuration(a.end_ms - a.start_ms)} · inferred from packet timing`}</title>
          </rect>
        ))}
      </svg>
      <ul className="pulse-legend" aria-label="Apps">
        {lanes.map((l) => (
          <li key={l.app}>
            <button className={focusApp === l.app ? "on" : ""} onClick={() => onPickApp(l.app)} aria-pressed={focusApp === l.app}>
              <i style={{ background: `hsl(${Math.round(appHue(l.app) * 360)} 60% 62%)` }} />
              {appName(l.app)}
            </button>
          </li>
        ))}
      </ul>
      {absent && <p className="pulse-note subtle">{appName(absent)}: no traffic on the monitored network interfaces in this range{answers.length ? " (its AI answers below come from packet timing on this computer)" : ""}.</p>}
      {view.to - view.from > 0 && win.note && <p className="pulse-note subtle">{win.note}</p>}
    </Row>
  );
}

function FocusChips({ appName, tasks, selected }: { appName: (id: string) => string; tasks: Task[]; selected: Step | undefined }) {
  const { focus, set } = useFocus();
  const task = focus.task ? tasks.find((t) => t.id === focus.task) : undefined;
  const chips: { k: string; label: string; clear: () => void }[] = [];
  if (focus.app) chips.push({ k: "app", label: `App · ${appName(focus.app)}`, clear: () => set({ app: undefined }) });
  if (focus.task) chips.push({ k: "task", label: `Task · ${task?.name ?? focus.task}`, clear: () => set({ task: undefined, step: undefined }) });
  if (selected) chips.push({ k: "step", label: selected.label.startsWith(KIND_LABEL[selected.kind]) ? selected.label : `${KIND_LABEL[selected.kind]} · ${selected.label}`, clear: () => set({ step: undefined }) });
  if (!chips.length) return <p className="pulse-focus subtle">Click an app, task or step to focus it.</p>;
  return (
    <ul className="pulse-focus" aria-label="Focus">
      {chips.map((c) => (
        <li key={c.k}>
          <span>{c.label}</span>
          <button onClick={c.clear} aria-label={`Clear ${c.k}`}>
            ×
          </button>
        </li>
      ))}
    </ul>
  );
}

export function StepDetail({ s, task, onZoom, onRelations, onTraffic }: { s: Step; task: Task | undefined; onZoom: () => void; onRelations: () => void; onTraffic: () => void }) {
  const how = s.evidence === "inferred" ? "inferred from packet timing on this computer" : s.evidence === "reported" ? "reported by the agent’s own telemetry" : s.evidence;
  return (
    <div className="pulse-detail">
      <p className="caps">{KIND_LABEL[s.kind]}</p>
      <h2>{s.label}</h2>
      <dl>
        <dt>When</dt>
        <dd className="mono">
          {new Date(s.start_ms).toLocaleTimeString()} · {formatDuration(s.end_ms - s.start_ms)}
        </dd>
        {s.ok !== null && (
          <>
            <dt>Result</dt>
            <dd>{s.ok ? "succeeded" : "failed"}</dd>
          </>
        )}
        {s.tokens_in !== null && (
          <>
            <dt>Tokens</dt>
            <dd className="mono">
              {s.tokens_in.toLocaleString()} in · {(s.tokens_out ?? 0).toLocaleString()} out
            </dd>
          </>
        )}
        {s.cost_basis && (
          <>
            <dt>Cost</dt>
            <dd>{s.cost_usd !== null ? `$${s.cost_usd.toFixed(4)} · ` : ""}{s.cost_basis}</dd>
          </>
        )}
        {s.nodes.length > 0 && (
          <>
            <dt>Involves</dt>
            <dd>{s.nodes.map((n) => n.replace(/^[a-z]+:(local:|remote:|cloud:)?/, "")).join(" → ")}</dd>
          </>
        )}
        {task && (
          <>
            <dt>Task</dt>
            <dd>{task.name ?? task.id}{task.verdict.value ? ` · ${task.verdict.value.split(":")[0]}` : ""}</dd>
          </>
        )}
        <dt>How known</dt>
        <dd>{how}</dd>
      </dl>
      <div className="pulse-actions">
        <button onClick={onZoom}>Zoom to this</button>
        <button onClick={onRelations}>Relationships</button>
        <button onClick={onTraffic}>Traffic then</button>
      </div>
    </div>
  );
}

function nearest<T extends { t_ms: number }>(list: T[], t: number, maxGap = 6_500): T | undefined {
  let best: T | undefined;
  for (const p of list) if (Math.abs(p.t_ms - t) <= maxGap && (!best || Math.abs(p.t_ms - t) < Math.abs(best.t_ms - t))) best = p;
  return best;
}

function Readout({ t, data, net, steps, appName }: { t: number; data: PulseData | undefined; net: ActivityWindow | undefined; steps: Step[]; appName: (id: string) => string }) {
  const sys = nearest(data?.sys ?? [], t);
  const active = steps.filter((s) => s.start_ms <= t && s.end_ms >= t && s.kind !== "turn").slice(0, 6);
  let netLine = "not recorded";
  if (net) {
    const k = Math.floor((t / 1000 - net.from) / net.resolution);
    if (k >= 0 && k < net.total.length && net.covered[k]) {
      const [i, o] = net.total[k];
      const top = net.lanes.map((l) => ({ app: l.app, v: (l.series[k]?.[0] ?? 0) + (l.series[k]?.[1] ?? 0) })).sort((a, b) => b.v - a.v)[0];
      netLine = `${formatBytes((i + o) / net.resolution)}/s${top && top.v > 0 ? ` · most: ${appName(top.app)}` : ""}`;
    }
  }
  return (
    <div className="pulse-readout">
      <p className="caps mono">{new Date(t).toLocaleTimeString()}</p>
      <dl>
        <dt>Network</dt>
        <dd className="mono">{netLine}</dd>
        <dt>CPU</dt>
        <dd className="mono">{sys?.cpu_pct != null ? `${Math.round(sys.cpu_pct)} % · AI ${Math.round(sys.ai_cpu_pct ?? 0)} %` : "not sampled"}</dd>
        <dt>Memory</dt>
        <dd className="mono">{sys?.mem_used_mb != null ? `${formatBytes(sys.mem_used_mb * 1_048_576)} · AI ${formatBytes(sys.ai_rss_mb * 1_048_576)}` : "not sampled"}</dd>
        {(data?.devices ?? []).map((name, k) => {
          const g = nearest((data?.gpu ?? []).filter((p) => p.node === `gpu:${k}`), t, 65_000);
          return (
            <span key={k} style={{ display: "contents" }}>
              <dt>{shortGpu(name)}</dt>
              <dd className="mono">{g?.util_pct != null ? `${Math.round(g.util_pct)} %${g.power_w != null ? ` · ${Math.round(g.power_w)} W` : ""}` : "not sampled"}</dd>
            </span>
          );
        })}
      </dl>
      {active.length > 0 && (
        <>
          <p className="caps">Running then</p>
          <ul className="pulse-active">
            {active.map((s) => (
              <li key={s.id}>
                <i className={`k-${s.kind}`} /> {s.label}
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

function Guide({ data }: { data: PulseData | undefined }) {
  return (
    <div className="pulse-guide">
      <p className="caps">How to read Pulse</p>
      <p>Everything shares one clock. Point at a moment to read every track; click a task, step or app to focus it, and the other views keep that focus.</p>
      <ul className="pulse-keys">
        <li><kbd>W</kbd> <kbd>S</kbd> zoom · <kbd>A</kbd> <kbd>D</kbd> pan</li>
        <li><kbd>Shift</kbd> + drag: choose a range</li>
        <li><kbd>L</kbd> or double-click: live</li>
      </ul>
      <p className="caps">Legend</p>
      <ul className="pulse-key-legend">
        <li><i className="k-model_call" /> model call (reported)</li>
        <li><i className="k-tool" /> tool (reported)</li>
        <li><i className="k-waiting" /> permission wait (reported)</li>
        <li><i className="k-answer" /> network answer (inferred)</li>
        <li><i className="k-unknown" /> not sampled (unknown)</li>
      </ul>
      {data && (
        <details>
          <summary>Not known here</summary>
          <ul className="subtle">
            <li>CPU and memory: {data.sys_basis}</li>
            <li>GPU: {data.gpu_basis}</li>
            {data.unavailable.map((u) => (
              <li key={u}>{u}</li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
