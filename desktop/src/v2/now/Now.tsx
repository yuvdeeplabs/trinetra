// One resource large, the others as dials to switch to, what stands behind it, who uses it.
// Opened from the instruments of Now.
import { memo, useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { CollectorHealth } from "../api";
import { useMoment } from "../deck/data";
import { momentNote } from "../deck/note";
import { useReplay } from "../deck/replay";
import { Empty, Gauge, Segments, TimeChart, fmtRange, fmtUnit, type Range } from "../parts";
import { Consumers } from "./Consumers";
import { GpuPanel, MemoryPanel, NetworkPanel, SHARED_VRAM } from "./details";
import { charts, pressed, resources, shownAt, split, type Resource, type Shown } from "./resources";
import { KEEP_MS, useSystem } from "./useSystem";
import "./now.css";

const LOCK = "trinetra.v2.now.lock";
const readLock = () => {
  try {
    return localStorage.getItem(LOCK);
  } catch {
    return null;
  }
};
const writeLock = (id: string | null) => {
  try {
    if (id) localStorage.setItem(LOCK, id);
    else localStorage.removeItem(LOCK);
  } catch {
    /* storage is off: the choice lasts for this visit */
  }
};
const SPANS = [
  { id: "60000", label: "1 min" },
  { id: "300000", label: "5 min" },
  { id: "900000", label: "15 min" },
];

export default function Resource({ initial, onApp, onHistory, onConnections }: { initial?: string; onApp: (id: string) => void; onSession: (id: string) => void; onConnections: () => void; onHistory: (fromMs: number, toMs: number) => void }) {
  const { value: live, error: liveError } = useSystem();
  const replay = useReplay();
  const moment = useMoment(replay);
  const { at } = replay;
  const s = useMemo<Shown | undefined>(() => (live && at != null ? shownAt(at, moment.value, live) : live), [live, at, moment.value]);
  const waiting = at != null && !moment.value;
  const error = at == null ? liveError : moment.error;
  const [picked, setPicked] = useState<string | null>(initial ?? null);
  const [lock, setLock] = useState(readLock);
  const list = useMemo(() => (s ? resources(s) : []), [s]);
  const ids = list.map((r) => r.id).join();
  // follows the highest sustained load (steadied by the engine) until the user picks one
  const busiest = s ? pressed(s, list) : null;
  const chosen = useRef(!!initial);
  useEffect(() => {
    if (!s || waiting) return;
    // "gpu:<name>" comes from Bindu, which knows a GPU by its name only
    if (picked?.startsWith("gpu:")) {
      const gpus = list.filter((r) => r.kind === "gpu");
      const named = gpus.find((r) => r.gpu != null && s.gpus[r.gpu]?.name === picked.slice(4)) ?? gpus[0];
      if (named) return setPicked(named.id);
    }
    if (picked && (chosen.current || lock) && list.some((r) => r.id === picked)) return;
    setPicked(lock && list.some((r) => r.id === lock) ? lock : busiest);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ids, picked, busiest, lock, waiting]);
  const pick = useCallback(
    (id: string) => {
      chosen.current = true;
      setPicked(id);
      if (lock) {
        setLock(id);
        writeLock(id);
      }
    },
    [lock],
  );
  const openApp = useRef(onApp);
  openApp.current = onApp;
  const app = useCallback((id: string) => openApp.current(id), []);

  // digits work anywhere on the page except where one types
  useEffect(() => {
    const on = (e: globalThis.KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented || !/^[1-9]$/.test(e.key) || el.closest?.("input, textarea, select, [contenteditable]")) return;
      const id = ids.split(",")[+e.key - 1];
      if (id) pick(id);
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, [ids, pick]);

  const r = list.find((x) => x.id === picked) ?? null;
  if (!s || !r)
    return (
      <div className="v2">
        {liveError && !live ? <Empty title="The system counters can't be read">{liveError}. Trying again every 2 seconds; if this stays, restart Trinetra.</Empty> : <p className="v2-dim">{at == null || (!moment.value && !moment.error) ? "Reading the system counters..." : "This resource isn't recorded at the replayed moment."}</p>}
      </div>
    );
  const press = pressed(s, list);
  const top = s.pressure ? list.find((x) => x.id === press) : null;
  return (
    <div className="v2 v2-now">
      {error && <div className="v2-warnline" role="alert">{at == null ? `The last update failed: ${error}. The figures below are from before. Trying again every 2 seconds.` : `The replayed moment can't be read: ${error}`}</div>}
      {at == null && <Health list={s.collectors} />}
      <Graph s={s} r={r} at={at} onHistory={onHistory}>
        <button
          className="v2-btn"
          aria-pressed={!!lock}
          title={lock ? "Now opens with this resource. Click to open with the busiest one again" : "Keep this resource when Now opens, instead of the busiest one"}
          onClick={() => {
            const next = lock ? null : r.id;
            if (!next) chosen.current = false; // back to following the load
            setLock(next);
            writeLock(next);
          }}
        >
          {lock ? "Locked" : "Lock"}
        </button>
      </Graph>
      <Dials list={list} selected={r.id} onPick={pick} />
      {top && (
        <p className="v2-now-why">
          <b>Highest sustained load: {top.id === r.id ? top.title : <button className="v2-link" onClick={() => pick(top.id)}>{top.title}</button>}.</b> <span className="v2-dim">{s.pressure!.why}</span>
        </p>
      )}
      {r.gpu >= 0 && s.gpus[r.gpu] && <GpuPanel gpu={s.gpus[r.gpu]} models={s.models} gpus={s.gpus.length} past={at != null} onApp={app} />}
      {r.kind === "memory" && at == null && live && <MemoryPanel m={live.memory} />}
      <section className="v2-section">
        <h2>Programs using the most</h2>
        {at != null && moment.value && <p className="v2-dim">Programs {momentNote({ at, past: moment.value })}</p>}
        <Consumers apps={s.apps} sort={at != null && (r.sort === "ram" || r.sort === "disk") ? "mem" : r.sort} onApp={app} limit={15} past={at != null} empty={at == null ? undefined : moment.value ? "No program was recorded at this moment" : "Reading…"} />
        {r.kind === "memory" && at == null && <p className="v2-note">RAM is what a program holds by itself; memory it shares with others isn't in it. Committed is what it asked for.</p>}
        {at != null && <p className="v2-note">Of past moments, the processor, committed memory, GPU and traffic of each program are kept{r.kind === "memory" ? "; how the memory was made up is not" : ""}.</p>}
        {(r.kind === "vram" || r.kind === "gpu") && <p className="v2-note">{SHARED_VRAM}</p>}
      </section>
      {r.kind === "network" && at == null && live && <NetworkPanel s={live} onApp={app} onConnections={onConnections} />}
    </div>
  );
}

const TALL = 320;
function Graph({ s, r, at, onHistory, children }: { s: Shown; r: Resource; at: number | null; onHistory: (a: number, b: number) => void; children: React.ReactNode }) {
  const [span, setSpan] = useState(300_000);
  const [fixed, setFixed] = useState<Range | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  // another moment: the part of the graph chosen before may not hold it
  useEffect(() => setFixed(null), [at]);
  const from = fixed?.[0] ?? s.nowMs - span, to = fixed?.[1] ?? s.nowMs;
  const range = useMemo<Range>(() => [from, to], [from, to]);
  const bounds = useMemo<Range>(() => [s.nowMs - KEEP_MS, s.nowMs], [s.nowMs]);
  const list = useMemo(() => charts(r, s), [r, s]);
  const main = list[0];
  // points are kept for 15 minutes; a moment before them has none
  const gone = at != null && !list.some((c) => c.t.some((t, i) => t >= from && t <= to && c.series.some((x) => x.values[i] != null)));
  const [num, unit] = r.value == null ? ["–", ""] : split(r.value);
  return (
    <section className="v2-section" aria-label={r.title}>
      <div className="v2-row v2-head">
        <h1>{r.title}</h1>
        <span className="v2-now-value" title={r.value == null ? "Not available" : undefined}>
          {num}
          <small>{unit}</small>
        </span>
        <span className="v2-grow" />
        <span className="v2-now-tools">
        {fixed && (
          <button className="v2-btn" onClick={() => setFixed(null)}>
            {at == null ? "Back to live" : "Back to the moment"}
          </button>
        )}
        <Segments label="Period" options={SPANS} value={fixed ? null : String(span)} onChange={(v) => (setSpan(+v), setFixed(null))} />
        <button className="v2-btn" title={`Open ${fmtRange(from, to)} in History (or double-click the graph)`} onClick={() => onHistory(Math.round(from), Math.round(to))}>
          History
        </button>
        {children}
        </span>
      </div>
      {gone && r.value != null && (
        <Empty compact title="The finer readings of this moment are gone" action={{ label: "Show it in History", onClick: () => onHistory(Math.round(at! - 1_800_000), Math.round(Math.min(at! + 1_800_000, Date.now()))) }}>
          Readings every 2 seconds are kept for 15 minutes. History has every minute, and later every hour.
        </Empty>
      )}
      {!(gone && r.value != null) && list.map((c) => (
        <TimeChart
          key={c.title}
          title={c.title}
          sub={c.sub}
          hideTitle={list.length === 1}
          t={c.t}
          series={c.series}
          unit={c.unit}
          yMax={c.yMax}
          minTop={c.minTop}
          range={range}
          bounds={bounds}
          onRange={setFixed}
          cursor={cursor}
          onCursor={setCursor}
          onDoubleClick={(t) => onHistory(Math.round(t - 150_000), Math.round(Math.min(t + 150_000, s.nowMs)))}
          height={c.small ? 145 : list.length > 1 ? 215 : TALL}
          empty={r.value == null ? (at == null ? "Not available on this computer right now" : "Not recorded at this moment") : "No samples in this period yet"}
        />
      ))}
      {!gone && <Stats chart={main} range={range} />}
    </section>
  );
}

function Stats({ chart, range }: { chart: ReturnType<typeof charts>[number]; range: Range }) {
  const f = fmtUnit[chart.unit];
  return (
    <p className="v2-now-stats v2-dim">
      {chart.sub && chart.series.length === 1 && <span>{chart.title}, {chart.sub}</span>}
      {chart.series.map((x) => {
        let n = 0, sum = 0, max = 0;
        chart.t.forEach((t, i) => {
          const v = x.values[i];
          if (v == null || t < range[0] || t > range[1]) return;
          n++;
          sum += v;
          max = Math.max(max, v);
        });
        return (
          <span key={x.key}>
            {chart.series.length > 1 && `${x.name}: `}
            {n ? <>average <b>{f(sum / n)}</b>, highest <b>{f(max)}</b></> : "nothing recorded"}
          </span>
        );
      })}
    </p>
  );
}

const Dials = memo(function Dials({ list, selected, onPick }: { list: Resource[]; selected: string; onPick: (id: string) => void }) {
  const refs = useRef(new Map<string, HTMLButtonElement>());
  const key = (e: KeyboardEvent) => {
    const i = list.findIndex((r) => r.id === selected);
    const n = { ArrowRight: i + 1, ArrowDown: i + 1, ArrowLeft: i - 1, ArrowUp: i - 1, Home: 0, End: list.length - 1 }[e.key];
    if (n === undefined) return;
    e.preventDefault();
    const id = list[(n + list.length) % list.length].id;
    onPick(id);
    refs.current.get(id)?.focus();
  };
  return (
    <div className="v2-gauges" role="group" aria-label="Resources: arrow keys or digits switch the graph">
      {list.map((r, i) => {
        const [num, unit] = r.value == null ? [null, ""] : split(r.value);
        return (
          <Gauge
            key={r.id}
            ref={(el: HTMLButtonElement | null) => void (el ? refs.current.set(r.id, el) : refs.current.delete(r.id))}
            name={r.name}
            value={num}
            unit={unit}
            frac={r.frac}
            sub={r.sub}
            title={`${r.arc}.${i < 9 ? ` Key ${i + 1}` : ""}`}
            shortcut={i < 9 ? String(i + 1) : undefined}
            selected={r.id === selected}
            tabIndex={r.id === selected ? 0 : -1}
            onClick={() => onPick(r.id)}
            onKeyDown={key}
          />
        );
      })}
    </div>
  );
});

const STATE = { degraded: "incomplete", off: "off", unavailable: "not available", ok: "" };
export function Health({ list }: { list: CollectorHealth[] }) {
  const [all, setAll] = useState(false);
  // "off" is the user's own choice, not a fault
  const bad = list.filter((c) => c.state !== "ok" && c.state !== "off").sort((a, b) => +(b.state === "unavailable") - +(a.state === "unavailable"));
  if (!bad.length) return null;
  const shown = all ? bad : bad.slice(0, 2);
  return (
    <div className="v2-warnline" role="status">
      {shown.map((c) => (
        <span key={c.id}>
          <b>
            {c.name}: {STATE[c.state]}.
          </b>{" "}
          {c.error} {c.fix && <span className="v2-dim">{c.fix}</span>}
        </span>
      ))}
      {bad.length > 2 && (
        <button className="v2-link" onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `${bad.length - 2} more`}
        </button>
      )}
    </div>
  );
}
