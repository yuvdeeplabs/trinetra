// Token view logic without React: ranges in local days, categories, filters, drill-down.
import type { Dim, SessionRow, Tok, TokFilter, TokQuery } from "../api";

export type RangeId = "today" | "yesterday" | "7d" | "30d" | "custom";
export interface Range {
  id: RangeId;
  /** local days, YYYY-MM-DD; only for `custom` */
  from?: string;
  to?: string;
}
export const RANGES: [RangeId, string][] = [["today", "Today"], ["yesterday", "Yesterday"], ["7d", "7 days"], ["30d", "30 days"], ["custom", "Custom"]];

const HOUR = 3_600_000;
const midnight = (ms: number, addDays = 0) => {
  const d = new Date(ms);
  // through the calendar, not by adding 24 hours: days with a clock change are 23 or 25 hours
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + addDays).getTime();
};
export const dayText = (ms: number) => {
  const d = new Date(ms);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
const parseDay = (s: string | undefined, fallback: number) => {
  const m = /^(\d{4})-(\d\d)-(\d\d)$/.exec(s ?? "");
  return m ? new Date(+m[1], +m[2] - 1, +m[3]).getTime() : fallback;
};

export interface Span {
  fromMs: number;
  toMs: number;
  bins: number;
  /** the last bin has not ended yet */
  open: boolean;
  /** a replayed moment ends it: nothing later is in it, so its last bin is shorter (`tail`) */
  tail?: { fromMs: number };
  /** the period begins after the replayed moment */
  after?: boolean;
}
/** Bounds and bins of a range. Bins are hours, quarter days, days or weeks; the end is rounded up to one. */
export function span(range: Range, now: number, replayed = false): Span {
  const today = midnight(now);
  let from: number, to: number;
  if (range.id === "yesterday") [from, to] = [midnight(now, -1), today];
  else if (range.id === "7d") [from, to] = [midnight(now, -6), now];
  else if (range.id === "30d") [from, to] = [midnight(now, -29), now];
  else if (range.id === "custom") {
    const a = parseDay(range.from, today), b = parseDay(range.to, today);
    from = Math.min(a, b);
    to = midnight(Math.max(a, b), 1);
    if (to > now && from < now) to = now;
  } else [from, to] = [today, now];
  const days = (to - from) / (24 * HOUR);
  const step = days <= 2.1 ? HOUR : days <= 10 ? 6 * HOUR : days <= 120 ? 24 * HOUR : 7 * 24 * HOUR;
  const bins = Math.max(1, Math.ceil((to - from) / step - 0.05));
  if (replayed && from >= now) return { fromMs: from, toMs: to, bins: 1, open: false, after: true };
  if (replayed && to === now) return { fromMs: from, toMs: now, bins, open: false, tail: { fromMs: from + (bins - 1) * step } };
  const open = to === now;
  return { fromMs: from, toMs: open ? from + bins * step : to, bins, open };
}

// ------------------------------------------------------------------------------- categories
export type Cat = "uncached" | "cacheWrite" | "cacheRead" | "output";
/** Fixed order and colour everywhere (validated for colour blindness in this order) */
export const CATS: { id: Cat; label: string; short: string; help: string }[] = [
  { id: "uncached", label: "New input", short: "New", help: "Input the model had not seen in this conversation: your message, new files, tool results" },
  { id: "cacheWrite", label: "Cache write", short: "Written", help: "Input stored so that the next call can reuse it" },
  { id: "cacheRead", label: "Cache read", short: "Cached", help: "Context sent again and read from the provider's cache" },
  { id: "output", label: "Output", short: "Output", help: "What the model wrote, reasoning included" },
];
/** Token counts exist: some call stated them. No calls at all is a true zero. */
export const known = (t: Tok) => t.calls === 0 || t.unknownCalls < t.calls;
export const value = (t: Tok, k: Cat | "total"): number | null => (known(t) ? t[k] : null);
export const share = (part: number | null, whole: number | null) => (part == null || !whole ? null : part / whole);
/** share of all input that was read from a cache */
export const cachedShare = (t: Tok) => (known(t) ? share(t.cacheRead, t.uncached + t.cacheRead + t.cacheWrite) : null);

// ------------------------------------------------------------------------------- drill-down
export const DIMS: [Dim, string, string][] = [
  ["app", "Application", "applications"], ["project", "Project", "projects"], ["session", "Session", "sessions"],
  ["agent", "Agent", "agents"], ["agentType", "Agent type", "agent types"], ["model", "Model", "models"],
  ["provider", "Provider", "providers"], ["branch", "Branch", "branches"], ["place", "Local or cloud", "places"],
  ["billing", "Billing", "billing types"], ["source", "Record source", "sources"], ["user", "User", "users"], ["device", "Device", "devices"],
];
export const dimLabel = (d: Dim) => DIMS.find((x) => x[0] === d)?.[1] ?? d;
export const dimPlural = (d: Dim) => DIMS.find((x) => x[0] === d)?.[2] ?? d;
const LEVELS: Dim[] = ["app", "project", "session"];
/** Where a click on a row of `dim` leads: the next level that isn't filtered yet. */
export function nextDim(dim: Dim, filter: TokFilter): Dim {
  if (dim === "agent" || dim === "agentType" || dim === "branch") return "session";
  const after = LEVELS.slice(LEVELS.indexOf(dim) + 1);
  return after.find((d) => !(d in filter)) ?? "session";
}

export interface ViewState {
  range: Range;
  groupBy: Dim;
  filter: TokFilter;
  /** what to call the filtered keys */
  names: Partial<Record<Dim, string>>;
  metric: "tokens" | "value";
}
export const START: ViewState = { range: { id: "today" }, groupBy: "app", filter: {}, names: {}, metric: "tokens" };
const KEY = "trinetra.v2.tokens";
export function load(): ViewState {
  try {
    const s = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    const dims = DIMS.map((d) => d[0]);
    const strings = (o: unknown) => Object.fromEntries(Object.entries((o as object) ?? {}).filter(([k, v]) => dims.includes(k as Dim) && typeof v === "string"));
    return {
      range: RANGES.some((r) => r[0] === s.range?.id) ? s.range : START.range,
      groupBy: dims.includes(s.groupBy) ? s.groupBy : START.groupBy,
      filter: strings(s.filter),
      names: strings(s.names),
      metric: s.metric === "value" ? "value" : "tokens",
    };
  } catch {
    return START;
  }
}
export const save = (s: ViewState) => {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* storage full or blocked: the view still works */
  }
};
export const query = (s: ViewState, sp: Span): TokQuery => ({ fromMs: sp.fromMs, toMs: sp.toMs, bins: sp.bins, groupBy: s.groupBy, filter: s.filter });

export const sessionName = (r: Pick<SessionRow, "title" | "id">) => r.title.trim() || `Session ${r.id.slice(0, 8)}`;
/** Projects are folders: the last part names them, the full path is a tooltip */
export const projectName = (p: string) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;
const SOURCE: Record<string, string> = { claude_code: "Claude Code records", codex: "Codex records", ollama_log: "Ollama log", gateway: "Gateway", otlp: "OpenTelemetry" };
export const sourceName = (id: string) => SOURCE[id] ?? id;
/** Session, agent and project keys can be empty when the records don't say */
export const groupName = (label: string, key: string) => label.trim() || key.trim() || "Not stated";
