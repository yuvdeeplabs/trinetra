// Token, session, insight and AI integration views in a plain browser, on SYNTHETIC data only.
// ?view=tokens|session|insights|settings &scenario=normal|noconsent|scanning|empty|nulls|many|long|error
// &theme=dark|light &range=today|yesterday|7d|30d &group=<Dim> &open=preview (settings: opens the diff)
import { createRoot } from "react-dom/client";
import { useState } from "react";
import "../../src/styles.css";
import type { FileStatus, GatewayStatus, InsightPrefs } from "../../src/v2/api";
import { NOW, insights, result, session, status } from "./fixtures";

const q = new URLSearchParams(location.search);
const scenario = q.get("scenario") ?? "normal";
document.documentElement.dataset.theme = q.get("theme") ?? "dark";
if (q.get("theme") === "light") {
  const s = document.createElement("style");
  // the application has no light theme yet: these stand in for it
  s.textContent = `:root[data-theme="light"]{--navy:#fff;--navy-raised:#f4f6f9;--navy-hover:#e9edf3;--slate:#d5dce6;--glacier:#1c6a80;--alpenglow:#a8502c;--gold:#8a5d0c;--text:#17202e;--text-2:#526073;--divider:rgba(20,30,48,.13);color-scheme:light}`;
  document.head.append(s);
}
if (q.get("range") || q.get("group")) localStorage.setItem("trinetra.v2.tokens", JSON.stringify({ range: { id: q.get("range") ?? "today" }, groupBy: q.get("group") ?? "app", metric: q.get("metric") ?? "tokens" }));
else if (!q.get("keep")) localStorage.removeItem("trinetra.v2.tokens");

const bad = scenario === "error";
let st = status(scenario);
let budget = { dailyTokens: scenario === "empty" ? null : 6_000_000, dailyUsd: null as number | null };
let list = insights(scenario);
let prefs: InsightPrefs = { sensitivity: "normal", watchCountries: ["Iceland"], watchHosts: ["example.org"], suppressed: ["new-destination:Photo Sync"] };
let files: FileStatus = { enabled: scenario !== "noconsent", folders: ["C:\\work\\weather-station", "C:\\work\\notes"], excluded: ["node_modules", ".git"], retentionDays: 14, watching: 2, events: 18_420, lost: scenario === "long" ? 340 : 0, error: null, attribution: "The operating system reports the change, not the program. The program is found by time." };
let gw: GatewayStatus = {
  enabled: scenario !== "noconsent", running: scenario !== "noconsent", address: scenario === "noconsent" ? null : "http://127.0.0.1:11500", port: 11500, error: null, requests: 1284, active: 2, eventsDropped: scenario === "long" ? 12 : 0,
  instructions: scenario === "noconsent" ? [] : [{ client: "OpenAI SDKs", setting: "OPENAI_BASE_URL", value: "http://127.0.0.1:11500/k/samplekey/openai/v1", note: "Your API key stays where it is." }],
  providers: [{ id: "ollama", name: "Ollama", upstream: "http://127.0.0.1:11434", reachable: true, detail: "3 models" }, { id: "a", name: "Provider A", upstream: "https://api.provider-a.example", reachable: null, detail: null }, { id: "b", name: "Provider B", upstream: "https://api.provider-b.example", reachable: false, detail: "Connection refused" }],
  clients: [
    { id: "claude", name: "Claude Code", installed: true, connected: false, configPath: "C:\\Users\\sample\\.claude\\settings.json", note: null, canConnect: true },
    { id: "codex", name: "Codex CLI", installed: true, connected: true, configPath: "C:\\Users\\sample\\.codex\\config.toml", note: null, canConnect: true },
    { id: "chat", name: "Desktop chat app", installed: true, connected: false, configPath: null, note: "It has no setting for another address. Its connections are still seen by the network monitor.", canConnect: false },
    { id: "x", name: "Other CLI", installed: false, connected: false, configPath: null, note: null, canConnect: false },
  ],
};
if (scenario === "nulls") {
  st.sources.forEach((s) => ((s.lastEventMs = null), (s.lastScanMs = null)));
  gw = { ...gw, running: false, address: null, error: "Port 11500 is in use by another program." };
  files = { ...files, watching: 0, error: "C:\\work\\notes can't be opened." };
}
const mock: Record<string, (a: any) => unknown> = {
  tokens_status: () => st,
  tokens_consent: (a) => (st = { ...st, consent: a.sources.length > 0, sources: st.sources.map((s) => ({ ...s, enabled: a.sources.includes(s.id) })) }),
  tokens_query: (a) => result(a.query, scenario),
  tokens_session: (a) => session(a.id, scenario),
  tokens_export: (a) => `C:\\Users\\sample\\Documents\\tokens.${a.format}`,
  tokens_budget: (a) => (a.set ? (budget = a.set) : budget),
  insights_list: () => list,
  insights_prefs: (a) => (a.set ? (prefs = a.set) : prefs),
  insights_dismiss: (a) => ((list = { ...list, items: list.items.map((i) => (i.id === a.id ? { ...i, dismissed: true } : i)) }), undefined),
  files_status: () => files,
  files_configure: (a) => (files = { ...files, ...a.config, watching: a.config.enabled ? a.config.folders.length : 0 }),
  gateway_status: () => gw,
  gateway_set: (a) => (gw = { ...gw, enabled: a.enabled, running: a.enabled, port: a.port, address: a.enabled ? `http://127.0.0.1:${a.port}` : null }),
  gateway_test: () => "Answered in 41 ms",
  gateway_preview: (a) => ({ client: a.client, path: "C:\\Users\\sample\\.claude\\settings.json", diff: `--- settings.json\n+++ settings.json\n@@ -1,6 +1,9 @@\n {\n   "model": "large-model-5",\n-  "env": {}\n+  "env": {\n+    "BASE_URL": "http://127.0.0.1:11500/a",\n+    "API_KEY": "********"\n+  }\n }`, warnings: ["Sessions that are already open keep the old address until they restart."] }),
  gateway_apply: (a) => (gw = { ...gw, clients: gw.clients.map((c) => (c.id === a.client ? { ...c, connected: true } : c)) }),
  gateway_restore: (a) => (gw = { ...gw, clients: gw.clients.map((c) => (c.id === a.client ? { ...c, connected: false } : c)) }),
};
(window as any).__TAURI_INTERNALS__ = {
  invoke: async (cmd: string, a: any) => {
    if (cmd.startsWith("plugin:event|")) return 0;
    if (bad) throw "The database is busy (synthetic error).";
    if (mock[cmd]) return structuredClone(mock[cmd](a ?? {}));
    throw new Error("not in harness: " + cmd);
  },
  transformCallback: () => 0,
  metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
};
(window as any).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };

// after the mock: the views talk to it as soon as they load
const [{ default: Tokens }, { default: Session }, { default: Insights }, { default: AiIntegration }] = await Promise.all([
  import("../../src/v2/tokens/Tokens"), import("../../src/v2/tokens/Session"), import("../../src/v2/insights/Insights"), import("../../src/v2/settings/AiIntegration"),
]);
function Page() {
  const [view, setView] = useState(q.get("view") ?? "tokens");
  const [id, setId] = useState("s-0");
  const note = (what: string) => (x: unknown) => console.log(what, JSON.stringify(x));
  return (
    <main className="content" style={{ height: "100vh" }}>
      <div className="page">
        {view === "tokens" && <Tokens onSession={(s) => (setId(s), setView("session"))} onApp={note("app")} />}
        {view === "session" && <Session id={id} onBack={() => setView("tokens")} onApp={note("app")} />}
        {view === "insights" && <Insights onLink={note("link")} />}
        {view === "settings" && <AiIntegration />}
      </div>
    </main>
  );
}
createRoot(document.getElementById("root")!).render(<Page />);
// for screenshots of a part or a state that needs clicks: ?click=<button text>|<button text> &scroll=<px>
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
for (const t of (q.get("click") ?? "").split("|").filter(Boolean)) {
  await wait(350);
  [...document.querySelectorAll<HTMLElement>("button, summary, tr[tabindex]")].find((b) => b.textContent?.trim().startsWith(t))?.click();
}
await wait(400);
document.querySelector(".content")!.scrollTop = Number(q.get("scroll") ?? 0);
void NOW;
