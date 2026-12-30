// Numbers, sizes, times: one way to write each in every V2 view. Null is never 0: it becomes NA.
import { fmtBits } from "../deck/units";

export const NA = "–";
export const NA_LONG = "Not available";
type N = number | null | undefined;
type Style = "short" | "long";
const na = (s?: Style) => (s === "long" ? NA_LONG : NA);
const bad = (v: N): v is null | undefined => v == null || !Number.isFinite(v);

/** At most 3 significant digits, never an exponent: 0.42, 4.2, 42, 420 */
function sig(v: number): string {
  const a = Math.abs(v);
  return v.toLocaleString("en-US", { maximumFractionDigits: a >= 100 ? 0 : a >= 10 ? 1 : 2 });
}
function scale(v: number, base: number, units: string[]): string {
  let i = 0;
  while (Math.abs(v) >= base * 0.9995 && i < units.length - 1) {
    v /= base;
    i++;
  }
  return `${i === 0 ? Math.round(v).toLocaleString("en-US") : sig(v)} ${units[i]}`;
}

/** Whole number with separators */
export const fmtNum = (v: N, s?: Style) => (bad(v) ? na(s) : Math.round(v).toLocaleString("en-US"));
/** `v` is 0..100. Below 10 it keeps one decimal, so 0.4 % is not "0 %" */
export const fmtPct = (v: N, s?: Style) => (bad(v) ? na(s) : `${v !== 0 && Math.abs(v) < 0.05 ? "<0.1" : Math.abs(v) < 9.95 ? (Math.round(v * 10) / 10).toString() : Math.round(v)}%`);
/** Megabytes (1,024-based, as Windows writes them) */
export const fmtMb = (v: N, s?: Style) => (bad(v) ? na(s) : Math.abs(v) < 10 && v !== 0 ? `${sig(v)} MB` : scale(v, 1024, ["MB", "GB", "TB"]));
/** Bytes, 1,024-based */
export const fmtBytes = (v: N, s?: Style) => (bad(v) ? na(s) : scale(v, 1024, ["B", "KB", "MB", "GB", "TB"]));
/** Bytes per second, 1,000-based: disks. Network rates are written in bits: `fmtBits` */
export const fmtRate = (v: N, s?: Style) => (bad(v) ? na(s) : scale(v, 1000, ["B/s", "kB/s", "MB/s", "GB/s"]));
/** 940, 12.4K, 1.24M, 3.1B */
export const fmtTokens = (v: N, s?: Style) => (bad(v) ? na(s) : scale(v, 1000, ["", "K", "M", "B"]).replace(" ", ""));
export const fmtUsd = (v: N, s?: Style) => (bad(v) ? na(s) : v !== 0 && Math.abs(v) < 0.01 ? "<$0.01" : v.toLocaleString("en-US", { style: "currency", currency: "USD", maximumFractionDigits: Math.abs(v) >= 1000 ? 0 : 2 }));

/** 850 ms, 4.2 s, 3 min 20 s, 2 h 5 min, 3 d 4 h */
export function fmtDuration(ms: N, s?: Style): string {
  if (bad(ms)) return na(s);
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)} s`;
  const sec = Math.round(ms / 1000);
  const two = (a: number, au: string, b: number, bu: string) => (b ? `${a} ${au} ${b} ${bu}` : `${a} ${au}`);
  if (sec < 60) return `${sec} s`;
  if (sec < 3600) return two(Math.floor(sec / 60), "min", sec % 60, "s");
  const min = Math.floor(sec / 60);
  if (min < 1440) return two(Math.floor(min / 60), "h", min % 60, "min");
  const h = Math.floor(min / 60);
  return two(Math.floor(h / 24), "d", h % 24, "h");
}
const TIME = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const TIME_S = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" });
const DATE = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short" });
const DATE_Y = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });
export const sameDay = (a: number, b: number) => new Date(a).toDateString() === new Date(b).toDateString();
export const fmtTime = (ms: N, seconds = false) => (bad(ms) ? NA : (seconds ? TIME_S : TIME).format(ms));
export const fmtDate = (ms: N) => (bad(ms) ? NA : (new Date(ms).getFullYear() === new Date().getFullYear() ? DATE : DATE_Y).format(ms));
/** The time alone when it is today */
export const fmtDateTime = (ms: N, seconds = false) => (bad(ms) ? NA : sameDay(ms, Date.now()) ? fmtTime(ms, seconds) : `${fmtDate(ms)}, ${fmtTime(ms, seconds)}`);
export function fmtRange(from: number, to: number): string {
  const s = to - from < 5 * 60_000;
  return sameDay(from, to) ? `${sameDay(to, Date.now()) ? "Today" : fmtDate(from)}, ${fmtTime(from, s)} to ${fmtTime(to, s)}` : `${fmtDate(from)}, ${fmtTime(from)} to ${fmtDate(to)}, ${fmtTime(to)}`;
}
export function fmtAgo(ms: N, now = Date.now()): string {
  if (bad(ms)) return NA;
  const d = now - ms;
  if (d < 5000) return "just now";
  const u = d < 60_000 ? `${Math.floor(d / 1000)} s` : d < 3_600_000 ? `${Math.floor(d / 60_000)} min` : d < 86_400_000 ? `${Math.floor(d / 3_600_000)} h` : `${Math.floor(d / 86_400_000)} d`;
  return `${u} ago`;
}

/** What a number is: picks its text and its axis steps */
export type Unit = "pct" | "mb" | "bytes" | "rate" | "bits" | "tokens" | "count" | "usd";
export const fmtUnit: Record<Unit, (v: N, s?: Style) => string> = { pct: fmtPct, mb: fmtMb, bytes: fmtBytes, rate: fmtRate, bits: (v, s) => (bad(v) ? na(s) : fmtBits(v)), tokens: fmtTokens, count: fmtNum, usd: fmtUsd };
