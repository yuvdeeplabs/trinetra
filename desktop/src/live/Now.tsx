// Now: the live system (Glance in the main window). What the computer is doing this minute:
// processors, memory, every GPU, the network and its health, and AI, with the busiest resource
// given the most room. History and investigation are Pulse's job ("Investigate" hands over the
// range). Shares its data with the widget, the overlay and Pulse (same collectors, same ring).
import { useRef, useState } from "react";
import { useFocus } from "../focus";
import { useNav } from "../nav";
import type { LiveGpu, ProcSample } from "./api";
import Chart, { spanLabel } from "./Chart";
import Customize from "./Customize";
import { C, gb, gpuParts, heat, memText, pct, rateParts, temp, watts } from "./format";
import { HealthCard, StateChip } from "./Health";
import { CockpitBoard, Lamps, useConditions } from "./Instruments";
import { usePrefs } from "./prefs";
import { recentMean, useLive, type LiveState } from "./useLive";
import "./live.css";

/** Busy-state with hysteresis: on after ~10 s above `on`, off after ~30 s below `off`. */
function useHot() {
  const hot = useRef(new Map<string, boolean>());
  return (id: string, short: number | null, long: number | null, on: number, off: number) => {
    const was = hot.current.get(id) ?? false;
    const now = was ? !(long !== null && long < off) : short !== null && short >= on;
    hot.current.set(id, now);
    return now;
  };
}

function Bar({ value, max, color, label }: { value: number | null; max: number | null; color: string; label: string }) {
  const f = value != null && max ? Math.min(1, value / max) : null;
  return (
    <span className="lbar" role="img" aria-label={label}>
      {f !== null && <span style={{ width: `${(f * 100).toFixed(1)}%`, background: color }} />}
    </span>
  );
}

function Fact({ k, children, title }: { k: string; children: React.ReactNode; title?: string }) {
  return (
    <div className="fact" title={title}>
      <dt>{k}</dt>
      <dd className="num">{children}</dd>
    </div>
  );
}

function aiOn(procs: ProcSample[], device: number) {
  return procs.filter((p) => p.gpu.some((g) => g.device === device && (g.util_pct > 1 || (g.dedicated_mb ?? 0) > 256)));
}

function Head({ title, sub, tip }: { title: string; sub: string; tip?: string }) {
  return (
    <header className="lcard-head">
      <h2 title={tip ?? title}>{title}</h2>
      <p className="lcard-sub">{sub}</p>
    </header>
  );
}

const CHART_H = 64;
const CHART_HOT = 112;

function GpuCard({ g, i, s, now, span, hot }: { g: LiveGpu; i: number; s: LiveState; now: number; span: number; hot: boolean }) {
  const l = g.latest;
  const integrated = g.vramTotalMb == null;
  const holders = aiOn(s.live?.aiProcesses ?? [], i);
  const h = heat(l?.temp_c);
  const { model, vendor, form } = gpuParts(g.name);
  const kind = integrated ? "integrated · shared memory" : `dedicated · ${gb(g.vramTotalMb, 0)} GB`;
  return (
    <section className={`lcard res${hot ? " hot" : ""}${holders.length ? " ai" : ""}`} aria-label={`${g.name}`}>
      <Head title={model} sub={[vendor, kind, form].filter(Boolean).join(" · ")} tip={g.name} />
      <div className="hero">
        <span className="big num">{pct(l?.util_pct)}<small>%</small></span>
        <span className="hero-side">
          {l?.temp_c != null && (
            <span className={`temp num ${h.cls}`} title="Reported by the display driver">
              {temp(l.temp_c)}C{h.word && <em> {h.word}</em>}
            </span>
          )}
          {holders.length > 0 && (
            <span className="ai-chip" title="AI processes using this GPU (observed per process)">
              {holders.map((p) => p.name.replace(/\.exe$/i, "")).join(", ")}
            </span>
          )}
        </span>
      </div>
      <Chart series={[{ points: (s.gpu[i] ?? []).map((p) => [p[0], p[1]]), color: C.compute, label: "Load", area: true }]} now={now} spanMs={span} max={100} height={hot ? CHART_HOT : CHART_H} format={(v) => `${Math.round(v)} %`} label={`${g.name} load`} />
      <dl className="facts">
        <Fact k={integrated ? "Shared memory" : "Video memory"}>
          {gb(l?.mem_used_mb)}
          {g.vramTotalMb != null && <small> / {gb(g.vramTotalMb, 0)} GB</small>}
          {g.vramTotalMb == null && l?.mem_used_mb != null && <small> GB</small>}
          {g.vramTotalMb != null && <Bar value={l?.mem_used_mb ?? null} max={g.vramTotalMb} color={C.mem} label="video memory in use" />}
        </Fact>
        <Fact k="Power" title={l?.power_w == null ? "This GPU's driver doesn't report power" : "Whole board, reported by the driver"}>
          {watts(l?.power_w)}
          {l?.power_w != null && <small> {l?.power_limit_w ? `/ ${Math.round(l.power_limit_w)} W` : "W"}</small>}
          {l?.power_limit_w != null && <Bar value={l?.power_w ?? null} max={l.power_limit_w} color={C.up} label="power against the limit" />}
        </Fact>
        {l?.clock_mhz != null && <Fact k="Clock">{Math.round(l.clock_mhz)}<small> MHz</small></Fact>}
        {l?.temp_c == null && <Fact k="Temperature" title="The driver doesn't report it">—</Fact>}
      </dl>
    </section>
  );
}

export default function Now({ appName }: { appName: (id: string) => string }) {
  const [prefs, update] = usePrefs();
  const layout = prefs.now.layout;
  const span = prefs.now.historyMs;
  const s = useLive(prefs.now.refreshMs, span, true);
  const [customizing, setCustomizing] = useState(false);
  const isHot = useHot();
  const conditions = useConditions(s);
  const nav = useNav();
  const focus = useFocus();
  const l = s.live;
  const now = l?.nowMs ?? Date.now();

  const cpuHot = isHot("cpu", recentMean(s.sys, 1, now, 10_000), recentMean(s.sys, 1, now, 30_000), 60, 35);
  const memFrac = l?.memUsedMb != null && l.memTotalMb ? l.memUsedMb / l.memTotalMb : null;
  const memHot = isHot("mem", memFrac, memFrac, 0.9, 0.85);
  const gpuHot = (l?.gpus ?? []).map((_, i) => isHot(`gpu${i}`, recentMean(s.gpu[i] ?? [], 1, now, 10_000), recentMean(s.gpu[i] ?? [], 1, now, 30_000), 50, 25));
  const netNow = (s.rateIn ?? 0) + (s.rateOut ?? 0);
  const netHot = isHot("net", recentMean(s.net, 1, now, 10_000), recentMean(s.net, 1, now, 30_000), 1_500_000, 300_000);
  const healthBad = l?.health.state === "down" || l?.health.state === "degraded";
  const aiProcs = l?.aiProcesses ?? [];
  const aiGpu = aiProcs.some((p) => p.gpu.some((g) => g.util_pct > 10));
  const aiTask = l?.ai.tasks.find((t) => t.endMs == null);

  // the one-sentence situation, most important first
  const busiestGpu = (l?.gpus ?? []).map((g, i) => ({ g, i, u: g.latest?.util_pct ?? 0 })).sort((a, b) => b.u - a.u)[0];
  let headline = "Your computer is quiet";
  let sub = "Nothing is using much processor, graphics or network right now.";
  if (l?.health.state === "down") {
    headline = l.health.verdict;
    sub = "See Network health below for which check fails and why.";
  } else if (aiGpu || aiTask) {
    const who = aiProcs.find((p) => p.gpu.some((g) => g.util_pct > 10))?.name.replace(/\.exe$/i, "");
    headline = "Your computer is busy with local AI";
    sub = [who && busiestGpu ? `${who} is using ${gpuParts(busiestGpu.g.name).model} at ${pct(busiestGpu.u)} %.` : null, aiTask ? `Task running: ${aiTask.name ?? aiTask.agent ?? "agent task"}.` : null].filter(Boolean).join(" ");
  } else if (busiestGpu && gpuHot[busiestGpu.i]) {
    headline = `${gpuParts(busiestGpu.g.name).model} is working hard`;
    sub = `Graphics load ${pct(busiestGpu.u)} %${busiestGpu.g.latest?.temp_c != null ? ` at ${temp(busiestGpu.g.latest.temp_c)}C` : ""}; no AI process is using it.`;
  } else if (cpuHot) {
    headline = "The processor is busy";
    sub = `CPU at ${pct(l?.cpuPct)} % across all cores.`;
  } else if (netHot) {
    const top = s.topApps[0];
    headline = "Heavy network traffic";
    sub = top ? `${top.name.replace(/\.exe$/i, "")} is the busiest app.` : "";
  } else if (healthBad) {
    headline = l!.health.verdict;
    sub = "";
  } else if (memHot) {
    headline = "Memory is nearly full";
    sub = `${gb(l?.memUsedMb)} of ${gb(l?.memTotalMb, 0)} GB in use.`;
  }

  const [inN, inU] = rateParts(s.rateIn);
  const [outN, outU] = rateParts(s.rateOut);
  const cpuH = heat(l?.cpuTempC);

  return (
    <div className="now">
      <header className="now-head">
        <div>
          <p className="kicker">
            <span className={`live-dot${s.error ? " off" : ""}`} aria-hidden="true" /> {s.error ? "Not updating" : "Live"} · last {spanLabel(span)}
          </p>
          <h1 tabIndex={-1}>{l ? headline : "Reading your computer…"}</h1>
          {sub && <p className="now-sub">{sub}</p>}
        </div>
        <div className="now-actions">
          <div className="now-layout" role="radiogroup" aria-label="Layout">
            {(["cards", "cockpit"] as const).map((v) => (
              <button key={v} type="button" role="radio" aria-checked={layout === v} className="seg" onClick={() => update((p) => ({ ...p, now: { ...p.now, layout: v } }))}>
                {v === "cards" ? "Cards" : "Instruments"}
              </button>
            ))}
          </div>
          <button
            type="button"
            className="lbutton ghost"
            onClick={() => {
              focus.set({ range: { from: now - Math.max(span, 15 * 60_000), to: now } });
              nav.go("pulse");
            }}
          >
            Investigate in Pulse
          </button>
          <button type="button" className="lbutton ghost" onClick={() => nav.go("mosaic")} title="Which programs hold the processor, memory, GPUs and network">
            Who is using it
          </button>
          <button type="button" className="lbutton ghost" aria-expanded={customizing} onClick={() => setCustomizing(!customizing)}>
            Customize
          </button>
        </div>
      </header>
      {s.error && <p className="error" role="alert">Live readings stopped: {s.error}</p>}

      <div className="now-body">
        <div className="now-main">
          {l && layout === "cards" && (
            <div className="now-lamps">
              <Lamps list={conditions} compact />
            </div>
          )}
          {l && layout === "cockpit" && <CockpitBoard s={s} list={conditions} appName={appName} onApp={(id) => nav.openApp(id)} />}
          <div className={`res-grid${layout === "cockpit" ? " cockpit" : ""}`}>
            {layout === "cards" && (
              <>
            <section className={`lcard res${cpuHot ? " hot" : ""}`} aria-label="Processor">
              <Head title="Processor" sub="all cores" />
              <div className="hero">
                <span className="big num">{pct(l?.cpuPct)}<small>%</small></span>
                <span className="hero-side">
                  {l?.cpuTempC != null ? (
                    <span className={`temp num ${cpuH.cls}`}>{temp(l.cpuTempC)}C{cpuH.word && <em> {cpuH.word}</em>}</span>
                  ) : (
                    <span className="temp unknown num" title={l?.cpuTempNote ? `Temperature unknown: ${l.cpuTempNote}` : "Temperature unknown"}>
                      —°C<span className="caption">no sensor access</span>
                    </span>
                  )}
                </span>
              </div>
              <Chart series={[{ points: s.sys.map((p) => [p[0], p[1]]), color: C.compute, label: "CPU", area: true }]} now={now} spanMs={span} max={100} height={cpuHot ? CHART_HOT : CHART_H} format={(v) => `${Math.round(v)} %`} label="Processor load" />
              <dl className="facts">
                <Fact k="AI processes" title="Share of all CPUs used by the AI processes Trinetra follows (observed)">
                  {l?.aiCpuPct == null ? "—" : l.aiCpuPct < 1 && l.aiCpuPct > 0 ? "<1" : pct(l.aiCpuPct)}
                  <small> %</small>
                </Fact>
              </dl>
            </section>

            <section className={`lcard res${memHot ? " hot" : ""}`} aria-label="Memory">
              <Head title="Memory" sub={l?.memTotalMb ? `${gb(l.memTotalMb, 0)} GB installed` : "installed size unknown"} />
              <div className="hero">
                <span className="big num">{gb(l?.memUsedMb)}<small>GB</small></span>
                <span className="hero-side subtle small num">{memFrac != null ? `${Math.round(memFrac * 100)} % in use` : ""}</span>
              </div>
              <Chart series={[{ points: s.sys.map((p) => [p[0], p[2] == null ? null : p[2] / 1024]), color: C.mem, label: "In use", area: true }]} now={now} spanMs={span} max={l?.memTotalMb ? l.memTotalMb / 1024 : undefined} height={memHot ? CHART_HOT : CHART_H} format={(v) => `${v.toFixed(1)} GB`} label="Memory in use" />
              <dl className="facts">
                <Fact k="AI processes">{l && l.aiRssMb > 0 ? memText(l.aiRssMb) : "—"}</Fact>
              </dl>
            </section>

            {(l?.gpus ?? []).map((g, i) => (
              <GpuCard key={g.name + i} g={g} i={i} s={s} now={now} span={span} hot={gpuHot[i]} />
            ))}

            <section className={`lcard res${netHot ? " hot" : ""}`} aria-label="Network throughput">
              <Head title="Network" sub={s.netState === "running" ? "throughput · all interfaces" : s.netState === "failed" ? "monitoring failed" : "paused or starting"} />
              <div className="hero">
                <span className="big num dl">
                  <span className="arrow" aria-label="download">↓</span>
                  {inN}
                  <small>{inU}</small>
                </span>
                <span className="hero-side num up">
                  <span className="arrow" aria-label="upload">↑</span> {outN} <small>{outU}</small>
                </span>
              </div>
              <Chart
                series={[
                  { points: s.net.map((p) => [p[0], p[1]]), color: C.compute, label: "Download", area: true },
                  { points: s.net.map((p) => [p[0], p[2]]), color: C.up, label: "Upload" },
                ]}
                now={now}
                spanMs={span}
                height={netHot ? CHART_HOT : CHART_H}
                format={(v) => rateParts(v).join(" ")}
                label="Network throughput"
                gapMs={10_000}
              />
              <p className="legend" aria-hidden="true">
                <span><i style={{ background: C.compute }} />Download</span>
                <span><i style={{ background: C.up }} />Upload</span>
                {s.net.length < 3 && <span className="subtle">collecting since this page opened</span>}
              </p>
              {netNow > 0 && s.topApps.length > 0 && (
                <ul className="top-apps" role="list">
                  {s.topApps.slice(0, 3).map((a) => (
                    <li key={a.id}>
                      <button type="button" className="link" onClick={() => nav.openApp(a.id)}>
                        {appName(a.id) || a.name.replace(/\.exe$/i, "")}
                      </button>
                      <span className="num subtle">{rateParts(a.rateIn + a.rateOut).join(" ")}</span>
                    </li>
                  ))}
                </ul>
              )}
            </section>

            {l && <HealthCard h={l.health} now={now} spanMs={span} />}
              </>
            )}
            <section className={`lcard ai-now${aiProcs.length || aiTask ? " active" : ""}`} aria-labelledby="ai-h">
              <header className="lcard-head">
                <h2 id="ai-h">AI now</h2>
                {aiTask ? <StateChip state="ai">task running</StateChip> : null}
              </header>
              {!l?.ai.observing && aiProcs.length === 0 && <p className="subtle">No AI process is running. Agent tasks show here when AI observability is on.</p>}
              {aiTask && (
                <div className="ai-task">
                  <b>{aiTask.name ?? "Agent task"}</b>
                  <span className="subtle num">
                    {aiTask.agent ?? "agent"} · {Math.round((now - aiTask.startMs) / 1000)} s · {aiTask.modelCalls} model calls
                  </span>
                </div>
              )}
              {(l?.ai.steps ?? []).slice(0, 4).map((st, k) => (
                <div key={k} className="ai-step">
                  <span>{st.label}</span>
                  <span className="subtle num">
                    {st.tokensOut != null && `${st.tokensOut} tokens · `}
                    {st.evidence}
                  </span>
                </div>
              ))}
              {aiProcs.length > 0 && (
                <table className="ai-procs">
                  <thead>
                    <tr>
                      <th scope="col">Process</th>
                      <th scope="col">CPU</th>
                      <th scope="col">Memory</th>
                      <th scope="col">GPU</th>
                    </tr>
                  </thead>
                  <tbody className="num">
                    {aiProcs.slice(0, 5).map((p) => {
                      const gu = p.gpu.reduce((a, g) => a + g.util_pct, 0);
                      return (
                        <tr key={p.pid}>
                          <th scope="row">{p.name.replace(/\.exe$/i, "")}</th>
                          <td>{p.cpu_pct.toFixed(0)} %</td>
                          <td>{memText(p.rss_mb)}</td>
                          <td>{p.gpu.length ? `${Math.round(gu)} %` : p.on_gpu === null ? "—" : "0 %"}</td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              )}
              {aiTask && (
                <button type="button" className="link" onClick={() => (focus.set({ task: aiTask.id, taskName: aiTask.name ?? undefined }), nav.go("traces"))}>
                  Open the running task in Waterfall
                </button>
              )}
            </section>
          </div>
        </div>
        {customizing && <Customize onClose={() => setCustomizing(false)} live={s} />}
      </div>
    </div>
  );
}
