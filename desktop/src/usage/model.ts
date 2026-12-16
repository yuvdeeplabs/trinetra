// Usage Explorer: one model for network and AI use. A source gives rows (period, dimensions,
// metrics); a measure picks what is drawn; grouping and filtering are the same for all of them.
// A metric nobody reported is null and stays null through every sum: unknown is never zero.
import { acctReport, type Granularity } from "../history/acctApi";
import { friendlyInterface, formatBytes } from "../api";
import { usageAi, usageNetwork, type Pair } from "../tools/api";

export type Subject = "network" | "ai";
export type Gran = "5min" | "hour" | "day" | "week";
export type SourceId = "net" | "iface" | "calls" | "tools" | "traffic";
export type DimId = "app" | "service" | "network" | "interface" | "provider" | "model" | "place" | "billing" | "tool" | "server" | "split";
export type MeasureId = "bytes" | "down" | "up" | "calls" | "tokens" | "reported" | "estimated" | "subscription" | "tools" | "traffic" | "answers";

export interface View {
  subject: Subject;
  measure: MeasureId;
  group: DimId;
  filters: Partial<Record<DimId, string>>;
  /** Hours back from now, or a fixed range (unix seconds) */
  hours: number | null;
  from: number;
  to: number;
  gran: Gran;
}
/** What another page asks the explorer to open on */
export type Preset = Partial<Pick<View, "subject" | "measure" | "group" | "filters" | "hours">>;

export type Metrics = Record<string, number | null>;
export interface Row {
  bin: number;
  d: Partial<Record<DimId, string>>;
  m: Metrics;
}

export const DIM: Record<DimId, { label: string; plural: string }> = {
  app: { label: "Application", plural: "applications" },
  service: { label: "Service", plural: "services" },
  network: { label: "Destination network", plural: "networks" },
  interface: { label: "Interface", plural: "interfaces" },
  provider: { label: "Provider", plural: "providers" },
  model: { label: "Model", plural: "models" },
  place: { label: "Local or cloud", plural: "places" },
  billing: { label: "Billing", plural: "billing kinds" },
  tool: { label: "Tool", plural: "tools" },
  server: { label: "MCP server", plural: "servers" },
  split: { label: "Type", plural: "types" },
};
const BILLING: Record<string, string> = { charged: "Pay per use", subscription: "Subscription", web: "Web app", local: "Local", unknown: "Not reported" };
const PLACE: Record<string, string> = { local: "This computer", remote: "Your network", cloud: "Cloud", unknown: "Not reported" };

export interface Measure {
  id: MeasureId;
  subject: Subject;
  label: string;
  /** One plain sentence: what it is and how it is known */
  what: string;
  how: "observed" | "reported" | "estimated" | "inferred";
  source: SourceId;
  unit: "bytes" | "count" | "usd";
  value: (m: Metrics) => number | null;
  dims: DimId[];
  /** The "Type" grouping: parts of this measure */
  split?: { label: string; parts: [string, string][] };
  finest: Gran;
}
/** null when nothing is known, else the sum of what is */
export const add = (...v: (number | null | undefined)[]) => v.reduce<number | null>((a, x) => (x == null ? a : (a ?? 0) + x), null);

const NET: DimId[] = ["app", "service", "network", "interface"];
const CALLS: DimId[] = ["app", "provider", "model", "place", "billing"];
const INOUT: Measure["split"] = { label: "Direction", parts: [["in", "Download"], ["out", "Upload"]] };
export const MEASURES: Measure[] = [
  { id: "bytes", subject: "network", label: "All traffic", what: "Download and upload together, measured on this computer.", how: "observed", source: "net", unit: "bytes", value: (m) => add(m.in, m.out), dims: [...NET, "split"], split: INOUT, finest: "5min" },
  { id: "down", subject: "network", label: "Download", what: "Data received, measured on this computer.", how: "observed", source: "net", unit: "bytes", value: (m) => m.in, dims: NET, finest: "5min" },
  { id: "up", subject: "network", label: "Upload", what: "Data sent, measured on this computer.", how: "observed", source: "net", unit: "bytes", value: (m) => m.out, dims: NET, finest: "5min" },
  { id: "calls", subject: "ai", label: "Requests", what: "Model calls reported by AI programs. Programs that report nothing are not counted.", how: "reported", source: "calls", unit: "count", value: (m) => m.calls, dims: CALLS, finest: "5min" },
  { id: "tokens", subject: "ai", label: "Tokens", what: "Token counts reported with each request. Cached input is counted once.", how: "reported", source: "calls", unit: "count", value: (m) => add(m.inp, m.cached, m.out), dims: [...CALLS, "split"], split: { label: "Token type", parts: [["inp", "New input"], ["cached", "Cached input"], ["out", "Output"]] }, finest: "5min" },
  { id: "reported", subject: "ai", label: "Reported cost", what: "Cost stated by the program that made the request, for pay-per-use billing.", how: "reported", source: "calls", unit: "usd", value: (m) => m.reported, dims: CALLS, finest: "5min" },
  { id: "estimated", subject: "ai", label: "Estimated API cost", what: "Reported tokens at public API prices. An estimate, not a bill.", how: "estimated", source: "calls", unit: "usd", value: (m) => m.estimated, dims: CALLS, finest: "5min" },
  { id: "subscription", subject: "ai", label: "Subscription usage", what: "What plan-covered requests would cost at API prices. You were not charged this.", how: "estimated", source: "calls", unit: "usd", value: (m) => m.subscription, dims: CALLS, finest: "5min" },
  { id: "tools", subject: "ai", label: "Tool calls", what: "Tools used by AI agents, as the agents reported them.", how: "reported", source: "tools", unit: "count", value: (m) => m.calls, dims: ["tool", "app", "server"], finest: "5min" },
  { id: "traffic", subject: "ai", label: "AI traffic", what: "Data exchanged with AI services, measured on the network. Says nothing about tokens or cost.", how: "observed", source: "traffic", unit: "bytes", value: (m) => add(m.in, m.out), dims: ["app", "service", "provider", "place", "split"], split: { label: "Direction", parts: [["in", "Received"], ["out", "Sent"]] }, finest: "hour" },
  { id: "answers", subject: "ai", label: "Answers seen", what: "Answers recognised from the timing of encrypted traffic. Inferred, and never added to requests.", how: "inferred", source: "traffic", unit: "count", value: (m) => m.answers, dims: ["app", "service", "provider", "place"], finest: "hour" },
];
export const measureOf = (id: MeasureId) => MEASURES.find((m) => m.id === id)!;

// ---------------------------------------------------------------- periods
const SECS: Record<Gran, number> = { "5min": 300, hour: 3600, day: 86_400, week: 604_800 };
export const GRANS: [Gran, string][] = [["5min", "5 minutes"], ["hour", "Hour"], ["day", "Day"], ["week", "Week"]];
const MAX_BINS = 320;
const order: Gran[] = ["5min", "hour", "day", "week"];

export const rangeOf = (v: View, now = Date.now() / 1000) => (v.hours != null ? { from: now - v.hours * 3600, to: now } : { from: v.from, to: v.to });
/** Hours back that network detail finer than a day is kept; the last answer says */
let detailHours = 24;
const inDetail = (from: number) => from >= Date.now() / 1000 - (detailHours + 1) * 3600;
/** The finest period a view can be answered in from `from` on: older app, service and network
 * history is kept as daily totals */
export function finestOf(v: Pick<View, "measure" | "group" | "filters">, from: number): Gran {
  const m = measureOf(v.measure);
  return m.source === "net" && v.group !== "interface" && v.filters.interface == null && !inDetail(from) ? "day" : m.finest;
}
/** Granularities that make sense for a range: enough periods to see a shape, few enough to draw */
export function gransFor(span: number, finest: Gran): Gran[] {
  const ok = order.filter((g) => order.indexOf(g) >= order.indexOf(finest) && span / SECS[g] <= MAX_BINS && (span / SECS[g] >= 2 || g === finest || (g === "day" && span >= SECS.day)));
  return ok.length ? ok : ["week"];
}
export function defaultGran(span: number, finest: Gran): Gran {
  const ok = gransFor(span, finest);
  return ok.find((g) => span / SECS[g] <= 64) ?? ok[ok.length - 1];
}
/** Period edges in local time (days and weeks follow the calendar, also across clock changes) */
export function boundsOf(from: number, to: number, gran: Gran): number[] {
  const d = new Date(from * 1000);
  if (gran === "5min") d.setMinutes(Math.floor(d.getMinutes() / 5) * 5, 0, 0);
  else if (gran === "hour") d.setMinutes(0, 0, 0);
  else d.setHours(0, 0, 0, 0);
  if (gran === "week") d.setDate(d.getDate() - ((d.getDay() + 6) % 7));
  const out = [Math.floor(d.getTime() / 1000)];
  while (out[out.length - 1] < to && out.length < 1000) {
    if (gran === "day") d.setDate(d.getDate() + 1);
    else if (gran === "week") d.setDate(d.getDate() + 7);
    else d.setTime(d.getTime() + SECS[gran] * 1000);
    out.push(Math.floor(d.getTime() / 1000));
  }
  return out;
}

// ---------------------------------------------------------------- data
export interface Data {
  rows: Row[];
  bounds: number[];
  /** Share of each period that was recorded (0 to 1) */
  covered: number[];
  notes: string[];
  /** Oldest record of this source, unix seconds; null: nothing stored yet */
  since: number | null;
}

/** Stored pairs answer a question about at most two of app, service and network */
export function pairFor(group: DimId, filters: View["filters"]): Pair {
  const used = new Set<DimId>([group, ...(Object.keys(filters) as DimId[])]);
  if (used.has("network")) return used.has("service") && !used.has("app") ? "serviceNetwork" : "appNetwork";
  return "appService";
}

const sinceCover = (bounds: number[], since: number | null) => bounds.slice(0, -1).map((b, i) => (since == null || bounds[i + 1] <= since ? 0 : b >= since ? 1 : (bounds[i + 1] - since) / (bounds[i + 1] - b)));

export async function load(v: View, bounds: number[], appName: (id: string) => string): Promise<Data> {
  const m = measureOf(v.measure);
  if (v.subject === "network" && (v.group === "interface" || v.filters.interface != null)) return loadInterfaces(v, bounds);
  if (v.subject === "network") {
    const pair = pairFor(v.group, v.filters);
    const u = await usageNetwork(pair, bounds);
    detailHours = u.retentionHours;
    const daily = v.gran === "day" || v.gran === "week";
    const net = (c: { b: string; label: string }) => c.label || (c.b ? `AS${c.b}` : "");
    return {
      bounds,
      covered: u.covered,
      since: u.oldest,
      notes: [
        daily
          ? `Daily totals by application, service and network are kept for ${u.dailyDays} days; hours and minutes for ${u.retentionHours} hours.`
          : `Hours and minutes are kept for ${u.retentionHours} hours; older use is kept as daily totals for ${u.dailyDays} days.`,
      ],
      rows: u.cells.map((c) => ({
        bin: c.bin,
        d: pair === "appService" ? { app: appName(c.a), service: c.b } : pair === "appNetwork" ? { app: appName(c.a), network: net(c) } : { service: c.a, network: net(c) },
        m: { in: c.bytesIn, out: c.bytesOut },
      })),
    };
  }
  const u = await usageAi(bounds);
  const notes = u.truncated ? ["There is more telemetry in this range than one query reads; a shorter range shows all of it."] : [];
  if (m.source === "traffic")
    return {
      bounds,
      since: u.traffic_since,
      covered: sinceCover(bounds, u.traffic_since),
      notes: [...notes, "AI traffic is stored per hour for 90 days."],
      rows: u.traffic.map((c) => ({ bin: c.bin, d: { app: c.app, service: c.service, provider: c.provider, place: PLACE[c.place] ?? c.place }, m: { in: c.bytes_in, out: c.bytes_out, answers: c.answers || null } })),
    };
  const since = { since: u.reported_since, covered: sinceCover(bounds, u.reported_since) };
  if (m.source === "tools")
    return { bounds, ...since, notes: [...notes, "Agent reports are kept for 30 days."], rows: u.tools.map((c) => ({ bin: c.bin, d: { tool: c.tool, app: c.app, server: c.server ?? "Built in" }, m: { calls: c.calls, failed: c.failed, ms: c.ms, timed: c.timed } })) };
  const rows = u.calls.map((c) => {
    const plan = c.billing === "subscription";
    return {
      bin: c.bin,
      d: { app: c.app, provider: c.provider, model: c.model ?? "", place: c.place === "local" ? "Local" : PLACE[c.place], billing: BILLING[c.billing] },
      m: {
        calls: c.calls, failed: c.failed, inp: c.inp, cached: c.cached, out: c.out,
        noTokens: Math.max(c.inp_unknown, c.out_unknown),
        reported: plan ? null : c.usd_reported,
        estimated: plan ? null : c.usd_estimated,
        subscription: plan ? add(c.usd_reported, c.usd_estimated) : null,
        noCost: c.usd_unknown, ms: c.ms, timed: c.timed,
      },
    };
  });
  return { bounds, ...since, notes: [...notes, "Agent reports are kept for 30 days."], rows };
}

const ACCT: Record<Gran, Granularity> = { "5min": "fivemin", hour: "hour", day: "day", week: "week" };
/** Interface totals come from the operating system's counters, which go back months */
async function loadInterfaces(v: View, bounds: number[]): Promise<Data> {
  const req = { from: bounds[0], to: bounds[bounds.length - 1], granularity: ACCT[v.gran] };
  const all = await acctReport({ ...req, interface: null });
  // VPN and virtual adapters carry the same bytes a second time, so only internet interfaces stack
  const list = all.interfaces.filter((i) => i.internet).slice(0, 12);
  const reports = await Promise.all(list.map((i) => acctReport({ ...req, interface: i.id })));
  const binOf = (t: number) => {
    let lo = 0;
    let hi = bounds.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (bounds[mid] <= t) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  };
  const rows: Row[] = [];
  reports.forEach((r, k) =>
    r.periods.forEach((p) => {
      const bin = binOf(p.start);
      if (p.state !== "unavailable" && bin < bounds.length - 1 && p.start >= bounds[0]) rows.push({ bin, d: { interface: friendlyInterface(list[k].name) }, m: { in: p.rx + p.recRx, out: p.tx + p.recTx } });
    }),
  );
  const secs = new Array(bounds.length - 1).fill(0);
  all.periods.forEach((p) => {
    const bin = binOf(p.start);
    if (bin < secs.length && p.start >= bounds[0] && p.state !== "unavailable") secs[bin] += p.state === "measured" ? p.end - p.start : Math.max(p.measuredSecs, 1);
  });
  const now = Date.now() / 1000;
  const covered = secs.map((s, i) => Math.min(1, s / Math.max(1, Math.min(bounds[i + 1], now) - bounds[i])));
  return { rows, bounds, covered, since: all.recordingSince, notes: ["From the operating system's counters. VPN and virtual adapters are left out: they carry the same data a second time."] };
}

// ---------------------------------------------------------------- grouping
export const NONE = "\u0000none";
export const OTHER = "\u0000other";
export const nameOf = (k: string) => (k === OTHER ? "Everything else" : k === NONE ? "Not identified" : k);

export interface Group {
  key: string;
  value: number | null;
  m: Metrics;
  bins: (number | null)[];
}

export function filterRows(rows: Row[], f: View["filters"]): Row[] {
  const fs = Object.entries(f) as [DimId, string][];
  return fs.length ? rows.filter((r) => fs.every(([k, want]) => (r.d[k] || NONE) === want)) : rows;
}

export function groupRows(rows: Row[], group: DimId, m: Measure, bins: number): Group[] {
  if (group === "split" && m.split)
    return m.split.parts.map(([key, label]) => {
      const g: Group = { key: label, value: null, m: {}, bins: new Array(bins).fill(null) };
      rows.forEach((r) => {
        g.value = add(g.value, r.m[key]);
        g.bins[r.bin] = add(g.bins[r.bin], r.m[key]);
      });
      return g;
    });
  const by = new Map<string, Group>();
  for (const r of rows) {
    const key = r.d[group] || NONE;
    let g = by.get(key);
    if (!g) by.set(key, (g = { key, value: null, m: {}, bins: new Array(bins).fill(null) }));
    const v = m.value(r.m);
    g.value = add(g.value, v);
    g.bins[r.bin] = add(g.bins[r.bin], v);
    for (const k in r.m) g.m[k] = add(g.m[k], r.m[k]);
  }
  return [...by.values()].sort((a, b) => (b.value ?? -1) - (a.value ?? -1) || a.key.localeCompare(b.key));
}

/** Validated categorical palette for the dark surface, in its fixed order */
const SERIES = ["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23", "#9887ef"];
export const REST = "#5d677a";

/** The drawn series: the largest seven and the rest together. A colour belongs to a name by its rank
 * before filtering, so narrowing the view doesn't repaint what stays. */
export function seriesOf(groups: Group[], unfiltered: Group[]): { key: string; color: string; bins: (number | null)[]; value: number | null }[] {
  const drawn = groups.filter((g) => g.value != null && g.value > 0);
  const top = drawn.slice(0, drawn.length === SERIES.length + 1 ? SERIES.length + 1 : SERIES.length);
  const used = new Set<string>();
  const color = new Map<string, string>();
  const named = top.filter((g) => g.key !== NONE).slice(0, SERIES.length);
  for (const g of named) {
    const c = SERIES[unfiltered.filter((x) => x.key !== NONE).findIndex((x) => x.key === g.key)];
    if (c && !used.has(c)) (used.add(c), color.set(g.key, c));
  }
  for (const g of named) if (!color.has(g.key)) {
    const c = SERIES.find((x) => !used.has(x))!;
    used.add(c);
    color.set(g.key, c);
  }
  const keep = top.filter((g) => color.has(g.key) || g.key === NONE);
  const rest = drawn.filter((g) => !keep.includes(g));
  const out = keep.map((g) => ({ key: g.key, color: color.get(g.key) ?? "#8a94a6", bins: g.bins, value: g.value }));
  if (rest.length) out.push({ key: OTHER, color: REST, value: add(...rest.map((g) => g.value)), bins: rest[0].bins.map((_, i) => add(...rest.map((g) => g.bins[i]))) });
  return out;
}

// ---------------------------------------------------------------- text
export const compact = (n: number) => (n < 10_000 ? Math.round(n).toLocaleString() : n < 1e6 ? `${(n / 1e3).toFixed(n < 1e5 ? 1 : 0)}K` : n < 1e9 ? `${(n / 1e6).toFixed(n < 1e7 ? 2 : 1)}M` : `${(n / 1e9).toFixed(2)}B`);
export const usd = (n: number) => (n === 0 ? "$0" : n < 0.01 ? `$${n.toFixed(4)}` : `$${n < 1000 ? n.toFixed(2) : Math.round(n).toLocaleString()}`);
export const fmt = (unit: Measure["unit"], v: number | null) => (v == null ? "—" : unit === "bytes" ? formatBytes(v) : unit === "usd" ? usd(v) : compact(v));

export function periodText(from: number, to: number, gran: Gran): string {
  const a = new Date(from * 1000);
  const b = new Date(to * 1000);
  const day: Intl.DateTimeFormatOptions = { weekday: "short", month: "short", day: "numeric" };
  if (gran === "day") return a.toLocaleDateString([], day);
  if (gran === "week") return `${a.toLocaleDateString([], { month: "short", day: "numeric" })} – ${new Date(b.getTime() - 1000).toLocaleDateString([], { month: "short", day: "numeric" })}`;
  const t: Intl.DateTimeFormatOptions = { hour: "2-digit", minute: "2-digit" };
  return `${a.toLocaleDateString([], day)}, ${a.toLocaleTimeString([], t)} – ${b.toLocaleTimeString([], t)}`;
}
