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

export type Landing = "now" | "mosaic" | "pulse" | "metro";
export type NowLayout = "cards" | "cockpit";

/**
 * Gaming overlay readings, in the user's order. Each device is one reading: a GPU shows its load and
 * temperature together (and its video memory and power when those are on), so names never repeat.
 */
export type OverlayItem = "cpu" | "gpu" | "vram" | "gpuPower" | "mem" | "net" | "ping" | "ai";

export const OVERLAY_ITEMS: { id: OverlayItem; label: string; hint?: string }[] = [
  { id: "cpu", label: "CPU", hint: "load, and temperature where the system reports it" },
  { id: "gpu", label: "GPU", hint: "load and temperature, one reading per GPU" },
  { id: "vram", label: "Video memory", hint: "added to each GPU with its own memory" },
  { id: "gpuPower", label: "GPU power", hint: "added to each GPU that reports it" },
  { id: "mem", label: "RAM" },
  { id: "net", label: "Network", hint: "download and upload" },
  { id: "ping", label: "Latency", hint: "gateway, or the first internet target if on" },
  { id: "ai", label: "AI", hint: "only while an AI process or task is active" },
];

export type OverlayLayout = "line" | "stack" | "graph";

export interface OverlayPrefs {
  items: { id: OverlayItem; on: boolean }[];
  layout: OverlayLayout;
  /** One reading per GPU, or only the busiest */
  gpus: "all" | "busiest";
  refreshMs: number;
  /** Text size (CSS px) */
  fontPx: number;
  valueColor: string;
  labelColor: string;
  /** Dark outline behind the text, for any background */
  shadow: boolean;
  /** Opacity of a backing panel; 0 = none (fully transparent) */
  panel: number;
}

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
  /** Warning lamps: lit conditions on top (widget) */
  lamps?: boolean;
}

export interface LivePrefs {
  landing: Landing;
  /** Now: cards (one per device) or the instrument board */
  now: { historyMs: number; refreshMs: number; layout: NowLayout };
  widget: SurfacePrefs;
  overlay: OverlayPrefs;
}

export const DEFAULT_PREFS: LivePrefs = {
  landing: "now",
  now: { historyMs: 120_000, refreshMs: 2000, layout: "cards" },
  widget: { metrics: ["cpu", "mem", "gpu", "net", "ping"], refreshMs: 2000, historyMs: 60_000, scale: 1, opacity: 0.88, lamps: true },
  overlay: {
    items: [
      { id: "cpu", on: true },
      { id: "gpu", on: true },
      { id: "vram", on: false },
      { id: "gpuPower", on: false },
      { id: "mem", on: true },
      { id: "net", on: true },
      { id: "ping", on: true },
      { id: "ai", on: false },
    ],
    layout: "line",
    gpus: "all",
    // the hardware sampler runs every 2 s while watched: polling faster only repeats it
    refreshMs: 2000,
    fontPx: 13,
    valueColor: "#f4f6fa",
    labelColor: "#8cc4d4",
    shadow: true,
    panel: 0,
  },
};

/** Every known item exactly once, keeping the user's order (new items go last, off). */
function normaliseItems(items: unknown): OverlayPrefs["items"] {
  const known = new Set(OVERLAY_ITEMS.map((i) => i.id));
  const seen = new Set<OverlayItem>();
  const out: OverlayPrefs["items"] = [];
  if (Array.isArray(items))
    for (const it of items as { id: OverlayItem; on: unknown }[])
      if (it && known.has(it.id) && !seen.has(it.id)) {
        seen.add(it.id);
        out.push({ id: it.id, on: it.on === true });
      }
  if (!out.length) return DEFAULT_PREFS.overlay.items;
  for (const d of DEFAULT_PREFS.overlay.items) if (!seen.has(d.id)) out.push({ id: d.id, on: false });
  return out;
}

const HEX = /^#[0-9a-f]{6}$/i;
function overlayPrefs(o: Partial<OverlayPrefs> | undefined): OverlayPrefs {
  const d = DEFAULT_PREFS.overlay;
  const v = { ...d, ...o };
  return {
    items: normaliseItems(o?.items),
    layout: ["line", "stack", "graph"].includes(v.layout) ? v.layout : d.layout,
    gpus: v.gpus === "busiest" ? "busiest" : "all",
    refreshMs: [1000, 2000, 5000].includes(v.refreshMs) ? v.refreshMs : d.refreshMs,
    fontPx: Number.isFinite(v.fontPx) ? Math.min(24, Math.max(10, v.fontPx)) : d.fontPx,
    valueColor: HEX.test(v.valueColor) ? v.valueColor : d.valueColor,
    labelColor: HEX.test(v.labelColor) ? v.labelColor : d.labelColor,
    shadow: v.shadow !== false,
    panel: Number.isFinite(v.panel) ? Math.min(0.9, Math.max(0, v.panel)) : 0,
  };
}

const KEY = "trinetra.live.v1";

export function loadPrefs(): LivePrefs {
  try {
    const p = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<LivePrefs>;
    return {
      landing: (["now", "mosaic", "pulse", "metro"] as Landing[]).includes(p.landing as Landing) ? (p.landing as Landing) : DEFAULT_PREFS.landing,
      now: { ...DEFAULT_PREFS.now, ...p.now, layout: p.now?.layout === "cockpit" ? "cockpit" : "cards" },
      widget: { ...DEFAULT_PREFS.widget, ...p.widget },
      overlay: overlayPrefs(p.overlay),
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
