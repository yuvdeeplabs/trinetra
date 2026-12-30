// Live resources, network health and AI now (Glance, widget, overlay). Commands: live_snapshot and
// net_health_config in desktop/src-tauri/src/cmd_ai.rs; window commands in glance.rs.
import { invoke } from "@tauri-apps/api/core";

export interface GpuSample {
  ts_ns: number;
  device: number;
  util_pct: number | null;
  mem_used_mb: number | null;
  mem_total_mb: number | null;
  power_w: number | null;
  temp_c: number | null;
  clock_mhz: number | null;
  fan_pct: number | null;
  power_limit_w: number | null;
}

/** [time ms, utilization %, power W, temperature °C, memory MB] */
export type GpuPoint = [number, number | null, number | null, number | null, number | null];
/** [time ms, CPU %, memory MB, CPU temperature °C] */
export type SysPoint = [number, number | null, number | null, number | null];

export interface LiveGpu {
  name: string;
  collector: string;
  vramTotalMb: number | null;
  latest: GpuSample | null;
  points: GpuPoint[];
}

export interface ProcGpu {
  device: number;
  util_pct: number;
  dedicated_mb: number | null;
}

export interface ProcSample {
  pid: number;
  name: string;
  parent: string | null;
  cpu_pct: number;
  rss_mb: number;
  on_gpu: boolean | null;
  gpu: ProcGpu[];
}

/** A program from the full process scan (grouped by executable); observed */
export interface TopProc {
  name: string;
  exe: string | null;
  processes: number;
  /** share of all CPUs, averaged since the previous scan; null after the first scan */
  cpu_pct: number | null;
  rss_mb: number;
  gpu: ProcGpu[];
}

export interface LiveTask {
  id: string;
  name: string | null;
  agent: string | null;
  startMs: number;
  endMs: number | null;
  modelCalls: number;
}

export interface LiveStep {
  label: string;
  kind: string;
  startMs: number;
  endMs: number;
  tokensOut: number | null;
  evidence: string;
}

export type Outcome =
  | { kind: "reply"; ms: number }
  | { kind: "timeout" | "unreachable" | "icmpBlocked" | "notPermitted" | "failed" };

export type ProbeState = "good" | "degraded" | "down" | "icmpBlocked" | "unknown";

export interface ProbeStatus {
  kind: "gateway" | "target" | "dns";
  label: string;
  address: string | null;
  method: string;
  state: ProbeState;
  last: Outcome | null;
  lastNs: number | null;
  sent: number;
  lost: number;
  lossPct: number | null;
  rttMs: number | null;
  rttMinMs: number | null;
  rttMaxMs: number | null;
  jitterMs: number | null;
  recent: [number, number | null][];
  note: string | null;
}

export interface HealthConfig {
  gateway: boolean;
  internet: boolean;
  targets: string[];
  dns: boolean;
  dnsName: string;
}

export interface Health {
  config: HealthConfig;
  verdict: string;
  state: "good" | "degraded" | "down" | "unknown";
  gateway: string | null;
  resolvers: string[];
  probes: ProbeStatus[];
  periodMs: number;
}

export interface Live {
  nowMs: number;
  periodMs: number;
  mode: string;
  cpuPct: number | null;
  cpuTempC: number | null;
  cpuTempNote: string | null;
  memUsedMb: number | null;
  memTotalMb: number | null;
  aiCpuPct: number | null;
  aiRssMb: number;
  sysPoints: SysPoint[];
  gpus: LiveGpu[];
  gpuUnavailable: string[];
  aiProcesses: ProcSample[];
  /** Programs holding the most CPU, memory or GPU at the last full process scan (bounded) */
  topProcesses: TopProc[];
  topAtMs: number | null;
  /** CPU of topProcesses averages over this (ms); 0 after the first scan */
  topWindowMs: number;
  ai: { observing: boolean; tasks: LiveTask[]; steps: LiveStep[] };
  health: Health;
}

export const fetchLive = (sinceMs: number, spanMs: number) => invoke<Live>("live_snapshot", { sinceMs, spanMs });
export const healthConfig = (config?: HealthConfig) => invoke<Health>("net_health_config", { config: config ?? null });
export const setOverlay = (visible: boolean) => invoke<void>("live_set_overlay", { visible });
/** Anchor, display (by name; null = primary) and offset in logical pixels */
export const placeOverlay = (corner: string, monitor: string | null, offsetX: number, offsetY: number) =>
  invoke<void>("live_overlay_place", { corner, monitor, offsetX, offsetY });
/** Overlay shortcut ("" disables it) and auto-hide while Trinetra is in front */
export const overlayOptions = (o: { hotkey?: string; hideOverTrinetra?: boolean }) => invoke<void>("live_overlay_options", { hotkey: o.hotkey ?? null, hideOverTrinetra: o.hideOverTrinetra ?? null });
export interface MonitorInfo {
  name: string;
  primary: boolean;
  width: number;
  height: number;
}
export const listMonitors = () => invoke<MonitorInfo[]>("live_monitors");
export const fitLiveWindow = (width: number, height: number) => invoke<void>("live_fit", { width, height }).catch(() => {});

export interface GlanceWindows {
  widget: boolean;
  hud: boolean;
  overlay: boolean;
  overlayCorner: string;
  overlayMonitor: string | null;
  overlayOffset: [number, number];
  overlayHotkey: string;
  overlayHotkeyActive: boolean;
  overlayHotkeyError: string | null;
  defaultOverlayHotkey: string;
  overlayHideOverTrinetra: boolean;
  liveWindows: boolean;
  mainHotkey: string;
  mainHotkeyActive: boolean;
  mainHotkeyError: string | null;
}
/** Shortcut that opens Trinetra on Now from anywhere ("" disables it) */
export const setMainHotkey = (accelerator: string) => invoke<void>("glance_set_main_hotkey", { accelerator });
export const glanceWindows = () => invoke<GlanceWindows>("glance_settings");
