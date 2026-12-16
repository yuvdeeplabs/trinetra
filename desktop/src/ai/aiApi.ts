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
  program: string | null;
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

// --- AI relationship graph (backend/ai/graph.rs) ---
export type GNodeKind = "place" | "app" | "agent" | "subagent" | "model" | "tool" | "mcp_server" | "service" | "device";
export type Relation = "reaches" | "hosts" | "runs_as" | "spawns" | "calls" | "uses" | "provided_by" | "served_by" | "runs_on";
export interface GMetrics {
  calls: number | null;
  failed: number | null;
  tokens_in: number | null;
  tokens_out: number | null;
  cost: CostKind[];
  bytes_in: number | null;
  bytes_out: number | null;
  busy_ms: number | null;
  answers: number | null;
  tasks: number | null;
  verified: number | null;
}
export interface Fact extends Val<string> {
  label: string;
}
export interface GNode {
  id: string;
  kind: GNodeKind;
  label: string;
  location: Location | null;
  metrics: GMetrics;
  facts: Fact[];
  last_unix_ms: number | null;
}
export interface GEdge {
  from: string;
  to: string;
  relation: Relation;
  evidence: Evidence;
  basis: string;
  count: number;
  failed: number;
  tokens: number | null;
  bytes: number | null;
  ms: number | null;
}
export interface Graph {
  generated_unix: number;
  window_secs: number;
  nodes: GNode[];
  edges: GEdge[];
  tasks: Task[];
  unavailable: string[];
  notes: string[];
}
export type StepKind = "turn" | "model_call" | "tool" | "waiting" | "answer" | "outcome";
export interface Step {
  id: string;
  parent: string | null;
  kind: StepKind;
  label: string;
  start_ms: number;
  end_ms: number;
  ok: boolean | null;
  nodes: string[];
  tokens_in: number | null;
  tokens_out: number | null;
  cost_usd: number | null;
  cost_basis: string | null;
  evidence: Evidence;
  /** The Trinetra task it ran under, if any */
  task: string | null;
}
export interface GpuPoint {
  t_ms: number;
  node: string | null;
  name: string;
  util_pct: number | null;
  power_w: number | null;
  mem_used_mb: number | null;
  /** °C; per-minute points carry the minute's maximum */
  temp_c?: number | null;
}
export interface Replay {
  task: Task;
  start_ms: number;
  end_ms: number;
  steps: Step[];
  gpu: GpuPoint[];
  gpu_basis: string;
  graph: Graph;
}
export const aiGraph = (windowSecs: number) => invoke<Graph>("ai_graph", { windowSecs });
export const aiReplay = (taskId: string) => invoke<Replay>("ai_replay", { taskId });

export interface SysPoint {
  t_ms: number;
  cpu_pct: number | null;
  mem_used_mb: number | null;
  mem_total_mb: number | null;
  ai_cpu_pct: number | null;
  ai_rss_mb: number;
  cpu_temp_c?: number | null;
}
/** Network health over a range: per probe and minute (or per probe for the last minute) */
export interface NetHealthPoint {
  t_ms: number;
  probe: string;
  rtt_ms: number | null;
  rtt_max_ms: number | null;
  jitter_ms: number | null;
  sent: number;
  lost: number;
}
export interface OverviewBin {
  t_ms: number;
  cpu_avg: number | null;
  ai_cpu_avg: number | null;
  mem_avg_mb: number | null;
  gpu_max: number | null;
  /** Each GPU's average use, in the order of PulseOverview.gpu_names */
  gpus?: (number | null)[];
  temp_max_c: number | null;
  rtt_avg_ms: number | null;
  loss_pct: number | null;
}
export interface PulseOverview {
  from_ms: number;
  bin_ms: number;
  bins: OverviewBin[];
  gpu_names?: string[];
}
export const pulseOverview = (hours: number, bins: number) => invoke<PulseOverview>("pulse_overview", { hours, bins });
export interface Pulse {
  from_ms: number;
  to_ms: number;
  steps: Step[];
  tasks: Task[];
  gpu: GpuPoint[];
  gpu_basis: string;
  devices: string[];
  sys: SysPoint[];
  sys_basis: string;
  net?: NetHealthPoint[];
  unavailable: string[];
}
export const aiPulse = (fromMs: number, toMs: number) => invoke<Pulse>("ai_pulse", { fromMs, toMs });
