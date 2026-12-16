// SYNTHETIC AI relationship graphs for the UI harness (layout review only; never shipped).
// Shapes, ids, relations, facts and evidence follow backend/ai/graph.rs; the numbers are invented.
// Owner during rc.3: the AI Bindu workstream.
// ?graph=busy | sparse | uninstrumented | zero | crowded | empty
import type { CostKind, Evidence, GEdge, GMetrics, GNode, GNodeKind, Graph, Location, Relation, Task } from "../src/ai/aiApi";

const NONE: GMetrics = { calls: null, failed: null, tokens_in: null, tokens_out: null, cost: [], bytes_in: null, bytes_out: null, busy_ms: null, answers: null, tasks: null, verified: null };
const T0 = Date.now();
/** Grows while the page is open, so a live relationship is seen flowing between polls */
const tick = () => Math.floor((Date.now() - T0) / 3000);
const NO_GPU_LINK = "No AI process was seen on a GPU in this window, or this system does not report GPU use per process: engines are not linked to a GPU";
const NVIDIA = "NVIDIA GeForce RTX 4080 Laptop GPU", RADEON = "AMD Radeon 780M Graphics";

class B {
  nodes = new Map<string, GNode>();
  edges: GEdge[] = [];
  now = Date.now();
  node(id: string, kind: GNodeKind, label: string, agoS: number | null, m: Partial<GMetrics> = {}, location: Location | null = null) {
    this.nodes.set(id, { id, kind, label, location, metrics: { ...NONE, ...m }, facts: [], last_unix_ms: agoS == null ? null : this.now - agoS * 1000 });
    return id;
  }
  edge(from: string, to: string, relation: Relation, evidence: Evidence, basis: string, x: Partial<GEdge> = {}) {
    this.edges.push({ from, to, relation, evidence, basis, count: 0, failed: 0, tokens: null, bytes: null, ms: null, ...x });
  }
  place(l: Location) {
    return this.node(`place:${l}`, "place", l === "local" ? "This computer" : l === "remote" ? "Your network" : "Cloud", null, {}, l);
  }
  service(l: Location, name: string, provider: string, agoS: number, inn: number, out: number, ev: Evidence = "observed", answers: number | null = null) {
    const id = this.node(`svc:${l}:${name}`, "service", name, agoS, { bytes_in: inn, bytes_out: out, answers }, l);
    this.nodes.get(id)!.facts.push({ label: "Provider", value: provider, evidence: ev, basis: "identified by host name" });
    this.edge(this.place(l), id, "hosts", "observed", "location of the service");
    return id;
  }
  gpu(k: number, name: string, use: number | null, mem: number | null, power: number | null) {
    const id = this.node(`gpu:${k}`, "device", name, 1, {}, "local");
    const f = (label: string, v: number | null, unit: string) => ({
      label,
      value: v == null ? null : `${v.toFixed(0)} ${unit}`,
      evidence: (v == null ? "unknown" : "observed") as Evidence,
      basis: v == null ? "not reported by Windows GPU counters" : "whole device, from Windows GPU counters",
    });
    this.nodes.get(id)!.facts = [f("Use", use, "%"), f("Memory in use", mem, "MB"), f("Power", power, "W")];
    this.edge(this.place("local"), id, "hosts", "observed", "a GPU of this machine");
    return id;
  }
  app(name: string, agoS: number, inn: number, out: number) {
    return this.node(`app:${name}`, "app", name, agoS, { bytes_in: inn, bytes_out: out });
  }
  tool(id: string, label: string, agoS: number, calls: number, failed = 0) {
    return this.node(`tool:${id}`, "tool", label, agoS, { calls, failed, busy_ms: calls * 310 });
  }
  reaches(app: string, svc: string, bytes: number, ev: Evidence = "observed", count = 0) {
    this.edge(app, svc, "reaches", ev, `traffic from this app, service identified by ${ev === "observed" ? "host name" : "port"}`, { bytes, count });
  }
  calls(from: string, model: string, n: number, tokens: number, failed = 0) {
    this.edge(from, model, "calls", "reported", "model calls reported by the agent", { count: n, tokens, failed, ms: n * 4200 });
  }
  uses(from: string, tool: string, n: number, failed = 0) {
    this.edge(from, tool, "uses", "reported", "tool calls reported by the agent", { count: n, failed, ms: n * 310 });
  }
  served(model: string, svc: string, n: number) {
    this.edge(model, svc, "served_by", "inferred", "a reported call to this model matched a network answer from this service (start within 2 s)", { count: n });
  }
  mcp(server: string, tool: string, label: string, user: string, agoS: number, n: number) {
    const t = this.tool(`mcp__${server}__${tool}`, label, agoS, n);
    const m = this.node(`mcp:${server}`, "mcp_server", server, agoS, { calls: n, failed: 0, busy_ms: n * 700 });
    this.uses(user, t, n);
    this.edge(t, m, "provided_by", "reported", "MCP tool name in the agent's telemetry", { count: n });
  }
  onGpu(from: string, gpu: string, text: string) {
    this.edge(from, gpu, "runs_on", "observed", `Windows GPU counters: ${text}`, { count: 1 });
  }
  done(tasks: Task[] = [], unavailable: string[] = []): Graph {
    return { generated_unix: Math.floor(this.now / 1000), window_secs: 86400, nodes: [...this.nodes.values()], edges: this.edges, tasks, unavailable, notes: [] };
  }
}

const plan = (calls: number, usd: number | null, unknown = 0): CostKind => ({ billing: "subscription", label: "API-equivalent value, covered by a plan", calls, usd, unknown, estimated: false, details: [] });
const charged = (calls: number, usd: number, unknown: number): CostKind => ({ billing: "charged", label: "Charged to an API key", calls, usd, unknown, estimated: true, details: [] });

function task(id: string, name: string, agent: string, program: string, agoS: number, dur: number, verdict: string | null): Task {
  const start = Date.now() - agoS * 1000;
  return {
    id, name, agent, program, start_unix_ms: start, end_unix_ms: start + dur * 1000, exit_code: 0,
    verdict: { value: verdict, evidence: verdict ? "observed" : "unknown", basis: "independent check" }, accepted: null, model_calls: 12,
    tokens_in: { value: 48_000, evidence: "reported", basis: "reported by the agent" }, tokens_out: { value: 3_900, evidence: "reported", basis: "reported by the agent" }, cost: [],
  };
}

function busy(): Graph {
  const b = new B(), k = tick();
  const cc = b.node("agent:claude-code", "agent", "Claude Code agent", 4, { calls: 182 + k, failed: 2, tokens_in: 2_410_000 + k * 9000, tokens_out: 96_400, cost: [plan(182 + k, 14.2)], tasks: 3, verified: 2 });
  const sub = b.node("agent:claude-code/Explore", "subagent", "Explore", 190, { calls: 24, failed: 0, tokens_in: 310_000, tokens_out: 8_100, cost: [plan(24, 0.9)] });
  const cx = b.node("agent:codex_cli", "agent", "Codex agent", 2400, { calls: 41, failed: 1, tokens_in: 520_000, tokens_out: 21_000, cost: [plan(41, null, 41)], tasks: 1, verified: 0 });
  const apC = b.app("claude code", 4, 8_900_000 + k * 60_000, 31_000_000 + k * 190_000);
  const apF = b.app("firefox", 380, 5_400_000, 610_000);
  const opus = b.node("model:claude-opus-5-5", "model", "claude-opus-5-5", 4, { calls: 150 + k, failed: 2, tokens_in: 2_200_000 + k * 9000, tokens_out: 91_000 });
  const haiku = b.node("model:claude-haiku-5-5", "model", "claude-haiku-5-5", 190, { calls: 38, failed: 0, tokens_in: 400_000, tokens_out: 11_000 });
  const gpt = b.node("model:gpt-5.5-codex", "model", "gpt-5.5-codex", 2400, { calls: 41, failed: 1, tokens_in: 520_000, tokens_out: 21_000, cost: [plan(41, null, 41)] });
  const qwen = b.node("model:qwen-local:latest", "model", "qwen-local:latest", 900, { calls: 18, failed: 0, tokens_in: 120_000, tokens_out: 5_300 });
  b.nodes.get(qwen)!.facts.push({ label: "Runs", value: "on a local or private-network engine", evidence: "reported", basis: "the agent used a custom endpoint for a non-cloud model" });
  const anth = b.service("cloud", "Anthropic API", "Anthropic", 4, 8_900_000 + k * 60_000, 31_000_000 + k * 190_000, "observed", 96);
  const oai = b.service("cloud", "ChatGPT", "OpenAI", 380, 5_400_000, 610_000);
  const oll = b.service("local", "Ollama", "Ollama", 900, 410_000, 2_900_000, "observed", 18);
  const g0 = b.gpu(0, NVIDIA, 63, 7300, 92);
  b.gpu(1, RADEON, 4, 620, null);
  for (const [t, ago, n, f] of [["Bash", 4, 210 + k, 9], ["Read", 30, 164, 0], ["Edit", 60, 71, 2], ["Grep", 200, 75, 0]] as const) b.uses(cc, b.tool(t, t, ago, n, f), t === "Grep" ? 44 : n, f);
  b.uses(sub, "tool:Grep", 31);
  b.mcp("docs", "search_docs", "search_docs", cc, 300, 12);
  b.uses(cx, b.tool("shell", "shell", 2400, 33, 1), 33, 1);
  b.edge(cc, sub, "spawns", "reported", "span parents: the call runs under an Agent tool");
  b.calls(cc, opus, 150 + k, 2_291_000 + k * 9000, 2);
  b.calls(cc, haiku, 14, 90_000);
  b.calls(sub, haiku, 24, 318_100);
  b.calls(cc, qwen, 18, 125_300);
  b.calls(cx, gpt, 41, 541_000, 1);
  b.edge(cc, apC, "runs_as", "observed", "Trinetra started this program for the task", { count: 3 });
  b.reaches(apC, anth, 39_900_000 + k * 250_000, "observed", 96);
  b.reaches(apC, oll, 3_310_000);
  b.reaches(apF, oai, 6_010_000);
  b.served(opus, anth, 88);
  b.served(haiku, anth, 8);
  b.served(qwen, oll, 18);
  b.onGpu(oll, g0, "process llama-server (started by ollama) used up to 97% and 6900 MB");
  return b.done(
    [task("a1b2c3d4e5f6", "Fix the parser test", "claude", "claude code", 900, 47, "VERIFIED (3 tests pass)"), task("b1b2c3d4e5f7", "Tidy the settings page", "codex", "codex", 2600, 180, null)],
    [`power of ${RADEON}: not exposed without administrator rights or a vendor tool (unknown)`],
  );
}

/** The common real case: two apps reaching two cloud services, an idle GPU, no telemetry */
function sparse(): Graph {
  const b = new B(), k = tick();
  const inn = 1_900_000 + k * 40_000, out = 5_200_000 + k * 90_000;
  b.reaches(b.app("claude code", 3, inn, out), b.service("cloud", "Anthropic API", "Anthropic", 3, inn, out), inn + out);
  b.reaches(b.app("google chrome", 520, 840_000, 120_000), b.service("cloud", "ChatGPT", "OpenAI", 520, 840_000, 120_000), 960_000);
  b.gpu(0, NVIDIA, 0, 410, 6);
  return b.done([], [NO_GPU_LINK]);
}

/** AI apps and a local engine, known only from network and GPU evidence */
function uninstrumented(): Graph {
  const b = new B(), k = tick();
  const oll = b.service("local", "Ollama", "Ollama", 2, 220_000, 1_800_000 + k * 22_000, "observed", 14 + k);
  const lan = b.service("remote", "LM Studio", "LM Studio", 1500, 90_000, 400_000, "inferred");
  const claude = b.service("cloud", "Claude", "Anthropic", 45, 3_300_000, 410_000);
  const gemini = b.service("cloud", "Gemini", "Google", 2900, 700_000, 60_000);
  const py = b.app("python", 2, 1_600_000 + k * 22_000, 190_000);
  const web = b.app("open webui", 1500, 400_000, 90_000);
  const ff = b.app("firefox", 45, 4_000_000, 470_000);
  b.reaches(py, oll, 1_790_000 + k * 22_000, "observed", 14 + k);
  b.reaches(web, oll, 230_000);
  b.reaches(web, lan, 490_000, "inferred");
  b.reaches(ff, claude, 3_710_000);
  b.reaches(ff, gemini, 760_000);
  const g0 = b.gpu(0, NVIDIA, 91, 8100, 118);
  b.gpu(1, RADEON, 6, 610, null);
  b.onGpu(oll, g0, "process llama-server (started by ollama) used up to 96% and 7400 MB");
  return b.done();
}

/** Telemetry arrived (an agent and its tools are reported) but it holds no model call */
function zero(): Graph {
  const b = new B();
  const cc = b.node("agent:claude-code", "agent", "Claude Code agent", null); // the graph dates an agent only by its model calls
  b.uses(cc, b.tool("Read", "Read", 70, 6), 6);
  b.uses(cc, b.tool("Bash", "Bash", 85, 3), 3);
  b.gpu(0, NVIDIA, 1, 400, 6);
  return b.done([], [NO_GPU_LINK]);
}

function crowded(): Graph {
  const b = new B(), k = tick();
  const agents = ([["claude-code", "Claude Code agent", 3], ["codex_cli", "Codex agent", 40], ["research-orchestrator-service", "research-orchestrator-service", 700], ["nightly-evaluation-runner", "nightly-evaluation-runner", 5000]] as const).map(([id, l, ago], i) =>
    b.node(`agent:${id}`, "agent", l, ago, { calls: 400 - i * 90 + (i ? 0 : k), failed: i, tokens_in: Math.round(3_000_000 / (i + 1)), tokens_out: Math.round(90_000 / (i + 1)), cost: [charged(100, 3.2 / (i + 1), i ? 12 : 0)], tasks: 2, verified: Math.max(0, 2 - i) }),
  );
  for (const [s, ago] of [["Explore", 20], ["security-review", 900], ["general-purpose", 1400]] as const) {
    const id = b.node(`agent:claude-code/${s}`, "subagent", s, ago, { calls: 20, failed: 0, tokens_in: 90_000, tokens_out: 4000 });
    b.edge(agents[0], id, "spawns", "reported", "span parents: the call runs under an Agent tool");
  }
  const models = ["claude-opus-5-5", "claude-haiku-5-5", "gpt-5.5-codex", "mistralai/Mistral-Small-3.2-24B-Instruct-2506-GGUF", "qwen-local:latest", "text-embedding-3-large", "gemini-3.5-flash-preview", "deepseek-ai/DeepSeek-R2-Distill-Qwen-32B", "gpt-5.5-mini"].map((m, i) => {
    const n = 190 - i * 18 + (i ? 0 : k), tin = Math.round(1_500_000 / (i + 1));
    const id = b.node(`model:${m}`, "model", m, i * 130 + 3, { calls: n, failed: 0, tokens_in: tin, tokens_out: Math.round(40_000 / (i + 1)) });
    b.calls(agents[i % 4], id, n, tin + (i ? 0 : k * 800));
    return id;
  });
  const svcs = ([["cloud", "Anthropic API", "Anthropic"], ["cloud", "OpenAI API", "OpenAI"], ["cloud", "ChatGPT", "OpenAI"], ["cloud", "Gemini API", "Google"], ["cloud", "Amazon Bedrock", "Amazon"], ["cloud", "Hugging Face Inference", "Hugging Face"], ["remote", "vLLM", "vLLM"], ["remote", "LM Studio", "LM Studio"], ["local", "Ollama", "Ollama"], ["local", "llama.cpp", "llama.cpp"]] as const).map(([l, n, p], i) =>
    b.service(l, n, p, i * 60 + 3, Math.round(9_000_000 / (i + 1)) + (i ? 0 : k * 50_000), Math.round(2_000_000 / (i + 1)), l === "remote" ? "inferred" : "observed", i === 0 ? 120 : null),
  );
  for (const [m, s] of [[0, 0], [1, 0], [2, 1], [3, 6], [4, 8], [5, 1], [6, 3], [7, 7]]) b.served(models[m], svcs[s], 20);
  ([["claude code", [0, 8]], ["codex", [1]], ["google chrome", [2, 3]], ["Visual Studio Code Insiders", [1, 4]], ["python", [5, 6, 9]], ["Trinetra Evaluation Harness Worker", [7]]] as [string, number[]][]).forEach(([name, reach], i) => {
    const a = b.app(name, i * 200 + 3, Math.round(4_000_000 / (i + 1)) + (i ? 0 : k * 50_000), Math.round(900_000 / (i + 1)));
    for (const x of reach) b.reaches(a, svcs[x], Math.round(4_000_000 / (x + 1)) + (x ? 0 : k * 50_000), x === 6 || x === 7 ? "inferred" : "observed");
  });
  b.edge(agents[0], "app:claude code", "runs_as", "observed", "Trinetra started this program for the task", { count: 3 });
  b.edge(agents[1], "app:codex", "runs_as", "inferred", "a reported model call matched a network answer of this app (start within 2 s)", { count: 30 });
  ["Bash", "Read", "Edit", "Grep", "Glob", "Write", "WebSearch", "WebFetch", "NotebookEdit", "TodoWrite", "shell", "apply_patch"].forEach((t, i) => b.uses(agents[i < 10 ? 0 : 1], b.tool(t, t, i * 90, 300 - i * 24, i % 5 ? 0 : 3), 300 - i * 24));
  b.mcp("docs", "search_docs", "search_docs", agents[2], 800, 9);
  b.mcp("calendar-and-scheduling", "list_calendar_events", "list_calendar_events", agents[2], 900, 7);
  b.mcp("browser", "take_page_snapshot", "take_page_snapshot", agents[2], 950, 5);
  const g0 = b.gpu(0, NVIDIA, 88, 9900, 120);
  b.gpu(1, RADEON, null, null, null);
  b.onGpu(svcs[8], g0, "process llama-server (started by ollama) used up to 97% and 9100 MB");
  return b.done([task("a1b2c3d4e5f6", "Compare retrieval settings across the evaluation set", "claude", "claude code", 900, 47, "VERIFIED (3 tests pass)")]);
}

export function aiGraphFixture(kind: string): Graph {
  switch (kind) {
    case "sparse": return sparse();
    case "uninstrumented": return uninstrumented();
    case "zero": return zero();
    case "crowded": return crowded();
    case "empty": return new B().done();
    default: return busy();
  }
}
