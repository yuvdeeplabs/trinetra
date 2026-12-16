// Usage Explorer: how much, over time, by whom. One way of asking for network and AI use: choose a
// measure and a range, group it, click a name to narrow it and see what it is made of.
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useFocus } from "../focus";
import { useNav } from "../nav";
import { isShown } from "../glance/live";
import { csv, saveCsv } from "../tools/api";
import Chart from "./Chart";
import {
  add, boundsOf, compact, defaultGran, DIM, finestOf, filterRows, fmt, GRANS, gransFor, groupRows, load, MEASURES, measureOf, nameOf, NONE, OTHER, rangeOf, seriesOf, usd,
  type Data, type DimId, type Group, type Measure, type Metrics, type Preset, type View,
} from "./model";
import "./usage.css";

const RANGES: [string, number][] = [["24 hours", 24], ["3 days", 72], ["7 days", 168], ["30 days", 720], ["90 days", 2160]];
const START: View = { subject: "network", measure: "bytes", group: "app", filters: {}, hours: 24, from: 0, to: 0, gran: "hour" };
const FIRST_ROWS = 12;

/** Keep a view answerable: a measure of its subject, a grouping it has, a granularity that fits */
export function settle(v: View): View {
  let m = measureOf(v.measure);
  if (m.subject !== v.subject) m = MEASURES.find((x) => x.subject === v.subject)!;
  const filters = Object.fromEntries(Object.entries(v.filters).filter(([k]) => m.dims.includes(k as DimId))) as View["filters"];
  const group = m.dims.includes(v.group) ? v.group : m.dims[0];
  const r = rangeOf(v);
  const finest = finestOf({ measure: m.id, group, filters }, r.from);
  const gran = gransFor(r.to - r.from, finest).includes(v.gran) ? v.gran : defaultGran(r.to - r.from, finest);
  return { ...v, measure: m.id, filters, group, gran };
}

export function fromPreset(p: Preset): View {
  const v: View = { ...START, hours: p.subject === "ai" ? 168 : 24, ...p };
  const r = rangeOf(v);
  return settle({ ...v, gran: defaultGran(r.to - r.from, measureOf(v.measure).finest) });
}

/** Narrow to one name and show what it is made of. Network history keeps pairs of app, service and
 * network, and interface totals on their own, so there the older of two other filters gives way. */
function withFilter(v: View, dim: DimId, key: string): View {
  const m = measureOf(v.measure);
  const split: DimId | null = m.split ? "split" : null;
  if (v.subject === "ai") {
    const filters = { ...v.filters, [dim]: key };
    const free = m.dims.filter((d) => filters[d] == null && d !== "split");
    return { ...v, filters, group: free.find((d) => d !== "billing") ?? free[0] ?? split ?? dim };
  }
  if (dim === "interface") return { ...v, filters: { interface: key }, group: split ?? dim };
  const others = (["app", "service", "network"] as DimId[]).filter((d) => d !== dim && v.filters[d] != null);
  const kept = others[others.length - 1];
  return { ...v, filters: kept ? { [kept]: v.filters[kept], [dim]: key } : { [dim]: key }, group: kept ? (split ?? dim) : dim === "app" ? "network" : "app" };
}

interface Col {
  id: string;
  label: string;
  hint?: string;
  get: (g: Group) => number | null;
  show: (v: number | null) => ReactNode;
}
const dur = (v: number | null) => (v == null ? "—" : v >= 60_000 ? `${(v / 60_000).toFixed(1)} min` : v >= 1000 ? `${(v / 1000).toFixed(1)} s` : `${Math.round(v)} ms`);
function columns(m: Measure, group: DimId): Col[] {
  if (group === "split") return [{ id: "value", label: m.label, get: (g) => g.value, show: (v) => fmt(m.unit, v) }];
  const c = (id: string, label: string, unit: Measure["unit"], hint?: string): Col => ({ id, label, hint, get: (g) => g.m[id] ?? null, show: (v) => fmt(unit, v) });
  const failed = c("failed", "Failed", "count");
  const avg: Col = { id: "avg", label: "Average time", get: (g) => (g.m.ms != null && g.m.timed ? g.m.ms / g.m.timed : null), show: dur };
  if (m.source === "net") return [c("in", "Download", "bytes"), c("out", "Upload", "bytes"), { id: "both", label: "Total", get: (g) => add(g.m.in, g.m.out), show: (v) => fmt("bytes", v) }];
  if (m.source === "traffic") return [c("in", "Received", "bytes"), c("out", "Sent", "bytes"), c("answers", "Answers seen", "count", "Inferred from the timing of encrypted traffic")];
  if (m.source === "tools") return [c("calls", "Calls", "count"), failed, avg, { id: "ms", label: "Total time", get: (g) => g.m.ms ?? null, show: dur }];
  return [
    c("calls", "Requests", "count"),
    failed,
    c("inp", "New input", "count", "Input tokens not served from a cache"),
    c("cached", "Cached", "count", "Input tokens served from a cache"),
    c("out", "Output", "count", "Output tokens"),
    c("reported", "Reported cost", "usd", "Stated by the program, pay-per-use billing"),
    c("estimated", "Est. API cost", "usd", "Reported tokens at public API prices"),
    c("subscription", "Plan usage", "usd", "What plan-covered requests would cost at API prices; not charged"),
    avg,
  ];
}

const HOW = { observed: "Measured", reported: "Reported", estimated: "Estimated", inferred: "Inferred" };
let last: View | null = null; // the view survives a look at something else

const dateInput = (t: number) => {
  const d = new Date(t * 1000);
  return new Date(d.getTime() - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 10);
};

/** Loads a view's data; refreshed once a minute while it reaches to now and the window is shown */
export function useUsage(v: View, appName: (id: string) => string) {
  const [data, setData] = useState<{ key: string; d: Data } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const names = useRef(appName);
  names.current = appName;
  // the query depends on which stored table answers the view, not on every click
  const key = JSON.stringify([v.subject, measureOf(v.measure).source, v.subject === "network" ? [v.group, Object.keys(v.filters)] : 0, v.hours, v.from, v.to, v.gran]);
  useEffect(() => {
    let alive = true;
    const r = rangeOf(v);
    load(v, boundsOf(r.from, r.to, v.gran), (id) => names.current(id)).then(
      (d) => {
        if (!alive) return;
        setData({ key, d });
        setError(null);
      },
      (e) => alive && setError(String(e)),
    );
    return () => {
      alive = false;
    };
  }, [key, tick]);
  useEffect(() => {
    if (v.hours == null) return;
    const t = setInterval(() => isShown() && setTick((x) => x + 1), 60_000);
    return () => clearInterval(t);
  }, [v.hours]);
  return { data: data?.d ?? null, stale: data?.key !== key, error };
}

const COLUMNS_CSV: Record<string, [string, string][]> = {
  net: [["in", "bytes_received"], ["out", "bytes_sent"]],
  traffic: [["in", "bytes_received"], ["out", "bytes_sent"], ["answers", "answers_inferred"]],
  tools: [["calls", "tool_calls"], ["failed", "failed"], ["ms", "total_ms"]],
  calls: [
    ["calls", "requests"], ["failed", "failed"], ["inp", "new_input_tokens"], ["cached", "cached_input_tokens"], ["out", "output_tokens"],
    ["reported", "reported_cost_usd"], ["estimated", "estimated_api_cost_usd"], ["subscription", "subscription_value_usd"], ["ms", "total_ms"],
  ],
};
interface Shown {
  rows: Data["rows"];
  groups: Group[];
  total: number | null;
  series: ReturnType<typeof seriesOf>;
  noTokens: number;
  noCost: number;
  data: Data;
  v: View;
  m: Measure;
}
/** One line per period and name. A value nobody reported is an empty cell, and a period without any
 * record is a line of its own with nothing but its recorded share, so neither reads as zero. For AI
 * the share is stated only where it is none: whether a program reported all along isn't known. */
function toCsv({ data, rows, groups, v, m }: Shown): string {
  const iso = (t: number) => new Date(t * 1000).toISOString();
  const span = (i: number) => [iso(data.bounds[i]), iso(data.bounds[i + 1]), v.subject === "network" || data.covered[i] === 0 ? Math.round(data.covered[i] * 100) : null];
  const blank = (used: Set<number>, values: number) =>
    data.covered.flatMap((c, i) => (c === 0 && !used.has(i) ? [{ bin: i, line: [...span(i), ...new Array(values + 1).fill(null)] }] : []));
  const lines = (known: { bin: number; line: (string | number | null)[] }[], values: number) =>
    [...known, ...blank(new Set(known.map((k) => k.bin)), values)].sort((a, b) => a.bin - b.bin).map((k) => k.line);
  const head = ["period_start_utc", "period_end_utc", "period_recorded_percent", (v.group === "split" ? m.split!.label : DIM[v.group].label).toLowerCase().replace(/ /g, "_")];
  if (v.group === "split") return csv([[...head, m.unit === "bytes" ? "bytes" : "tokens"], ...lines(groups.flatMap((g) => g.bins.flatMap((x, i) => (x == null ? [] : [{ bin: i, line: [...span(i), g.key, x] }]))), 1)]);
  const cols = COLUMNS_CSV[m.source];
  const cells = new Map<string, { bin: number; name: string; m: Metrics }>();
  for (const r of rows) {
    const name = r.d[v.group] || NONE;
    const id = `${r.bin} ${name}`;
    let e = cells.get(id);
    if (!e) cells.set(id, (e = { bin: r.bin, name, m: {} }));
    for (const [k] of cols) e.m[k] = add(e.m[k], r.m[k]);
  }
  const sorted = [...cells.values()].sort((a, b) => a.bin - b.bin || a.name.localeCompare(b.name));
  return csv([[...head, ...cols.map(([, t]) => t)], ...lines(sorted.map((e) => ({ bin: e.bin, line: [...span(e.bin), nameOf(e.name), ...cols.map(([k]) => e.m[k])] })), cols.length)]);
}

export default function Explorer({ preset, appName }: { preset?: Preset; appName: (id: string) => string }) {
  const nav = useNav();
  const { set: setFocus } = useFocus();
  const [v, setV] = useState<View>(() => preset ? fromPreset(preset) : (last ?? START));
  last = v;
  const [sort, setSort] = useState<{ id: string; desc: boolean } | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const [all, setAll] = useState(false);
  const up = (p: Partial<View>) => {
    setMsg(null);
    setV((x) => settle({ ...x, ...p }));
  };
  const m = measureOf(v.measure);
  const range = rangeOf(v);
  const { data, stale, error } = useUsage(v, appName);

  const fresh = useMemo<Shown | null>(() => {
    if (!data || stale) return null;
    const bins = data.bounds.length - 1;
    const rows = filterRows(data.rows, v.filters);
    const groups = groupRows(rows, v.group, m, bins);
    const count = (k: string) => rows.reduce((a, r) => a + (r.m[k] ?? 0), 0);
    return {
      rows, groups, data, v, m,
      total: groups.reduce<number | null>((a, g) => add(a, g.value), null),
      series: seriesOf(groups, groupRows(data.rows, v.group, m, bins)),
      noTokens: count("noTokens"),
      noCost: count("noCost"),
    };
  }, [data, stale, v]);
  // while the next answer loads, the previous picture stays, dimmed
  const shown = useRef<Shown | null>(null);
  if (fresh) shown.current = fresh;
  const cur = shown.current;

  const cols = cur ? columns(cur.m, cur.v.group) : [];
  const s = sort && (sort.id === "name" || cols.some((c) => c.id === sort.id)) ? sort : null;
  const table = useMemo(() => {
    if (!cur || !s) return cur?.groups ?? [];
    if (s.id === "name") return [...cur.groups].sort((a, b) => nameOf(a.key).localeCompare(nameOf(b.key)) * (s.desc ? -1 : 1));
    const get = cols.find((c) => c.id === s.id)!.get;
    // unknown values go last in either direction
    return [...cur.groups].sort((a, b) => {
      const [x, y] = [get(a), get(b)];
      return x == null || y == null ? Number(x == null) - Number(y == null) : s.desc ? y - x : x - y;
    });
  }, [cur, s?.id, s?.desc]);

  const finest = finestOf(v, range.from);
  const finerThan = (span: number, from: number) => gransFor(span, finestOf(v, from)).find((g) => GRANS.findIndex(([x]) => x === g) < GRANS.findIndex(([x]) => x === v.gran));
  const canZoom = !!data && !stale && v.gran !== m.finest && !!finerThan(data.bounds[1] - data.bounds[0], data.bounds[data.bounds.length - 2]);
  const closer = (bin: number) => {
    const [from, to] = [data!.bounds[bin], data!.bounds[bin + 1]];
    const gran = finerThan(to - from, from);
    if (gran) up({ hours: null, from, to, gran });
    else setMsg("Hours of that day are no longer kept, only its total.");
  };
  const exportCsv = () =>
    cur &&
    saveCsv(`trinetra-${cur.v.subject}-${cur.m.id}-by-${cur.v.group}`, toCsv(cur)).then(
      (p) => p && setMsg(`Saved to ${p}`),
      (e) => setMsg(`Export failed: ${String(e)}`),
    );
  const regroup = (g: DimId) => {
    // interface totals are a separate account: filters of one don't apply to the other
    const isIface = v.group === "interface" || v.filters.interface != null;
    up({ group: g, filters: v.subject === "network" && g !== "split" && (g === "interface") !== isIface ? {} : v.filters });
  };

  const filters = Object.entries(v.filters) as [DimId, string][];
  const empty = !!cur && cur.series.length === 0;
  const blind = cur && !empty ? cur.data.covered.filter((c, i) => c < 0.02 && cur.data.bounds[i] < Date.now() / 1000).length : 0;
  const head = (id: string, label: string, firstDesc: boolean) => (
    <button onClick={() => setSort({ id, desc: s?.id === id ? !s.desc : firstDesc })}>
      {label}
      {s?.id === id && <span aria-hidden="true">{s.desc ? " ↓" : " ↑"}</span>}
    </button>
  );
  const ariaSort = (id: string) => (s?.id === id ? (s.desc ? "descending" : "ascending") : undefined);
  return (
    <div className="ux">
      <header className="ux-head">
        <div>
          <h1 tabIndex={-1}>Usage Explorer</h1>
          <p className="ey-muted">What was used, when, and by what. All of it is stored on this computer.</p>
        </div>
        <div className="ey-seg" role="group" aria-label="What to analyse">
          <button aria-pressed={v.subject === "network"} onClick={() => v.subject !== "network" && up({ subject: "network", measure: "bytes", group: "app", filters: {}, hours: 24, gran: "hour" })}>
            Network
          </button>
          <button aria-pressed={v.subject === "ai"} onClick={() => v.subject !== "ai" && up({ subject: "ai", measure: "calls", group: "model", filters: {}, hours: 168, gran: "day" })}>
            AI
          </button>
        </div>
      </header>

      <div className="ux-controls">
        <label>
          <span>Measure</span>
          <select value={v.measure} onChange={(e) => up({ measure: e.target.value as View["measure"] })}>
            {MEASURES.filter((x) => x.subject === v.subject).map((x) => (
              <option key={x.id} value={x.id}>
                {x.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          <span>Group by</span>
          <select value={v.group} onChange={(e) => regroup(e.target.value as DimId)}>
            {m.dims.map((d) => (
              <option key={d} value={d}>
                {d === "split" ? m.split!.label : DIM[d].label}
              </option>
            ))}
          </select>
        </label>
        <div className="ux-field">
          <span>Range</span>
          <div className="ey-seg" role="group" aria-label="Range">
            {RANGES.map(([t, h]) => (
              <button key={h} aria-pressed={v.hours === h} onClick={() => up({ hours: h, gran: defaultGran(h * 3600, finestOf(v, Date.now() / 1000 - h * 3600)) })}>
                {t}
              </button>
            ))}
          </div>
        </div>
        <div className="ux-field">
          <span>Dates</span>
          <span className={"ux-datebox" + (v.hours == null ? " on" : "")}>
            <input
              type="date"
              aria-label="From date"
              value={dateInput(range.from)}
              max={dateInput(range.to - 1)}
              onChange={(e) => {
                const t = new Date(`${e.target.value}T00:00`).getTime() / 1000;
                if (t < range.to) up({ hours: null, from: t, to: range.to });
              }}
            />
            –
            <input
              type="date"
              aria-label="To date"
              value={dateInput(range.to - 1)}
              min={dateInput(range.from)}
              max={dateInput(Date.now() / 1000)}
              onChange={(e) => {
                const d = new Date(`${e.target.value}T00:00`);
                d.setDate(d.getDate() + 1);
                const t = Math.min(d.getTime() / 1000, Math.ceil(Date.now() / 1000));
                if (t > range.from) up({ hours: null, from: range.from, to: t });
              }}
            />
          </span>
        </div>
        <label>
          <span>Every</span>
          <select value={v.gran} onChange={(e) => up({ gran: e.target.value as View["gran"] })}>
            {GRANS.filter(([g]) => gransFor(range.to - range.from, finest).includes(g)).map(([g, t]) => (
              <option key={g} value={g}>
                {t}
              </option>
            ))}
          </select>
        </label>
      </div>

      {filters.length > 0 && (
        <div className="ux-filters" role="group" aria-label="Filters">
          {filters.map(([d, k]) => (
            <button key={d} className="ux-chip" title="Remove this filter" onClick={() => up({ filters: Object.fromEntries(filters.filter(([x]) => x !== d)), group: d })}>
              <em>{DIM[d].label}</em> {nameOf(k)} <span aria-hidden="true">×</span>
            </button>
          ))}
          {filters.length > 1 && (
            <button className="ey-link" onClick={() => up({ filters: {}, group: filters[0][0] })}>
              Clear
            </button>
          )}
          {v.subject === "network" ? (
            <button className="ey-link ux-support" onClick={() => nav.push({ section: "sessions" })}>
              See live connections →
            </button>
          ) : (
            m.source !== "traffic" && (
              <button
                className="ey-link ux-support"
                onClick={() => {
                  setFocus({ range: { from: range.from * 1000, to: range.to * 1000 } });
                  nav.push({ section: "traces" });
                }}
              >
                Open the agent runs behind this →
              </button>
            )
          )}
        </div>
      )}

      {error && <p className="ux-notes">Usage couldn’t be read: {error}</p>}
      {!cur && !error && <p className="ux-empty">Reading history…</p>}
      {cur && (
        <div className={"ux-body" + (stale ? " stale" : "")} aria-busy={stale}>
          <div className="ux-total">
            <span className="ux-big">{cur.total == null ? "Unknown" : fmt(cur.m.unit, cur.total)}</span>
            <span>
              <b>{cur.m.label}</b>
              <i className={`ux-how ${cur.m.how}`}>{HOW[cur.m.how]}</i>
              <br />
              <span className="ey-muted">{cur.m.what}</span>
            </span>
            <button className="sm-btn ux-csv" onClick={exportCsv} disabled={cur.rows.length === 0}>
              Export CSV
            </button>
          </div>
          {msg && (
            <p className="sm-msg" role="status">
              {msg}
            </p>
          )}
          {empty ? (
            <Empty s={cur} filtered={filters.length > 0} onTraffic={() => up({ measure: "traffic", group: "service", filters: {} })} />
          ) : (
            <>
              <Chart
                series={cur.series}
                bounds={cur.data.bounds}
                covered={cur.data.covered}
                gran={cur.v.gran}
                unit={cur.m.unit}
                onPick={canZoom ? closer : undefined}
                label={`${cur.m.label} by ${DIM[cur.v.group].label.toLowerCase()} over time. The table below has the same figures.`}
              />
              {cur.series.length > 1 && (
                <ul className="ux-legend" aria-label="Legend">
                  {cur.series.map((x) => (
                    <li key={x.key}>
                      <i style={{ background: x.color }} />
                      {nameOf(x.key)}
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
          <p className="ux-notes">
            {canZoom && !empty && "Click a period to look closer. "}
            {blind > 0 && `${blind} of ${cur.data.covered.length} periods ${blind === 1 ? "was" : "were"} not recorded (dotted); that is not the same as zero. `}
            {cur.m.unit === "usd" && !empty && cur.noCost > 0 && `${compact(cur.noCost)} requests have no known price and are not included. `}
            {cur.m.id === "tokens" && !empty && cur.noTokens > 0 && `${compact(cur.noTokens)} requests did not report every token count; what is missing is not included. `}
            {cur.data.notes.join(" ")}
          </p>

          {cur.rows.length > 0 && (
            <div className="ux-tablewrap">
              <table className="ux-table">
                <thead>
                  <tr>
                    <th aria-sort={ariaSort("name")}>{head("name", cur.v.group === "split" ? cur.m.split!.label : DIM[cur.v.group].label, false)}</th>
                    {cols.map((c) => (
                      <th key={c.id} className="n" title={c.hint} aria-sort={ariaSort(c.id)}>
                        {head(c.id, c.label, true)}
                      </th>
                    ))}
                    <th className="n">Share</th>
                  </tr>
                </thead>
                <tbody>
                  {(all ? table : table.slice(0, FIRST_ROWS)).map((g) => {
                    const color = (cur.series.find((x) => x.key === g.key) ?? cur.series.find((x) => x.key === OTHER))?.color;
                    const share = g.value != null && cur.total ? g.value / cur.total : null;
                    return (
                      <tr key={g.key}>
                        <td>
                          <i className="ux-dot" style={{ background: g.value ? color : "transparent" }} />
                          {cur.v.group !== "split" && v.filters[cur.v.group] == null ? (
                            <button className="ux-name" onClick={() => setV((x) => settle(withFilter(x, cur.v.group, g.key)))} title={`Narrow to ${nameOf(g.key)}`}>
                              {nameOf(g.key)}
                            </button>
                          ) : (
                            nameOf(g.key)
                          )}
                        </td>
                        {cols.map((c) => {
                          const x = c.get(g);
                          return (
                            <td key={c.id} className={"n" + (x == null ? " unk" : "")} title={x == null ? "Not known or not applicable" : undefined}>
                              {c.show(x)}
                            </td>
                          );
                        })}
                        <td className={"n" + (share == null ? " unk" : "")}>
                          {share == null ? (
                            "—"
                          ) : (
                            <>
                              <span className="ux-bar" aria-hidden="true">
                                <i style={{ width: `${share * 100}%` }} />
                              </span>
                              <span className="ux-pct">{share > 0 && share < 0.01 ? "<1" : Math.round(share * 100)}%</span>
                            </>
                          )}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
              {table.length > FIRST_ROWS && (
                <button className="ey-link ux-all" onClick={() => setAll(!all)}>
                  {all ? "Show fewer" : `Show all ${table.length} ${DIM[cur.v.group].plural}`}
                </button>
              )}
            </div>
          )}
          {cur.m.source === "calls" && cur.rows.length > 0 && (
            <p className="ux-notes">Cost appears three ways and they are never added together: stated by the program, estimated from public prices, and the value of requests a plan already covers.</p>
          )}
        </div>
      )}
    </div>
  );
}

/** Nothing to draw: say which nothing it is */
function Empty({ s: { m, data, rows, noCost, noTokens }, filtered, onTraffic }: { s: Shown; filtered: boolean; onTraffic: () => void }) {
  const say = (t: string) => <p className="ux-empty">{t}</p>;
  if (m.unit === "usd" && noCost > 0) return say(`${compact(noCost)} requests were reported without a known price, so this total is unknown, not ${usd(0)}.`);
  if (m.id === "tokens" && noTokens > 0) return say(`${compact(noTokens)} requests were reported without token counts, so this total is unknown, not zero.`);
  if (m.unit === "usd" && rows.length > 0) return say(`No request here has ${m.id === "subscription" ? "plan-covered usage" : m.id === "reported" ? "a reported cost" : "an estimated cost"}. The table shows what was reported.`);
  if (filtered) return say("Nothing matches these filters in this range.");
  if (m.subject === "network") return say("No traffic was recorded in this range.");
  if (m.source === "traffic") {
    if (data.since == null) return say("No AI traffic has been recorded yet. Turn on AI tracking in Settings to see it.");
    return say(m.id === "answers" ? "No answers were recognised in this range. That doesn’t mean none were given." : "No traffic to AI services was seen in this range.");
  }
  return (
    <div className="ux-empty">
      <p>
        {data.since == null ? "No AI program has reported its work to Trinetra yet." : "No AI program reported this in this range."} AI may still have been used: only programs set up to report show their requests, tokens and costs.
      </p>
      <button className="ey-link" onClick={onTraffic}>
        See AI traffic measured on the network →
      </button>
    </div>
  );
}
