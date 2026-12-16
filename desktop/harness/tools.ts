// SYNTHETIC sessions and usage for the fixtures harness (layout and behaviour only). Addresses are
// from the documentation ranges and names are invented; nothing here was measured.
import type { AiUsage, CallCell, NetUsage, Pair, Session, Sessions } from "../src/tools/api";
import type { AcctReport, AcctRequest } from "../src/history/acctApi";

const rnd = (seed: number) => {
  const x = Math.sin(seed * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
};
// app, service, network, AS number, host, weight (bytes/s), share sent
const FLOWS: [string, string, string, string, string | null, number, number][] = [
  ["Game Launcher", "", "Example Content Network", "64500", "dl.games.example", 420_000, 0.01],
  ["Web Browser", "Video", "Example Video", "64501", "v12.video.example", 180_000, 0.02],
  ["Web Browser", "Search", "Example Search", "64502", "www.search.example", 9_000, 0.2],
  ["Web Browser", "", "Northern Hosting", "64503", "static.news.example", 14_000, 0.05],
  ["Coding Agent", "Claude", "Example AI", "64504", "api.ai.example", 26_000, 0.55],
  ["Backup", "Cloud storage", "Example Storage", "64505", "sync.storage.example", 70_000, 0.96],
  ["Mail", "Mail", "Example Mail", "64506", "imap.mail.example", 3_000, 0.2],
  ["Music", "Music", "Example Audio", "64507", "audio.music.example", 16_000, 0.02],
  ["Chat", "Chat", "Example Chat", "64508", "gateway.chat.example", 5_000, 0.4],
  ["System updates", "Updates", "Example Content Network", "64500", "update.os.example", 30_000, 0.01],
  ["Remote shell", "SSH", "Northern Hosting", "64503", null, 1_200, 0.5],
  ["Weather with a very long product name", "", "", "", null, 300, 0.1],
];
const busyAt = (t: number, k: number) => {
  const h = new Date(t * 1000).getHours() + new Date(t * 1000).getMinutes() / 60;
  const day = Math.max(0.03, Math.sin(((h - 7) / 16) * Math.PI));
  return day * (0.35 + rnd(Math.floor(t / 3600) * 13 + k * 7)) * (rnd(Math.floor(t / 10_800) + k * 31) > 0.35 ? 1 : 0.04);
};

export function usageNetworkFixture(pair: Pair, bounds: number[]): NetUsage {
  const now = Date.now() / 1000;
  const days = bounds[1] - bounds[0] >= 23 * 3600;
  const oldest = now - (days ? 34 * 24 : 24) * 3600;
  const gap = [now - 9.2 * 3600, now - 7.1 * 3600];
  const cells = new Map<string, NetUsage["cells"][number]>();
  const covered = bounds.slice(0, -1).map((from, bin) => {
    const to = Math.min(bounds[bin + 1], now);
    let n = 0;
    let all = 0;
    for (let t = from; t < to; t += 300) {
      all++;
      if (t < oldest || (t > gap[0] && t < gap[1])) continue;
      n++;
      FLOWS.forEach(([app, svc, org, asn, , w, up], k) => {
        const v = w * 300 * busyAt(t, k);
        const [a, b, label] = pair === "appService" ? [app, svc, ""] : pair === "appNetwork" ? [app, asn, org] : [svc, asn, org];
        const id = `${bin}|${a}|${b}`;
        const c = cells.get(id) ?? { bin, a, b, label, bytesIn: 0, bytesOut: 0 };
        c.bytesIn += Math.round(v * (1 - up));
        c.bytesOut += Math.round(v * up);
        cells.set(id, c);
      });
    }
    return all ? n / all : 0;
  });
  return { cells: [...cells.values()], covered, retentionHours: 24, dailyDays: 90, oldest: Math.floor(oldest) };
}

const CALLS: Pick<CallCell, "app" | "provider" | "model" | "place" | "billing">[] = [
  { app: "claude-code", provider: "Anthropic", model: "claude-opus-5-5", place: "cloud", billing: "subscription" },
  { app: "claude-code", provider: "Anthropic", model: "claude-haiku-5-5", place: "cloud", billing: "subscription" },
  { app: "codex_exec", provider: "OpenAI", model: "gpt-example-codex", place: "cloud", billing: "unknown" },
  { app: "research-script", provider: "Anthropic", model: "claude-sonnet-5-5", place: "cloud", billing: "charged" },
  { app: "ollama-proxy", provider: "Ollama", model: "qwen-local:latest", place: "local", billing: "local" },
  { app: "trinetra-browser", provider: "ChatGPT", model: "ChatGPT (model not visible)", place: "cloud", billing: "web" },
];
export function usageAiFixture(bounds: number[], none: boolean): AiUsage {
  const now = Date.now() / 1000;
  const since = Math.floor(now - 19 * 86_400);
  const out: AiUsage = { calls: [], tools: [], traffic: [], reported_since: none ? null : since, traffic_since: since, truncated: false };
  bounds.slice(0, -1).forEach((from, bin) => {
    const to = Math.min(bounds[bin + 1], now);
    const hours = (to - Math.max(from, since)) / 3600;
    if (hours <= 0) return;
    const f = (k: number) => {
      let s = 0;
      for (let t = Math.max(from, since); t < to; t += 3600) s += busyAt(t, k + 40);
      return s;
    };
    CALLS.forEach((c, k) => {
      const calls = Math.round(f(k) * [60, 34, 18, 8, 22, 5][k] * Math.min(1, hours));
      if (none || !calls) return;
      const web = c.billing === "web";
      const codex = c.app === "codex_exec";
      out.calls.push({
        ...c, bin, calls, failed: Math.round(calls * 0.02 * rnd(bin + k)),
        inp: web ? null : calls * [900, 400, 3_000, 2_100, 700][k], out: web ? null : calls * [620, 140, 480, 700, 240][k],
        cached: web || c.billing === "local" ? null : calls * [48_000, 9_000, 21_000, 0][k],
        inp_unknown: web ? calls : 0, out_unknown: web ? calls : 0, cached_unknown: web || c.billing === "local" ? calls : 0,
        usd_reported: ["subscription", "charged"].includes(c.billing) ? calls * [0.043, 0.002, 0, 0.017][k] : null,
        usd_estimated: codex && rnd(bin) > 0.3 ? calls * 0.011 : null, usd_unknown: codex && rnd(bin) <= 0.3 ? calls : 0,
        ms: web ? null : calls * [9_200, 1_400, 11_000, 6_300, 2_900][k], timed: web || codex ? 0 : calls,
      });
    });
    if (!none)
      (["Bash", "Read", "Edit", "Grep", "mcp__files__search", "WebFetch"] as const).forEach((tool, k) => {
        const calls = Math.round(f(0) * [30, 26, 14, 12, 6, 2][k] * Math.min(1, hours));
        if (calls) out.tools.push({ bin, app: "claude-code", tool, server: tool.startsWith("mcp__") ? "files" : null, calls, failed: Math.round(calls * [0.09, 0.01, 0.03, 0, 0.2, 0.1][k]), ms: calls * [4_100, 60, 90, 130, 800, 2_300][k], timed: calls });
      });
    [["Coding Agent", "Claude", "Anthropic", "cloud"], ["Web Browser", "ChatGPT", "OpenAI", "cloud"], ["Editor", "Ollama", "Ollama", "local"]].forEach(([app, service, provider, place], k) => {
      const x = f(k * 2);
      if (x > 0.2) out.traffic.push({ bin, app, service, provider, place: place as "cloud", bytes_in: Math.round(x * 4e6), bytes_out: Math.round(x * 9e6), answers: Math.round(x * 9), observed: k < 2 });
    });
  });
  return out;
}

const started = Date.now();
export function sessionsFixture(): Sessions {
  const t = (Date.now() - started) / 1000;
  const sessions: Session[] = [];
  for (let k = 0; k < 46; k++) {
    const f = FLOWS[k % FLOWS.length];
    const local = k % 11 === 10;
    const v6 = k % 7 === 3;
    const idle = rnd(k) > 0.6 ? Math.round(12 + rnd(k + 9) * 200) : 0;
    const rate = idle ? 0 : Math.max(0, Math.round(f[5] * (0.3 + 0.7 * Math.abs(Math.sin(t / 5 + k))) * (k < 12 ? 1 : 0.1) - (k % 5 === 4 ? f[5] : 0)));
    const age = 20 + Math.round(rnd(k + 3) * 9000) + Math.round(t);
    const remoteAddress = local ? "192.168.1.20" : v6 ? `2001:db8:${(k * 37).toString(16)}::${k + 1}` : `203.0.113.${k + 1}`;
    const udp = k % 6 === 1;
    const total = f[5] * age * 0.2;
    sessions.push({
      id: `s${k}`, app: f[0], pid: k % 12 === 11 ? null : 4000 + k * 12, protocol: udp ? "UDP" : "TCP",
      localAddress: v6 ? "2001:db8:1::5" : "192.168.1.5", localPort: 50_000 + k * 7, remoteAddress, remotePort: f[1] === "SSH" ? 22 : local ? 445 : 443,
      hostname: local ? null : f[4], hostnameSource: local || !f[4] ? null : udp ? "quic" : k % 4 ? "tls" : "dns", service: local ? null : f[1] || null, serviceConfidence: f[1] ? "observed" : "unknown",
      organisation: local ? "" : f[2], asn: local ? "" : f[3], portProtocol: f[1] === "SSH" ? "ssh" : local ? "microsoft-ds" : "https",
      bytesIn: Math.round(total * (1 - f[6])), bytesOut: Math.round(total * f[6]), packetsIn: Math.round(total / 1100), packetsOut: Math.round(total / 2600),
      rateIn: Math.round(rate * (1 - f[6])), rateOut: Math.round(rate * f[6]), observedSecs: age, idleSecs: idle, active: idle < 10, attribution: k % 12 === 11 ? "unknown" : "confirmed", own: false,
    });
  }
  return { sessions, more: 0 };
}

export function acctFixture(r: AcctRequest): AcctReport {
  const step = { fivemin: 300, hour: 3600, day: 86_400, week: 604_800, month: 2_592_000, year: 31_536_000 }[r.granularity];
  const since = Date.now() / 1000 - 52 * 86_400;
  const scale = r.interface === "eth" ? 0.4 : r.interface === "wifi" ? 0.6 : 1;
  const periods = [];
  for (let t = r.from; t < Math.min(r.to, Date.now() / 1000); t += step) {
    const ok = t + step > since;
    const v = ok ? step * 260_000 * scale * (0.3 + rnd(Math.floor(t / step) + (r.interface === "eth" ? 5 : 0))) : 0;
    periods.push({ start: t, end: t + step, rx: v * 0.88, tx: v * 0.12, recRx: 0, recTx: 0, measuredSecs: ok ? step : 0, state: ok ? "measured" : "unavailable" });
  }
  const i = (id: string, name: string, internet: boolean) => ({ id, name, kind: internet ? "physical" : "tunnel", detail: "", lastSeen: 0, internet });
  return { granularity: r.granularity, resolution: "", periods, total: periods[0], peak: null, interfaces: [i("wifi", "Wi-Fi", true), i("eth", "Ethernet", true), i("vpn", "VPN", false)], included: ["wifi", "eth"], recordingSince: since, notes: [] } as unknown as AcctReport;
}
