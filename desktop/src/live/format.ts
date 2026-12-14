// Number formatting for the live surfaces. Unknown is "—", never 0.
import { formatRate } from "../api";

export const UNKNOWN = "—";
export const pct = (v: number | null | undefined) => (v == null ? UNKNOWN : `${Math.round(v)}`);
export const gb = (mb: number | null | undefined, digits = 1) => (mb == null ? UNKNOWN : (mb / 1024).toFixed(mb >= 102_400 ? 0 : digits));
export const temp = (c: number | null | undefined) => (c == null ? UNKNOWN : `${Math.round(c)}°`);
/** Memory with its unit: MB under 1 GB, else GB. */
export const memText = (mb: number | null | undefined) => (mb == null ? UNKNOWN : mb < 1000 ? `${Math.round(mb)} MB` : `${(mb / 1024).toFixed(1)} GB`);
export const watts = (w: number | null | undefined) => (w == null ? UNKNOWN : w >= 100 ? `${Math.round(w)}` : w.toFixed(1));
export const ms = (v: number | null | undefined) => (v == null ? UNKNOWN : v < 10 ? v.toFixed(1) : `${Math.round(v)}`);
export const rate = (v: number | null | undefined) => (v == null ? UNKNOWN : formatRate(v));

/** Rate split into number and unit for large type ("4.0", "MB/s"). */
export function rateParts(v: number | null | undefined): [string, string] {
  if (v == null) return [UNKNOWN, ""];
  const s = formatRate(v);
  const i = s.indexOf(" ");
  return i < 0 ? [s, ""] : [s.slice(0, i), s.slice(i + 1)];
}

/** Temperature band: a label as well as a colour (status is never colour alone). */
export function heat(c: number | null | undefined): { cls: string; word: string } {
  if (c == null) return { cls: "", word: "" };
  if (c >= 90) return { cls: "hot", word: "hot" };
  if (c >= 80) return { cls: "warm", word: "warm" };
  return { cls: "", word: "" };
}

/** A GPU name without vendor boilerplate: "NVIDIA GeForce RTX 4080 Laptop GPU" → "RTX 4080 Laptop". */
export function shortGpu(name: string): string {
  return name
    .replace(/^(NVIDIA|AMD|Intel\(R\)|Intel|Apple)\s+/i, "")
    .replace(/^(GeForce|Radeon\(TM\)|Radeon)\s+/i, (m) => (/radeon/i.test(m) ? "Radeon " : ""))
    .replace(/\s+(GPU|Graphics)$/i, "")
    .trim();
}

/** Chart palette (validated against the dark surface): compute/download, AI, upload, memory. */
export const C = { compute: "#38a3d1", ai: "#c4960f", up: "#e0703f", mem: "#9d7ff0" };
