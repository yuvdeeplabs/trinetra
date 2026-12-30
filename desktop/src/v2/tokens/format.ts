// The shared formatters as these views use them: in sentences and figures unknown is spelled out
// ("Not available"); tables use the shared dash with the same words as tooltip.
import { NA_LONG, fmtBytes, fmtDateTime, fmtDuration, fmtNum, fmtPct, fmtTokens, fmtUsd } from "../parts";
type N = number | null | undefined;
export { fmtAgo as ago, fmtDate as day, fmtTime as time } from "../parts";
export const count = (n: N) => fmtNum(n, "long");
export const tokens = (n: N) => fmtTokens(n, "long");
export const usd = (n: N) => fmtUsd(n, "long");
export const bytes = (n: N) => fmtBytes(n, "long");
export const duration = (n: N) => fmtDuration(n, "long");
export const when = (ms: N) => (ms == null ? NA_LONG : fmtDateTime(ms));
/** a share, 0..1; not rounded up to a whole that it isn't */
export const pct = (x: N) => (x != null && x < 1 && x >= 0.995 ? (x > 0.999 ? ">99.9%" : `${(x * 100).toFixed(1)}%`) : fmtPct(x == null ? x : x * 100, "long"));
