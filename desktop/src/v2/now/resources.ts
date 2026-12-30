// The resources of this computer as Now shows them: one entry per dial, and the charts behind it.
import type { AppRow, MemoryDetail, Moment, SystemNow } from "../api";
import { fmtBits, fmtMb, fmtPct, fmtRate, type Series, type Unit } from "../parts";

/** What is shown: now, or a replayed moment, which has no details of the memory */
export type Shown = Omit<SystemNow, "memory"> & { memory: Pick<MemoryDetail, "inUseMb" | "totalMb"> | null };
/** The moment in the shape of now. `s` lends the points that are still in memory */
export function shownAt(at: number, m: Moment | null, s: SystemNow): Shown {
  const until = (p: (number | null)[][]) => p.filter((x) => x[0]! <= at);
  const points = until(s.points), last = points[points.length - 1];
  const disk = last && at - last[0]! < 60_000 ? last : null;
  return {
    nowMs: at,
    cpuPct: m?.cpuPct ?? null,
    memory: m?.memMb != null && m.memTotalMb ? { inUseMb: m.memMb, totalMb: m.memTotalMb } : null,
    gpus: m?.gpus ?? [],
    diskReadBps: disk?.[4] ?? null,
    diskWriteBps: null,
    diskBusyPct: disk?.[3] ?? null,
    netInBps: m?.netInBps ?? null,
    netOutBps: m?.netOutBps ?? null,
    apps: m?.apps ?? [],
    models: [],
    links: [],
    pressure: null,
    points,
    gpuPoints: s.gpuPoints.map(until),
    collectors: s.collectors,
  };
}

export type Kind = "cpu" | "memory" | "gpu" | "vram" | "shared" | "disk" | "network";
export interface Chart {
  title: string;
  sub: string;
  unit: Unit;
  yMax?: number | null;
  minTop?: number;
  t: number[];
  series: Series[];
  /** next to the main chart: how high it is */
  small?: boolean;
}
export interface Resource {
  /** cpu, memory, disk, network, gpu0, vram0, shared0... */
  id: string;
  kind: Kind;
  gpu: number;
  name: string;
  title: string;
  value: string | null;
  frac: number | null;
  sub: string;
  arc: string;
  /** column of the consumers table that it sorts by */
  sort: string;
}

/** "NVIDIA GeForce RTX 4080 Laptop GPU" -> "RTX 4080" */
export function shortGpu(name: string): string {
  const s = name.replace(/\((R|TM|C)\)/gi, "").replace(/\b(NVIDIA|AMD|Intel|GeForce|Laptop|Mobile|GPU|Graphics|Corporation)\b/gi, " ").replace(/\s+/g, " ").trim();
  return s && s.length > 1 ? s : name;
}
export function gpuNames(s: Pick<SystemNow, "gpus">): string[] {
  const short = s.gpus.map((g) => shortGpu(g.name));
  return short.map((n, i) => (short.filter((m) => m === n).length > 1 ? `${n} #${short.slice(0, i + 1).filter((m) => m === n).length}` : n));
}
/** "12.4 GB" -> ["12.4", "GB"] */
export const split = (text: string): [string, string] => {
  const m = /^(\S+?)\s*(%|[A-Za-z/]+)$/.exec(text);
  return m ? [m[1], m[2]] : [text, ""];
};
export const sumN = (a: number | null, b: number | null) => (a == null && b == null ? null : (a ?? 0) + (b ?? 0));
const of = (a: number | null | undefined, b: number | null | undefined) => (a == null || !b ? null : a / b);
const or = (v: number | null | undefined, f: (v: number) => string) => (v == null ? null : f(v));
const peak = (pts: (number | null)[][], cols: number[]) => pts.reduce((m, p) => Math.max(m, cols.reduce((a, c) => a + (p[c] ?? 0), 0)), 0);

export function resources(s: Shown): Resource[] {
  const m = s.memory;
  const names = gpuNames(s);
  const net = sumN(s.netInBps, s.netOutBps), disk = sumN(s.diskReadBps, s.diskWriteBps);
  const one = { gpu: -1 };
  return [
    { ...one, id: "cpu", kind: "cpu", name: "CPU", title: "CPU", value: or(s.cpuPct, fmtPct), frac: of(s.cpuPct, 100), sub: "all cores", arc: "Full arc: 100% of all cores", sort: "cpu" },
    { ...one, id: "memory", kind: "memory", name: "Memory", title: "Memory in use", value: or(m && (m.inUseMb / m.totalMb) * 100, fmtPct), frac: m && of(m.inUseMb, m.totalMb), sub: m ? `of ${fmtMb(m.totalMb)}` : "", arc: "Full arc: all physical memory", sort: "ram" },
    ...s.gpus.flatMap((g, i) => {
      const out: Resource[] = [{ gpu: i, id: `gpu${i}`, kind: "gpu", name: names[i], title: `${names[i]}: GPU use`, value: or(g.utilPct, fmtPct), frac: of(g.utilPct, 100), sub: "GPU use", arc: `${g.name}. Full arc: 100% busy`, sort: "gpu" }];
      const pts = s.gpuPoints[i] ?? [];
      if (g.dedicatedUsedMb != null || g.dedicatedTotalMb != null || pts.some((p) => p[2] != null))
        out.push({ gpu: i, id: `vram${i}`, kind: "vram", name: "GPU memory", title: `${names[i]}: dedicated GPU memory`, value: or(g.dedicatedUsedMb, fmtMb), frac: of(g.dedicatedUsedMb, g.dedicatedTotalMb), sub: s.gpus.length > 1 ? names[i] : g.dedicatedTotalMb != null ? `of ${fmtMb(g.dedicatedTotalMb)}` : "dedicated", arc: `Memory on the card, ${g.name}. ${g.dedicatedTotalMb != null ? `Full arc: ${fmtMb(g.dedicatedTotalMb)}` : "Its size is not available"}`, sort: "vram" });
      if (g.sharedUsedMb != null || pts.some((p) => p[3] != null))
        out.push({ gpu: i, id: `shared${i}`, kind: "shared", name: "Shared GPU", title: `${names[i]}: shared GPU memory`, value: or(g.sharedUsedMb, fmtMb), frac: of(g.sharedUsedMb, m?.totalMb), sub: s.gpus.length > 1 ? names[i] : "in system RAM", arc: `System memory lent to ${g.name}. Full arc: all physical memory`, sort: "vram" });
      return out;
    }),
    { ...one, id: "disk", kind: "disk", name: "Disk", title: "Disk", value: or(s.diskBusyPct, fmtPct), frac: of(s.diskBusyPct, 100), sub: disk == null ? "" : fmtRate(disk), arc: "Busiest disk. Full arc: active 100% of the time", sort: "disk" },
    { ...one, id: "network", kind: "network", name: "Network", title: "Network", value: or(net, fmtBits), frac: of(net, Math.max(peak(s.points, [5, 6]), 1)), sub: "in and out", arc: "Full arc: the highest of the last 15 minutes", sort: "net" },
  ];
}

/** The charts of a resource; two measures with different units are two charts, never two axes */
export function charts(r: Resource, s: Shown): Chart[] {
  const col = (p: (number | null)[][], i: number) => p.map((x) => x[i]);
  const sys = s.points, t = sys.map((p) => p[0]!);
  const g = s.gpuPoints[r.gpu] ?? [], gt = g.map((p) => p[0]!);
  const one = (name: string, values: (number | null)[]): Series[] => [{ key: "v", name, color: "var(--v2-c1)", values }];
  switch (r.kind) {
    case "cpu":
      return [{ title: "CPU", sub: "% of all cores", unit: "pct", yMax: 100, t, series: one("CPU", col(sys, 1)) }];
    case "memory":
      return [{ title: "Memory in use", sub: s.memory ? `the axis ends at the total, ${fmtMb(s.memory.totalMb)}` : "", unit: "mb", yMax: s.memory?.totalMb, t, series: one("In use", col(sys, 2)) }];
    case "gpu":
      return [{ title: "GPU use", sub: "% busy", unit: "pct", yMax: 100, t: gt, series: one("GPU use", col(g, 1)) }];
    case "vram": {
      const total = s.gpus[r.gpu]?.dedicatedTotalMb;
      return [{ title: "Dedicated GPU memory", sub: total ? `the axis ends at the card's ${fmtMb(total)}` : "", unit: "mb", yMax: total, t: gt, series: one("Dedicated", col(g, 2)) }];
    }
    case "shared":
      return [{ title: "Shared GPU memory", sub: "system RAM lent to the GPU", unit: "mb", minTop: 512, t: gt, series: one("Shared", col(g, 3)) }];
    case "disk":
      return [
        { title: "Active time", sub: "busiest disk, % of time", unit: "pct", yMax: 100, t, series: one("Active", col(sys, 3)) },
        { title: "Throughput", sub: "read and write together", unit: "rate", minTop: 1e6, t, small: true, series: one("Throughput", col(sys, 4)) },
      ];
    case "network":
      return [
        {
          title: "Network",
          sub: "all programs",
          unit: "bits",
          minTop: 12_500,
          t,
          series: [
            { key: "in", name: "Download", color: "var(--v2-c1)", values: col(sys, 5) },
            { key: "out", name: "Upload", color: "var(--v2-c2)", values: col(sys, 6) },
          ],
        },
      ];
  }
}

/** The dial of the resource under the most pressure */
export function pressed(s: Shown, list: Resource[]): string {
  const p = s.pressure?.resource ?? "cpu";
  const named = list.find((r) => r.kind === p && r.gpu === s.pressure?.gpu);
  if (named) return named.id;
  const best = (kind: Kind) => list.filter((r) => r.kind === kind).sort((a, b) => (b.frac ?? -1) - (a.frac ?? -1))[0]?.id;
  return (p === "gpu" || p === "vram" ? best(p) : list.find((r) => r.id === p)?.id) ?? "cpu";
}
export const appDisk = (a: Pick<AppRow, "readBps" | "writeBps">) => sumN(a.readBps, a.writeBps);
export const appNet = (a: AppRow) => sumN(a.netInBps, a.netOutBps);
