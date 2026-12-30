// SYNTHETIC fixtures for the token, session, insight and integration views. Every name, path and
// number is invented; nothing here was measured on a computer.
import type { AgentRow, Dim, Finding, InsightList, SessionDetail, SessionRow, Tok, TokCall, TokGroup, TokQuery, TokResult, TokStatus } from "../../src/v2/api";

export const NOW = Date.now();
const DAY = 86_400_000, HOUR = 3_600_000;
let seed = 7;
const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
const zero: Tok = { calls: 0, uncached: 0, cacheRead: 0, cacheWrite: 0, output: 0, reasoning: null, total: 0, apiEquivUsd: null, unpricedCalls: 0, reportedUsd: null, failed: 0, unknownCalls: 0, latencyMsAvg: null };
/** `n` tokens split like an agent session: mostly context read again from the cache */
export function tok(n: number, calls: number, over: Partial<Tok> = {}, cached = 0.955): Tok {
  const cacheRead = Math.round(n * cached), output = Math.round(n * (1 - cached) * 0.18), uncached = Math.round(n * (1 - cached) * 0.12);
  const cacheWrite = Math.round(n) - cacheRead - output - uncached;
  return { ...zero, calls, cacheRead, output, uncached, cacheWrite, reasoning: Math.round(output * 0.35), total: Math.round(n), apiEquivUsd: (cacheRead * 0.5 + cacheWrite * 6.25 + uncached * 5 + output * 25) / 1e6, latencyMsAvg: 7400, ...over };
}
const unknownTok = (calls: number): Tok => ({ ...zero, calls, unknownCalls: calls, unpricedCalls: calls });
const scale = (t: Tok, f: number): Tok => {
  const o = { ...t };
  for (const k of ["calls", "uncached", "cacheRead", "cacheWrite", "output", "total", "failed", "unknownCalls", "unpricedCalls"] as const) o[k] = Math.round(t[k] * f);
  o.reasoning = t.reasoning == null ? null : Math.round(t.reasoning * f);
  o.apiEquivUsd = t.apiEquivUsd == null ? null : t.apiEquivUsd * f;
  return o;
};
const LONG = "monorepo-with-a-name-nobody-would-type-by-hand/packages/customer-notification-preferences-service-integration-tests";
const names: Partial<Record<Dim, string[]>> = {
  app: ["Claude Code", "Codex", "Ollama"],
  project: ["weather-station", "garden-planner", "recipe-index", ""],
  session: ["Rework the forecast pipeline", "Fix the watering schedule", "Import old recipes", "Tidy the build", "Review the parser"],
  agent: ["Main conversation", "explore-1", "tests-1", "explore-2", "review-1"],
  agentType: ["main", "explore", "test runner", "reviewer"],
  model: ["large-model-5", "small-model-5", "local-model:7b"],
  provider: ["Provider A", "Provider B", "Ollama"],
  branch: ["main", "feature/forecast", ""],
  place: ["Cloud", "This computer"],
  billing: ["not_stated", "subscription", "local"],
  source: ["The program's own records", "Ollama's log"],
  user: ["sample-user"],
  device: ["This computer"],
};
const split = [0.62, 0.21, 0.1, 0.05, 0.02];
function group(name: string, key: string, t: Tok, k: number): TokGroup {
  return { key, label: name, tok: t, sessions: Math.max(1, 6 - k), firstMs: NOW - 20 * HOUR, lastMs: NOW - k * 47 * 60_000 };
}
const sessionRows = (total: Tok, long: boolean): SessionRow[] => names.session!.map((title, k) => ({
  id: `s-${k}`, title: long ? `${title} and also ${LONG} because the title was generated from a very long first sentence` : title,
  app: k === 1 ? "Codex" : "Claude Code", project: k === 4 ? null : `C:\\work\\${long ? LONG.replaceAll("/", "\\") : names.project![k % 3]}`, model: "large-model-5",
  firstMs: NOW - (k ? 1 : 3) * DAY, lastMs: NOW - k * 80 * 60_000, tok: scale(total, split[k]), agents: k ? 1 : 5,
}));
export function result(q: TokQuery, scenario: string): TokResult {
  const empty = scenario === "empty";
  const nulls = scenario === "nulls";
  const days = (q.toMs - q.fromMs) / DAY;
  const f = Object.keys(q.filter).reduce((a) => a * 0.62, 1);
  const total = empty ? zero : nulls ? unknownTok(38) : tok(5_040_000 * Math.max(0.6, days * 0.9) * f, Math.round(412 * Math.max(0.6, days) * f), { failed: 3, unpricedCalls: 6, unknownCalls: 2 });
  const bin = (q.toMs - q.fromMs) / q.bins;
  const w = Array.from({ length: q.bins }, (_, i) => {
    const t = q.fromMs + i * bin, h = new Date(t).getHours();
    return t > NOW || (bin <= HOUR && (h < 8 || h === 13 || h > 22)) ? 0 : 0.3 + Math.abs(Math.sin(i * 1.7) + Math.cos(i * 0.6));
  });
  const sum = w.reduce((a, b) => a + b, 0) || 1;
  let list = scenario === "long" && q.groupBy !== "billing" ? [LONG, ...(names[q.groupBy] ?? []).map((n) => `${n} ${LONG}`)] : names[q.groupBy] ?? [];
  let parts = split;
  if (scenario === "many" && q.groupBy !== "billing") {
    list = Array.from({ length: 60 }, (_, i) => `${["harbour", "meadow", "lantern", "granite", "willow", "copper"][i % 6]}-${i + 1}`);
    const p = list.map((_, i) => 1 / (i + 1.5)), s = p.reduce((a, b) => a + b, 0);
    parts = p.map((x) => x / s);
  }
  const groups = empty ? [] : list.map((n, k) => {
    const local = n === "Ollama" || n === "local-model:7b";
    const t = scale(total, parts[k] ?? 0.01);
    return group(q.groupBy === "billing" ? { not_stated: "Not stated by the program", subscription: "Covered by a plan", local: "Local, no charge" }[n]! : n || "No project stated", q.groupBy === "session" ? `s-${k}` : n, local ? { ...t, cacheRead: 0, cacheWrite: 0, uncached: t.total - t.output, reasoning: null, apiEquivUsd: null, unpricedCalls: t.calls } : t, k);
  });
  return {
    total, previous: empty || nulls ? zero : scale(total, 0.71), groups,
    other: scenario === "many" ? group("", "", scale(total, 0.03), 0) : null,
    series: w.map((x, i) => ({ t: q.fromMs + i * bin, tok: x ? scale(total, x / sum) : zero })),
    sessions: empty ? [] : sessionRows(total, scenario === "long"),
  };
}

export function session(id: string, scenario: string): SessionDetail {
  const nulls = scenario === "nulls";
  const n = 900;
  const calls: TokCall[] = [];
  let ctx = 24_000, sub = 9_000;
  for (let i = 0; i < n; i++) {
    const day = Math.floor((i / n) * 3), agent = i % 9 === 4 ? "explore-1" : i % 31 === 7 ? "tests-1" : null;
    const t = new Date(NOW).setHours(8, 0, 0, 0) - (3 - day) * DAY + (((i / n) * 3) % 1) * 9 * HOUR;
    const grow = Math.round(200 + rnd() * 620);
    if (agent) sub = sub > 60_000 ? 9_000 : sub + grow * 3;
    else ctx = i === 640 ? 38_000 : ctx + grow;
    const c = agent ? sub : ctx;
    const miss = i === 300 || i === 600;
    const cacheRead = miss ? 0 : Math.max(0, c - grow - 40), uncached = 3 + Math.round(rnd() * 37), cacheWrite = Math.max(0, c - cacheRead - uncached);
    const output = Math.round(80 + rnd() * rnd() * 5200);
    calls.push(nulls || i === 450
      ? { id: `c${i}`, t, model: null, agent, uncached: null, cacheRead: null, cacheWrite: null, output: null, reasoning: null, context: null, apiEquivUsd: null, latencyMs: null, status: null, sources: ["claude_code"] }
      : { id: `c${i}`, t, model: agent ? "small-model-5" : "large-model-5", agent, uncached, cacheRead, cacheWrite, output, reasoning: Math.round(output * 0.3), context: uncached + cacheRead + cacheWrite, apiEquivUsd: (cacheRead * 0.5 + cacheWrite * 6.25 + uncached * 5 + output * 25) / 1e6, latencyMs: 2500 + rnd() * 16000, status: i === 220 ? "overloaded" : "ok", sources: i % 5 ? ["claude_code"] : ["claude_code", "gateway"] });
  }
  const add = (cs: TokCall[]): Tok => {
    const s = (k: "uncached" | "cacheRead" | "cacheWrite" | "output" | "reasoning") => cs.reduce((a, c) => a + (c[k] ?? 0), 0);
    const u = cs.filter((c) => c.context == null).length;
    return { ...zero, calls: cs.length, uncached: s("uncached"), cacheRead: s("cacheRead"), cacheWrite: s("cacheWrite"), output: s("output"), reasoning: u === cs.length ? null : s("reasoning"), total: s("uncached") + s("cacheRead") + s("cacheWrite") + s("output"), apiEquivUsd: u === cs.length ? null : cs.reduce((a, c) => a + (c.apiEquivUsd ?? 0), 0), unknownCalls: u, unpricedCalls: u, latencyMsAvg: u === cs.length ? null : 9100, failed: cs.filter((c) => c.status === "overloaded").length };
  };
  const all = add(calls);
  const agentRow = (aid: string, parent: string | null, type: string | null, cs: TokCall[]): AgentRow => ({ id: aid, parent, type, tok: add(cs), firstMs: cs[0]?.t ?? NOW, lastMs: cs.at(-1)?.t ?? NOW });
  const by = [0, 1, 2].map((d) => calls.filter((_, i) => Math.floor((i / n) * 3) === d));
  const findings: Finding[] = nulls ? [] : [
    { kind: "context-growth", title: "Each call sends more context than the one before", detail: "Average context rose from 74,000 tokens on the first day to 171,000 on the second. The same kind of call processed 2.3 times as much input.", evidence: "reported", confidence: "high", advice: "Start a new session when the subject changes, or compact the conversation before a long break." },
    { kind: "cache-miss", title: "The cache expired twice", detail: "2 calls after breaks of 15 hours wrote the whole context to the cache again: 310,000 tokens at the higher cache-write price.", evidence: "inferred", confidence: "medium", advice: "Before a long break, finish the task or note where you stopped and start a new session." },
    { kind: "subagents", title: "Sub-agents used 6 % of the tokens", detail: "2 sub-agents made 124 calls with their own, smaller contexts.", evidence: "reported", confidence: "high", advice: null },
  ];
  const long = scenario === "long";
  const file = (k: number) => `C:\\work\\weather-station\\${long ? LONG.replaceAll("/", "\\") + "\\" : "src\\"}module_${k % 14}.rs`;
  return {
    row: { ...sessionRows(all, long)[0], id, tok: all, firstMs: calls[0].t, lastMs: calls[n - 1].t },
    calls, callsTotal: scenario === "many" ? 11_840 : n,
    agents: [agentRow("main", null, "main", calls.filter((c) => !c.agent)), agentRow("explore-1", "main", "explore", calls.filter((c) => c.agent === "explore-1")), agentRow("tests-1", "explore-1", "test runner", calls.filter((c) => c.agent === "tests-1")), { id: "review-1", parent: "main", type: null, tok: unknownTok(4), firstMs: NOW - DAY, lastMs: NOW - DAY }],
    tools: nulls ? [] : [["Read", 412], ["Edit", 268], ["Bash", 201], ["Grep", 96], ["Write", 31], ["Agent", 2]].map(([name, c]) => ({ name: String(name), calls: Number(c) })),
    files: nulls ? [] : Array.from({ length: 64 }, (_, k) => ({ path: file(k), op: k % 3 ? "edit" : "read", t: NOW - DAY - k * 9 * 60_000, tool: k % 3 ? "Edit" : "Read" })),
    days: by.map((cs, d) => {
      const c = cs.map((x) => x.context).filter((x): x is number => x != null), dt = new Date(NOW - (3 - d) * DAY);
      return { day: `${dt.getFullYear()}-${String(dt.getMonth() + 1).padStart(2, "0")}-${String(dt.getDate()).padStart(2, "0")}`, tok: add(cs), contextAvg: c.length ? c.reduce((a, b) => a + b, 0) / c.length : null, contextMax: c.length ? Math.max(...c) : null };
    }),
    findings,
  };
}

export function status(scenario: string): TokStatus {
  const scanning = scenario === "scanning", consent = scenario !== "noconsent";
  return {
    consent, scanning, scanned: scanning ? 214 : 868, toScan: scanning ? 868 : 868, dbBytes: 48_300_000, retentionDays: 180,
    sources: [
      { id: "claude_code", name: "Claude Code", detected: true, enabled: consent, path: "C:\\Users\\sample\\.claude\\projects", files: 868, bytes: 1_940_000_000, events: consent ? 61_204 : 0, lastEventMs: consent ? NOW - 4 * 60_000 : null, lastScanMs: consent ? NOW - 20_000 : null, error: null, note: "Exact counts per call, session, sub-agent and tool, for plan and API sign-in alike. It doesn't record which of the two paid." },
      { id: "codex", name: "Codex (command line and IDE)", detected: scenario !== "empty", enabled: consent, path: scenario === "long" ? `C:\\Users\\sample\\${LONG.replaceAll("/", "\\")}\\sessions` : "C:\\Users\\sample\\.codex\\sessions", files: 41, bytes: 88_000_000, events: consent ? 1_902 : 0, lastEventMs: consent ? NOW - 26 * HOUR : null, lastScanMs: consent ? NOW - 20_000 : null, error: consent && scenario !== "empty" ? "3 files could not be read; they are tried again at the next scan." : null, note: "Exact counts per call and session, with the plan when signed in with ChatGPT." },
      { id: "ollama_log", name: "Ollama", detected: true, enabled: false, path: "C:\\Users\\sample\\AppData\\Local\\Ollama", files: 5, bytes: 3_100_000, events: 0, lastEventMs: null, lastScanMs: null, error: null, note: "Exact counts and duration of every request to the local engine, from its log. The log doesn't name the program that asked." },
    ],
  };
}
export function insights(scenario: string): InsightList {
  const none = scenario === "empty" || scenario === "nulls";
  const link = (view: "app" | "session" | "history" | "address", id: string) => ({ view, id, fromMs: NOW - DAY, toMs: NOW });
  const x = scenario === "long" ? ` ${LONG}` : "";
  return {
    learning: scenario === "normal" ? null : "Learning what is normal here: 3 of 7 days recorded. Findings that compare with your usual use start after that.",
    summary: [
      { label: "Today", findings: none ? 0 : 3, tokens: none ? null : 2_310_000, netBytes: none ? null : 1_840_000_000, newDestinations: none ? null : 4 },
      { label: "Yesterday", findings: none ? 0 : 2, tokens: none ? null : 5_040_000, netBytes: none ? null : 6_120_000_000, newDestinations: none ? null : 11 },
    ],
    items: none ? [] : [
      { id: "i1", kind: "token-spike", t: NOW - 2 * HOUR, endMs: NOW - HOUR, title: "Token use was 4 times the usual hour", what: `1,240,000 tokens between 14:00 and 15:00, 97 % of them read from cache, in one session.${x}`, why: "The usual hour with activity is 310,000 tokens (median of 86 hours in 14 days).", appId: "claude", appName: "Claude Code", evidence: "reported", confidence: "high", link: link("session", "s-0"), dismissed: false },
      { id: "i2", kind: "new-country", t: NOW - 5 * HOUR, endMs: null, title: "First connection to a country on your watch list", what: "Photo Sync connected to 203.0.113.24, registered in Iceland, and sent 2.1 MB.", why: "No connection to an address registered there in 30 days. The registration country is not where the server stands, and says nothing about intent.", appId: "photosync", appName: "Photo Sync", evidence: "inferred", confidence: "low", link: link("address", "203.0.113.24"), dismissed: false },
      { id: "i3", kind: "gpu-sustained", t: NOW - 7 * HOUR, endMs: NOW - 6 * HOUR, title: "GPU busy for 52 minutes with no window in front", what: "GPU 0 was on average 91 % busy while the local model server held a 7B model.", why: "At this time of day it is below 10 % on 12 of 14 days.", appId: "ollama", appName: "Ollama", evidence: "measured", confidence: "medium", link: link("history", "gpu"), dismissed: false },
      { id: "i4", kind: "upload", t: NOW - DAY - 3 * HOUR, endMs: NOW - DAY - 2 * HOUR, title: "Large upload overnight", what: "Backup Tool sent 4.4 GB between 02:10 and 03:05.", why: "It sends 120 MB on a usual night (9 nights).", appId: "backup", appName: "Backup Tool", evidence: "measured", confidence: "high", link: link("app", "backup"), dismissed: false },
      { id: "i5", kind: "file-burst", t: NOW - DAY - 6 * HOUR, endMs: null, title: "Many files changed at once", what: "312 files changed in one recorded folder within 40 seconds.", why: "The usual minute with changes has 6.", appId: null, appName: null, evidence: "measured", confidence: "medium", link: null, dismissed: true },
    ],
  };
}
