// Network rates as the deck writes them: bits, 1,000-based. Null is unknown, never zero.
import { NA } from "../parts/fmt";

/** Bytes per second -> ["12.4", "Mbps"]. Too little for a tenth of a megabit is written in kbps */
export function bits(bytesPerS: number | null | undefined): [string, string] {
  if (bytesPerS == null || !Number.isFinite(bytesPerS)) return [NA, ""];
  const m = (bytesPerS * 8) / 1e6;
  if (m >= 1000) return [(m / 1000).toFixed(m >= 10_000 ? 1 : 2), "Gbps"];
  if (m >= 100) return [m.toFixed(0), "Mbps"];
  if (m >= 0.1 || m < 0.0005) return [m.toFixed(1), "Mbps"];
  return [Math.max(1, Math.round(m * 1000)).toString(), "kbps"];
}
export const fmtBits = (v: number | null | undefined) => bits(v).join(" ").trim();

/** 940K, 1.28M: without a space, as on a counter */
export function counter(v: number | null | undefined): string {
  if (v == null) return NA;
  for (const [k, u] of [[1e9, "B"], [1e6, "M"], [1e3, "K"]] as const) if (v >= k * 0.9995) return (v / k).toFixed(v / k >= 99.95 ? 0 : v / k >= 9.995 ? 1 : 2) + u;
  return Math.round(v).toString();
}
export const tidy = (s: string) => s.replace(/(\.\d*?)0+(?=[A-Z]|$)/, "$1").replace(/\.(?=[A-Z]|$)/, "");
