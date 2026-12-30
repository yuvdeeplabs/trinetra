// Where did the tokens go? Totals by category, the course over time, and a breakdown that drills
// from application to project to session.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useLivePoll } from "../../glance/live";
import { tokBudget, tokExport, tokQuery, tokStatus, type Budget, type Dim, type SessionRow, type Tok, type TokGroup, type TokResult, type TokStatus } from "../api";
import { replayNow, useReplay } from "../deck/replay";
import { Empty, Segments, Table, fmtDateTime, sameDay, type Column as Col } from "../parts";
import { SourcePicker } from "./Consent";
import { ago, bytes, count, day, duration, pct, time, tokens, usd, when } from "./format";
import { CATS, DIMS, RANGES, cachedShare, dayText, dimLabel, dimPlural, groupName, known, load, nextDim, projectName, query, save, sessionName, share, span, value, type RangeId, type Span, type ViewState } from "./model";
import { Legend, MixBar, RowBar, StackChart, useHidden, useWidth, type Column } from "./Stack";
import "./tokens.css";

// survives opening a session and coming back
let past: ViewState[] = [];

export default function Tokens({ onSession, onApp }: { onSession: (id: string) => void; onApp: (id: string) => void }) {
  const [scanning, setScanning] = useState(false);
  const status = useLivePoll(tokStatus, [], scanning ? 2000 : 15_000);
  const [saved, setSaved] = useState<TokStatus>();
  const st = status.value ?? saved;
  useEffect(() => setScanning(!!st?.scanning), [st?.scanning]);
  return (
    <div className="v2 tk">
      {!st?.consent && <div className="v2-row v2-head"><h1 tabIndex={-1}>AI tokens</h1></div>}
      {status.error && <Failed what="The state of the usage records can't be read." error={status.error} retry={status.refresh} />}
      {!st && !status.error && <p className="v2-dim">Loading…</p>}
      {st && !st.consent && (
        <section className="tk-first">
          <h2>See which project, session and agent uses your tokens</h2>
          <p>Some AI programs write a record or a log of every call. Trinetra can read the token counts from them. Choose which ones.</p>
          <SourcePicker first status={st} onDone={(s) => { setSaved(s); status.refresh(); }} />
        </section>
      )}
      {st?.consent && <Usage st={st} onSession={onSession} onApp={onApp} />}
    </div>
  );
}

export function Failed({ what, error, retry }: { what: string; error: string; retry: () => void }) {
  return <div className="v2-warnline" role="alert"><span>{what} {error}</span><button className="v2-link" onClick={retry}>Try again</button></div>;
}

/** `res` is null for a period after the replayed moment */
interface Reply { key: string; span: Span; res: TokResult | null; billing: TokGroup[] }
type Answer = Reply & { res: TokResult };

function Usage({ st, onSession, onApp }: { st: TokStatus; onSession: (id: string) => void; onApp: (id: string) => void }) {
  const { at } = useReplay();
  const spanNow = (v: ViewState) => span(v.range, replayNow(), at != null);
  const [view, setView] = useState(load);
  const [canBack, setCanBack] = useState(past.length > 0);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;
  const show = (v: ViewState) => (setView(v), save(v), setCanBack(past.length > 0), setNote(null));
  const go = (p: Partial<ViewState>) => {
    past = [...past.slice(-49), viewRef.current];
    show({ ...viewRef.current, ...p });
  };
  const back = useCallback(() => {
    const v = past.pop();
    if (v) show(v);
    return !!v;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    // before the shell's own Alt+Left, which would leave the page
    const stop = (e: Event) => (e.preventDefault(), e.stopImmediatePropagation());
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey && e.key === "ArrowLeft" && past.length && back()) stop(e);
    };
    const onMouse = (e: MouseEvent) => {
      if (e.button === 3 && past.length && back()) stop(e);
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mouseup", onMouse, true);
    return () => (window.removeEventListener("keydown", onKey, true), window.removeEventListener("mouseup", onMouse, true));
  }, [back]);

  const key = JSON.stringify([view.range, view.groupBy, view.filter, at]);
  const live = useLivePoll<Reply>(async () => {
    const sp = spanNow(view), q = query(view, sp);
    if (sp.after) return { key, span: sp, res: null, billing: [] };
    const cut = sp.tail?.fromMs;
    const [main, billing, full, tail] = await Promise.all([
      tokQuery(cut == null ? q : { ...q, bins: 1 }),
      view.groupBy === "billing" ? null : tokQuery({ ...q, groupBy: "billing", bins: 1 }),
      // whole hours or days up to the last one, then what of it lies before the replayed moment
      cut != null && sp.bins > 1 ? tokQuery({ ...q, toMs: cut, bins: sp.bins - 1 }) : null,
      cut != null ? tokQuery({ ...q, fromMs: cut, bins: 1 }) : null,
    ]);
    const res = tail ? { ...main, series: [...(full?.series ?? []), ...tail.series] } : main;
    return { key, span: sp, res, billing: (billing ?? main).groups };
  }, [key], at != null && !st.scanning ? 3_600_000 : st.scanning ? 5000 : 20_000);
  const a = live.value;
  const filters = Object.keys(view.filter) as Dim[];

  const open = (g: TokGroup) => {
    if (view.groupBy === "session") return g.key ? onSession(g.key) : setNote({ text: "The records don't say which session these calls belong to, so there is nothing to open.", bad: false });
    const filter = { ...view.filter, [view.groupBy]: g.key };
    go({ filter, names: { ...view.names, [view.groupBy]: groupName(g.label, g.key) }, groupBy: nextDim(view.groupBy, filter) });
  };
  const drop = (d: Dim) => {
    const filter = { ...view.filter }, names = { ...view.names };
    delete filter[d];
    delete names[d];
    go({ filter, names, groupBy: d });
  };
  const doExport = async (format: "csv" | "json") => {
    try {
      const path = await tokExport(query(view, spanNow(view)), format);
      setNote(path ? { text: `Saved to ${path}`, bad: false } : null);
    } catch (e) {
      setNote({ text: `Not exported. ${e}`, bad: true });
    }
  };
  const setRange = (id: RangeId) => {
    if (id !== "custom") return go({ range: { id } });
    const s = spanNow(view);
    go({ range: { id, from: dayText(s.fromMs), to: dayText(Math.min(replayNow(), s.toMs - 1)) } });
  };

  return (
    <>
      <div className="v2-row v2-head">
        <h1 tabIndex={-1}>AI tokens</h1>
        <button className="v2-btn" disabled={!canBack} onClick={back} title="Back to the previous selection (Alt+Left)" aria-label="Back to the previous selection">←</button>
        <Segments label="Period" value={view.range.id} options={RANGES.map(([id, label]) => ({ id, label: at == null || sameDay(at, Date.now()) ? label : id === "today" ? day(at) : id === "yesterday" ? "Day before" : label }))} onChange={setRange} />
        {view.range.id === "custom" && (
          <span className="tk-dates">
            <input className="v2-input" type="date" aria-label="First day" value={view.range.from ?? ""} max={dayText(replayNow())} onChange={(e) => e.target.value && go({ range: { ...view.range, from: e.target.value } })} />
            to
            <input className="v2-input" type="date" aria-label="Last day" value={view.range.to ?? ""} max={dayText(replayNow())} onChange={(e) => e.target.value && go({ range: { ...view.range, to: e.target.value } })} />
          </span>
        )}
        {at != null && spanNow(view).tail && <span className="v2-dim">Up to {fmtDateTime(at)}</span>}
        <span className="v2-grow" />
        <button className="v2-btn" disabled={!a?.res?.total.calls} onClick={() => doExport("csv")}>Export CSV</button>
        <button className="v2-btn" disabled={!a?.res?.total.calls} onClick={() => doExport("json")}>Export JSON</button>
      </div>
      {filters.length > 0 && (
        <div className="tk-chips" aria-label="Filters">
          {filters.map((d) => (
            <span className="tk-chip" key={d}>
              <span title={view.names[d]}><em>{dimLabel(d)}</em> {view.names[d] ?? view.filter[d]}</span>
              <button onClick={() => drop(d)} aria-label={`Remove the filter ${dimLabel(d)}`}>×</button>
            </span>
          ))}
          {filters.length > 1 && <button className="v2-link" onClick={() => go({ filter: {}, names: {}, groupBy: "app" })}>Remove all</button>}
          {view.filter.app && <button className="v2-link" onClick={() => onApp(view.filter.app!)}>Open application</button>}
        </div>
      )}
      {note && <p className={note.bad ? "tk-error" : "v2-dim"} role="status">{note.text}</p>}
      {st.scanning && (
        <div className="tk-scan" role="status">
          <span>Reading usage records: {count(st.scanned)} of {count(st.toScan)} files. The figures below are partial.</span>
          <progress max={Math.max(1, st.toScan)} value={st.scanned} aria-label="Files read" />
        </div>
      )}
      {live.error && <Failed what={a ? "The figures could not be refreshed; the last ones are shown." : "The usage can't be read."} error={live.error} retry={live.refresh} />}
      {!a && !live.error && <p className="v2-dim">Loading…</p>}
      {a && (
        <div className="tk-body" data-stale={a.key !== key || undefined} aria-busy={a.key !== key}>
          {!answered(a) ? (
            <Empty title="This period begins after the replayed moment">Choose an earlier one, or return to live.</Empty>
          ) : a.res.total.calls > 0 ? (
            <>
              <Totals a={a} view={view} />
              <Course a={a} view={view} setMetric={(metric) => { const v = { ...viewRef.current, metric }; setView(v); save(v); }} />
              <Breakdown a={a} view={view} open={open} setDim={(groupBy) => go({ groupBy })} />
              {view.groupBy !== "session" && a.res.sessions.length > 0 && <Biggest a={a} onSession={onSession} />}
            </>
          ) : (
            <Empty title={filters.length ? "Nothing matches these filters in this period" : st.scanning ? "Nothing found for this period yet" : "No AI calls recorded in this period"}>
              {filters.length ? "Remove a filter or choose another period." : st.scanning ? "The records are still being read." : "Choose another period, or check the sources below."}
            </Empty>
          )}
        </div>
      )}
      <div className="tk-two">
        <BudgetBox />
        <Sources st={st} />
      </div>
    </>
  );
}

const answered = (a: Reply): a is Answer => a.res != null;
const change = (now: number | null, before: number | null) => {
  if (now == null || before == null || !before) return null;
  const r = now / before - 1;
  return Math.abs(r) < 0.005 ? "same as" : `${r > 0 ? "+" : "−"}${r > 9.99 ? "over 999" : Math.abs(r * 100).toFixed(0)}% against`;
};

function Totals({ a, view }: { a: Answer; view: ViewState }) {
  const { total: t, previous: p, groups, sessions } = a.res;
  const cached = cachedShare(t), total = value(t, "total"), before = value(p, "total");
  const rel = change(total, before);
  const top = groups.reduce<TokGroup | null>((m, g) => (g.tok.total > (m?.tok.total ?? 0) ? g : m), null);
  const s = sessions[0];
  const reported = t.reportedUsd;
  return (
    <section className="tk-totals" aria-label="Totals">
      <div className="tk-figures">
        <div className="tk-hero">
          <span>Tokens</span>
          <strong data-na={total == null || undefined}>{tokens(total)}</strong>
          <small>{p.calls === 0 ? "No calls recorded in the period before" : rel ? `${rel} the period before (${tokens(before)})` : "No comparison with the period before"}</small>
        </div>
        <Figure label="Calls" v={count(t.calls)} sub={[t.failed ? `${count(t.failed)} failed` : "", t.unknownCalls ? `${count(t.unknownCalls)} without token counts` : ""].filter(Boolean).join(", ")} />
        <Figure label="Input read from cache" v={pct(cached)} sub="of all input" />
        <Figure label="Average answer time" v={duration(t.latencyMsAvg)} />
        <Figure label="API-equivalent value" v={usd(t.apiEquivUsd)} sub="Not money spent under a subscription" title="What the same calls would cost at public API prices" />
      </div>
      {t.calls > 0 && <MixBar tok={t} />}
      {t.total > 0 && known(t) && (
        <p className="tk-say">
          {top && groups.length > 1 && total ? <>Most went to {dimLabel(view.groupBy).toLowerCase()} <b>{groupName(top.label, top.key)}</b> ({pct(top.tok.total / total)}). </> : null}
          {s && view.groupBy !== "session" && total ? <>The biggest session is <b>{sessionName(s)}</b> ({pct(s.tok.total / total)}). </> : null}
          {cached != null && cached > 0.5 ? "Cached input is not waste: it is the conversation so far, sent again with every call, and it is charged far less than new input." : null}
        </p>
      )}
      {t.calls > 0 && (
        <p className="tk-money">
          <span><em>Billing</em> {a.billing.length ? a.billing.map((g) => `${groupName(g.label, g.key)} ${known(g.tok) ? tokens(g.tok.total) : `${count(g.tok.calls)} calls`}${total && known(g.tok) ? ` (${pct(g.tok.total / total)})` : ""}`).join(" · ") : "Not available"}</span>
          {a.billing.some((g) => g.key === "not_stated") && <span className="v2-dim">Not stated: the records don't say whether a plan or an API key paid.</span>}
          <span><em>Cost stated by the programs</em> {usd(reported)}</span>
          {t.unpricedCalls > 0 && <span><em>No known price</em> {count(t.unpricedCalls)} calls, not in the value</span>}
        </p>
      )}
    </section>
  );
}
export function Figure({ label, v, sub, title }: { label: string; v: string; sub?: string; title?: string }) {
  return <div className="tk-fig" title={title}><span>{label}</span><strong data-na={v === "Not available" || undefined}>{v}</strong>{sub ? <small>{sub}</small> : null}</div>;
}

const SERIES = CATS.map((c) => ({ name: c.label.toLowerCase(), color: `var(--tk-${c.id})` }));
const VALUE = [{ name: "API-equivalent value", color: "var(--tk-value)" }];
export const reasoningRow = (n: number | null) => (n ? <span><i /><b>{tokens(n)}</b> of the output is reasoning</span> : null);

function Course({ a, view, setMetric }: { a: Answer; view: ViewState; setMetric: (m: ViewState["metric"]) => void }) {
  const [hidden, toggle] = useHidden();
  const bin = a.span.tail && a.span.bins > 1 ? (a.span.tail.fromMs - a.span.fromMs) / (a.span.bins - 1) : (a.span.toMs - a.span.fromMs) / a.span.bins;
  const hourly = bin < 5_000_000, quarter = !hourly && bin < 40_000_000;
  const byValue = view.metric === "value";
  const { columns, xTicks } = useMemo(() => {
    const s = a.res.series;
    const columns: Column[] = s.map(({ t, tok }) => ({
      title: `${day(t)}${hourly || quarter ? `, ${time(t)} to ${time(Math.min(t + bin, a.span.toMs))}` : bin > 100_000_000 ? ` to ${day(t + bin - 1)}` : ""}`,
      values: byValue ? (tok.calls && tok.apiEquivUsd == null ? null : [tok.apiEquivUsd ?? 0]) : known(tok) ? CATS.map((c) => (hidden.has(c.id) ? 0 : tok[c.id])) : null,
      extra: <>{!byValue && reasoningRow(tok.reasoning)}<span className="tk-tipnote">{count(tok.calls)} calls{tok.unknownCalls ? `, ${count(tok.unknownCalls)} without counts` : ""}</span></>,
    }));
    const every = quarter ? 4 : Math.max(1, Math.ceil(s.length / 8));
    return { columns, xTicks: s.flatMap(({ t }, i) => (i % every ? [] : [{ i, label: hourly && s.length <= 26 ? time(t) : hourly ? `${day(t)} ${time(t)}` : day(t) }])) };
  }, [a, byValue, hidden, bin, hourly, quarter]);
  const unknown = columns.filter((c) => !c.values).length;
  return (
    <section>
      <div className="tk-head">
        <h2>{byValue ? "API-equivalent value" : "Tokens"} per {hourly ? "hour" : quarter ? "6 hours" : bin > 100_000_000 ? "week" : "day"}</h2>
        {!byValue && <Legend hidden={hidden} onToggle={toggle} />}
        <span className="v2-grow" />
        <Segments label="Show" value={view.metric} options={[{ id: "tokens", label: "Tokens" }, { id: "value", label: "API-equivalent value" }]} onChange={setMetric} />
      </div>
      {unknown > 0 && columns.every((c) => !c.values?.some(Boolean)) ? <Empty compact title={byValue ? "No known price for these calls" : "No token counts stated in this period"} /> : <StackChart label={byValue ? "API-equivalent value over time" : "Tokens over time by category"} series={byValue ? VALUE : SERIES.map((s, k) => ({ ...s, name: hidden.has(CATS[k].id) ? `${s.name} (hidden)` : s.name }))} columns={columns} xTicks={xTicks} format={byValue ? usd : tokens} />}
      {byValue && <p className="v2-dim">What the calls would cost at public API prices. Not money spent under a subscription.</p>}
      {unknown > 0 && columns.some((c) => c.values?.some(Boolean)) && <p className="v2-dim">{unknown} {unknown === 1 ? "interval has" : "intervals have"} calls {byValue ? "without a known price" : "without token counts"}; the chart leaves them empty.</p>}
    </section>
  );
}

const PAGE = 25;
const TEXT = ["name", "bar", "project"];
/** Numbers stay right-aligned when a whole column is unknown */
const numeric = <R,>(c: (Col<R> | false)[]) => c.filter((x) => !!x).map((x) => (TEXT.includes(x.key) ? x : { ...x, align: "right" as const }));
const inputOf = (t: Tok) => t.uncached + t.cacheRead + t.cacheWrite;

function Breakdown({ a, view, open, setDim }: { a: Answer; view: ViewState; open: (g: TokGroup) => void; setDim: (d: Dim) => void }) {
  const [ref, w] = useWidth<HTMLElement>();
  const { groups, other, total } = a.res;
  const dim = view.groupBy;
  const columns = useMemo(() => {
    const max = Math.max(...groups.map((g) => g.tok.total), 1), sum = value(total, "total");
    const c: (Col<TokGroup> | false)[] = [
      { key: "name", label: dimLabel(dim), value: (g) => groupName(g.label, g.key), render: (g) => <span className="tk-name" title={groupName(g.label, g.key)}>{groupName(g.label, g.key)}</span> },
      { key: "bar", label: "Mix", title: "Length: size against the largest row. Colours: the categories above", value: () => "", sortable: false, width: "16%", render: (g) => <RowBar tok={g.tok} max={max} /> },
      { key: "total", label: "Tokens", value: (g) => value(g.tok, "total"), render: (g) => tokens(g.tok.total) },
      { key: "share", label: "Share", value: (g) => share(value(g.tok, "total"), sum), render: (g) => pct(share(g.tok.total, sum)) },
      w > 860 && { key: "uncached", label: "New input", value: (g) => value(g.tok, "uncached"), render: (g) => tokens(g.tok.uncached) },
      w > 860 && { key: "write", label: "Cache write", value: (g) => value(g.tok, "cacheWrite"), render: (g) => tokens(g.tok.cacheWrite) },
      { key: "cached", label: "Cached input", title: "Share of the input that was read from the cache", value: (g) => cachedShare(g.tok), render: (g) => (inputOf(g.tok) ? pct(cachedShare(g.tok)) : "") },
      { key: "output", label: "Output", value: (g) => value(g.tok, "output"), render: (g) => tokens(g.tok.output) },
      { key: "value", label: "API-equiv.", title: "What the calls would cost at public API prices. Not money spent under a subscription", value: (g) => g.tok.apiEquivUsd, render: (g) => usd(g.tok.apiEquivUsd) },
      w > 760 && { key: "calls", label: "Calls", value: (g) => g.tok.calls, render: (g) => count(g.tok.calls) },
      w > 700 && { key: "last", label: "Last call", value: (g) => g.lastMs, render: (g) => when(g.lastMs) },
    ];
    return numeric(c);
  }, [groups, total, dim, w]);
  return (
    <section ref={ref}>
      <div className="tk-head">
        <h2>By {dimLabel(dim).toLowerCase()}</h2>
        <label className="tk-select">Group by <select className="v2-input" value={dim} onChange={(e) => setDim(e.target.value as Dim)}>{DIMS.map(([d, l]) => <option key={d} value={d}>{l}</option>)}</select></label>
        <span className="v2-dim">{dim === "session" ? "Select a row to open the session" : `Select a row to see its ${dimPlural(nextDim(dim, { ...view.filter, [dim]: "" }))}`}</span>
      </div>
      <Table label={`Tokens by ${dimLabel(dim).toLowerCase()}`} rows={groups} rowKey={(g) => g.key} columns={columns} defaultSort={BY_TOTAL} onRow={open} limit={PAGE} />
      {other && <p className="v2-dim">Not listed: smaller {dimPlural(dim)} with {tokens(value(other.tok, "total"))} tokens in total ({pct(share(value(other.tok, "total"), value(total, "total")))}).</p>}
    </section>
  );
}
const BY_TOTAL = { key: "total", dir: "desc" } as const;

function Biggest({ a, onSession }: { a: Answer; onSession: (id: string) => void }) {
  const [ref, w] = useWidth<HTMLElement>();
  const rows = a.res.sessions, sum = value(a.res.total, "total");
  const max = Math.max(...rows.map((s) => s.tok.total), 1);
  const columns: (Col<SessionRow> | false)[] = [
    { key: "name", label: "Session", value: sessionName, render: (s) => <span className="tk-name" title={sessionName(s)}>{sessionName(s)}</span> },
    w > 640 && { key: "bar", label: "Mix", value: () => "", sortable: false, width: "16%", render: (s) => <RowBar tok={s.tok} max={max} /> },
    w > 640 && { key: "project", label: "Project", value: (s) => s.project, render: (s) => <span className="tk-name tk-short" title={`${s.app}: ${s.project}`}>{projectName(s.project!)}</span> },
    { key: "total", label: "Tokens", value: (s) => value(s.tok, "total"), render: (s) => tokens(s.tok.total) },
    { key: "share", label: "Share", value: (s) => share(value(s.tok, "total"), sum), render: (s) => pct(share(s.tok.total, sum)) },
    { key: "cached", label: "Cached input", value: (s) => cachedShare(s.tok), render: (s) => pct(cachedShare(s.tok)) },
    { key: "value", label: "API-equiv.", value: (s) => s.tok.apiEquivUsd, render: (s) => usd(s.tok.apiEquivUsd) },
    w > 760 && { key: "agents", label: "Sub-agents", value: (s) => s.agents },
    w > 700 && { key: "last", label: "Last call", value: (s) => s.lastMs, render: (s) => when(s.lastMs) },
  ];
  return (
    <section ref={ref}>
      <div className="tk-head"><h2>Biggest sessions</h2></div>
      <Table label="Biggest sessions" rows={rows} rowKey={(s) => s.id} columns={numeric(columns)} defaultSort={BY_TOTAL} onRow={(s) => onSession(s.id)} />
    </section>
  );
}

function BudgetBox() {
  const { at } = useReplay();
  const that = at == null || sameDay(at, Date.now()) ? "today" : `on ${day(at)}`;
  const live = useLivePoll<{ b: Budget; today: Tok }>(async () => {
    const s = span({ id: "today" }, replayNow(), at != null);
    const [b, r] = await Promise.all([tokBudget(), tokQuery({ fromMs: s.fromMs, toMs: s.toMs, bins: 1, groupBy: "app", filter: {} })]);
    return { b, today: r.total };
  }, [at], 60_000);
  const [edit, setEdit] = useState<{ tokens: string; usd: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const b = live.value?.b, today = live.value?.today;
  // empty: no limit
  const parse = (s: string) => (s.trim() ? Number(s.replaceAll(/[\s,_]/g, "")) : null);
  const save = async () => {
    const t = parse(edit!.tokens), u = parse(edit!.usd);
    if ([t, u].some((x) => x != null && !(x > 0))) return setError("Enter a number above 0, or leave the field empty for no limit.");
    try {
      await tokBudget({ dailyTokens: t == null ? null : Math.round(t), dailyUsd: u });
      setEdit(null);
      setError(null);
      live.refresh();
    } catch (e) {
      setError(`Not saved. ${e}`);
    }
  };
  const line = (label: string, used: number | null, limit: number, f: (n: number | null) => string) => {
    const x = used == null ? null : used / limit;
    return (
      <div className="tk-budget" key={label}>
        <span>{label}</span><span><b>{f(used)}</b> of {f(limit)}{x == null ? "" : ` (${pct(x)})`}{x != null && x >= 1 ? ", over the limit" : ""}</span>
        <div className="tk-meter" data-level={x == null ? undefined : x >= 1 ? "over" : x >= 0.8 ? "near" : "ok"} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={limit} aria-valuenow={used == null ? undefined : Math.min(used, limit)} aria-valuetext={f(used)}><i style={{ width: `${Math.min(1, x ?? 0) * 100}%` }} /></div>
      </div>
    );
  };
  return (
    <section>
      <div className="tk-head"><h2>Daily budget</h2><span className="v2-grow" />{b && !edit && <button className="v2-link" onClick={() => setEdit({ tokens: b.dailyTokens?.toString() ?? "", usd: b.dailyUsd?.toString() ?? "" })}>{b.dailyTokens == null && b.dailyUsd == null ? "Set a budget" : "Change"}</button>}</div>
      {live.error && <Failed what="The budget can't be read." error={live.error} retry={live.refresh} />}
      {b && !edit && b.dailyTokens == null && b.dailyUsd == null && <p className="v2-dim">No budget set. A budget only shows how far today's use has come; it stops nothing.</p>}
      {b && !edit && b.dailyTokens != null && line(`Tokens ${that}`, today ? value(today, "total") : null, b.dailyTokens, tokens)}
      {b && !edit && b.dailyUsd != null && line(`API-equivalent value ${that}`, today ? (today.calls ? today.apiEquivUsd : 0) : null, b.dailyUsd, usd)}
      {edit && (
        <form className="tk-form" onSubmit={(e) => (e.preventDefault(), save())}>
          <label>Tokens a day<input className="v2-input" inputMode="numeric" value={edit.tokens} placeholder="No limit" onChange={(e) => setEdit({ ...edit, tokens: e.target.value })} /></label>
          <label>API-equivalent value a day ($)<input className="v2-input" inputMode="decimal" value={edit.usd} placeholder="No limit" onChange={(e) => setEdit({ ...edit, usd: e.target.value })} /></label>
          <span><button className="v2-btn tk-primary">Save</button> <button type="button" className="v2-btn" onClick={() => (setEdit(null), setError(null))}>Cancel</button></span>
        </form>
      )}
      {error && <p role="alert" className="tk-error">{error}</p>}
    </section>
  );
}

export function Sources({ st }: { st: TokStatus }) {
  return (
    <section>
      <div className="tk-head"><h2>Sources</h2><span className="v2-grow" /><span className="v2-dim">{bytes(st.dbBytes)} stored, kept {count(st.retentionDays)} days</span></div>
      <ul className="tk-sources">
        {st.sources.map((s) => {
          const state = !s.detected ? "Not found" : !s.enabled ? "Off" : s.error ? "Reading, with problems" : "Reading";
          return (
            <li key={s.id}>
              <div><strong>{s.name}</strong><span data-state={s.error && s.enabled ? "warn" : s.enabled && s.detected ? "ok" : "off"}>{state}</span></div>
              {s.detected && s.enabled && <small>{count(s.events)} calls, last {s.lastEventMs == null ? "call not known" : ago(s.lastEventMs)}</small>}
              {s.error && <small className="tk-error">{s.error}</small>}
              <small>{s.note}</small>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
