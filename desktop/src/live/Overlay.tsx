// Gaming overlay (the "overlay" window, index.html#/overlay, AI builds): a thin readout above the
// game on a transparent, click-through, never-focused window. By default bare text with an
// outline (no panel), so it covers almost nothing. Three layouts: one line, a stack, or a stack
// with small traces. Each device is one reading (a GPU's load and temperature together), and every
// value keeps a fixed width, so the readout doesn't jitter or resize as numbers change.
// It is a separate desktop window: nothing is injected into games, so anti-cheat software has
// nothing to see; games in exclusive full screen draw over it (borderless works).
import { useLayoutEffect, useRef } from "react";
import { fitLiveWindow } from "./api";
import { C, gpuTag, ms, pct, rateParts } from "./format";
import { usePrefs, type OverlayPrefs } from "./prefs";
import { useLive, type LiveState } from "./useLive";
import "./live.css";

/** One value in a reading: text, unit, the width it reserves (ch), and an optional state */
interface Part {
  v: string;
  u?: string;
  w: number;
  state?: "hot" | "warn" | "down";
}

interface Seg {
  key: string;
  label: string;
  parts: Part[];
  /** Trace for the graph layout ([time ms, value]) and its top */
  series?: [number, number | null][];
  max?: number;
}

const degrees = (c: number | null | undefined): Part | null =>
  c == null ? null : { v: `${Math.round(c)}°`, w: 3, state: c >= 90 ? "hot" : c >= 80 ? "warn" : undefined };

/** The readings, in the user's order; a reading whose data is unknown shows "—", never 0 */
export function overlaySegs(s: LiveState, p: OverlayPrefs): Seg[] {
  const l = s.live;
  if (!l) return [];
  const on = new Set(p.items.filter((i) => i.on).map((i) => i.id));
  const names = l.gpus.map((g) => g.name);
  const out: Seg[] = [];
  for (const { id, on: shown } of p.items) {
    if (!shown) continue;
    switch (id) {
      case "cpu": {
        const parts: Part[] = [{ v: `${pct(l.cpuPct)}%`, w: 4 }];
        const t = degrees(l.cpuTempC);
        if (t) parts.push(t);
        out.push({ key: "cpu", label: "CPU", parts, series: s.sys.map((x) => [x[0], x[1]]), max: 100 });
        break;
      }
      case "gpu": {
        let gpus = l.gpus.map((g, i) => ({ g, i }));
        if (p.gpus === "busiest" && gpus.length > 1) gpus = [gpus.reduce((a, b) => ((b.g.latest?.util_pct ?? -1) > (a.g.latest?.util_pct ?? -1) ? b : a))];
        for (const { g, i } of gpus) {
          const x = g.latest;
          const parts: Part[] = [{ v: `${pct(x?.util_pct)}%`, w: 4 }];
          const t = degrees(x?.temp_c);
          if (t) parts.push(t);
          if (on.has("vram") && g.vramTotalMb != null && x?.mem_used_mb != null) parts.push({ v: (x.mem_used_mb / 1024).toFixed(1), u: "GB", w: 4 });
          if (on.has("gpuPower") && x?.power_w != null) parts.push({ v: `${Math.round(x.power_w)}`, u: "W", w: 3 });
          out.push({ key: `gpu${i}`, label: gpuTag(names, i), parts, series: (s.gpu[i] ?? []).map((q) => [q[0], q[1]]), max: 100 });
        }
        break;
      }
      case "mem": {
        const used = l.memUsedMb;
        out.push({
          key: "mem",
          label: "RAM",
          parts: [{ v: used == null ? "—" : (used / 1024).toFixed(1), u: l.memTotalMb ? `/${Math.round(l.memTotalMb / 1024)} GB` : "GB", w: 4 }],
          series: s.sys.map((x) => [x[0], x[2]]),
          max: l.memTotalMb ?? undefined,
        });
        break;
      }
      case "net": {
        const [a, au] = rateParts(s.rateIn);
        const [b, bu] = rateParts(s.rateOut);
        out.push({
          key: "net",
          label: "NET",
          parts: [
            { v: `↓\uFE0E${a}`, u: au, w: 5 },
            { v: `↑\uFE0E${b}`, u: bu, w: 5 },
          ],
          series: s.net.map((x) => [x[0], x[1]]),
        });
        break;
      }
      case "ping": {
        const pr = l.health.probes.find((x) => x.kind === "target" && x.rttMs != null) ?? l.health.probes.find((x) => x.kind === "gateway");
        if (!pr) break;
        const state = pr.state === "down" ? "down" : pr.state === "degraded" ? "warn" : undefined;
        const parts: Part[] =
          pr.state === "down" ? [{ v: "down", w: 4, state }] : pr.state === "icmpBlocked" ? [{ v: "filtered", w: 4 }] : [{ v: ms(pr.rttMs), u: "ms", w: 3, state }];
        if (pr.lossPct) parts.push({ v: `${Math.round(pr.lossPct)}%`, u: "loss", w: 3, state: "warn" });
        out.push({ key: "ping", label: pr.kind === "gateway" ? "LAN" : "PING", parts, series: pr.recent });
        break;
      }
      case "ai": {
        const busy = l.aiProcesses.filter((x) => x.cpu_pct > 1 || x.gpu.some((g) => g.util_pct > 1));
        const task = l.ai.tasks.find((t) => t.endMs == null);
        if (busy.length || task) out.push({ key: "ai", label: "AI", parts: [{ v: task ? (task.name ?? "task") : busy[0].name.replace(/\.exe$/i, ""), w: 0 }] });
        break;
      }
      default:
        break;
    }
  }
  return out;
}

function Trace({ points, now, max, color }: { points: [number, number | null][]; now: number; max?: number; color: string }) {
  const span = 60_000;
  const pts = points.filter((q) => q[0] >= now - span && q[1] !== null) as [number, number][];
  if (pts.length < 2) return <span className="otrace" />;
  const top = max ?? Math.max(1, ...pts.map((q) => q[1]));
  const d = pts.map(([t, v], k) => `${k ? "L" : "M"}${(((t - now + span) / span) * 60).toFixed(1)},${(13 - (Math.min(v, top) / top) * 12).toFixed(1)}`).join("");
  return (
    <svg className="otrace" viewBox="0 0 60 14" preserveAspectRatio="none" aria-hidden="true">
      <path d={d} fill="none" stroke={color} strokeWidth="1.5" vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
    </svg>
  );
}

/** The readout itself (also the live preview in Customize). */
export function OverlayView({ s, p, refFn }: { s: LiveState; p: OverlayPrefs; refFn?: (e: HTMLDivElement | null) => void }) {
  const segs = overlaySegs(s, p);
  const now = s.live?.nowMs ?? Date.now();
  const style = {
    ["--ofs" as string]: `${p.fontPx}px`,
    ["--ov" as string]: p.valueColor,
    ["--ol" as string]: p.labelColor,
    background: p.panel > 0 ? `rgba(8, 12, 20, ${p.panel})` : "transparent",
  };
  return (
    <div ref={refFn} className={`loverlay l-${p.layout}${p.shadow ? " shadow" : ""}${p.panel > 0 ? " panel" : ""}`} style={style} aria-label="Trinetra overlay">
      {!s.live && (
        <span className="oseg">
          <span className="olabel">Trinetra</span>
          <span className="opart">{s.error ? "not updating" : "…"}</span>
        </span>
      )}
      {segs.map((g) => (
        <span key={g.key} className="oseg">
          <span className="olabel">{g.label}</span>
          <span className="ovals">
            {g.parts.map((x, k) => (
              <span key={k} className={`opart num${x.state ? ` s-${x.state}` : ""}`} style={x.w ? { minWidth: `${x.w}ch` } : undefined}>
                {x.v}
                {x.u && <small>{x.u}</small>}
                {x.state === "hot" || x.state === "down" ? <b aria-label={x.state}>!</b> : null}
              </span>
            ))}
          </span>
          {p.layout === "graph" && g.series && <Trace points={g.series} now={now} max={g.max} color={g.key === "mem" ? C.mem : C.compute} />}
        </span>
      ))}
    </div>
  );
}

export default function Overlay() {
  const [prefs] = usePrefs();
  const p = prefs.overlay;
  const s = useLive(p.refreshMs, 60_000);
  const root = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    const r = root.current?.getBoundingClientRect();
    if (r) fitLiveWindow(Math.ceil(r.width) + 1, Math.ceil(r.height) + 1);
  });
  return (
    <OverlayView
      s={s}
      p={p}
      refFn={(e) => {
        root.current = e;
      }}
    />
  );
}
