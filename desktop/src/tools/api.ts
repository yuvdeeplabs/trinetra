// Tools: bindings for cmd_tools.rs (Live Sessions and Usage Explorer). Field names follow the Rust
// structs. Everything read here is already tracked or stored on this computer.
import { invoke } from "@tauri-apps/api/core";
import { formatRate } from "../api";
import { fmtBits } from "../v2/deck/units";

/** The AI build's shell: rates in bits there, as before in the network-only build */
export const inDeck = () => document.documentElement.dataset.shell === "deck";
export const rateText = (bytesPerS: number) => (inDeck() ? fmtBits(bytesPerS) : formatRate(bytesPerS));

export interface Session {
  id: string;
  app: string;
  pid: number | null;
  protocol: string;
  localAddress: string;
  localPort: number | null;
  remoteAddress: string;
  remotePort: number | null;
  hostname: string | null;
  hostnameSource: "tls" | "quic" | "dns" | "browser" | null;
  service: string | null;
  serviceConfidence: string;
  organisation: string;
  asn: string;
  portProtocol: string;
  bytesIn: number;
  bytesOut: number;
  packetsIn: number;
  packetsOut: number;
  rateIn: number;
  rateOut: number;
  /** First to last packet Trinetra saw: the connection itself may be older */
  observedSecs: number;
  idleSecs: number;
  active: boolean;
  attribution: "confirmed" | "inferred" | "unknown";
  own: boolean;
}
export interface Sessions {
  sessions: Session[];
  more: number;
}
export const liveSessions = () => invoke<Sessions>("live_sessions");

/** The two dimensions stored together: app + service, app + network, service + network */
export type Pair = "appService" | "appNetwork" | "serviceNetwork";
export interface NetUsage {
  cells: { bin: number; a: string; b: string; label: string; bytesIn: number; bytesOut: number }[];
  /** Share of each period that was recorded; 0 = nothing recorded, which is not "no traffic" */
  covered: number[];
  retentionHours: number;
  oldest: number | null;
  /** How long daily totals are kept; periods shorter than a day only go back retentionHours */
  dailyDays: number;
}
export const usageNetwork = (pair: Pair, bounds: number[]) => invoke<NetUsage>("usage_network", { pair, bounds });

export type Billing = "charged" | "subscription" | "web" | "local" | "unknown";
export interface CallCell {
  bin: number;
  app: string;
  provider: string;
  model: string | null;
  place: "local" | "cloud" | "unknown";
  billing: Billing;
  calls: number;
  failed: number;
  /** Input not served from a cache */
  inp: number | null;
  out: number | null;
  cached: number | null;
  inp_unknown: number;
  out_unknown: number;
  cached_unknown: number;
  usd_reported: number | null;
  usd_estimated: number | null;
  usd_unknown: number;
  ms: number | null;
  timed: number;
}
export interface ToolCell {
  bin: number;
  app: string;
  tool: string;
  server: string | null;
  calls: number;
  failed: number;
  ms: number | null;
  timed: number;
}
export interface TrafficCell {
  bin: number;
  app: string;
  service: string;
  provider: string;
  place: "local" | "remote" | "cloud";
  /** null: not measured (an engine on this computer is seen as answers only) */
  bytes_in: number | null;
  bytes_out: number | null;
  answers: number;
  observed: boolean;
}
export interface AiUsage {
  calls: CallCell[];
  tools: ToolCell[];
  traffic: TrafficCell[];
  reported_since: number | null;
  traffic_since: number | null;
  truncated: boolean;
}
export const usageAi = (bounds: number[]) => invoke<AiUsage>("usage_ai", { bounds });

export const saveCsv = (name: string, csv: string) => invoke<string | null>("tools_save_csv", { name, csv });

/** One CSV field. Names come from other programs and servers, so a leading formula character is
 * neutralised: a spreadsheet must not run what a host name says. */
export function csvField(v: string | number | null | undefined): string {
  if (v == null) return "";
  if (typeof v === "number") return String(v);
  const s = /^[=+\-@\t\r]/.test(v) ? `'${v}` : v;
  return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}
export const csv = (rows: (string | number | null | undefined)[][]) => rows.map((r) => r.map(csvField).join(",")).join("\r\n") + "\r\n";

export function duration(secs: number): string {
  if (secs < 60) return `${Math.round(secs)} s`;
  if (secs < 3600) return `${Math.floor(secs / 60)} min`;
  if (secs < 86_400) return `${Math.floor(secs / 3600)} h ${Math.floor((secs % 3600) / 60)} min`;
  return `${Math.floor(secs / 86_400)} d ${Math.floor((secs % 86_400) / 3600)} h`;
}
