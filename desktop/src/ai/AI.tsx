// AI observability (experimental): which apps use AI, where inference runs, answers, agent tasks,
// tokens, costs, outcomes and hardware, each value with its evidence. Off until the user turns it on.
import { useEffect, useState } from "react";
import { useFocus } from "../focus";
import { useNav } from "../nav";
import type { Task } from "./aiApi";
import { formatBytes } from "../api";
import { useLivePoll } from "../glance/live";
import "./ai.css";
import {
  aiOverview,
  aiSetEnabled,
  aiSetTaskAcceptance,
  aiStatus,
  type AiStatus,
  type CostKind,
  type Evidence,
  type Location,
  type Overview,
  type Val,
} from "./aiApi";

const WINDOWS = [
  { secs: 3600, label: "1 hour" },
  { secs: 86_400, label: "24 hours" },
  { secs: 7 * 86_400, label: "7 days" },
];

const WHERE: Record<Location, string> = { local: "this computer", remote: "your network", cloud: "cloud service" };

function Ev({ e, basis }: { e: Evidence; basis?: string }) {
  return (
    <span className={`ev ev-${e}`} title={basis}>
      {e}
    </span>
  );
}

/** A value with its evidence; unknown is written out, never shown as 0. */
function V<T>({ v, fmt }: { v: Val<T>; fmt?: (x: T) => string }) {
  if (v.value === null) {
    return (
      <span className="ai-unknown" title={v.basis}>
        unknown
      </span>
    );
  }
  return (
    <>
      {fmt ? fmt(v.value) : String(v.value)}
      <Ev e={v.evidence} basis={v.basis} />
    </>
  );
}

const ms = (x: number) => (x >= 10_000 ? `${(x / 1000).toFixed(1)} s` : `${Math.round(x)} ms`);
const usd = (x: number) => (x === 0 ? "$0" : x < 0.01 ? `$${x.toFixed(4)}` : `$${x.toFixed(2)}`);
const num = (x: number) => x.toLocaleString();
const time = (unixMs: number) => new Date(unixMs).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

function Costs({ kinds }: { kinds: CostKind[] }) {
  if (kinds.length === 0) return <span className="ai-unknown">no model calls reported</span>;
  return (
    <ul className="plain-list">
      {kinds.map((k) => (
        <li key={k.billing}>
          {k.calls} {k.calls === 1 ? "call" : "calls"}, {k.label}
          {k.usd !== null && (
            <>
              {": "}
              {usd(k.usd)}
              <Ev e={k.estimated ? "estimated" : "reported"} />
            </>
          )}
          {k.unknown > 0 && <span className="subtle"> ({k.unknown} with unknown cost)</span>}
        </li>
      ))}
    </ul>
  );
}

function Off({ status, onChange }: { status: AiStatus; onChange: (s: AiStatus) => void }) {
  const [error, setError] = useState<string | null>(null);
  return (
    <section className="ai-section">
      <p className="lead">
        AI observability shows which apps use AI services, where inference runs (this computer, your network or the cloud),
        and, when an agent reports it, its model calls, tokens, costs and whether its work passed an independent check.
      </p>
      <ul className="plain-list subtle">
        <li>Uses the capture Trinetra already runs, plus the loopback interface for AI engines on this computer.</li>
        <li>Agents can send OpenTelemetry to a receiver on 127.0.0.1 only. Prompts and responses are not recorded.</li>
        <li>GPU and process readings are taken only while AI is active. Nothing leaves this computer.</li>
      </ul>
      {status.restartNeeded && <p className="notice">AI observability was turned off in this session. It starts again after Trinetra restarts.</p>}
      <div className="ai-actions">
        <button
          type="button"
          className="pill"
          onClick={() =>
            aiSetEnabled(true, status.cloudAnswers)
              .then(onChange)
              .catch((e) => setError(String(e)))
          }
        >
          Turn on AI observability
        </button>
      </div>
      {error && <p className="notice">{error}</p>}
    </section>
  );
}

function Settings({ status, onChange }: { status: AiStatus; onChange: (s: AiStatus) => void }) {
  const [error, setError] = useState<string | null>(null);
  const set = (enabled: boolean, cloud: boolean) =>
    aiSetEnabled(enabled, cloud)
      .then(onChange)
      .catch((e) => setError(String(e)));
  return (
    <details className="acct-settings">
      <summary>AI observability settings</summary>
      <label className="setting">
        <input type="checkbox" checked={status.enabled} onChange={(e) => set(e.target.checked, status.cloudAnswers)} /> Watch AI activity
        (turning it off stops it now; turning it on again takes effect after a restart)
      </label>
      <label className="setting">
        <input type="checkbox" checked={status.cloudAnswers} onChange={(e) => set(status.enabled, e.target.checked)} /> Count answers from
        cloud AI services too (experimental: not validated, may miss or invent answers)
      </label>
      {error && <p className="notice">{error}</p>}
    </details>
  );
}

/** The period in one sentence and a few figures, built only from what was observed or reported. */
function PeriodSummary({ o }: { o: Overview }) {
  const ag = o.agents;
  const tasks = ag?.tasks ?? [];
  const word = (t: Task) => t.verdict.value?.split(":")[0]?.trim().toUpperCase() ?? null;
  const verified = tasks.filter((t) => word(t)?.startsWith("VERIFIED")).length;
  const failed = tasks.filter((t) => /FAIL|REGRESS/.test(word(t) ?? "")).length;
  const pending = tasks.filter((t) => t.accepted === null).length;
  const services = new Map<string, Location>();
  o.activity.forEach((a) => services.set(a.service, a.location));
  const byLoc = (l: Location) => [...services.values()].filter((x) => x === l).length;
  const sentence: string[] = [];
  if (tasks.length)
    sentence.push(
      `${tasks.length} agent ${tasks.length === 1 ? "task" : "tasks"}${verified ? `, ${verified} verified by an independent check` : ""}${failed ? `, ${failed} failed it` : ""}`,
    );
  if (services.size)
    sentence.push(`AI traffic to ${services.size} ${services.size === 1 ? "service" : "services"} (${[["local", byLoc("local")], ["on your network", byLoc("remote")], ["cloud", byLoc("cloud")]].filter(([, n]) => n).map(([l, n]) => `${n} ${l}`).join(", ")})`);
  const headline = sentence.length ? `${sentence.join("; ")}.` : "No AI activity in this period.";
  return (
    <section className="ai-summary" aria-label="This period">
      <h2>{headline}</h2>
      {pending > 0 && (
        <p className="ai-pending">
          {pending} {pending === 1 ? "task is" : "tasks are"} waiting for your decision (accept or reject below). Trinetra never decides for you.
        </p>
      )}
      <div className="ai-figs">
        <div>
          <span>Model calls</span>
          <b className="num">{ag ? num(ag.model_calls) : "—"}</b>
          {ag && <small>{ag.failed_calls ? `${ag.failed_calls} failed` : "none failed"}{ag.retries ? ` · ${ag.retries} retried` : ""}</small>}
        </div>
        <div>
          <span>Tokens in / out</span>
          <b className="num">{ag?.tokens_in.value != null ? `${num(ag.tokens_in.value)} / ${num(ag.tokens_out.value ?? 0)}` : "—"}</b>
          <small>{ag?.tokens_in.value != null ? "reported by agents" : "not reported"}</small>
        </div>
        <div>
          <span>Cost</span>
          <b className="ai-cost">{ag ? <Costs kinds={ag.cost_by_kind} /> : "—"}</b>
          <small>kept apart by kind, never added</small>
        </div>
        <div>
          <span>Answers seen on the network</span>
          <b className="num">{num(o.answers.length)}</b>
          <small>inferred from packet timing</small>
        </div>
      </div>
    </section>
  );
}

function Report({ o, onRefresh }: { o: Overview; onRefresh: () => void }) {
  const { focus, set } = useFocus();
  const nav = useNav();
  // a task chosen elsewhere is highlighted and brought into view
  useEffect(() => {
    if (focus.task) document.getElementById(`ai-task-${focus.task}`)?.scrollIntoView({ block: "center" });
  }, [focus.task]);
  const openTask = (t: Task, where: "pulse" | "traces" | "bindu") => {
    const end = t.end_unix_ms ?? Date.now();
    const pad = Math.max(2_000, (end - t.start_unix_ms) * 0.06);
    set({ task: t.id, taskName: t.name ?? undefined, app: t.program ?? undefined, step: undefined, range: { from: t.start_unix_ms - pad, to: Math.min(Date.now(), end + pad) } });
    if (where === "bindu") sessionStorage.setItem("trinetra.bindu.mode", "ai");
    nav.push({ section: where });
  };
  const hw = o.hardware;
  const ag = o.agents;
  const [allAnswers, setAllAnswers] = useState(false);
  return (
    <>
      <PeriodSummary o={o} />

      <section className="ai-section" aria-labelledby="ai-agents">
        <h2 id="ai-agents">Agent tasks</h2>
        {!ag ? (
          <p className="subtle">{o.agents_error ?? "No agent telemetry."}</p>
        ) : ag.records === 0 ? (
          <p className="subtle">
            No agent telemetry in this period. Agents that support OpenTelemetry can report to{" "}
            {o.health.endpoint ? <code>{o.health.endpoint}</code> : "the local receiver (not listening)"}.
          </p>
        ) : (
          <>
            {ag.tasks.length > 0 && (
              <table className="data-table">
                <thead>
                  <tr>
                    <th className="ai-task-col">Task</th>
                    <th className="num">Model calls</th>
                    <th>Tokens in / out</th>
                    <th>Cost</th>
                    <th>Independent check</th>
                    <th>Your decision</th>
                  </tr>
                </thead>
                <tbody>
                  {ag.tasks.map((t) => (
                    <tr key={t.id} id={`ai-task-${t.id}`} className={[focus.task === t.id ? "ai-row-on" : "", t.accepted === null ? "ai-row-pending" : ""].join(" ").trim() || undefined}>
                      <td>
                        {t.name ?? t.id}
                        <div className="ai-actions">
                          <button type="button" className="link" onClick={() => openTask(t, "pulse")}>
                            Pulse
                          </button>
                          <button type="button" className="link" onClick={() => openTask(t, "traces")}>
                            Waterfall
                          </button>
                          <button type="button" className="link" onClick={() => openTask(t, "bindu")}>
                            Replay
                          </button>
                        </div>
                        <div className="subtle">
                          {t.agent ?? "agent"} · {time(t.start_unix_ms)}
                          {t.exit_code !== null && ` · exit ${t.exit_code}`}
                        </div>
                      </td>
                      <td className="num">{t.model_calls}</td>
                      <td className="num nowrap">
                        {t.tokens_in.value === null ? <V v={t.tokens_in} /> : `${num(t.tokens_in.value)} / ${num(t.tokens_out.value ?? 0)}`}
                      </td>
                      <td>
                        <Costs kinds={t.cost} />
                      </td>
                      <td className="ai-verdict">
                        {t.verdict.value === null ? (
                          <V v={t.verdict} />
                        ) : (
                          <>
                            <span className={`verdict-word ${/^VERIFIED|^PASS/i.test(t.verdict.value) ? "s-good" : /FAIL|REGRESS/i.test(t.verdict.value) ? "s-down" : ""}`}>
                              {t.verdict.value.split(":")[0]}
                            </span>
                            <Ev e={t.verdict.evidence} basis={t.verdict.basis} />
                            <span className="verdict-why" title={t.verdict.value}>
                              {t.verdict.value.includes(":") ? t.verdict.value.slice(t.verdict.value.indexOf(":") + 1).trim() : ""}
                            </span>
                          </>
                        )}
                      </td>
                      <td>
                        {t.accepted === null ? <span className="subtle">pending</span> : t.accepted ? "accepted" : "rejected"}
                        <div className="ai-actions">
                          <button type="button" className="link" onClick={() => aiSetTaskAcceptance(t.id, true).then(onRefresh)}>
                            Accept
                          </button>
                          <button type="button" className="link" onClick={() => aiSetTaskAcceptance(t.id, false).then(onRefresh)}>
                            Reject
                          </button>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <div className="acct-figures">
              <div>
                <span className="rate-label">Tool calls</span>
                <span className="acct-figure small">{num(ag.tools)}</span>
              </div>
              <div>
                <span className="rate-label">Retries / failed calls</span>
                <span className="acct-figure small">
                  {ag.retries} / {ag.failed_calls}
                </span>
              </div>
            </div>
            <div>
              <span className="rate-label">Cost, kept apart by kind (never added together)</span>
              <Costs kinds={ag.cost_by_kind} />
              {ag.ignored_local_cost !== null && (
                <p className="subtle">
                  An agent priced local-model calls at {usd(ag.ignored_local_cost)} with its own cloud price table; ignored (no API charge).
                </p>
              )}
            </div>
            {ag.mcp.length > 0 && (
              <div>
                <span className="rate-label">MCP servers</span>
                <ul className="plain-list">
                  {ag.mcp.map((m) => (
                    <li key={m.server}>
                      {m.server}: {m.calls} calls{m.failed > 0 ? `, ${m.failed} failed` : ""}, {ms(m.busy_ms)}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </>
        )}
      </section>

      <section className="ai-section" aria-labelledby="ai-where">
        <h2 id="ai-where">Where AI runs</h2>
        {o.activity.length === 0 ? (
          <p className="subtle">No AI services seen in this period.</p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>App</th>
                <th>Service</th>
                <th>Inference</th>
                <th>Recognised by</th>
                <th className="num">Received</th>
                <th className="num">Sent</th>
              </tr>
            </thead>
            <tbody>
              {o.activity.map((a) => (
                <tr key={`${a.app}|${a.service}|${a.location}`}>
                  <td>{a.app}</td>
                  <td>
                    {a.service} <span className="subtle">{a.kind === "engine" ? "engine" : a.kind}</span>
                  </td>
                  <td>{WHERE[a.location]}</td>
                  <td>
                    <V v={a.identified} />
                  </td>
                  <td className="num">{formatBytes(a.bytes_in)}</td>
                  <td className="num">{formatBytes(a.bytes_out)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="ai-section" aria-labelledby="ai-answers">
        <h2 id="ai-answers">Answers</h2>
        <p className="subtle">
          Answer boundaries and timing are inferred from packet timing. Tokens, model and cost appear only when the AI software reports the
          same call.
        </p>
        {o.answers.length === 0 ? (
          <p className="subtle">No answers detected in this period.</p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>Time</th>
                <th>App</th>
                <th>Service</th>
                <th className="num">First data</th>
                <th className="num">Duration</th>
                <th>Tokens in / out</th>
                <th>Model</th>
                <th>Cost</th>
                <th>GPU energy</th>
              </tr>
            </thead>
            <tbody>
              {o.answers.slice(0, allAnswers ? 100 : 10).map((a) => (
                <tr key={`${a.start_unix_ms}|${a.app}|${a.service}`}>
                  <td>{time(a.start_unix_ms)}</td>
                  <td>{a.app}</td>
                  <td>
                    {a.service} <span className="subtle">{WHERE[a.location]}</span>
                    {a.experimental && <Ev e="inferred" basis="experimental detector for cloud services" />}
                  </td>
                  <td className="num">
                    <V v={a.ttfb_ms} fmt={ms} />
                  </td>
                  <td className="num">
                    <V v={a.duration_ms} fmt={ms} />
                  </td>
                  <td>
                    {a.tokens_in.value === null ? (
                      <V v={a.tokens_in} />
                    ) : (
                      <>
                        {num(a.tokens_in.value)} / {a.tokens_out.value === null ? "unknown" : num(a.tokens_out.value)}
                        <Ev e={a.tokens_in.evidence} basis={a.tokens_in.basis} />
                      </>
                    )}
                  </td>
                  <td>
                    <V v={a.model} />
                  </td>
                  <td>
                    <V v={a.cost_usd} fmt={usd} />
                  </td>
                  <td>
                    <V v={a.gpu_energy_j} fmt={(j) => `${Math.round(j)} J`} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {o.answers.length > 10 && (
          <button type="button" className="link" onClick={() => setAllAnswers(!allAnswers)}>
            {allAnswers ? "Show the latest 10" : `Show all ${Math.min(100, o.answers.length)}${o.answers.length > 100 ? " (latest 100)" : ""}`}
          </button>
        )}
      </section>

      <section className="ai-section" aria-labelledby="ai-hw">
        <h2 id="ai-hw">AI on this computer’s hardware</h2>
        <p className="subtle">
          Live load, temperatures and power of every device are on{" "}
          <button type="button" className="link" onClick={() => nav.go("now")}>
            Now
          </button>
          ; history in Pulse.
        </p>
        {hw.ai_processes.length === 0 && <p className="subtle">No AI process is running.</p>}
        {hw.ai_processes.length > 0 && (
          <ul className="plain-list">
            {hw.ai_processes.map((p) => (
              <li key={p.pid}>
                {p.name} (pid {p.pid}): CPU {p.cpu_pct.toFixed(1)}%, memory {Math.round(p.rss_mb)} MB
                {p.gpu.length > 0 && `, GPU ${p.gpu.map((g) => `${Math.round(g.util_pct)}% on ${hw.devices[g.device]?.name ?? "?"}`).join(", ")}`}
              </li>
            ))}
          </ul>
        )}
        <details className="ai-gpus">
          <summary>Each GPU right now</summary>
        {hw.devices.length === 0 ? (
          <p className="subtle">No GPU readings available.</p>
        ) : (
          <table className="data-table">
            <thead>
              <tr>
                <th>GPU</th>
                <th className="num">Utilisation</th>
                <th className="num">Memory</th>
                <th className="num">Board power</th>
                <th>Source</th>
              </tr>
            </thead>
            <tbody>
              {hw.devices.map((d, i) => {
                const g = hw.latest.find((x) => x.device === i);
                const unknown = <span className="ai-unknown">{hw.sampling ? "unknown" : "not sampling"}</span>;
                return (
                  <tr key={`${d.name}|${i}`}>
                    <td>{d.name}</td>
                    <td className="num">{g?.util_pct != null ? `${Math.round(g.util_pct)}%` : unknown}</td>
                    <td className="num">
                      {g?.mem_used_mb != null ? `${Math.round(g.mem_used_mb)}${g.mem_total_mb != null ? ` / ${Math.round(g.mem_total_mb)}` : ""} MB` : unknown}
                    </td>
                    <td className="num">{g?.power_w != null ? `${g.power_w.toFixed(1)} W` : unknown}</td>
                    <td className="subtle">{d.collector}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
        </details>
        {hw.unavailable.length > 0 && <p className="subtle">Not available: {hw.unavailable.join("; ")}.</p>}
      </section>

      <details className="acct-settings">
        <summary>Sources and limits</summary>
        <ul className="plain-list subtle">
          <li>Engines on this computer: {o.health.engine.loopback ?? "unknown"}</li>
          <li>
            Agent telemetry receiver:{" "}
            {o.health.receiver.listening
              ? `listening on ${o.health.endpoint}, ${o.health.receiver.requests} exports, ${o.health.receiver.duplicates} duplicates ignored, ${o.health.receiver.rejected} refused`
              : (o.health.receiver.error ?? "not listening")}
          </li>
          <li>
            Packets analysed: {num(o.health.engine.frames)}, dropped: {num(o.health.engine.queue_dropped)}, connections refused at the limit:{" "}
            {num(o.health.engine.conns_refused)}
          </li>
          {o.health.engine.store_error && <li>Storage: {o.health.engine.store_error}</li>}
          <li>Hardware sources: {hw.available.join("; ")}</li>
          {o.notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      </details>
    </>
  );
}

export default function AI() {
  const status = useLivePoll(aiStatus, [], 5000);
  const [win, setWin] = useState(86_400);
  const running = status.value?.running ?? false;
  const overview = useLivePoll(() => aiOverview(win), [win], 3000, running);
  const s = status.value;
  return (
    <div className="ai-page">
      <header className="page-header">
        <h1 tabIndex={-1}>AI</h1>
        <p className="subtle">Experimental. Every value says how it is known: observed, reported, inferred, estimated or unknown.</p>
      </header>
      {!s ? (
        <p className="subtle">{status.error ?? "Loading…"}</p>
      ) : !s.built ? (
        <p className="notice">This build of Trinetra doesn't include AI observability.</p>
      ) : !s.running ? (
        <Off status={s} onChange={() => status.refresh()} />
      ) : (
        <>
          <div className="segmented" role="radiogroup" aria-label="Period">
            {WINDOWS.map((w) => (
              <button key={w.secs} type="button" role="radio" aria-checked={w.secs === win} onClick={() => setWin(w.secs)}>
                {w.label}
              </button>
            ))}
          </div>
          {overview.error && <p className="notice">{overview.error}</p>}
          {overview.value ? <Report o={overview.value} onRefresh={overview.refresh} /> : <p className="subtle">Loading…</p>}
          <Settings status={s} onChange={() => status.refresh()} />
        </>
      )}
    </div>
  );
}
