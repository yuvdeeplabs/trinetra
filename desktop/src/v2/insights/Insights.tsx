// What was unusual: findings with their numbers, what normal looks like here, and how sure it is.
import { useEffect, useMemo, useState } from "react";
import { useLivePoll } from "../../glance/live";
import { useFocus } from "../../focus";
import { insightDismiss, insightList, insightPrefs, type Insight, type InsightPrefs } from "../api";
import { replayNow, useReplay } from "../deck/replay";
import { Empty, Evidence, Segments, fmtDateTime } from "../parts";
import { bytes, count, day, time, tokens } from "../tokens/format";
import { dayText } from "../tokens/model";
import { Failed } from "../tokens/Tokens";
import "../tokens/tokens.css";
import "./insights.css";

type Link = NonNullable<Insight["link"]>;
const LINK: Record<Link["view"], string> = { app: "Open application", session: "Open session", history: "Show in history", address: "Investigate address" };
const PERIODS = [{ id: "2", label: "2 days" }, { id: "7", label: "7 days" }, { id: "30", label: "30 days" }] as const;

export default function Insights({ onLink }: { onLink: (l: Link) => void }) {
  const { at } = useReplay();
  const [days, setDays] = useState<"2" | "7" | "30">("7");
  const [showHidden, setShowHidden] = useState(false);
  const { focus } = useFocus();
  const [all, setAll] = useState(false);
  const only = !all && focus.appId ? focus.appId : null;
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const live = useLivePoll(() => {
    const to = replayNow(), d = new Date(to);
    return insightList(new Date(d.getFullYear(), d.getMonth(), d.getDate() - Number(days) + 1).getTime(), to);
  }, [days, at], at == null ? 30_000 : 3_600_000);
  const v = live.value;
  const hidden = v?.items.filter((i) => i.dismissed).length ?? 0;
  const groups = useMemo(() => {
    const m = new Map<string, Insight[]>();
    for (const i of [...(v?.items ?? [])].sort((a, b) => b.t - a.t)) if ((showHidden || !i.dismissed) && (!only || i.appId === only)) m.set(dayText(i.t), [...(m.get(dayText(i.t)) ?? []), i]);
    return [...m.values()];
  }, [v, showHidden, only]);
  const dismiss = async (i: Insight, always: boolean) => {
    setBusy(i.id);
    setError(null);
    try {
      await insightDismiss(i.id, always);
      live.refresh();
    } catch (e) {
      setError(`Not hidden. ${e}`);
    }
    setBusy(null);
  };
  const dayName = (ms: number) => {
    const y = new Date();
    y.setDate(y.getDate() - 1);
    return dayText(ms) === dayText(Date.now()) ? "Today" : dayText(ms) === dayText(y.getTime()) ? "Yesterday" : day(ms);
  };
  return (
    <div className="v2 tk">
      <div className="v2-row v2-head">
        <h1 tabIndex={-1}>Insights</h1>
        <Segments label="Period" value={days} options={[...PERIODS]} onChange={setDays} />
        {at != null && <span className="v2-dim">Up to {fmtDateTime(at)}</span>}
        {focus.appId && (
          <button className="v2-btn" aria-pressed={!all} onClick={() => setAll(!all)} title={all ? "Only the findings about the selected program" : "Show the findings about every program"}>
            Only {focus.appLabel ?? "the selected program"}{all ? "" : " ×"}
          </button>
        )}
        <span className="v2-grow" />
        {hidden > 0 && <button className="v2-link" onClick={() => setShowHidden(!showHidden)}>{showHidden ? "Hide dismissed" : `Show ${hidden} dismissed`}</button>}
      </div>
      {live.error && <Failed what={v ? "The findings could not be refreshed; the last ones are shown." : "The findings can't be read."} error={live.error} retry={live.refresh} />}
      {!v && !live.error && <p className="v2-dim">Loading…</p>}
      {v?.learning && <p className="in-learning">{v.learning}</p>}
      {/* the sums of today and yesterday end now, so they are left out while a moment is replayed */}
      {v && at == null && v.summary.length > 0 && (
        <div className="in-days">
          {v.summary.map((s) => (
            <section key={s.label} aria-label={s.label}>
              <h2>{s.label}</h2>
              <dl>
                <div><dt>Findings</dt><dd>{count(s.findings)}</dd></div>
                <div><dt>AI tokens</dt><dd data-na={s.tokens == null || undefined}>{tokens(s.tokens)}</dd></div>
                <div><dt>Network traffic</dt><dd data-na={s.netBytes == null || undefined}>{bytes(s.netBytes)}</dd></div>
                <div><dt>New destinations</dt><dd data-na={s.newDestinations == null || undefined}>{count(s.newDestinations)}</dd></div>
              </dl>
            </section>
          ))}
        </div>
      )}
      {v && (
        <section>
          <h2>Findings</h2>
          {error && <p role="alert" className="tk-error">{error}</p>}
          {!groups.length && <Empty title={hidden ? "Every finding of this period is dismissed" : "No findings in this period"}>{v.learning ? "Comparisons with your usual use start once enough days are recorded." : "Nothing recorded differed enough from the usual. This is not proof that nothing happened."}</Empty>}
          {groups.map((g) => (
            <div key={g[0].id} className="in-group">
              <h3>{dayName(g[0].t)}</h3>
              <ul>
                {g.map((i) => (
                  <li key={i.id} data-dismissed={i.dismissed || undefined}>
                    <div className="in-when">{time(i.t)}{i.endMs != null && <><br />to {dayText(i.endMs) !== dayText(i.t) && `${day(i.endMs)}, `}{time(i.endMs)}</>}</div>
                    <div className="in-main">
                      <strong>{i.title}</strong>
                      <p>{i.what}</p>
                      <p><span className="v2-dim">Why unusual:</span> {i.why}</p>
                      <p className="tk-basis">{i.appName ?? "Application not known"} · <Evidence kind={i.evidence} /> · {i.confidence} confidence{i.dismissed ? " · dismissed" : ""}</p>
                    </div>
                    <div className="in-acts">
                      {i.link && <button className="v2-btn" onClick={() => onLink(i.link!)}>{LINK[i.link.view]}</button>}
                      {!i.dismissed && <button className="v2-link" disabled={busy === i.id} onClick={() => dismiss(i, false)}>Dismiss</button>}
                      {!i.dismissed && <button className="v2-link" disabled={busy === i.id} onClick={() => dismiss(i, true)} title="Hides this finding and does not report the same pattern again">Always ignore this</button>}
                    </div>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </section>
      )}
      <Preferences changed={v} onSaved={live.refresh} />
    </div>
  );
}

const SENSE = [{ id: "low", label: "Low" }, { id: "normal", label: "Normal" }, { id: "high", label: "High" }] as const;
const SENSE_TEXT = { low: "Only large differences from the usual.", normal: "Clear differences from the usual.", high: "Small differences too. Expect more findings that turn out to be harmless." };

function Preferences({ changed, onSaved }: { /** another list: "always ignore" may have added a pattern */ changed: unknown; onSaved: () => void }) {
  const [p, setP] = useState<InsightPrefs | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [turn, setTurn] = useState(0);
  useEffect(() => {
    let on = true;
    insightPrefs().then((x) => on && (setP(x), setError(null)), (e) => on && setError(`The settings can't be read. ${e}`));
    return () => {
      on = false;
    };
  }, [changed, turn]);
  const save = async (x: Partial<InsightPrefs>) => {
    try {
      setP(await insightPrefs({ ...p!, ...x }));
      setError(null);
      onSaved();
    } catch (e) {
      setError(`Not saved. ${e}`);
    }
  };
  return (
    <section className="in-prefs">
      <h2>What to report</h2>
      {error && <p role="alert" className="tk-error">{error} {!p && <button className="v2-link" onClick={() => setTurn(turn + 1)}>Try again</button>}</p>}
      {p && (
        <>
          <div className="tk-head"><span>Sensitivity</span><Segments label="Sensitivity" value={p.sensitivity} options={[...SENSE]} onChange={(sensitivity) => save({ sensitivity })} /><span className="v2-dim">{SENSE_TEXT[p.sensitivity]}</span></div>
          <div className="in-lists">
            <Watch title="Networks to watch" note="Reports when a program exchanges data with a network whose organisation contains one of these words. Which network was reached says nothing about intent." placeholder="Organisation name" items={p.watchHosts} clean={(s) => s.toLowerCase()} onChange={(watchHosts) => save({ watchHosts })} />
            {p.suppressed.length > 0 && <Watch title="Always ignored" note="Remove an entry to have it reported again." items={p.suppressed} onChange={(suppressed) => save({ suppressed })} />}
          </div>
        </>
      )}
    </section>
  );
}
function Watch({ title, note, placeholder, items, clean = (s) => s, onChange }: { title: string; note: string; placeholder?: string; items: string[]; clean?: (s: string) => string; onChange: (items: string[]) => Promise<void> }) {
  const [text, setText] = useState("");
  return (
    <div>
      <h3>{title}</h3>
      <p className="v2-dim">{note}</p>
      {items.length > 0 && <div className="tk-chips">{items.map((x) => <span className="tk-chip" key={x}><span title={x}>{x}</span><button aria-label={`Remove ${x}`} onClick={() => onChange(items.filter((y) => y !== x))}>×</button></span>)}</div>}
      {placeholder && (
        <form className="tk-chips" onSubmit={(e) => {
          e.preventDefault();
          const add = clean(text.trim());
          if (add && !items.includes(add)) onChange([...items, add]);
          setText("");
        }}>
          <input className="v2-input" aria-label={title} placeholder={placeholder} value={text} maxLength={253} onChange={(e) => setText(e.target.value)} />
          <button className="v2-btn" disabled={!text.trim()}>Add</button>
        </form>
      )}
    </div>
  );
}
