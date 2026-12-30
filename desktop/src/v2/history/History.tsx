// The whole computer over any period, like a map: wheel and drag to zoom, back and forward through
// the places visited, one crosshair in every chart; a click replays that moment. A gap means nothing was recorded.
import { useFocus } from "../../focus";
import { appLink } from "../api";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { historyQuery, type HistoryQuery, type HistoryResult } from "../api";
import { useIcons } from "../deck/data";
import { replayAt, useReplay } from "../deck/replay";
import { AppIcon } from "../deck/TopApps";
import { Empty, Segments, Table, TimeChart, fmtBytes, fmtDate, fmtDateTime, fmtDuration, fmtMb, fmtPct, fmtRange, fmtTokens, type Column, type Range, type Series, type Unit } from "../parts";
import "./history.css";

const H = 3_600_000, D = 24 * H;
const SPANS = [["1h", H, "1 h"], ["6h", 6 * H, "6 h"], ["24h", D, "24 h"], ["7d", 7 * D, "7 d"], ["30d", 30 * D, "30 d"], ["1y", 365 * D, "1 y"]] as const;
const BINS = 360;
/** Shortest period: finer than the stored minutes there is nothing to see */
const MIN = 5 * 60_000;

interface Place {
  range: Range;
  app: { id: string; name: string } | null;
}
interface Saved extends Place {
  name: string;
}
const KEY = "trinetra.v2.investigations";
const loadSaved = (): Saved[] => {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(v) ? (v.filter((x) => typeof x?.name === "string" && Array.isArray(x?.range)) as Saved[]) : [];
  } catch {
    return [];
  }
};

// going back and forth asks again only after a minute; bounded, oldest out
const cache = new Map<string, { at: number; r: HistoryResult }>();
window.addEventListener("trinetra-history-deleted", () => cache.clear());
async function load(q: HistoryQuery): Promise<HistoryResult> {
  const key = JSON.stringify(q);
  const hit = cache.get(key);
  if (hit && Date.now() - hit.at < 60_000) return hit.r;
  const r = await historyQuery(q);
  if (q.toMs < Date.now() - 120_000) {
    cache.set(key, { at: Date.now(), r });
    if (cache.size > 40) cache.delete(cache.keys().next().value!);
  }
  return r;
}

type Bin = HistoryResult["bins"][number];
const CHARTS: { key: string; title: string; sub?: string; unit: Unit; yMax?: number; lines: { key: keyof Bin; name: string; color: string }[] }[] = [
  { key: "cpu", title: "Processor", sub: "% of all cores", unit: "pct", yMax: 100, lines: [{ key: "cpu", name: "Average", color: "var(--v2-c1)" }, { key: "cpuMax", name: "Highest", color: "var(--v2-c2)" }] },
  { key: "mem", title: "Memory", unit: "mb", lines: [{ key: "memMb", name: "Memory", color: "var(--v2-c1)" }] },
  { key: "gpu", title: "GPU", sub: "busiest GPU", unit: "pct", yMax: 100, lines: [{ key: "gpu", name: "GPU", color: "var(--v2-c1)" }] },
  { key: "vram", title: "GPU memory", unit: "mb", lines: [{ key: "vramMb", name: "GPU memory", color: "var(--v2-c1)" }] },
  { key: "net", title: "Network", unit: "bits", lines: [{ key: "netIn", name: "Download", color: "var(--v2-c1)" }, { key: "netOut", name: "Upload", color: "var(--v2-c2)" }] },
  { key: "tokens", title: "AI tokens", sub: "per point", unit: "tokens", lines: [{ key: "tokens", name: "Tokens", color: "var(--v2-c1)" }] },
  { key: "files", title: "File changes", sub: "per point, in the folders you record", unit: "count", lines: [{ key: "files", name: "Changes", color: "var(--v2-c1)" }] },
];

type AppRow = HistoryResult["apps"][number];
function Icon({ id, name }: { id: string; name: string }) {
  return <AppIcon url={useIcons([id])(id)} app={{ name, publisher: null }} />;
}
const COLS: Column<AppRow>[] = [
  { key: "name", label: "Application", value: (a) => a.name, render: (a) => <span className="hx-app"><Icon id={a.id} name={a.name} />{a.name}</span> },
  { key: "cpu", label: "CPU", value: (a) => a.cpu, render: (a) => fmtPct(a.cpu), title: "Average over the recorded period, of all cores" },
  { key: "mem", label: "Committed", value: (a) => a.memMb, render: (a) => fmtMb(a.memMb), title: "Average while it ran; memory asked for, not RAM use" },
  { key: "gpu", label: "GPU", value: (a) => a.gpu, render: (a) => fmtPct(a.gpu) },
  { key: "vram", label: "GPU memory", value: (a) => a.vramMb, render: (a) => fmtMb(a.vramMb) },
  { key: "net", label: "Data", title: "Received and sent in the period", value: (a) => a.netBytes, render: (a) => fmtBytes(a.netBytes) },
];

/** A period of this length that holds the moment: up to now when that does, else around it */
const periodAt = (at: number | null, ms: number): Range => {
  const now = Date.now(), end = at == null || at >= now - ms ? now : Math.min(now, at + ms / 2);
  return [end - ms, end];
};
/** The period, longer where needed to hold the moment */
const holding = ([a, b]: Range, at: number | null): Range => {
  if (at == null || (at >= a && at <= b)) return [a, b];
  const more = Math.max((b - a) * 0.1, MIN);
  return at < a ? [at - more, b] : [a, Math.min(Date.now(), at + more)];
};

/** The period selected in another view, with some room around a short one */
const selected = (r: { from: number; to: number } | null): Range | null => {
  if (!r) return null;
  const pad = Math.max(0, 900_000 - (r.to - r.from)) / 2;
  return [r.from - pad, Math.min(Date.now(), r.to + pad)];
};

export interface HistoryProps {
  from?: Range;
  onApp: (id: string, from: number, to: number) => void;
  onProject: () => void;
  onInsight: () => void;
}

export default function History({ from, onApp, onProject, onInsight }: HistoryProps) {
  const shared = useFocus();
  const { at } = useReplay();
  const [trail, setTrail] = useState<{ list: Place[]; at: number }>(() => ({ list: [{ range: holding(from ?? selected(shared.focus.range) ?? [Date.now() - D, Date.now()], at), app: shared.focus.appId ? { id: shared.focus.appId, name: shared.focus.appLabel ?? "the selected program" } : null }], at: 0 }));
  // the program looked at here is the selection everywhere, and clearing it there clears it here
  const picked = shared.focus.appId ?? null, was = useRef(picked);
  const place = trail.list[trail.at];
  // zooming moves the charts at once; the place is visited when the hand rests
  const [view, setView] = useState<Range>(place.range);
  const [compare, setCompare] = useState(false);
  const [cursor, setCursor] = useState<number | null>(null);
  const [data, setData] = useState<{ d: HistoryResult; before: HistoryResult | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(loadSaved);
  const [turn, setTurn] = useState(0);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

  const visit = useCallback((p: Place) => {
    clearTimeout(timer.current);
    setView(p.range);
    setTrail((t) => {
      const list = [...t.list.slice(0, t.at + 1), p].slice(-50);
      return { list, at: list.length - 1 };
    });
  }, []);
  // another moment was chosen elsewhere, or a view without it: the period grows to hold it
  const held = useRef(at);
  useEffect(() => {
    if (held.current === at) return;
    held.current = at;
    const range = holding(place.range, at);
    if (range[0] !== place.range[0] || range[1] !== place.range[1]) visit({ range, app: place.app });
  }, [at, place, visit]);
  useEffect(() => {
    if (was.current === picked) return;
    was.current = picked;
    if (picked !== (place.app?.id ?? null)) visit({ range: place.range, app: picked ? { id: picked, name: shared.focus.appLabel ?? "the selected program" } : null });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [picked]);
  useEffect(() => {
    const id = place.app?.id ?? null;
    if (id === picked) return;
    was.current = id;
    if (!id) return void shared.set({ app: undefined, appId: undefined, appLabel: undefined });
    shared.set({ app: undefined, appId: id, appLabel: place.app!.name });
    let on = true; // cleared before the answer: it stays cleared
    appLink(id).then((l) => on && l.net && shared.set({ app: l.net, appId: id, appLabel: place.app!.name }), () => {});
    return () => void (on = false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [place.app?.id]);
  const step = (by: number) => {
    clearTimeout(timer.current);
    const at = Math.max(0, Math.min(trail.list.length - 1, trail.at + by));
    setView(trail.list[at].range);
    setTrail({ ...trail, at });
  };
  const app = place.app;
  const zoom = useCallback(
    (r: Range | null) => {
      const next: Range = r ? [Math.round(r[0]), Math.round(r[1])] : periodAt(at, D);
      setView(next);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => visit({ range: next, app }), 250);
    },
    [app, visit, at],
  );
  useEffect(() => () => clearTimeout(timer.current), []);

  useEffect(() => {
    let gone = false;
    const [a, b] = place.range;
    setBusy(true);
    const q = { fromMs: a, toMs: b, bins: BINS, app: place.app?.id ?? null };
    Promise.all([load(q), compare ? load({ ...q, fromMs: a - (b - a), toMs: a }) : null]).then(
      ([d, before]) => {
        if (gone) return;
        setData({ d, before });
        setError(null);
        setBusy(false);
      },
      (e) => {
        if (gone) return;
        setError(String(e));
        setData(null); // what is shown belongs to another period
        setBusy(false);
      },
    );
    return () => void (gone = true);
  }, [place, compare, turn]);

  const d = data?.d;
  const binMs = d?.binMs;
  const replay = useCallback((t: number) => replayAt(t, binMs), [binMs]);
  const span = place.range[1] - place.range[0];
  const charts = useMemo(() => {
    if (!d) return [];
    const t = d.bins.map((b) => b.t);
    const shift = data?.before ? Math.round((d.bins[0]?.t - data.before.bins[0]?.t) / d.binMs) : 0;
    const past = new Map(data?.before?.bins.map((b, i) => [i, b]));
    return CHARTS.map((c) => {
      const series: Series[] = c.lines.map((l) => ({ key: l.key, name: l.name, color: l.color, values: d.bins.map((b) => b[l.key]), area: c.lines.length === 1 }));
      if (data?.before && shift > 0) series.push({ key: "before", name: "Period before", color: "var(--v2-text-2)", values: d.bins.map((_, i) => past.get(i)?.[c.lines[0].key] ?? null), area: false });
      return { ...c, t, series, any: series.some((s) => s.values.some((v) => v !== null)) };
    });
  }, [d, data]);
  const bounds = useMemo<Range>(() => [Math.min(d?.oldestMs ?? Date.now() - D, place.range[0]), Date.now() + 60_000], [d?.oldestMs, place]);
  const keep = (list: Saved[]) => {
    localStorage.setItem(KEY, JSON.stringify(list));
    setSaved(list);
  };
  const [naming, setNaming] = useState<string | null>(null);
  const offered = Math.abs(place.range[1] - periodAt(at, span)[1]) < 300_000;

  return (
    <div className="v2 hx">
      <div className="v2-row v2-head">
        <h1 tabIndex={-1}>History</h1>
        <span className="v2-row v2-tight">
          <button className="v2-btn" onClick={() => step(-1)} disabled={trail.at === 0} aria-label="Previous view" title="Previous view">←</button>
          <button className="v2-btn" onClick={() => step(1)} disabled={trail.at >= trail.list.length - 1} aria-label="Next view" title="Next view">→</button>
        </span>
        <Segments
          label="Period"
          options={SPANS.map(([id, , label]) => ({ id: id as string, label }))}
          value={offered ? (SPANS.find(([, ms]) => Math.abs(ms - span) < 1000)?.[0] ?? null) : null}
          onChange={(id) => visit({ range: periodAt(at, SPANS.find((s) => s[0] === id)![1]), app })}
        />
        <label className="hx-check">
          <input type="checkbox" checked={compare} onChange={(e) => setCompare(e.target.checked)} /> Compare with the period before
        </label>
        <span className="v2-grow" />
        {naming === null ? (
          <button className="v2-btn" onClick={() => setNaming(`${app ? app.name + ", " : ""}${fmtRange(...place.range)}`)}>Save this view</button>
        ) : (
          <form
            className="v2-row v2-tight"
            onSubmit={(e) => {
              e.preventDefault();
              if (naming.trim()) keep([{ name: naming.trim().slice(0, 120), ...place }, ...saved].slice(0, 50));
              setNaming(null);
            }}
          >
            <input className="v2-input" autoFocus value={naming} onChange={(e) => setNaming(e.target.value)} aria-label="Name of this view" />
            <button className="v2-btn">Save</button>
            <button type="button" className="v2-btn" onClick={() => setNaming(null)}>Cancel</button>
          </form>
        )}
      </div>
      <p className="v2-dim" aria-live="polite">
        {fmtRange(...view)} · {fmtDuration(view[1] - view[0])}
        {d && ` · each point covers ${fmtDuration(d.binMs)}`}
        {busy && " · reading…"}
        {d && " · click a chart to replay that moment"}
      </p>
      {(app || saved.length > 0) && (
        <div className="v2-row">
          {app && <button className="v2-btn" onClick={() => visit({ range: place.range, app: null })} title="Show the whole computer again">Only {app.name} ×</button>}
          {saved.map((s, i) => (
            <span key={s.name + i} className="hx-saved">
              <button className="v2-link" onClick={() => visit({ range: s.range, app: s.app })}>{s.name}</button>
              <button className="v2-link" onClick={() => keep(saved.filter((_, k) => k !== i))} aria-label={`Remove the saved view ${s.name}`}>×</button>
            </span>
          ))}
        </div>
      )}
      {error && <Empty title="The history can't be read" action={{ label: "Try again", onClick: () => setTurn((n) => n + 1) }}>{error}</Empty>}
      {d && d.insights.length > 0 && (
        <ul className="hx-found" aria-label="Findings in this period">
          {d.insights.filter((i) => !i.dismissed).slice(0, 6).map((i) => (
            <li key={i.id}>
              <button className="v2-link" onClick={() => visit({ range: [i.t - H, (i.endMs ?? i.t) + H], app })} title={i.what}>{fmtDateTime(i.t)}: {i.title}</button>
            </li>
          ))}
          <li><button className="v2-link" onClick={onInsight}>All insights</button></li>
        </ul>
      )}
      {d && (
        <div className="hx-charts">
          {charts.filter((c) => c.any).map((c) => (
            <TimeChart key={c.key} title={c.title} sub={c.sub} t={c.t} series={c.series} unit={c.unit} yMax={c.yMax} range={view} onRange={zoom} cursor={cursor} onCursor={setCursor} gapMs={d.binMs * 1.6} minSpanMs={MIN} bounds={bounds} height={190} mark={at} onPick={replay} />
          ))}
        </div>
      )}
      {d && charts.every((c) => !c.any) && (
        <Empty title="Nothing was recorded in this period">
          {d.oldestMs ? `The oldest record is from ${fmtDate(d.oldestMs)}.` : "Trinetra records from the moment it first runs."}
        </Empty>
      )}
      {d && charts.some((c) => c.any) && charts.some((c) => !c.any) && <p className="v2-dim">Not recorded here: {charts.filter((c) => !c.any).map((c) => c.title.toLowerCase()).join(", ")}.</p>}
      {d?.notes.map((n) => <p key={n} className="v2-dim">{n}</p>)}
      {d && !app && (
        <section className="v2-section">
          <h2>Programs in this period</h2>
          <Table label="Programs in this period" rows={d.apps} rowKey={(a) => a.id} columns={COLS} defaultSort={{ key: "cpu", dir: "desc" }} limit={12} onRow={(a) => visit({ range: place.range, app: { id: a.id, name: a.name } })} empty="No program was recorded." />
          <p className="v2-dim">Choose a program to see only it. The 40 heaviest programs of each minute are kept.</p>
        </section>
      )}
      {app && <p><button className="v2-btn" onClick={() => onApp(app.id, ...place.range)}>Open {app.name}: processes, connections, files</button></p>}
      {d && d.tokens.length > 0 && (
        <section className="v2-section">
          <h2>AI tokens by project</h2>
          <ul className="hx-tokens">{d.tokens.slice(0, 8).map((g) => <li key={g.key}><span>{g.label}</span><b>{fmtTokens(g.tok.total)}</b></li>)}</ul>
          <button className="v2-link" onClick={onProject}>Open AI and tokens</button>
        </section>
      )}
    </div>
  );
}
