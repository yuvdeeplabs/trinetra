// Observability V2: the typed contract between the views in this folder and the Rust side
// (OWNER: lead). Every nullable number means "not available", never zero.
import { invoke as tauri } from "@tauri-apps/api/core";
import type { Graph } from "../ai/aiApi";
import type { MetroGraph } from "../metro/api";
import type { TrafficFilter } from "../nav";
import { trafficOnly, type ActivityWindow, type IntervalDetail } from "../river/api";

/** All commands of this contract go through one Tauri command, except those that open a dialog. */
const invoke = <T>(name: string, args: Record<string, unknown> = {}) => tauri<T>("v2", { name, args });

/** Where a value comes from. `measured`: an OS or driver counter; `reported`: stated by the provider
 * or the program itself; the rest as named. */
export type Evidence = "measured" | "reported" | "inferred" | "estimated" | "unavailable";

// ------------------------------------------------------------------------------------ tokens
export interface Tok {
  calls: number;
  /** input not read from and not written to a cache */
  uncached: number;
  cacheRead: number;
  cacheWrite: number;
  /** includes reasoning */
  output: number;
  /** part of output, never added to it; null when no call stated it */
  reasoning: number | null;
  /** uncached + cacheRead + cacheWrite + output */
  total: number;
  /** what the same calls would cost at public API prices: NOT money spent under a plan */
  apiEquivUsd: number | null;
  /** calls whose model has no known price */
  unpricedCalls: number;
  reportedUsd: number | null;
  failed: number;
  /** calls that stated no token counts (they are in `calls`, not in the sums) */
  unknownCalls: number;
  latencyMsAvg: number | null;
}
export type Dim = "app" | "project" | "branch" | "provider" | "model" | "session" | "agent" | "agentType" | "place" | "billing" | "source" | "user" | "device";
export type TokFilter = Partial<Record<Dim, string>>;
export interface TokGroup {
  key: string;
  label: string;
  tok: Tok;
  sessions: number;
  firstMs: number;
  lastMs: number;
}
export interface TokQuery {
  fromMs: number;
  toMs: number;
  groupBy: Dim;
  filter: TokFilter;
  bins: number;
}
export interface TokResult {
  total: Tok;
  /** the period of the same length just before */
  previous: Tok;
  groups: TokGroup[];
  /** groups beyond the limit, summed */
  other: TokGroup | null;
  series: { t: number; tok: Tok }[];
  /** the ten biggest sessions of the period */
  sessions: SessionRow[];
}
export interface SessionRow {
  id: string;
  title: string;
  app: string;
  project: string | null;
  model: string | null;
  firstMs: number;
  lastMs: number;
  tok: Tok;
  agents: number;
}
export interface TokCall {
  id: string;
  t: number;
  model: string | null;
  agent: string | null;
  uncached: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
  output: number | null;
  reasoning: number | null;
  /** all input the model processed for this call */
  context: number | null;
  apiEquivUsd: number | null;
  latencyMs: number | null;
  status: string | null;
  sources: string[];
}
export interface AgentRow {
  id: string;
  parent: string | null;
  type: string | null;
  tok: Tok;
  firstMs: number;
  lastMs: number;
}
export interface Finding {
  kind: string;
  title: string;
  detail: string;
  evidence: Evidence;
  confidence: "low" | "medium" | "high";
  advice: string | null;
}
export interface SessionDetail {
  row: SessionRow;
  /** at most 2,000, evenly thinned when there are more (callsTotal says how many) */
  calls: TokCall[];
  callsTotal: number;
  agents: AgentRow[];
  tools: { name: string; calls: number }[];
  /** paths the program itself reported editing or reading through its tools */
  files: { path: string; op: string; t: number; tool: string }[];
  /** per day of the session: did it become more expensive? */
  days: { day: string; tok: Tok; contextAvg: number | null; contextMax: number | null }[];
  findings: Finding[];
}
export interface TokSource {
  id: string;
  name: string;
  detected: boolean;
  enabled: boolean;
  path: string | null;
  files: number;
  bytes: number;
  events: number;
  lastEventMs: number | null;
  lastScanMs: number | null;
  error: string | null;
  /** what it gives and what it can't */
  note: string;
}
export interface TokStatus {
  consent: boolean;
  scanning: boolean;
  scanned: number;
  toScan: number;
  sources: TokSource[];
  dbBytes: number;
  retentionDays: number;
}
export interface Budget {
  dailyTokens: number | null;
  dailyUsd: number | null;
}

export const tokStatus = () => invoke<TokStatus>("tokens_status");
export const tokConsent = (sources: string[]) => invoke<TokStatus>("tokens_consent", { sources });
export const tokQuery = (query: TokQuery) => invoke<TokResult>("tokens_query", { query });
export const tokSession = (id: string) => invoke<SessionDetail>("tokens_session", { id });
/** Asks where to save; null when cancelled */
export const tokExport = (query: TokQuery, format: "csv" | "json") => tauri<string | null>("tokens_export", { query, format });
export const tokBudget = (set?: Budget) => invoke<Budget>("tokens_budget", { set: set ?? null });

// --------------------------------------------------------------------------- system, processes
export interface MemoryDetail {
  totalMb: number;
  availableMb: number;
  inUseMb: number;
  commitMb: number;
  commitLimitMb: number;
  /** sum over processes; shared pages are not in it */
  processPrivateMb: number | null;
  processPrivateWsMb: number | null;
  compressedMb: number | null;
  cacheMb: number | null;
  standbyMb: number | null;
  modifiedMb: number | null;
  kernelPagedMb: number | null;
  kernelNonpagedMb: number | null;
  /** system RAM lent to GPUs, when the OS reports it */
  gpuSharedMb: number | null;
  /** in use, minus what the lines above explain; can be negative because they overlap */
  residualMb: number | null;
  processesUnreadable: number;
  notes: string[];
}
export interface GpuDetail {
  name: string;
  utilPct: number | null;
  dedicatedUsedMb: number | null;
  dedicatedTotalMb: number | null;
  sharedUsedMb: number | null;
  tempC: number | null;
  powerW: number | null;
  /** engine type (3D, Compute, VideoDecode, VideoEncode, Copy...) to busy % */
  engines: { name: string; pct: number }[];
}
export interface ProcRow {
  /** pid plus start time: never reused */
  id: string;
  pid: number;
  parentId: string | null;
  name: string;
  exe: string | null;
  user: string | null;
  startedMs: number | null;
  services: string[];
  cpuPct: number | null;
  privateMb: number | null;
  wsMb: number | null;
  gpuPct: number | null;
  vramMb: number | null;
  gpuSharedMb: number | null;
  readBps: number | null;
  writeBps: number | null;
}
export interface AppRow {
  /** stable id: the lower-case path of the main executable, or its name when the OS hides the path */
  id: string;
  name: string;
  publisher: string | null;
  version: string | null;
  exe: string | null;
  /** plain words, for known components */
  what: string | null;
  processes: number;
  cpuPct: number | null;
  /** physical memory only this program uses */
  ramMb: number | null;
  /** memory it asked for (committed), wherever it is now: not RAM use */
  privateMb: number | null;
  gpuPct: number | null;
  vramMb: number | null;
  readBps: number | null;
  writeBps: number | null;
  netInBps: number | null;
  netOutBps: number | null;
}
/** A connection between two programs of this computer */
export interface LocalLink {
  clientId: string;
  clientName: string;
  clientPid: number;
  serverId: string;
  serverName: string;
  serverPid: number;
  port: number;
  connections: number;
  firstMs: number;
  lastMs: number;
  open: boolean;
}
export interface LoadedModel {
  engine: string;
  model: string;
  vramMb: number | null;
  sizeMb: number | null;
  contextLength: number | null;
  expiresMs: number | null;
  /** the process that holds it, and how that is known */
  workerPid: number | null;
  workerBasis: Evidence;
  /** programs connected to the engine lately; several share one worker, so GPU use is not split between them */
  clients: { appId: string; name: string; pid: number; open: boolean; lastMs: number }[];
}
export type ResourceId = "cpu" | "memory" | "gpu" | "vram" | "disk" | "network";
export interface SystemNow {
  nowMs: number;
  cpuPct: number | null;
  memory: MemoryDetail | null;
  gpus: GpuDetail[];
  diskReadBps: number | null;
  diskWriteBps: number | null;
  /** busiest disk, % of time active */
  diskBusyPct: number | null;
  netInBps: number | null;
  netOutBps: number | null;
  apps: AppRow[];
  models: LoadedModel[];
  links: LocalLink[];
  /** resource under the highest sustained pressure (with hysteresis), and why */
  pressure: { resource: ResourceId; pct: number; why: string; /** index in `gpus` */ gpu?: number | null } | null;
  /** [ms, cpu %, memory in use MB, disk busy %, disk B/s, net in B/s, net out B/s]; newest last */
  points: (number | null)[][];
  /** one list per GPU: [ms, busy %, dedicated MB, shared MB] */
  gpuPoints: (number | null)[][][];
  collectors: CollectorHealth[];
}
export interface CollectorHealth {
  id: string;
  name: string;
  state: "ok" | "degraded" | "off" | "unavailable";
  lastMs: number | null;
  everyMs: number | null;
  lost: number;
  permission: string;
  capabilities: string[];
  error: string | null;
  fix: string | null;
}
export interface AppExplore {
  app: AppRow;
  users: string[];
  startedMs: number | null;
  path: string | null;
  procs: ProcRow[];
  links: LocalLink[];
  models: LoadedModel[];
  /** [ms, cpu %, private MB, gpu %, vram MB, disk B/s]; one point a minute */
  minutes: (number | null)[][];
  files: FileEvent[];
  tokens: Tok | null;
  insights: Insight[];
  /** null: its traffic can't be told from other programs' */
  destinations: Destination[] | null;
}
export interface Destination {
  kind: "network" | "service";
  /** empty: not identified */
  name: string;
  asn: string | null;
  bytesIn: number;
  bytesOut: number;
}
/** `sinceMs`: only points after it (0 = the last 15 minutes) */
export const systemNow = (sinceMs: number) => invoke<SystemNow>("system_now", { sinceMs });
export const appExplore = (id: string, fromMs: number, toMs: number) => invoke<AppExplore>("app_explore", { id, fromMs, toMs });

// ------------------------------------------------------------------------------------- history
export interface HistoryQuery {
  fromMs: number;
  toMs: number;
  bins: number;
  app: string | null;
}
export interface HistoryResult {
  /** seconds one stored observation covers here: bins are never finer than that */
  resolutionS: number;
  binMs: number;
  /** one per bin; null = nothing recorded (a gap, not zero) */
  bins: {
    t: number;
    cpu: number | null;
    cpuMax: number | null;
    memMb: number | null;
    gpu: number | null;
    vramMb: number | null;
    netIn: number | null;
    netOut: number | null;
    tokens: number | null;
    files: number | null;
  }[];
  apps: { id: string; name: string; cpu: number | null; memMb: number | null; gpu: number | null; vramMb: number | null; netBytes: number | null }[];
  tokens: TokGroup[];
  insights: Insight[];
  oldestMs: number | null;
  notes: string[];
}
export const historyQuery = (query: HistoryQuery) => invoke<HistoryResult>("history_explore", { query });

// -------------------------------------------------------------------------------- time replay
export interface TrafficSeries {
  startMs: number;
  stepMs: number;
  /** seconds of the finest recording the steps are made of */
  resolutionS: number;
  /** [bytes/s in, bytes/s out] of each step; null = nothing recorded */
  bins: ([number, number] | null)[];
  oldestMs: number | null;
}
/** The computer at one moment, from readings (resolutionS 0) or the stored minute or hour */
export interface Moment {
  tMs: number;
  fromMs: number | null;
  resolutionS: number;
  cpuPct: number | null;
  memMb: number | null;
  memTotalMb: number | null;
  gpus: GpuDetail[];
  netInBps: number | null;
  netOutBps: number | null;
  /** only name, processor, committed memory, GPU and network are kept per program */
  apps: AppRow[];
  /** seconds the programs' figures are averaged over; null = not recorded */
  appsS: number | null;
  appsNetS: number | null;
}
/** `interface`: an interface of the bandwidth accounting; null = all captured traffic */
export const trafficSeries = (query: { fromMs: number; toMs: number; bins: number; interface: string | null }) => invoke<TrafficSeries>("traffic_series", { query });
/** Bindu's graph of a past period (Unix seconds), from the finest record that is kept of it */
export interface PastGraph extends MetroGraph {
  source: "seconds" | "history" | "day";
  /** share of the period that was recorded; 0: nothing was, which isn't "no traffic" */
  covered: number;
  /** bytes of the network interface that weren't traced to a program */
  untraced: number;
}
export const binduPast = (from: number, to: number, expand: string[]) => invoke<PastGraph>("bindu_past", { from: Math.floor(from), to: Math.ceil(to), expand });
export const binduAiPast = (from: number, to: number) => invoke<Graph>("bindu_ai_past", { from: Math.floor(from), to: Math.ceil(to) });
export const riverWindow = (from: number, to: number, filter?: TrafficFilter) => invoke<ActivityWindow>("river_window", { from: Math.floor(from), to: Math.ceil(to), filter: trafficOnly(filter) });
export const riverInterval = (from: number, to: number, filter?: TrafficFilter) => invoke<IntervalDetail & { source: "seconds" | "history"; untraced: number; note: string | null }>("river_interval", { from: Math.floor(from), to: Math.ceil(to), filter: trafficOnly(filter) });
/** A program's id in the network view (`net`) and in the application pages (`id`); null: none known */
export const appLink = (id: string) => invoke<{ id: string | null; net: string | null; name: string | null }>("app_link", { id });
export const moment = (tMs: number, stepMs: number) => invoke<Moment>("moment", { tMs: Math.round(tMs), stepMs: Math.round(stepMs) });
/** Data URL of the icon in a program's own file */
export const appIcon = (id: string) => invoke<string | null>("app_icon", { id });

// ------------------------------------------------------------------------------------ insights
export interface Insight {
  id: string;
  kind: string;
  t: number;
  endMs: number | null;
  title: string;
  /** what was seen, with the numbers */
  what: string;
  /** what normal looks like here, from how many observations */
  why: string;
  appId: string | null;
  appName: string | null;
  evidence: Evidence;
  confidence: "low" | "medium" | "high";
  link: { view: "app" | "session" | "history" | "address"; id: string; fromMs: number; toMs: number } | null;
  dismissed: boolean;
}
export interface InsightPrefs {
  sensitivity: "low" | "normal" | "high";
  watchCountries: string[];
  watchHosts: string[];
  suppressed: string[];
}
export interface InsightList {
  items: Insight[];
  summary: { label: string; findings: number; tokens: number | null; netBytes: number | null; newDestinations: number | null }[];
  learning: string | null;
}
export const insightList = (fromMs: number, toMs: number) => invoke<InsightList>("insights_list", { fromMs, toMs });
export const insightPrefs = (set?: InsightPrefs) => invoke<InsightPrefs>("insights_prefs", { set: set ?? null });
/** Hides this finding; `always` also suppresses the same pattern from now on */
export const insightDismiss = (id: string, always: boolean) => invoke<void>("insights_dismiss", { id, always });

// ------------------------------------------------------------------------------- file activity
export interface FileEvent {
  t: number;
  op: "create" | "modify" | "rename" | "delete" | "read";
  path: string;
  from: string | null;
  appId: string | null;
  appName: string | null;
  session: string | null;
  basis: Evidence;
  /** plain words: how the program was established */
  how: string;
}
export interface FileStatus {
  enabled: boolean;
  folders: string[];
  excluded: string[];
  retentionDays: number;
  watching: number;
  events: number;
  lost: number;
  error: string | null;
  attribution: string;
}
export const fileStatus = () => invoke<FileStatus>("files_status");
export const fileConfigure = (config: { enabled: boolean; folders: string[]; excluded: string[]; retentionDays: number }) => invoke<FileStatus>("files_configure", { config });
export const fileQuery = (fromMs: number, toMs: number, app: string | null, path: string | null) => invoke<FileEvent[]>("files_query", { fromMs, toMs, app, path });

// ------------------------------------------------------------------------------------- gateway
export interface GatewayClient {
  id: string;
  name: string;
  installed: boolean;
  /** configured to use the gateway now */
  connected: boolean;
  configPath: string | null;
  /** why it can't or needn't be connected */
  note: string | null;
  canConnect: boolean;
}
export interface GatewayStatus {
  enabled: boolean;
  running: boolean;
  address: string | null;
  port: number;
  error: string | null;
  requests: number;
  active: number;
  eventsDropped: number;
  providers: { id: string; name: string; upstream: string; reachable: boolean | null; detail: string | null }[];
  clients: GatewayClient[];
  /** settings for programs configured by hand (filled while it runs); `value` contains the local key: hide it until asked */
  instructions: { client: string; setting: string; value: string; note: string }[];
}
export interface ConfigChange {
  client: string;
  path: string;
  /** unified diff of the settings file with secrets masked */
  diff: string;
  warnings: string[];
}
export const gatewayStatus = () => invoke<GatewayStatus>("gateway_status");
export const gatewaySet = (enabled: boolean, port: number) => invoke<GatewayStatus>("gateway_set", { enabled, port });
export const gatewayTest = (provider: string) => invoke<string>("gateway_test", { provider });
export const gatewayPreview = (client: string) => invoke<ConfigChange>("gateway_preview", { client });
export const gatewayApply = (client: string) => invoke<GatewayStatus>("gateway_apply", { client });
export const gatewayRestore = (client: string) => invoke<GatewayStatus>("gateway_restore", { client });
