// Network health: what the connection is doing, from probes the user can see and control.
import { useState } from "react";
import { healthConfig, type Health, type HealthConfig, type ProbeStatus } from "./api";
import Chart from "./Chart";
import { C, ms } from "./format";

const STATE_WORD: Record<ProbeStatus["state"], string> = {
  good: "Healthy",
  degraded: "Degraded",
  down: "Not responding",
  icmpBlocked: "Reachable · ping filtered",
  unknown: "Unknown",
};

export function StateChip({ state, children }: { state: string; children: React.ReactNode }) {
  return (
    <span className={`state-chip s-${state}`}>
      <svg viewBox="0 0 12 12" width="10" height="10" aria-hidden="true">
        {state === "good" ? <path d="M2.5 6.5l2.2 2.2L9.5 3.5" /> : state === "down" ? <path d="M3 3l6 6M9 3l-6 6" /> : state === "degraded" ? <path d="M6 2.5v4.5M6 9v.5" /> : <circle cx="6" cy="6" r="3" />}
      </svg>
      {children}
    </span>
  );
}

function ProbeRow({ p, now, spanMs }: { p: ProbeStatus; now: number; spanMs: number }) {
  return (
    <li className="probe">
      <div className="probe-head">
        <span className="probe-name" title={p.method}>
          {p.label}
          {p.address && p.address !== p.label && <span className="subtle"> {p.address}</span>}
        </span>
        <StateChip state={p.state}>{STATE_WORD[p.state]}</StateChip>
      </div>
      <dl className="probe-facts num">
        <div>
          <dt>Latency</dt>
          <dd>{p.rttMs == null ? "—" : <>{ms(p.rttMs)}<small> ms</small></>}</dd>
        </div>
        <div>
          <dt>Jitter</dt>
          <dd>{p.jitterMs == null ? "—" : <>{ms(p.jitterMs)}<small> ms</small></>}</dd>
        </div>
        <div>
          <dt>Loss</dt>
          <dd title={`${p.lost} of ${p.sent} probes in the last minute`}>{p.lossPct == null ? "—" : <>{p.lossPct < 10 && p.lossPct > 0 ? p.lossPct.toFixed(1) : Math.round(p.lossPct)}<small> %</small></>}</dd>
        </div>
      </dl>
      {p.recent.some((r) => r[1] !== null) && (
        <Chart series={[{ points: p.recent, color: C.compute, label: "Round trip", area: true }]} now={now} spanMs={Math.min(spanMs, 60_000)} height={36} format={(v) => `${ms(v)} ms`} label={`${p.label} round trip`} gapMs={20_000} axis={false} />
      )}
      {p.note && <p className="probe-note">{p.note}</p>}
    </li>
  );
}

export function HealthCard({ h, now, spanMs }: { h: Health; now: number; spanMs: number }) {
  const [editing, setEditing] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const apply = (c: HealthConfig) =>
    healthConfig(c)
      .then(() => setErr(null))
      .catch((e) => setErr(String(e)));
  const c = h.config;
  return (
    <section className="lcard health" aria-labelledby="health-h">
      <header className="lcard-head">
        <h2 id="health-h">Network health</h2>
        <StateChip state={h.state}>{h.verdict}</StateChip>
      </header>
      <ul className="probes" role="list">
        {h.probes.map((p) => (
          <ProbeRow key={`${p.kind}:${p.label}`} p={p} now={now} spanMs={spanMs} />
        ))}
      </ul>
      {!c.internet && (
        <div className="health-offer">
          <p>
            <b>Internet latency is off.</b> Turning it on sends one ping to {c.targets.join(" and ") || "your targets"} every 2 s while
            you watch (every 15 s otherwise), and a TCP check on port 443 when ping gets no answer.
          </p>
          <button type="button" className="lbutton" onClick={() => apply({ ...c, internet: true })}>
            Check internet latency
          </button>
        </div>
      )}
      <div className="health-foot">
        <span className="subtle">
          {h.gateway ? `Gateway ${h.gateway}` : "No gateway"} · DNS {h.resolvers.join(", ") || "unknown"} · every {Math.round(h.periodMs / 1000)} s
        </span>
        <button type="button" className="link" aria-expanded={editing} onClick={() => setEditing(!editing)}>
          {editing ? "Done" : "Configure checks"}
        </button>
      </div>
      {editing && <HealthEditor c={c} onApply={apply} />}
      {err && <p className="error" role="alert">{err}</p>}
    </section>
  );
}

function HealthEditor({ c, onApply }: { c: HealthConfig; onApply: (c: HealthConfig) => void }) {
  const [targets, setTargets] = useState(c.targets.join(", "));
  const [name, setName] = useState(c.dnsName);
  return (
    <form
      className="health-editor"
      onSubmit={(e) => {
        e.preventDefault();
        onApply({ ...c, targets: targets.split(/[\s,]+/).filter(Boolean), dnsName: name });
      }}
    >
      <label className="check">
        <input type="checkbox" checked={c.gateway} onChange={(e) => onApply({ ...c, gateway: e.target.checked })} />
        Default gateway <span className="subtle">ping stays on your local network</span>
      </label>
      <label className="check">
        <input type="checkbox" checked={c.internet} onChange={(e) => onApply({ ...c, internet: e.target.checked })} />
        Internet targets <span className="subtle">one ping each per round; TCP port 443 when ping gets no answer</span>
      </label>
      <label className="field">
        Targets <span className="subtle">addresses or host names, up to 8</span>
        <input value={targets} onChange={(e) => setTargets(e.target.value)} spellCheck={false} />
      </label>
      <label className="check">
        <input type="checkbox" checked={c.dns} onChange={(e) => onApply({ ...c, dns: e.target.checked })} />
        DNS resolution time <span className="subtle">one query to each configured resolver every 10 s while you watch, every minute otherwise</span>
      </label>
      <label className="field">
        Name to resolve
        <input value={name} onChange={(e) => setName(e.target.value)} spellCheck={false} />
      </label>
      <button type="submit" className="lbutton">Save targets</button>
    </form>
  );
}
