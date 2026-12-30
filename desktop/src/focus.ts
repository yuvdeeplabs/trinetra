// Shared focus (OWNER: lead): what the user is looking at — an app, a task, a step and a time
// range — kept while they move between Pulse, Bindu, River and the AI page, so a lens change
// never loses the selection. Session-scoped (sessionStorage), never sent anywhere.
import { createContext, useContext } from "react";
import type { Target } from "./ui/target";

export interface Focus {
  /** Pinned range (Unix ms). null: live, the last `liveSpan` ms */
  range: { from: number; to: number } | null;
  liveSpan: number;
  /** App id (as in AppSummary.id / activity lanes) */
  app?: string;
  /** The same program in the application pages (AI builds; null: it has none there), and its name */
  appId?: string | null;
  appLabel?: string;
  /** Trinetra task id, and its name for display */
  task?: string;
  taskName?: string;
  /** Selected step (span) id */
  step?: string;
  /** Address, domain, prefix or network being investigated (Atlas) */
  target?: Target;
}

/** Nothing selected beyond the time range. */
export const isEmptyFocus = (f: Focus) => !f.app && !f.appId && !f.task && !f.step && !f.target && !f.range;

export interface FocusApi {
  focus: Focus;
  /** Merge a change; pass `undefined` to clear a field */
  set: (patch: Partial<Focus>) => void;
  clear: () => void;
}

export const LIVE_SPANS = [5 * 60_000, 15 * 60_000, 60 * 60_000] as const;
export const EMPTY_FOCUS: Focus = { range: null, liveSpan: 15 * 60_000 };
const KEY = "trinetra.focus";

export function loadFocus(): Focus {
  try {
    const f = JSON.parse(sessionStorage.getItem(KEY) ?? "null") as Focus | null;
    if (f && typeof f.liveSpan === "number") return f;
  } catch {
    /* ignore */
  }
  return EMPTY_FOCUS;
}

export function saveFocus(f: Focus) {
  try {
    sessionStorage.setItem(KEY, JSON.stringify(f));
  } catch {
    /* ignore */
  }
}

/** The range in view: the pinned one, or the live window ending now. */
export function focusRange(f: Focus, now = Date.now()): { from: number; to: number; live: boolean } {
  return f.range ? { ...f.range, live: false } : { from: now - f.liveSpan, to: now, live: true };
}

export const FocusContext = createContext<FocusApi | null>(null);

export function useFocus(): FocusApi {
  const f = useContext(FocusContext);
  if (!f) throw new Error("useFocus outside FocusContext");
  return f;
}
