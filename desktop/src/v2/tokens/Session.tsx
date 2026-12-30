// One AI session: how its context grew, whether it became more expensive, which agents, tools and
// files took part, and every call.
import { useMemo, useState } from "react";
import { useLivePoll } from "../../glance/live";
import { tokSession, type AgentRow, type SessionDetail, type TokCall } from "../api";
import { useReplay } from "../deck/replay";
import { BarRow, Empty, Evidence, Segments, Table, fmtRange, type Column as Col } from "../parts";
import { count, day, duration, pct, time, tokens, usd, when } from "./format";
import { CATS, cachedShare, groupName, known, projectName, sessionName, share, sourceName, value } from "./model";
import { Legend, MixBar, StackChart, useHidden, useWidth, type Column } from "./Stack";
import { Failed, Figure, reasoningRow } from "./Tokens";
import "./tokens.css";

export default function Session({ id, onApp }: { id: string; onApp: (id: string) => void }) {
  const live = useLivePoll<{ id: string; d: SessionDetail }>(async () => ({ id, d: await tokSession(id) }), [id], 15_000);
  const d = live.value?.id === id ? live.value.d : undefined;
  return (
    <div className="v2 tk">
      {live.error && <Failed what={d ? "The session could not be refreshed; the last state is shown." : "The session can't be read."} error={live.error} retry={live.refresh} />}
      {!d && !live.error && <p className="v2-dim">Loading…</p>}
      {d && <Detail d={d} onApp={onApp} />}
    </div>
  );
}

const agentName = (a: { id: string; type?: string | null } | undefined, id: string) => (a?.type && a.type !== a.id ? `${a.type} ${id.slice(0, 8)}` : id);

function Detail({ d, onApp }: { d: SessionDetail; onApp: (id: string) => void }) {
  const { row, agents } = d;
  const t = row.tok;
  const { at } = useReplay();
  return (
    <>
      <header className="tk-sess">
        <h1 tabIndex={-1}>{sessionName(row)}</h1>
        <p className="v2-dim">
          <button className="v2-link" onClick={() => onApp(row.app)}>{row.app}</button>
          {" · "}{row.project ? <span title={row.project}>{projectName(row.project)}</span> : "Project not stated"} · {row.model ?? "Model not stated"} · {fmtRange(row.firstMs, row.lastMs)} ({duration(row.lastMs - row.firstMs)})
        </p>
        {at != null && row.lastMs > at && <p className="v2-dim">The whole session is shown, with what came after the replayed moment.</p>}
      </header>
      <section className="tk-totals" aria-label="Totals">
        <div className="tk-figures">
          <div className="tk-hero"><span>Tokens</span><strong data-na={!known(t) || undefined}>{tokens(value(t, "total"))}</strong></div>
          <Figure label="Calls" v={count(t.calls)} sub={[t.failed ? `${count(t.failed)} failed` : "", t.unknownCalls ? `${count(t.unknownCalls)} without token counts` : ""].filter(Boolean).join(", ")} />
          <Figure label="Input read from cache" v={pct(cachedShare(t))} sub="of all input" />
          <Figure label="API-equivalent value" v={usd(t.apiEquivUsd)} sub="Not money spent under a subscription" title="What the same calls would cost at public API prices" />
          <Figure label="Cost stated by the program" v={usd(t.reportedUsd)} />
        </div>
        <MixBar tok={t} />
      </section>
      {d.findings.length > 0 && (
        <section>
          <h2>Findings</h2>
          <ul className="tk-findings">
            {d.findings.map((f, i) => (
              <li key={i}>
                <h3>{f.title}</h3>
                <p>{f.detail}</p>
                {f.advice && <p><span className="v2-dim">Advice:</span> {f.advice}</p>}
                <p className="tk-basis"><Evidence kind={f.evidence} /> <span>{f.confidence} confidence</span></p>
              </li>
            ))}
          </ul>
        </section>
      )}
      <Growth d={d} />
      <Days d={d} />
      <Agents agents={agents} total={value(t, "total")} />
      <div className="tk-two tk-even">
        <Tools d={d} />
        <Files d={d} />
      </div>
      <Calls d={d} />
    </>
  );
}

const SERIES = CATS.map((c) => ({ name: c.label.toLowerCase(), color: `var(--tk-${c.id})` }));
const ALL = "\0all", MAIN = "\0main";
/** The agent without a parent; its calls carry its own id or none */
const isMain = (c: TokCall, root: string | undefined) => c.agent == null || c.agent === root;

function Growth({ d }: { d: SessionDetail }) {
  const roots = d.agents.filter((a) => a.parent == null);
  const root = roots.length === 1 ? roots[0].id : undefined;
  const others = useMemo(() => [...new Set(d.calls.flatMap((c) => (isMain(c, root) ? [] : [c.agent!])))], [d, root]);
  const hasMain = useMemo(() => d.calls.some((c) => isMain(c, root)), [d, root]);
  const [pick, setPick] = useState<string | null>(null);
  // agents have contexts of their own: mixed in one chart they look like jumps
  const agent = pick ?? (others.length && hasMain ? MAIN : ALL);
  const [hidden, toggle] = useHidden();
  const calls = useMemo(() => d.calls.filter((c) => agent === ALL || (agent === MAIN ? isMain(c, root) : c.agent === agent)), [d, agent, root]);
  const { columns, xTicks } = useMemo(() => {
    const columns: Column[] = calls.map((c, i) => ({
      title: `Call ${i + 1}, ${when(c.t)}`,
      values: CATS.every((k) => c[k.id] == null) ? null : CATS.map((k) => (hidden.has(k.id) ? 0 : c[k.id])),
      extra: <>{reasoningRow(c.reasoning)}<span className="tk-tipnote">Context {tokens(c.context)}, value {usd(c.apiEquivUsd)}</span>{agent === ALL && <span className="tk-tipnote">{isMain(c, root) ? "Main conversation" : c.agent}</span>}</>,
    }));
    const xTicks: { i: number; label: string }[] = [];
    let last = "";
    calls.forEach((c, i) => {
      const s = day(c.t);
      if (s !== last && (!xTicks.length || i - xTicks.at(-1)!.i > calls.length / 12)) xTicks.push({ i, label: s });
      last = s;
    });
    return { columns, xTicks };
  }, [calls, hidden, agent, root]);
  const thin = d.callsTotal > d.calls.length;
  const known = calls.filter((c) => c.context != null);
  return (
    <section>
      <div className="tk-head">
        <h2>Context per call</h2>
        <Legend hidden={hidden} onToggle={toggle} />
        <span className="v2-grow" />
        {others.length > 0 && (
          <label className="tk-select">Agent <select className="v2-input" value={agent} onChange={(e) => setPick(e.target.value)}>
            {hasMain && <option value={MAIN}>Main conversation</option>}
            {others.map((a) => <option key={a} value={a}>{agentName(d.agents.find((x) => x.id === a), a)}</option>)}
            <option value={ALL}>All agents</option>
          </select></label>
        )}
      </div>
      {known.length ? (
        <>
          <StackChart label="Tokens of each call: context by category, and output on top" series={SERIES.map((s, k) => ({ ...s, name: hidden.has(CATS[k].id) ? `${s.name} (hidden)` : s.name }))} columns={columns} xTicks={xTicks} format={tokens} height={290} />
          <p className="v2-dim">
            Each step is one call, in order; the labels mark the first call of a day. First context {tokens(known[0].context)}, last {tokens(known.at(-1)!.context)}, largest {tokens(known.reduce((m, c) => Math.max(m, c.context!), 0))}.
            {thin && ` ${count(d.calls.length)} of ${count(d.callsTotal)} calls are drawn, evenly spaced.`}
            {known.length < calls.length && ` ${calls.length - known.length === 1 ? "1 call did not state its context and is" : `${count(calls.length - known.length)} calls did not state their context and are`} left empty.`}
          </p>
        </>
      ) : <Empty compact title="Context not available">The records of this session don't state how much input each call had.</Empty>}
    </section>
  );
}

type DayRow = SessionDetail["days"][number];
const dayLabel = (s: string) => {
  const m = /^(\d{4})-(\d\d)-(\d\d)/.exec(s);
  return m ? day(new Date(+m[1], +m[2] - 1, +m[3]).getTime()) : s;
};
function Days({ d }: { d: SessionDetail }) {
  const perCall = (r: DayRow, v: number | null) => {
    const n = r.tok.calls - r.tok.unknownCalls;
    return v == null || n <= 0 ? null : v / n;
  };
  const a = d.days.find((x) => x.contextAvg != null), b = d.days.filter((x) => x.contextAvg != null).at(-1);
  const va = a && perCall(a, a.tok.apiEquivUsd), vb = b && perCall(b, b.tok.apiEquivUsd);
  const cols: Col<DayRow>[] = [
    { key: "day", label: "Day", value: (r) => r.day, render: (r) => dayLabel(r.day) },
    { key: "calls", label: "Calls", value: (r) => r.tok.calls, render: (r) => count(r.tok.calls) },
    { key: "tokens", label: "Tokens", align: "right", value: (r) => value(r.tok, "total"), render: (r) => tokens(r.tok.total) },
    { key: "avg", label: "Average context", align: "right", title: "Main conversation only: sub-agents have contexts of their own", value: (r) => r.contextAvg, render: (r) => tokens(r.contextAvg) },
    { key: "max", label: "Largest context", align: "right", title: "Main conversation only", value: (r) => r.contextMax, render: (r) => tokens(r.contextMax) },
    { key: "cached", label: "Cached input", align: "right", value: (r) => cachedShare(r.tok), render: (r) => pct(cachedShare(r.tok)) },
    { key: "value", label: "API-equiv.", align: "right", title: "Not money spent under a subscription", value: (r) => r.tok.apiEquivUsd, render: (r) => usd(r.tok.apiEquivUsd) },
    { key: "per", label: "Value per call", align: "right", value: (r) => perCall(r, r.tok.apiEquivUsd), render: (r) => usd(perCall(r, r.tok.apiEquivUsd)) },
  ];
  const ratio = (x: number, y: number) => `${(y / x).toFixed(1)} times`;
  return (
    <section>
      <h2>Did it become more expensive?</h2>
      {a && b && a !== b && a.contextAvg ? (
        <p>From {dayLabel(a.day)} to {dayLabel(b.day)} the average context of the main conversation went from {tokens(a.contextAvg)} to {tokens(b.contextAvg)} tokens ({ratio(a.contextAvg, b.contextAvg!)}){va && vb ? <>, and the API-equivalent value of one call from {usd(va)} to {usd(vb)} ({ratio(va, vb)})</> : null}.</p>
      ) : <p className="v2-dim">{d.days.length > 1 ? "Not available: the calls don't state their context on more than one day." : "One day only, so there is nothing to compare."}</p>}
      <Table label="Days of this session" rows={d.days} rowKey={(r) => r.day} columns={cols} defaultSort={BY_DAY} limit={14} />
    </section>
  );
}
const BY_DAY = { key: "day", dir: "asc" } as const, BY_TOKENS = { key: "tokens", dir: "desc" } as const;

function Agents({ agents, total }: { agents: AgentRow[]; total: number | null }) {
  const max = Math.max(...agents.map((a) => a.tok.total), 1);
  if (!agents.length) return null;
  const cols: Col<AgentRow>[] = [
    { key: "name", label: "Agent", value: (a) => groupName(a.type ?? "", a.id), render: (a) => <span className="tk-name" title={a.id}>{a.type ?? (a.parent == null ? "Main conversation" : "Type not stated")} {a.type !== a.id && a.parent != null && <span className="v2-dim">{a.id.slice(0, 8)}</span>}</span> },
    { key: "tokens", label: "Tokens", align: "right", value: (a) => value(a.tok, "total"), render: (a) => tokens(a.tok.total) },
    { key: "bar", label: "Share", value: (a) => share(value(a.tok, "total"), total), width: "24%", align: "left", render: (a) => <span className="tk-share"><span className="v2-bar"><i style={{ width: `${(a.tok.total / max) * 100}%` }} /></span>{pct(share(a.tok.total, total))}</span> },
    { key: "calls", label: "Calls", value: (a) => a.tok.calls, render: (a) => count(a.tok.calls) },
    { key: "output", label: "Output", align: "right", value: (a) => value(a.tok, "output"), render: (a) => tokens(a.tok.output) },
    { key: "value", label: "API-equiv.", align: "right", value: (a) => a.tok.apiEquivUsd, render: (a) => usd(a.tok.apiEquivUsd) },
    { key: "time", label: "Active for", align: "right", value: (a) => (known(a.tok) || a.lastMs > a.firstMs ? a.lastMs - a.firstMs : null), render: (a) => duration(a.lastMs - a.firstMs) },
  ];
  return (
    <section>
      <div className="tk-head"><h2>Agents</h2><span className="v2-dim">Indented: started by the agent above</span></div>
      <Table label="Agents" rows={agents} rowKey={(a) => a.id} parent={(a) => a.parent} columns={cols} defaultSort={BY_TOKENS} limit={30} />
    </section>
  );
}

function Tools({ d }: { d: SessionDetail }) {
  const [all, setAll] = useState(false);
  const list = [...d.tools].sort((a, b) => b.calls - a.calls);
  return (
    <section>
      <div className="tk-head"><h2>Tools</h2></div>
      {list.length ? <div>{(all ? list : list.slice(0, 12)).map((t) => <BarRow key={t.name} label={t.name} title={t.name} value={t.calls} max={list[0].calls} text={count(t.calls)} />)}</div> : <Empty compact title="No tool calls recorded" />}
      {list.length > 12 && <button className="v2-link" onClick={() => setAll(!all)}>{all ? "Show the first 12" : `Show all ${list.length}`}</button>}
    </section>
  );
}

interface FileRow { path: string; ops: string; n: number; last: number }
function Files({ d }: { d: SessionDetail }) {
  const rows = useMemo(() => {
    const m = new Map<string, FileRow & { set: Set<string> }>();
    for (const f of d.files) {
      const r = m.get(f.path) ?? { path: f.path, ops: "", n: 0, last: 0, set: new Set<string>() };
      r.set.add(f.op);
      r.n++;
      r.last = Math.max(r.last, f.t);
      m.set(f.path, r);
    }
    return [...m.values()].map((r) => ({ ...r, ops: [...r.set].join(", ") }));
  }, [d]);
  const cols: Col<FileRow>[] = [
    // the end of a path tells more than its start
    { key: "path", label: "File", value: (r) => r.path, render: (r) => <span className="tk-file" title={r.path}><bdi>{r.path}</bdi></span> },
    { key: "ops", label: "Operation", value: (r) => r.ops },
    { key: "n", label: "Times", value: (r) => r.n },
    { key: "last", label: "Last", value: (r) => r.last, render: (r) => when(r.last) },
  ];
  return (
    <section>
      <div className="tk-head"><h2>Files</h2><span className="v2-dim">As the program reported its own tool use</span></div>
      <Table label="Files reported by the program" rows={rows} rowKey={(r) => r.path} columns={cols} defaultSort={BY_LAST} limit={12} empty={<Empty compact title="No file operations reported">The program did not report reading or editing files in this session.</Empty>} />
    </section>
  );
}
const BY_LAST = { key: "last", dir: "desc" } as const;

const PAGE = 100;
type Order = "time" | "context" | "output" | "value" | "slow";
const ORDERS: { id: Order; label: string; of: (c: TokCall) => number | null }[] = [
  { id: "time", label: "Newest", of: (c) => c.t }, { id: "context", label: "Largest context", of: (c) => c.context }, { id: "output", label: "Most output", of: (c) => c.output },
  { id: "value", label: "Highest value", of: (c) => c.apiEquivUsd }, { id: "slow", label: "Slowest", of: (c) => c.latencyMs },
];
const NONE = { key: "-", dir: "asc" } as const;
function Calls({ d }: { d: SessionDetail }) {
  const [ref, w] = useWidth<HTMLElement>();
  const [order, setOrder] = useState<Order>("time");
  const [page, setPage] = useState(0);
  const sorted = useMemo(() => {
    const f = ORDERS.find((o) => o.id === order)!.of;
    return [...d.calls].sort((a, b) => (f(b) ?? -1) - (f(a) ?? -1));
  }, [d, order]);
  const pages = Math.max(1, Math.ceil(sorted.length / PAGE)), p = Math.min(page, pages - 1);
  const rows = useMemo(() => sorted.slice(p * PAGE, (p + 1) * PAGE).map((c, i) => ({ c, i })), [sorted, p]);
  type R = { c: TokCall; i: number };
  const num = (key: string, label: string, f: (c: TokCall) => number | null, fmt: (n: number | null) => string): Col<R> => ({ key, label, value: (r) => f(r.c), render: (r) => fmt(f(r.c)), sortable: false, align: "right" });
  const cols: (Col<R> | false)[] = [
    // the order is chosen above, so the table sorts by position
    { key: "i", label: "Time", value: (r) => r.i, render: (r) => `${day(r.c.t)}, ${time(r.c.t, true)}`, sortable: false, align: "left" },
    { key: "agent", label: "Agent", value: (r) => r.c.agent ?? "Main", render: (r) => <span className="tk-name tk-short" title={r.c.agent ?? "Main agent"}>{r.c.agent ?? "Main"}</span>, sortable: false },
    w > 900 && { key: "model", label: "Model", value: (r) => r.c.model, render: (r) => <span className="tk-name tk-short" title={r.c.model ?? ""}>{r.c.model}</span>, sortable: false },
    num("context", "Context", (c) => c.context, tokens), num("new", "New", (c) => c.uncached, tokens), num("write", "Written", (c) => c.cacheWrite, tokens), num("read", "Cached", (c) => c.cacheRead, tokens),
    num("output", "Output", (c) => c.output, tokens), num("value", "API-equiv.", (c) => c.apiEquivUsd, usd),
    w > 760 && num("lat", "Took", (c) => c.latencyMs, duration),
    w > 700 && { key: "status", label: "Status", value: (r) => r.c.status, sortable: false },
    w > 1000 && { key: "src", label: "Recorded by", value: (r) => r.c.sources.map(sourceName).join(", ") || null, sortable: false },
  ];
  return (
    <section ref={ref}>
      <div className="tk-head">
        <h2>Calls</h2>
        <Segments label="Order" value={order} options={ORDERS.map(({ id, label }) => ({ id, label }))} onChange={(o) => (setOrder(o), setPage(0))} />
        <span className="v2-grow" />
        <span className="v2-dim">{sorted.length ? `${count(p * PAGE + 1)} to ${count(Math.min(sorted.length, (p + 1) * PAGE))} of ${count(sorted.length)}` : ""}{d.callsTotal > d.calls.length ? ` (an even selection of ${count(d.callsTotal)})` : ""}</span>
        <button className="v2-btn" disabled={p === 0} onClick={() => setPage(p - 1)} aria-label="Previous page">←</button>
        <button className="v2-btn" disabled={p >= pages - 1} onClick={() => setPage(p + 1)} aria-label="Next page">→</button>
      </div>
      <Table label="Calls" rows={rows} rowKey={(r) => r.c.id} columns={cols.filter((x) => !!x)} defaultSort={NONE} maxHeight="calc(620 * var(--u))" empty={<Empty compact title="No calls recorded" />} />
    </section>
  );
}
