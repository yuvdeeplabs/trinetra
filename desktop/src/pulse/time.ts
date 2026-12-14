// Time-axis helpers for Pulse (pure; no dependencies).

const STEPS = [
  1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000, 900_000, 1_800_000, 3_600_000, 7_200_000,
  10_800_000, 21_600_000, 43_200_000, 86_400_000,
];

/** Tick times (Unix ms) between t0 and t1 at least `minGapPx` apart on a `px`-wide axis, aligned to local time. */
export function niceTicks(t0: number, t1: number, px: number, minGapPx = 90): number[] {
  if (!(t1 > t0) || px <= 0) return [];
  const step = STEPS.find((s) => (s * px) / (t1 - t0) >= minGapPx) ?? STEPS[STEPS.length - 1];
  const off = new Date(t0).getTimezoneOffset() * 60_000; // local = utc - offset
  let t = Math.ceil((t0 - off) / step) * step + off;
  const out: number[] = [];
  for (; t <= t1 && out.length < 200; t += step) out.push(t);
  return out;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** "HH:MM:SS" below a minute's step, otherwise "HH:MM" (local, 24-hour). */
export function tickLabel(t: number, stepMs: number): string {
  const d = new Date(t);
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  return stepMs < 60_000 ? `${hm}:${pad(d.getSeconds())}` : hm;
}

/** Greedy interval packing into rows (lowest free row first); returns items in start order. */
export function packRows<T extends { start: number; end: number }>(items: T[], gap = 0): { item: T; row: number }[] {
  const sorted = [...items].sort((a, b) => a.start - b.start || a.end - b.end);
  const ends: number[] = [];
  return sorted.map((item) => {
    const end = Math.max(item.start, item.end);
    let row = ends.findIndex((e) => e + gap <= item.start);
    if (row < 0) row = ends.push(end) - 1;
    else ends[row] = end;
    return { item, row };
  });
}

/** "850 ms", "1.5 s", "4 min 12 s", "2 h 5 min", "14 h", "3 days". */
export function formatDuration(ms: number): string {
  const v = Math.max(0, ms);
  if (v < 1_000) return `${Math.round(v)} ms`;
  if (v < 60_000) return `${(v / 1_000).toFixed(1)} s`;
  if (v < 3_600_000) {
    const m = Math.floor(v / 60_000),
      s = Math.round((v % 60_000) / 1_000);
    return s ? `${m} min ${s} s` : `${m} min`;
  }
  if (v >= 47.5 * 3_600_000) return `${+(v / 86_400_000).toFixed(v % 86_400_000 < 1_800_000 || v % 86_400_000 > 84_600_000 ? 0 : 1)} days`;
  const h = Math.floor(v / 3_600_000);
  const m = Math.round((v % 3_600_000) / 60_000);
  return m && h < 10 ? `${h} h ${m} min` : `${Math.round(v / 3_600_000)} h`;
}
