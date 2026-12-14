// Preferences of the live surfaces (main-window Now, widget, gaming overlay). Kept in
// localStorage, which every Trinetra window shares; a change in one window reaches the others
// through the `storage` event.
import { useEffect, useState } from "react";

/** Metrics a compact surface can show */
export type Metric = "cpu" | "cpuTemp" | "mem" | "gpu" | "gpuTemp" | "vram" | "gpuPower" | "net" | "ping" | "ai";

export const METRICS: { id: Metric; label: string }[] = [
  { id: "cpu", label: "CPU" },
  { id: "cpuTemp", label: "CPU temperature" },
  { id: "mem", label: "Memory" },
  { id: "gpu", label: "GPU load (each GPU)" },
  { id: "gpuTemp", label: "GPU temperature" },
  { id: "vram", label: "Video memory" },
  { id: "gpuPower", label: "GPU power" },
  { id: "net", label: "Network throughput" },
  { id: "ping", label: "Latency (gateway or first target)" },
  { id: "ai", label: "AI activity" },
];

export type Landing = "now" | "pulse" | "metro";

export interface SurfacePrefs {
  metrics: Metric[];
  /** Polling period (ms) */
  refreshMs: number;
  /** Chart history (ms); the overlay shows none */
  historyMs: number;
  /** Size multiplier */
  scale: number;
  /** Background opacity 0..1 */
  opacity: number;
}

export interface LivePrefs {
  landing: Landing;
  now: { historyMs: number; refreshMs: number };
  widget: SurfacePrefs;
  overlay: SurfacePrefs & { horizontal: boolean };
}

export const DEFAULT_PREFS: LivePrefs = {
  landing: "now",
  now: { historyMs: 120_000, refreshMs: 1000 },
  widget: { metrics: ["cpu", "mem", "gpu", "net", "ping"], refreshMs: 2000, historyMs: 60_000, scale: 1, opacity: 0.88 },
  overlay: { metrics: ["gpu", "gpuTemp", "cpu", "ping"], refreshMs: 2000, historyMs: 0, scale: 1, opacity: 0.35, horizontal: false },
};

const KEY = "trinetra.live.v1";

export function loadPrefs(): LivePrefs {
  try {
    const p = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<LivePrefs>;
    return {
      landing: p.landing ?? DEFAULT_PREFS.landing,
      now: { ...DEFAULT_PREFS.now, ...p.now },
      widget: { ...DEFAULT_PREFS.widget, ...p.widget },
      overlay: { ...DEFAULT_PREFS.overlay, ...p.overlay },
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function savePrefs(p: LivePrefs) {
  localStorage.setItem(KEY, JSON.stringify(p));
  // `storage` fires only in the other windows: tell this one too
  window.dispatchEvent(new Event("trinetra-live-prefs"));
}

/** The preferences, following changes made in any window. */
export function usePrefs(): [LivePrefs, (f: (p: LivePrefs) => LivePrefs) => void] {
  const [prefs, setPrefs] = useState(loadPrefs);
  useEffect(() => {
    const on = (e: Event) => {
      if (e instanceof StorageEvent && e.key !== KEY) return;
      setPrefs(loadPrefs());
    };
    window.addEventListener("storage", on);
    window.addEventListener("trinetra-live-prefs", on);
    return () => {
      window.removeEventListener("storage", on);
      window.removeEventListener("trinetra-live-prefs", on);
    };
  }, []);
  return [prefs, (f) => savePrefs(f(loadPrefs()))];
}
