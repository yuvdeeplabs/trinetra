// Waterfall (AI builds): agent executions on their own page. Recent traces (a turn and everything
// under it) and Trinetra tasks on the left; the selected one as a full-width waterfall on its own
// time axis. Selection is the shared focus, so Pulse, Bindu and the AI page open on the same step.
import { useEffect, useMemo, useRef, useState } from "react";
import { aiPulse, type Step, type Task } from "../ai/aiApi";
import { useFocus } from "../focus";
import { useLivePoll } from "../glance/live";
import { useNav } from "../nav";
import { StepDetail, useWidth } from "./Pulse";
import { formatDuration, niceTicks, tickLabel } from "./time";
import Waterfall from "./Waterfall";
import "./pulse.css";

const DAY = 24 * 3_600_000;
const LABEL_W = 200;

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

/** Where an execution's time went. Kinds overlap (a tool contains its permission wait), so each is
 * the union of its own intervals; "agent" is the time no reported step covers (the agent's own
 * work between calls, as far as its telemetry shows). Tokens and cost sum what was reported. */
export function summarise(t: Trace) {
  const union = (list: Step[]) => {
    const iv = list.map((s) => [Math.max(t.start, s.start_ms), Math.min(t.end, s.end_ms)] as [number, number]).filter(([a, b]) => b > a).sort((a, b) => a[0] - b[0]);
    let total = 0;
    let cur: [number, number] | null = null;
    for (const [a, b] of iv) {
      if (cur && a <= cur[1]) cur[1] = Math.max(cur[1], b);
      else {
        if (cur) total += cur[1] - cur[0];
        cur = [a, b];
      }
    }
    return total + (cur ? cur[1] - cur[0] : 0);
  };
  const of = (k: Step["kind"]) => t.steps.filter((s) => s.kind === k);
  const work = t.steps.filter((s) => s.kind === "model_call" || s.kind === "tool" || s.kind === "waiting");
  const dur = Math.max(1, t.end - t.start);
  const calls = of("model_call");
  const priced = calls.filter((s) => s.cost_usd !== null);
  return {
    dur,
    model: union(calls),
    tool: union(of("tool").filter((s) => !of("waiting").some((w) => w.parent === s.id && w.start_ms <= s.start_ms + 1 && w.end_ms >= s.end_ms - 1))),
    waiting: union(of("waiting")),
    agent: Math.max(0, dur - union(work)),
    calls: calls.length,
    tools: of("tool").length,
    waits: of("waiting").length,
    tokensIn: calls.reduce((n, s) => n + (s.tokens_in ?? 0), 0),
    tokensOut: calls.reduce((n, s) => n + (s.tokens_out ?? 0), 0),
    tokensKnown: calls.some((s) => s.tokens_in !== null),
    cost: priced.length ? priced.reduce((n, s) => n + (s.cost_usd ?? 0), 0) : null,
    costPartial: priced.length > 0 && priced.length < calls.length,
    bases: [...new Set(calls.map((s) => s.cost_basis).filter(Boolean))] as string[],
    answers: of("answer").length,
  };
}

const money = (v: number) => (v === 0 ? "$0" : v < 0.01 ? `$${v.toFixed(4)}` : `$${v.toFixed(2)}`);

function ExecSummary({ t, task }: { t: Trace; task: Task | undefined }) {
  const m = useMemo(() => summarise(t), [t]);
  const parts: [string, number, string][] = [
    ["Model", m.model, "ks-model"],
    ["Tools", m.tool, "ks-tool"],
    ["Permission waits", m.waiting, "ks-wait"],
    ["Agent, between steps", m.agent, "ks-agent"],
  ];
  const verdict = task?.verdict.value ?? null;
  const word = verdict?.split(":")[0]?.trim() ?? null;
  const state = !task ? null : word ? (/^VERIFIED|PASS/i.test(word) ? "good" : /FAIL|REGRESS/i.test(word) ? "down" : "unknown") : task.exit_code != null ? (task.exit_code === 0 ? "ended" : "down") : "unknown";
  return (
    <section className="exec-sum" aria-label="Execution summary">
      <div className="exec-top">
        <div className="exec-title">
          <h2>{task?.name ?? t.root.label}</h2>
          <p className="subtle">
            {[task?.agent ?? null, new Date(t.start).toLocaleString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" }), formatDuration(m.dur), task?.exit_code != null ? `exit ${task.exit_code}` : null].filter(Boolean).join(" · ")}
          </p>
        </div>
        {task && (
          <div className={`exec-outcome s-${state}`} title={verdict ?? undefined}>
            <b>{word ?? (task.exit_code != null ? (task.exit_code === 0 ? "Finished" : "Failed") : "Outcome unknown")}</b>
            <span>{word ? `${task.verdict.evidence}${task.verdict.basis ? ` · ${task.verdict.basis}` : ""}` : "no independent check ran"}</span>
            {task.accepted !== null && <span>{task.accepted ? "accepted by you" : "rejected by you"}</span>}
          </div>
        )}
      </div>
      <div className="exec-split" role="img" aria-label={`Time: ${parts.map(([l, v]) => `${l} ${formatDuration(v)}`).join(", ")}`}>
        {parts.map(([l, v, c]) => (v > 0 ? <span key={l} className={c} style={{ flexGrow: v }} title={`${l}: ${formatDuration(v)}`} /> : null))}
      </div>
      <dl className="exec-facts">
        {parts.map(([l, v, c]) => (
          <div key={l}>
            <dt>
              <i className={c} aria-hidden="true" />
              {l}
            </dt>
            <dd className="num">
              {formatDuration(v)} <small>{Math.round((v / m.dur) * 100)} %</small>
            </dd>
          </div>
        ))}
        <div>
          <dt>Calls</dt>
          <dd className="num">
            {m.calls} model · {m.tools} tools{m.waits ? ` · ${m.waits} waits` : ""}
            {t.failed ? <b className="bad"> · {t.failed} failed</b> : null}
          </dd>
        </div>
        <div>
          <dt>Tokens (reported)</dt>
          <dd className="num">{m.tokensKnown ? `${m.tokensIn.toLocaleString()} in · ${m.tokensOut.toLocaleString()} out` : "not reported"}</dd>
        </div>
        <div>
          <dt>Cost</dt>
          <dd className="num" title={m.bases.join("; ") || undefined}>
            {m.cost === null ? "not reported" : `${money(m.cost)}${m.costPartial ? " (some calls unpriced)" : ""}`}
            {m.bases.length > 0 && <small> {m.bases.join("; ")}</small>}
          </dd>
        </div>
      </dl>
    </section>
  );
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
  // the inspector sits beside the tree when there is room for both
  const side = width >= 1000;
  const W = Math.max(120, width - LABEL_W - 24 - (side ? 316 : 0));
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
              <ExecSummary t={trace} task={tasks.find((x) => x.id === trace.task)} />
              <div className={`traces-work${side ? " side" : ""}`}>
                <div className="traces-tree">
                  <div className="traces-bar">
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
                  <div className="traces-axis">
                    <svg width={W} height={20} style={{ marginLeft: LABEL_W + 1, overflow: "visible" }} aria-hidden="true">
                      {ticks.map((t) => (
                        <text key={t} x={x(t)} y={13} textAnchor="middle" className="tick-label">
                          {tickLabel(t, tstep)}
                        </text>
                      ))}
                    </svg>
                  </div>
                  <Waterfall steps={trace.steps} title="Steps" x={x} W={W} labelW={LABEL_W} selected={focus.step} onPick={pick} onHover={() => {}} />
                </div>
                <div className="traces-detail">
                  {selected ? (
                    <StepDetail
                      s={selected}
                      task={tasks.find((t) => t.id === selected.task)}
                      execMs={trace.end - trace.start}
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
                  ) : (
                    <p className="subtle">Select a step to inspect it: timing, tokens, cost, what it involved and how Trinetra knows.</p>
                  )}
                </div>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
