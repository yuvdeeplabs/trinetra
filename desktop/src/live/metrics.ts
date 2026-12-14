// The compact metric readings shared by the widget and the gaming overlay.
import type { Metric } from "./prefs";
import { C, gb, gpuParts, ms, pct, rateParts, temp, watts } from "./format";
import type { LiveState } from "./useLive";

export interface Reading {
  key: string;
  label: string;
  value: string;
  unit: string;
  /** Second, smaller value (upload, VRAM total…) */
  extra?: string;
  color: string;
  /** [time ms, value] for a sparkline; omitted for metrics without history here */
  series?: [number, number | null][];
  max?: number;
  warn?: string;
}

export function readings(s: LiveState, metrics: Metric[]): Reading[] {
  const l = s.live;
  if (!l) return [];
  const out: Reading[] = [];
  const gpus = l.gpus.map((g, i) => ({ g, i })).sort((a, b) => (b.g.latest?.util_pct ?? -1) - (a.g.latest?.util_pct ?? -1));
  for (const m of metrics) {
    switch (m) {
      case "cpu":
        out.push({ key: "cpu", label: "CPU", value: pct(l.cpuPct), unit: "%", color: C.compute, series: s.sys.map((p) => [p[0], p[1]]), max: 100 });
        break;
      case "cpuTemp":
        if (l.cpuTempC != null) out.push({ key: "cpuT", label: "CPU", value: temp(l.cpuTempC), unit: "C", color: C.up, series: s.sys.map((p) => [p[0], p[3]]), max: 100, warn: l.cpuTempC >= 90 ? "hot" : undefined });
        break;
      case "mem":
        out.push({ key: "mem", label: "RAM", value: gb(l.memUsedMb), unit: "GB", extra: l.memTotalMb ? `/ ${gb(l.memTotalMb, 0)}` : undefined, color: C.mem, series: s.sys.map((p) => [p[0], p[2]]), max: l.memTotalMb ?? undefined });
        break;
      case "gpu":
        for (const { g, i } of gpus)
          out.push({
            key: `gpu${i}`,
            label: gpuParts(g.name).model,
            value: pct(g.latest?.util_pct),
            unit: "%",
            // one row per device: its temperature rides along when that metric is on
            extra: metrics.includes("gpuTemp") && g.latest?.temp_c != null ? `${temp(g.latest.temp_c)}C` : undefined,
            color: C.compute,
            series: (s.gpu[i] ?? []).map((p) => [p[0], p[1]]),
            max: 100,
            warn: metrics.includes("gpuTemp") && (g.latest?.temp_c ?? 0) >= 90 ? "hot" : undefined,
          });
        break;
      case "gpuTemp":
        if (metrics.includes("gpu")) break; // shown on each GPU's row
        for (const { g, i } of gpus)
          if (g.latest?.temp_c != null)
            out.push({ key: `gpuT${i}`, label: `${gpuParts(g.name).model}`, value: temp(g.latest.temp_c), unit: "C", color: C.up, series: (s.gpu[i] ?? []).map((p) => [p[0], p[3]]), max: 100, warn: g.latest.temp_c >= 90 ? "hot" : undefined });
        break;
      case "vram":
        for (const { g, i } of gpus)
          if (g.latest?.mem_used_mb != null && g.vramTotalMb != null)
            out.push({ key: `vram${i}`, label: `${gpuParts(g.name).model} VRAM`, value: gb(g.latest.mem_used_mb), unit: "GB", extra: `/ ${gb(g.vramTotalMb, 0)}`, color: C.mem, series: (s.gpu[i] ?? []).map((p) => [p[0], p[4]]), max: g.vramTotalMb });
        break;
      case "gpuPower":
        for (const { g, i } of gpus)
          if (g.latest?.power_w != null)
            out.push({ key: `pw${i}`, label: `${gpuParts(g.name).model}`, value: watts(g.latest.power_w), unit: "W", color: C.up, series: (s.gpu[i] ?? []).map((p) => [p[0], p[2]]), max: g.latest.power_limit_w ?? undefined });
        break;
      case "net": {
        const [a, au] = rateParts(s.rateIn);
        const [b, bu] = rateParts(s.rateOut);
        out.push({ key: "net", label: "↓", value: a, unit: au, extra: `↑ ${b} ${bu}`, color: C.compute, series: s.net.map((p) => [p[0], p[1]]) });
        break;
      }
      case "ping": {
        const p = l.health.probes.find((x) => x.kind === "target" && x.rttMs != null) ?? l.health.probes.find((x) => x.kind === "gateway");
        if (p)
          out.push({
            key: "ping",
            label: p.kind === "gateway" ? "Gateway" : p.label,
            value: p.state === "icmpBlocked" ? "filtered" : ms(p.rttMs),
            unit: p.state === "icmpBlocked" || p.rttMs == null ? "" : "ms",
            extra: p.lossPct ? `${Math.round(p.lossPct)} % loss` : p.jitterMs != null ? `±${ms(p.jitterMs)}` : undefined,
            color: C.compute,
            series: p.recent,
            warn: p.state === "down" ? "down" : p.state === "degraded" ? "degraded" : undefined,
          });
        break;
      }
      case "ai": {
        const busy = l.aiProcesses.filter((p) => p.cpu_pct > 1 || p.gpu.some((g) => g.util_pct > 1));
        const task = l.ai.tasks.find((t) => t.endMs == null);
        if (busy.length || task)
          out.push({ key: "ai", label: "AI", value: task ? "task" : busy[0].name.replace(/\.exe$/i, ""), unit: "", extra: task?.name ?? undefined, color: C.ai });
        break;
      }
    }
  }
  return out;
}
