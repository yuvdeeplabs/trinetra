// Tools, the fifth destination: engineering depth in three places. Usage at the top because it
// answers most questions; Network and AI below it, each tool with what it is for in plain words.
import { useEffect, useMemo, useState, type FormEvent } from "react";
import { useLivePoll } from "../glance/live";
import { lab } from "../lab/api";
import { useNav, type Section } from "../nav";
import { parseTarget } from "../ui/target";
import Chart from "../usage/Chart";
import { fromPreset, useUsage } from "../usage/Explorer";
import { DIM, fmt, groupRows, measureOf, nameOf, seriesOf, type Preset, type View } from "../usage/model";
import { tokQuery, type TokResult } from "../v2/api";
import { fmtTokens } from "../v2/parts/fmt";
import { inDeck, liveSessions, rateText } from "./api";
import "./tools.css";

type Open = (section: Section, preset?: Preset) => void;

const GLYPH: Record<string, string> = {
  sessions: "M4 7h11M12 4l3 3-3 3M20 17H9M12 14l-3 3 3 3",
  lab: "M9 3h6M10 3v6l-5 10a1 1 0 0 0 1 2h12a1 1 0 0 0 1-2l-5-10V3M7.5 15h9",
  atlas: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18",
  connections: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
  traces: "M4 5h9M7 9h10M10 13h6M8 17h12M4 5v14",
  models: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM18 15l.8 2.2L21 18l-2.2.8L18 21l-.8-2.2L15 18l2.2-.8z",
  toolcalls: "M14.5 6.5a4 4 0 0 0-5.3 5L4 16.700l3.300 3.300 5.200-5.200a4 4 0 0 0 5-5.300l-2.700 2.700-2.400-.600-.600-2.400z",
  ai: "M6 6h12v12H6zM9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4",
};

function Tool({ glyph, name, what, fact, onClick }: { glyph: string; name: string; what: string; fact?: string | null; onClick: () => void }) {
  return (
    <button className="tl-tool" onClick={onClick}>
      <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
        <path d={GLYPH[glyph]} />
      </svg>
      <span>
        <b>{name}</b>
        <small>{what}</small>
        {fact && <em>{fact}</em>}
      </span>
    </button>
  );
}

/** A day (or week) of use at a glance, opening into the explorer */
function Glance({ title, preset, onOpen, appName }: { title: string; preset: Preset; onOpen: Open; appName: (id: string) => string }) {
  const [v] = useState<View>(() => fromPreset(preset));
  const { data, error } = useUsage(v, appName);
  const m = measureOf(v.measure);
  const c = useMemo(() => {
    if (!data) return null;
    const groups = groupRows(data.rows, v.group, m, data.bounds.length - 1);
    return { series: seriesOf(groups, groups), total: groups.reduce<number | null>((a, g) => (g.value == null ? a : (a ?? 0) + g.value), null) };
  }, [data]);
  return (
    <section className="tl-glance">
      <button className="tl-glancehead" onClick={() => onOpen("usage", preset)}>
        <span>
          <b>{title}</b>
          <small>by {DIM[v.group].label.toLowerCase()}</small>
        </span>
        <span className="tl-num">{c ? fmt(m.unit, c.total) : "…"}</span>
      </button>
      {c && c.series.length > 0 ? (
        <>
          <Chart series={c.series} bounds={data!.bounds} covered={data!.covered} gran={v.gran} unit={m.unit} height={150} label={`${title} by ${DIM[v.group].label.toLowerCase()}`} onPick={() => onOpen("usage", preset)} />
          <ul className="ux-legend">
            {c.series.slice(0, 4).map((s) => (
              <li key={s.key}>
                <i style={{ background: s.color }} />
                {nameOf(s.key)}
              </li>
            ))}
            {c.series.length > 4 && <li>and more</li>}
          </ul>
        </>
      ) : (
        <p className="tl-none">{error ? "History can’t be read right now." : !data ? "Reading history…" : "Nothing recorded yet."}</p>
      )}
    </section>
  );
}

/** The same records as AI & Tokens, so the two never disagree */
function AiGlance({ onOpen }: { onOpen: Open }) {
  const [r, setR] = useState<TokResult | null>(null);
  const [error, setError] = useState(false);
  useEffect(() => {
    let on = true;
    const toMs = Date.now();
    tokQuery({ fromMs: toMs - 7 * 86_400_000, toMs, groupBy: "model", filter: {}, bins: 1 }).then(
      (x) => on && setR(x),
      () => on && setError(true),
    );
    return () => void (on = false);
  }, []);
  const top = r?.groups.slice(0, 5) ?? [];
  const max = Math.max(1, ...top.map((g) => g.tok.total));
  return (
    <section className="tl-glance">
      <button className="tl-glancehead" onClick={() => onOpen("tokens")}>
        <span>
          <b>AI tokens, last 7 days</b>
          <small>by model</small>
        </span>
        <span className="tl-num">{r ? (r.total.calls ? fmtTokens(r.total.total) : "–") : error ? "–" : "…"}</span>
      </button>
      {top.length > 0 ? (
        <ul className="tl-models">
          {top.map((g) => (
            <li key={g.key}>
              <span>{g.label || "Model not stated"}</span>
              {inDeck() ? <i><i style={{ width: `${(g.tok.total * 100) / max}%` }} /></i> : <i style={{ width: `${(g.tok.total * 100) / max}%` }} />}
              <b>{fmtTokens(g.tok.total)}</b>
            </li>
          ))}
        </ul>
      ) : (
        <p className="tl-none">{error ? "AI use can’t be read right now." : !r ? "Reading AI use…" : "No recorded AI use in this time. Choose which programs’ records to read in AI & Tokens."}</p>
      )}
    </section>
  );
}

export default function Tools({ onOpen, appName }: { onOpen: Open; appName: (id: string) => string }) {
  const nav = useNav();
  const [q, setQ] = useState("");
  const [bad, setBad] = useState(false);
  const live = useLivePoll(liveSessions, [], 2000).value;
  const capture = useLivePoll(lab.status, [], 5000).value;
  const active = live?.sessions.filter((s) => s.active);
  const look = (e: FormEvent) => {
    e.preventDefault();
    const t = parseTarget(q);
    if (t) nav.investigate(t);
    else setBad(true);
  };
  return (
    <div className="tl">
      <header>
        <h1 tabIndex={-1}>Tools</h1>
        <p className="ey-muted">For when you want to look closer. Nothing is captured or looked up online until you ask.</p>
      </header>

      <section aria-labelledby="tl-usage">
        <div className="tl-cat">
          <h2 id="tl-usage" className="ey-caps tl-h">
            Usage
          </h2>
          <button className="ey-link" onClick={() => onOpen("usage")}>
            Open Usage Explorer →
          </button>
          <button className="ey-link" onClick={() => onOpen("history")}>
            Totals by month and year →
          </button>
        </div>
        <div className="tl-glances">
          <Glance title="Network, last 24 hours" preset={{ subject: "network", measure: "bytes", group: "app", hours: 24 }} onOpen={onOpen} appName={appName} />
          <AiGlance onOpen={onOpen} />
        </div>
      </section>

      <div className="tl-cols">
        <section aria-labelledby="tl-net">
          <div className="tl-cat">
            <h2 id="tl-net" className="ey-caps tl-h">
              Network
            </h2>
          </div>
          <Tool
            glyph="sessions"
            name="Live Sessions"
            what="Every connection now: which app, to whom, how fast, for how long"
            fact={active && `${active.length} active, ${rateText(active.reduce((a, s) => a + s.rateIn + s.rateOut, 0))}`}
            onClick={() => onOpen("sessions")}
          />
          <Tool
            glyph="lab"
            name="Packet Laboratory"
            what="Capture packet headers when you choose, read them decoded, export PCAP"
            fact={capture && (capture.mode === "everyday" ? "Not capturing" : capture.mode === "headers" ? `Capturing headers, ${capture.retainedPackets.toLocaleString()} kept in memory` : "Capturing full packets to files")}
            onClick={() => onOpen("lab")}
          />
          <Tool glyph="atlas" name="Address lookup" what="Who owns an address: registration, DNS, routing, location" onClick={() => onOpen("atlas")} />
          <form className="tl-look" onSubmit={look}>
            <input
              value={q}
              onChange={(e) => {
                setQ(e.target.value);
                setBad(false);
              }}
              placeholder="IP address, domain, AS number or prefix"
              aria-label="Look up an address, domain, AS number or prefix"
              aria-invalid={bad}
              spellCheck={false}
            />
            <button className="sm-btn" disabled={!q.trim()}>
              Look up
            </button>
            {bad && <small role="alert">That isn’t an address, domain, AS number or prefix.</small>}
          </form>
          <Tool glyph="connections" name="Apps, services and countries" what="Everything reached since Trinetra started" onClick={() => onOpen("connections")} />
        </section>
        <section aria-labelledby="tl-ai">
          <div className="tl-cat">
            <h2 id="tl-ai" className="ey-caps tl-h">
              AI
            </h2>
          </div>
          <Tool glyph="traces" name="Agent runs" what="Each agent task step by step: model calls, tools, waiting, outcome" onClick={() => onOpen("traces")} />
          <Tool glyph="models" name="Models and tokens" what="Tokens by app, project, model and session" onClick={() => onOpen("tokens")} />
          <Tool glyph="toolcalls" name="Tool calls" what="Which tools agents used, how long they took, what failed" onClick={() => onOpen("usage", { subject: "ai", measure: "tools", group: "tool" })} />
          <Tool glyph="ai" name="Services and hardware" what="AI services in use, local engines and the graphics chips they run on" onClick={() => onOpen("ai")} />
        </section>
      </div>
    </div>
  );
}
