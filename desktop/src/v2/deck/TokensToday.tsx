// Tokens of the day shown, by program, leading to their sessions.
import { useLivePoll } from "../../glance/live";
import { tokQuery, tokStatus } from "../api";
import { fmtDate, sameDay } from "../parts/fmt";
import { load, save, type ViewState } from "../tokens/model";
import { ShareBar } from "./Instruments";
import { useReplay } from "./replay";
import { counter, tidy } from "./units";

const day0 = (t: number) => new Date(t).setHours(0, 0, 0, 0);

export function TokensToday({ onTokens }: { onTokens: () => void }) {
  const { at } = useReplay();
  const status = useLivePoll(tokStatus, [], 60_000).value;
  const { value: r, error } = useLivePoll(
    () => {
      const t = at ?? Date.now();
      return tokQuery({ fromMs: day0(t), toMs: t, groupBy: "app", filter: {}, bins: 1 });
    },
    [at],
    at == null ? 15_000 : 3_600_000,
  );
  const today = at == null || sameDay(at, Date.now());
  const go = (app?: { key: string; label: string }) => {
    const v: ViewState = { ...load(), range: today ? { id: "today" } : { id: "custom", from: iso(at!), to: iso(at!) }, groupBy: app ? "session" : "app", filter: app ? { app: app.key } : {}, names: app ? { app: app.label } : {} };
    save(v);
    onTokens();
  };
  const known = r && r.total.calls > r.total.unknownCalls;
  const groups = r?.groups.filter((g) => g.tok.total > 0) ?? [];
  return (
    <section className="dk-panel dk-tokens" aria-label="AI tokens">
      <h2 className="dk-title">AI tokens {today ? "today" : fmtDate(at)}</h2>
      {status && !status.consent ? (
        <div className="dk-ask">
          <p>Which program and session used your tokens? Choose the records Trinetra may count. Only counts are kept, on this computer.</p>
          <button className="dk-link" onClick={() => go()}>
            Choose records ›
          </button>
        </div>
      ) : (
        <>
          <button className="dk-total" onClick={() => go()} title={r ? `${r.total.total.toLocaleString("en-US")} tokens in ${r.total.calls.toLocaleString("en-US")} calls, repeated context included` : undefined}>
            {!r ? (error ? "–" : "…") : known ? tidy(counter(r.total.total)) : r.total.calls ? "–" : "0"}
          </button>
          <div className="dk-shares">
            {groups.slice(0, 6).map((g) => (
              <ShareBar key={g.key} name={g.label || "Not stated"} share={g.tok.total / Math.max(1, r!.total.total)} text={tidy(counter(g.tok.total))} onClick={() => go(g)} />
            ))}
            {r && !groups.length && <p className="dk-dim">{r.total.calls ? "The calls recorded state no token counts." : "No recorded AI calls."}</p>}
            {error && !r && <p className="dk-dim">The usage can't be read: {error}</p>}
          </div>
          <p className="dk-view">
            <button className="dk-link" onClick={() => go()}>
              View sessions <b aria-hidden="true">›</b>
            </button>
          </p>
        </>
      )}
    </section>
  );
}
const iso = (t: number) => {
  const d = new Date(t);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
