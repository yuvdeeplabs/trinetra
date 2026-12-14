// One live feed per window: resources and health (live_snapshot, only samples newer than what we
// hold) plus network throughput (glance_summary), merged into bounded client-side buffers.
// Polling stops while the window is hidden or minimised; a visible main window without focus
// polls at most every 2 s; nothing animates between polls.
import { useEffect, useRef, useState } from "react";
import { fetchGlance, type GlanceApp } from "../glance/api";
import { isShown, startOfTodayUnix, useVisible } from "../glance/live";
import { fetchLive, type GpuPoint, type Live, type SysPoint } from "./api";

const KEEP_MS = 15 * 60_000;

/** [time ms, download B/s, upload B/s] */
export type NetPoint = [number, number, number];

export interface LiveState {
  live: Live | null;
  sys: SysPoint[];
  gpu: GpuPoint[][];
  net: NetPoint[];
  rateIn: number | null;
  rateOut: number | null;
  topApps: GlanceApp[];
  netState: "starting" | "running" | "failed" | null;
  error: string | null;
  /** Time of the last answer (ms, local clock) */
  at: number;
}

const EMPTY: LiveState = { live: null, sys: [], gpu: [], net: [], rateIn: null, rateOut: null, topApps: [], netState: null, error: null, at: 0 };

function useFocused(): boolean {
  const [f, setF] = useState(() => document.hasFocus());
  useEffect(() => {
    const on = () => setF(document.hasFocus());
    window.addEventListener("focus", on);
    window.addEventListener("blur", on);
    return () => {
      window.removeEventListener("focus", on);
      window.removeEventListener("blur", on);
    };
  }, []);
  return f;
}

/**
 * The live feed. `refreshMs`: polling period while focused (floating windows are never focused,
 * so for them it is the period); `spanMs`: history to keep for charts; `slowWhenUnfocused`: main
 * window only.
 */
export function useLive(refreshMs: number, spanMs: number, slowWhenUnfocused = false): LiveState {
  const visible = useVisible();
  const focused = useFocused();
  const [state, setState] = useState<LiveState>(EMPTY);
  const since = useRef(0);
  const period = slowWhenUnfocused && !focused ? Math.max(refreshMs, 2000) : refreshMs;
  useEffect(() => {
    if (!visible) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const run = async () => {
      if (!isShown()) return;
      try {
        const [l, g] = await Promise.all([fetchLive(since.current, Math.max(spanMs, 60_000)), fetchGlance(startOfTodayUnix()).catch(() => null)]);
        if (!alive) return;
        setState((s) => {
          const cut = l.nowMs - KEEP_MS;
          const sys = [...s.sys, ...l.sysPoints].filter((p) => p[0] >= cut);
          const gpu = l.gpus.map((d, i) => [...(s.gpu[i] ?? []), ...d.points].filter((p) => p[0] >= cut));
          const ok = g && g.state === "running" && !g.paused;
          // the first answer brings the last minute of one-second ticks, so a graph opens filled
          const seed: NetPoint[] = ok && s.net.length === 0 ? g.timeline.slice(0, -1).map(([i, o], k, a) => [l.nowMs - (a.length - k) * 1000, i, o]) : [];
          const net = ok ? [...s.net, ...seed, [l.nowMs, g.rateIn, g.rateOut] as NetPoint].filter((p) => p[0] >= cut) : s.net;
          return {
            live: l,
            sys,
            gpu,
            net,
            rateIn: g && g.state === "running" && !g.paused ? g.rateIn : null,
            rateOut: g && g.state === "running" && !g.paused ? g.rateOut : null,
            topApps: g?.topApps ?? [],
            netState: g?.state ?? null,
            error: null,
            at: Date.now(),
          };
        });
        const last = Math.max(since.current, ...l.sysPoints.map((p) => p[0]), ...l.gpus.flatMap((d) => d.points.map((p) => p[0])));
        since.current = last;
      } catch (e) {
        if (alive) setState((s) => ({ ...s, error: String(e) }));
      } finally {
        if (alive) timer = setTimeout(run, period);
      }
    };
    run();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [visible, period, spanMs]);
  return state;
}

/** Values of the last `ms` (for "hot" detection with hysteresis by the caller). */
export function recentMean(points: [number, ...(number | null)[]][], idx: number, now: number, ms: number): number | null {
  const v = points.filter((p) => p[0] >= now - ms).map((p) => p[idx]).filter((x): x is number => typeof x === "number");
  return v.length ? v.reduce((a, b) => a + b, 0) / v.length : null;
}
