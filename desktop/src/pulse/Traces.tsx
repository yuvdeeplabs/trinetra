// Waterfall (AI builds): agent executions on their own page. Recent traces (a turn and everything
// under it) and Trinetra tasks on the left; the selected one as a full-width waterfall on its own
// time axis. Selection is the shared focus, so Pulse, Bindu and the AI page open on the same step.
import { useEffect, useMemo, useRef, useState } from "react";
import { aiPulse, type Step } from "../ai/aiApi";
import { useFocus } from "../focus";
import { useLivePoll } from "../glance/live";
import { useNav } from "../nav";
import { StepDetail, useWidth } from "./Pulse";
import { formatDuration, niceTicks, tickLabel } from "./time";
import Waterfall from "./Waterfall";
import "./pulse.css";

const DAY = 24 * 3_600_000;
const LABEL_W = 220;

interface Trace {
  id: string;
  root: Step;
  steps: Step[];
  start: number;
  end: number;
  calls: number;
  tokens: number;
  failed: number;
  task: string | null;
}

/** Groups steps under their root (a step whose parent is not in the list). Answers and outcomes join
 * the trace of their task. Most recent first. Pure. */
export function groupTraces(steps: Step[]): Trace[] {
  const byId = new Map(steps.map((s) => [s.id, s]));
  const rootOf = (s: Step) => {
    let r = s;
    for (let i = 0; i < 64 && r.parent && byId.has(r.parent) && r.parent !== r.id; i++) r = byId.get(r.parent)!;
    return r;
  };
  const traces = new Map<string, Trace>();
  for (const s of steps) {
    if (s.kind === "answer" || s.kind === "outcome") continue;
    const r = rootOf(s);
    const t = traces.get(r.id) ?? { id: r.id, root: r, steps: [], start: r.start_ms, end: r.end_ms, calls: 0, tokens: 0, failed: 0, task: r.task };
    t.steps.push(s);
    t.start = Math.min(t.start, s.start_ms);
    t.end = Math.max(t.end, s.end_ms);
    if (s.kind === "model_call") (t.calls += 1), (t.tokens += (s.tokens_in ?? 0) + (s.tokens_out ?? 0));
    if (s.ok === false) t.failed += 1;
    t.task = t.task ?? s.task;
    traces.set(r.id, t);
  }
  // network answers and outcomes of a task belong to its trace (when the task has exactly one)
  const byTask = new Map<string, Trace[]>();
  traces.forEach((t) => t.task && byTask.set(t.task, [...(byTask.get(t.task) ?? []), t]));
  for (const s of steps) {
    if (s.kind !== "answer" && s.kind !== "outcome") continue;
    const own = s.task ? byTask.get(s.task) : undefined;
    const t = own?.length === 1 ? own[0] : [...traces.values()].find((x) => x.task && s.kind === "outcome" && x.task === s.task);
    if (t && s.start_ms <= t.end + 2_000 && s.end_ms >= t.start - 2_000) t.steps.push(s);
  }
  return [...traces.values()].sort((a, b) => b.start - a.start);
}

export default function Traces({ appName: _appName }: { appName: (id: string) => string }) {
  const nav = useNav();
  const { focus, set } = useFocus();
  const data = useLivePoll(() => aiPulse(Date.now() - DAY, Date.now()), [], 10_000);
  const traces = useMemo(() => groupTraces(data.value?.steps ?? []), [data.value]);
  const tasks = data.value?.tasks ?? [];
  const taskName = (id: string | null) => (id ? (tasks.find((t) => t.id === id)?.name ?? id) : null);
  const [sel, setSel] = useState<string | null>(null);
  // the shared focus picks the trace: its step's trace, else its task's latest trace
  useEffect(() => {
    if (sel || !traces.length) return;
    const byStep = focus.step ? traces.find((t) => t.steps.some((s) => s.id === focus.step)) : undefined;
    const byTask = focus.task ? traces.find((t) => t.task === focus.task) : undefined;
    setSel((byStep ?? byTask ?? traces[0]).id);
  }, [traces, focus.step, focus.task, sel]);
  const trace = traces.find((t) => t.id === sel);
  const box = useRef<HTMLDivElement>(null);
  const width = useWidth(box);
  const W = Math.max(120, width - LABEL_W - 24);
  const [zoom, setZoom] = useState<{ from: number; to: number } | null>(null);
  useEffect(() => setZoom(null), [sel]);
  const span = trace ? { from: trace.start - (trace.end - trace.start) * 0.03 - 200, to: trace.end + (trace.end - trace.start) * 0.08 + 200 } : { from: 0, to: 1 };
  const v = zoom ?? span;
  const x = (t: number) => ((t - v.from) / (v.to - v.from)) * W;
  const ticks = niceTicks(v.from, v.to, W, 110);
  const tstep = ticks.length > 1 ? ticks[1] - ticks[0] : 1000;
  const selected = trace?.steps.find((s) => s.id === focus.step);
  const choose = (t: Trace) => {
    setSel(t.id);
    set({ task: t.task ?? undefined, taskName: taskName(t.task) ?? undefined, step: t.root.id, range: { from: t.start - 2_000, to: Math.min(Date.now(), t.end + 2_000) } });
  };
  const pick = (s: Step) => set({ step: s.id, task: s.task ?? trace?.task ?? undefined, taskName: taskName(s.task ?? trace?.task ?? null) ?? undefined });

  return (
    <div className="pulse-view traces">
      <header className="pulse-head traces-head">
        <div>
          <p className="caps">Trinetra · Waterfall</p>
          <h1 tabIndex={-1}>Waterfall</h1>
        </div>
        <p className="subtle">Agent executions of the last 24 hours, as reported by the agents’ own telemetry; network answers are inferred from packet timing.</p>
      </header>
      <div className="traces-body">
        <nav className="traces-list" aria-label="Recent agent executions">
          {data.error && <p className="subtle">{data.error}</p>}
          {!data.value && !data.error && <p className="subtle">Loading…</p>}
          {data.value && traces.length === 0 && <p className="subtle">No agent telemetry in the last 24 hours. Agents report here when they send OpenTelemetry to Trinetra.</p>}
          <ul>
            {traces.slice(0, 200).map((t) => (
              <li key={t.id}>
                <button type="button" className={t.id === sel ? "on" : ""} aria-current={t.id === sel} onClick={() => choose(t)}>
                  <span className="mono subtle">{new Date(t.start).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</span>{" "}
                  <b>{taskName(t.task) ?? t.root.label}</b>
                  <small className="subtle mono">
                    {formatDuration(t.end - t.start)} · {t.calls} calls{t.tokens ? ` · ${t.tokens.toLocaleString()} tok` : ""}
                    {t.failed ? ` · ${t.failed} failed` : ""}
                  </small>
                </button>
              </li>
            ))}
          </ul>
        </nav>
        <div className="traces-main" ref={box}>
          {trace && (
            <>
              <div className="traces-axis">
                <span className="traces-tools">
                  {zoom && (
                    <button type="button" onClick={() => setZoom(null)}>
                      Whole execution
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => {
                      set({ range: { from: trace.start - 2_000, to: Math.min(Date.now(), trace.end + 2_000) } });
                      nav.push({ section: "pulse" });
                    }}
                  >
                    Open in Pulse
                  </button>
                </span>
              </div>
              <svg width={W} height={20} style={{ marginLeft: LABEL_W + 1, overflow: "visible" }} aria-hidden="true">
                {ticks.map((t) => (
                  <text key={t} x={x(t)} y={13} textAnchor="middle" className="tick-label">
                    {tickLabel(t, tstep)}
                  </text>
                ))}
              </svg>
              <Waterfall steps={trace.steps} title={taskName(trace.task) ? `Execution of “${taskName(trace.task)}”` : `${trace.root.label} · ${new Date(trace.start).toLocaleString()}`} x={x} W={W} labelW={LABEL_W} selected={focus.step} onPick={pick} onHover={() => {}} />
              {selected && (
                <div className="traces-detail">
                  <StepDetail
                    s={selected}
                    task={tasks.find((t) => t.id === selected.task)}
                    onZoom={() => {
                      const d = Math.max(200, selected.end_ms - selected.start_ms);
                      setZoom({ from: selected.start_ms - d * 0.25, to: selected.end_ms + d * 0.25 });
                    }}
                    onRelations={() => {
                      sessionStorage.setItem("trinetra.bindu.mode", "ai");
                      nav.push({ section: "bindu" });
                    }}
                    onTraffic={() => nav.filterRiver({ app: focus.app, from: Math.floor(selected.start_ms / 1000) - 1, to: Math.ceil(selected.end_ms / 1000) + 1 })}
                  />
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
