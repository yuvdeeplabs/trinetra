// AI observability (experimental): bindings for cmd_ai.rs. Overview field names follow the Rust
// report structs (snake_case); the status follows serde camelCase.
import { invoke } from "@tauri-apps/api/core";

export interface AiStatus {
  built: boolean;
  enabled: boolean;
  running: boolean;
  restartNeeded: boolean;
  cloudAnswers: boolean;
}

/** observed: measured here; reported: stated by the AI software; inferred: from timing or context;
 * estimated: computed from a model; unknown: not available (never shown as zero). */
export type Evidence = "observed" | "reported" | "inferred" | "estimated" | "unknown";

export interface Val<T> {
  value: T | null;
  evidence: Evidence;
  basis: string;
}

export type Location = "local" | "remote" | "cloud";

export interface Activity {
  app: string;
  service: string;
  provider: string;
  kind: "web" | "api" | "engine";
  location: Location;
  identified: Val<string>;
  bytes_in: number;
  bytes_out: number;
  first_unix: number;
  last_unix: number;
}

export interface Answer {
  start_unix_ms: number;
  app: string;
  service: string;
  location: Location;
  shape: string;
  ttfb_ms: Val<number>;
  duration_ms: Val<number>;
  corroborated_by: string | null;
  tokens_in: Val<number>;
  tokens_out: Val<number>;
  model: Val<string>;
  cost_usd: Val<number>;
  gpu_energy_j: Val<number>;
  experimental: boolean;
}

export interface CostKind {
  billing: string;
  label: string;
  calls: number;
  usd: number | null;
  unknown: number;
  estimated: boolean;
  details: string[];
}

export interface Group {
  key: string;
  calls: number;
  usd: number | null;
  unknown_cost: number;
  inp: number;
  out: number;
}

export interface Task {
  id: string;
  name: string | null;
  agent: string | null;
  start_unix_ms: number;
  end_unix_ms: number | null;
  exit_code: number | null;
  verdict: Val<string>;
  accepted: boolean | null;
  model_calls: number;
  tokens_in: Val<number>;
  tokens_out: Val<number>;
  cost: CostKind[];
}

export interface Agents {
  records: number;
  truncated: boolean;
  model_calls: number;
  tokens_in: Val<number>;
  tokens_out: Val<number>;
  cost_by_kind: CostKind[];
  by_agent: Group[];
  by_model: Group[];
  tools: number;
  mcp: { server: string; calls: number; failed: number; tools: string[]; busy_ms: number }[];
  retries: number;
  failed_calls: number;
  duplicates_merged: number;
  ignored_local_cost: number | null;
  tasks: Task[];
  notes: string[];
}

export interface Device {
  hwid: string | null;
  name: string;
  collector: string;
}

export interface GpuSample {
  device: number;
  util_pct: number | null;
  mem_used_mb: number | null;
  mem_total_mb: number | null;
  power_w: number | null;
}

export interface Hardware {
  devices: Device[];
  available: string[];
  unavailable: string[];
  sampling: boolean;
  latest: GpuSample[];
  ai_processes: { pid: number; name: string; cpu_pct: number; rss_mb: number; on_gpu: boolean | null; gpu: { device: number; util_pct: number; dedicated_mb: number | null }[] }[];
}

export interface Overview {
  generated_unix: number;
  window_secs: number;
  activity: Activity[];
  answers: Answer[];
  agents: Agents | null;
  agents_error: string | null;
  hardware: Hardware;
  health: {
    endpoint: string | null;
    cloud_answers: boolean;
    receiver: { listening: string | null; error: string | null; requests: number; records: number; rejected: number; busy: number; duplicates: number };
    engine: {
      frames: number;
      queue_dropped: number;
      conns_tracked: number;
      conns_refused: number;
      answers: number;
      store_error: string | null;
      loopback: string | null;
      cost: { worker_ms: number; labelling_ms: number; socket_table_ms: number };
    };
  };
  notes: string[];
}

export const aiStatus = () => invoke<AiStatus>("ai_status");
export const aiSetEnabled = (enabled: boolean, cloudAnswers: boolean) => invoke<AiStatus>("ai_set_enabled", { enabled, cloudAnswers });
export const aiOverview = (windowSecs: number) => invoke<Overview>("ai_overview", { windowSecs });
export const aiSetTaskAcceptance = (taskId: string, accepted: boolean) => invoke<boolean>("ai_set_task_acceptance", { taskId, accepted });
