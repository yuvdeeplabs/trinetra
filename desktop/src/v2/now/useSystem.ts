// systemNow every 2 s while visible, asking only for new points and keeping the last 15 minutes.
import { useRef } from "react";
import { useLivePoll } from "../../glance/live";
import { systemNow, type SystemNow } from "../api";

export const KEEP_MS = 15 * 60_000;
type Points = (number | null)[][];

/** New points after the ones held, none twice, none older than 15 minutes */
export function merge(old: Points, add: Points, now: number): Points {
  const last = old.length ? old[old.length - 1][0]! : -Infinity;
  const out = old.concat(add.filter((p) => p[0]! > last));
  let i = 0;
  while (i < out.length && out[i][0]! < now - KEEP_MS) i++;
  return i ? out.slice(i) : out;
}

export function useSystem(enabled = true) {
  const held = useRef<{ points: Points; gpu: Points[] }>({ points: [], gpu: [] });
  return useLivePoll<SystemNow>(
    async () => {
      const h = held.current;
      // a slower collector's newest point may be older than the others': ask from the oldest of
      // them, unless that one has stopped
      const ends = [h.points, ...h.gpu].map((l) => (l.length ? l[l.length - 1][0]! : 0));
      const newest = Math.max(0, ...ends);
      const since = newest === 0 ? 0 : Math.min(...ends.filter((e) => e > newest - 60_000));
      const s = await systemNow(since);
      if (h.gpu.length && h.gpu.length !== s.gpus.length) h.gpu = [];
      h.points = merge(h.points, s.points, s.nowMs);
      h.gpu = s.gpuPoints.map((g, i) => merge(h.gpu[i] ?? [], g, s.nowMs));
      return { ...s, points: h.points, gpuPoints: h.gpu };
    },
    [],
    2000,
    enabled,
  );
}
