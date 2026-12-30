// Time Replay: the one moment every page shows. Null is live. The chosen moment stays while the
// user moves between pages, and everything returns to live together.
import { useSyncExternalStore } from "react";

export type SpanId = "1m" | "5m" | "1h" | "24h" | "7d";
export const SPANS: { id: SpanId; ms: number; bins: number; every: number }[] = [
  { id: "1m", ms: 60_000, bins: 60, every: 1000 },
  { id: "5m", ms: 300_000, bins: 150, every: 2000 },
  { id: "1h", ms: 3_600_000, bins: 180, every: 5000 },
  { id: "24h", ms: 86_400_000, bins: 180, every: 60_000 },
  { id: "7d", ms: 7 * 86_400_000, bins: 180, every: 300_000 },
];
export const spanOf = (id: SpanId) => SPANS.find((s) => s.id === id)!;

export interface Replay {
  /** Unix ms, or null: live */
  at: number | null;
  span: SpanId;
  /** end of the period shown while replaying (live: now) */
  end: number | null;
  /** width of the step the moment was chosen in */
  stepMs: number;
}
const KEY = "trinetra.v2.span";
const stored = (): SpanId => {
  try {
    const v = localStorage.getItem(KEY);
    return SPANS.some((s) => s.id === v) ? (v as SpanId) : "1h";
  } catch {
    return "1h";
  }
};
let state: Replay = { at: null, span: stored(), end: null, stepMs: 1000 };
const subs = new Set<() => void>();
const put = (next: Replay) => {
  state = next;
  subs.forEach((f) => f());
};
const subscribe = (f: () => void) => {
  subs.add(f);
  return () => void subs.delete(f);
};

/** The period a moment is shown in: the current one while it holds the moment, else around it */
function endFor(at: number, span: SpanId, end: number | null): number {
  const now = Date.now(), ms = spanOf(span).ms, e = Math.min(end ?? now, now);
  if (at <= e && at >= e - ms) return e;
  return Math.min(now, at + ms / 2);
}
/** Shows the computer as it was at `at` */
export function replayAt(at: number, stepMs = state.stepMs) {
  const t = Math.min(at, Date.now());
  put({ ...state, at: t, stepMs, end: endFor(t, state.span, state.end) });
}
export function goLive() {
  if (state.at != null || state.end != null) put({ ...state, at: null, end: null });
}
export function setSpan(span: SpanId) {
  try {
    localStorage.setItem(KEY, span);
  } catch {
    /* storage is off: the choice lasts for this visit */
  }
  // the same moment in the new period: again at the end of what was shown, or around the moment
  put({ ...state, span, end: state.at == null ? null : endFor(state.at, span, null) });
}
/** Earlier or later by `by` periods, the moment moving along */
export function shift(by: number) {
  const ms = spanOf(state.span).ms, now = Date.now();
  const end = Math.min((state.end ?? now) + by * ms, now);
  if (by > 0 && end >= now - 1000) return goLive();
  put({ ...state, end, at: Math.min((state.at ?? now) + by * ms, end) });
}
export const useReplay = (): Replay => useSyncExternalStore(subscribe, () => state);
/** Now, or the moment being replayed */
export const replayNow = () => state.at ?? Date.now();
