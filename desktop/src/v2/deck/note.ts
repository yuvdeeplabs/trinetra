// Says which moment a list shows and how exact its figures are.
import { fmtDateTime, fmtTime, sameDay } from "../parts/fmt";
import type { Deck } from "./data";

const every = (s: number | null | undefined) => (s === 60 ? "average of the minute" : s === 300 ? "average of 5 minutes" : s === 3600 ? "average of the hour" : s ? `average of ${s} s` : null);
export function momentNote(d: Pick<Deck, "at" | "past">): string | null {
  if (d.at == null) return null;
  const when = `at ${sameDay(d.at, Date.now()) ? fmtTime(d.at, true) : fmtDateTime(d.at)}`;
  if (!d.past) return when;
  const a = every(d.past.appsS), n = every(d.past.appsNetS);
  return `${when}, ${[a, n && n !== a ? `traffic ${n}` : null].filter(Boolean).join(", ") || "not recorded"}`;
}
