// Time Replay on its own, for views that draw no traffic chart: the same moment, period and keys
// as on Now.
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useFocus } from "../../focus";
import { fmtDateTime, fmtRange } from "../parts/fmt";
import { goLive, replayAt, setSpan, shift, spanOf, SPANS, useReplay } from "./replay";

export function ReplayBar() {
  const r = useReplay();
  const { focus, set } = useFocus();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const t = setInterval(() => document.visibilityState === "visible" && setNow(Date.now()), 5000);
    return () => clearInterval(t);
  }, []);
  const ms = spanOf(r.span).ms, to = r.end ?? now, from = to - ms;
  const step = Math.max(1000, Math.round(ms / 360 / 1000) * 1000);
  const drag = useRef(false);
  const choose = (t: number) => {
    const v = Math.min(Math.max(t, from), to);
    if (r.end == null && v > to - ms / 200) goLive();
    else replayAt(v, step);
  };
  const time = (e: PointerEvent) => {
    const b = e.currentTarget.getBoundingClientRect();
    return from + Math.min(1, Math.max(0, (e.clientX - b.left) / b.width)) * ms;
  };
  const key = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const cur = r.at ?? to, by = (e.shiftKey ? 10 : 1) * step;
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
      if (cur - by < from) shift(-0.5);
      replayAt(cur - by, step);
    } else if (e.key === "ArrowRight" || e.key === "ArrowUp") {
      if (r.at == null) return;
      if (cur + by >= Date.now()) goLive();
      else replayAt(cur + by, step);
    } else if (e.key === "Home") choose(from);
    else if (e.key === "End" || (e.key === "Escape" && r.at != null)) goLive();
    else if (e.key === "PageUp") shift(-1);
    else if (e.key === "PageDown") shift(1);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const place = r.at == null ? 1 : Math.min(1, Math.max(0, (r.at - from) / ms));
  return (
    <div className="dk-replaybar" role="region" aria-label="Time Replay">
      {r.at == null && focus.range ? (
        <button className="dk-live past" onClick={() => set({ range: null })} title="A period selected in another view. Click for live">
          {fmtRange(focus.range.from, focus.range.to)}
        </button>
      ) : r.at == null ? (
        <span className="dk-live">Live</span>
      ) : (
        <button className="dk-live past" onClick={goLive} title="Back to live (End or Escape)">
          {fmtDateTime(r.at, true)}
        </button>
      )}
      <span className="dk-shift">
        <button onClick={() => shift(-1)} aria-label="Earlier period" title="Earlier period (Page Up)">
          ‹
        </button>
        <button onClick={() => shift(1)} disabled={r.end == null} aria-label="Later period" title="Later period (Page Down)">
          ›
        </button>
      </span>
      <div
        className="dk-track"
        role="slider"
        tabIndex={0}
        aria-label={`Time Replay, ${fmtRange(from, to)}`}
        aria-valuemin={Math.round(from)}
        aria-valuemax={Math.round(to)}
        aria-valuenow={Math.round(r.at ?? to)}
        aria-valuetext={r.at == null ? "Live" : fmtDateTime(r.at, true)}
        title={fmtRange(from, to)}
        onKeyDown={key}
        onPointerDown={(e) => {
          if (e.button) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = true;
          choose(time(e));
        }}
        onPointerMove={(e) => drag.current && choose(time(e))}
        onPointerUp={() => (drag.current = false)}
        onPointerCancel={() => (drag.current = false)}
      >
        <i className="dk-ticks" />
        <i className="dk-thumb" style={{ left: `${place * 100}%` }} />
      </div>
      <div className="dk-spans" role="radiogroup" aria-label="Period of the slider">
        {SPANS.map((x) => (
          <button key={x.id} role="radio" aria-checked={x.id === r.span} onClick={() => setSpan(x.id)}>
            {x.id}
          </button>
        ))}
      </div>
    </div>
  );
}
