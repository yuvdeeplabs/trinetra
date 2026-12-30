// Network activity: received above the line, sent below it on the same scale, and Time Replay:
// a point of the chart, the slider or the keyboard chooses the moment every page shows.
import { memo, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { useLivePoll } from "../../glance/live";
import { acctReport } from "../../history/acctApi";
import type { AppRow, TrafficSeries } from "../api";
import { fmtDate, fmtDateTime, fmtRange, fmtTime } from "../parts/fmt";
import { timeTicks } from "../parts/chart";
import { useTraffic } from "./data";
import { useCanvas } from "./Instruments";
import { SPANS, goLive, replayAt, setSpan, shift, useReplay } from "./replay";
import { bits, fmtBits } from "./units";

const NICE = [1, 2, 2.5, 5, 10];
/** Steps of the axis: five up and three down; more down when sending needs it */
export function mirrorScale(maxIn: number, maxOut: number): { step: number; up: number; down: number } {
  const need = Math.max(maxIn / 5, maxOut / 5, 12_500 / 5);
  const bitsStep = need * 8, mag = 10 ** Math.floor(Math.log10(bitsStep));
  const step = ((NICE.find((n) => n * mag >= bitsStep * 0.999) ?? 10) * mag) / 8;
  const down = Math.max(3, Math.ceil(maxOut / step - 1e-9));
  return { step, up: Math.max(down > 3 ? 3 : 5, Math.ceil(maxIn / step - 1e-9)), down };
}
const axisLabel = (bytes: number, top: number) => {
  const [, unit] = bits(top);
  const k = unit === "Gbps" ? 1e9 : unit === "kbps" ? 1e3 : 1e6;
  return `${+((bytes * 8) / k).toFixed(2)} ${unit || "Mbps"}`;
};

// in units of the design: the plot inside the panel
const L = 109, T = 17, B = 40, RIGHT = 16;

/** `em`: width of the plot in letters. A step that began just before the period is still named */
const axisTicks = ([a, b]: [number, number], em: number) => timeTicks([a - (b - a) * 0.012, b], Math.max(2, Math.min(12.3, em / 4.6)));

const Plot = memo(function Plot({ s, range, scale, skip }: { skip: string; s: TrafficSeries | null; range: [number, number]; scale: ReturnType<typeof mirrorScale> }) {
  const ref = useCanvas(
    (c, w, h, u) => {
      const css = getComputedStyle(document.documentElement);
      const ink = (n: string) => css.getPropertyValue(n).trim();
      const x0 = L * u, x1 = w - RIGHT * u, y0 = T * u, y1 = h - B * u;
      const rows = scale.up + scale.down, unit = (y1 - y0 - 6 * u) / rows, zero = y0 + unit * scale.up;
      const x = (t: number) => x0 + ((t - range[0]) / (range[1] - range[0])) * (x1 - x0);
      const size = Math.max(11, 19.5 * u);
      c.font = `500 ${size}px Barlow, "Segoe UI", sans-serif`;
      c.textBaseline = "middle";
      const ticks = axisTicks(range, (x1 - x0) / size);
      // grid
      c.strokeStyle = "rgba(43, 225, 180, 0.8)";
      c.lineWidth = Math.max(1, u);
      c.setLineDash([Math.max(1, 2 * u), Math.max(2, 4 * u)]);
      c.beginPath();
      for (let i = 0; i <= rows; i++) {
        const y = Math.round(y0 + i * unit) + 0.5;
        c.moveTo(x0, y);
        c.lineTo(x1, y);
      }
      for (const k of ticks) {
        const at = Math.round(Math.max(x0, x(k.t))) + 0.5;
        if (at - x0 < 4 * u) continue;
        c.moveTo(at, y0);
        c.lineTo(at, y1);
      }
      c.stroke();
      c.setLineDash([]);
      // bars
      if (s) {
        c.save();
        c.beginPath();
        c.rect(x0, y0, x1 - x0, y1 - y0);
        c.clip();
        const up = c.createLinearGradient(0, y0, 0, zero);
        up.addColorStop(0, "#12fbc8");
        up.addColorStop(1, "#0af0b4");
        const dpr = window.devicePixelRatio || 1;
        const snap = (v: number) => Math.round(v * dpr) / dpr;
        const px = 1 / dpr;
        s.bins.forEach((b, i) => {
          if (!b) return;
          const a = snap(x(s.startMs + i * s.stepMs)), z = snap(x(s.startMs + (i + 1) * s.stepMs));
          const bw = Math.max(px, z - a - (z - a > 3 ? Math.max(px, 0.9 * u) : 0));
          const hi = (b[0] / scale.step) * unit, lo = (b[1] / scale.step) * unit;
          c.fillStyle = up;
          if (b[0] > 0) c.fillRect(a, zero - Math.max(px, hi), bw, Math.max(px, hi));
          c.fillStyle = ink("--sun");
          if (b[1] > 0) c.fillRect(a, zero + px, bw, Math.max(px, lo));
        });
        c.restore();
      }
      // axes
      c.strokeStyle = "#dff5ec";
      c.lineWidth = Math.max(1, 1.6 * u);
      c.beginPath();
      c.moveTo(x0, y0);
      c.lineTo(x0, y1);
      c.lineTo(x1, y1);
      c.fillStyle = ink("--ivory");
      c.textAlign = "right";
      const every = unit < size * 1.02 ? 2 : 1;
      for (let i = 0; i <= rows; i++) {
        const y = Math.round(y0 + i * unit) + 0.5;
        c.moveTo(x0 - 7 * u, y);
        c.lineTo(x0, y);
        if ((i - scale.up) % every === 0) c.fillText(axisLabel(Math.abs(scale.up - i) * scale.step, scale.up * scale.step), x0 - 17 * u, y, x0 - 19 * u); // "12.5 Mbps" is squeezed, not cut
      }
      c.textAlign = "center";
      for (const k of ticks) {
        const at = Math.round(Math.max(x0, x(k.t))) + 0.5, half = c.measureText(k.label).width / 2;
        c.moveTo(at, y1);
        c.lineTo(at, y1 + 6 * u);
        if (!skip.split("|").includes(String(k.t))) c.fillText(k.label, Math.min(Math.max(at, x0 + half - 8 * u), w - half - 1), y1 + 21 * u);
      }
      c.stroke();
      c.strokeStyle = "#0b1a18";
      c.lineWidth = px1();
      c.beginPath();
      c.moveTo(x0 + 1, zero);
      c.lineTo(x1, zero);
      c.stroke();
    },
    [s, range[0], range[1], scale, skip],
  );
  return <canvas ref={ref} className="dk-plot" aria-hidden="true" />;
});
const px1 = () => 1 / (window.devicePixelRatio || 1);

const DAY = 86_400_000;
function useInterfaces() {
  const { value } = useLivePoll(() => acctReport({ from: Math.floor((Date.now() - DAY) / 1000), to: Math.floor(Date.now() / 1000), granularity: "day", interface: null }), [], 300_000);
  return value?.interfaces.filter((i) => i.lastSeen * 1000 > Date.now() - 8 * DAY) ?? [];
}

export interface ActivityProps {
  /** programs at the moment replayed: the busiest is named at the cursor */
  apps: AppRow[];
  icon?: (id: string) => string | null;
  onApp?: (id: string) => void;
  /** the interface that is captured */
  monitored: string | null;
  paused?: boolean;
  onResume?: () => void;
  children?: ReactNode;
}

/** the larger of its two directions: the figure of the table */
const busiest = (a: AppRow) => Math.max(a.netInBps ?? 0, a.netOutBps ?? 0);

export function Activity({ apps, icon, onApp, monitored, paused, onResume }: ActivityProps) {
  const r = useReplay();
  const [iface, setIface] = useState<string | null>(null);
  const interfaces = useInterfaces();
  const { series: s, range, error } = useTraffic(iface);
  const [from, to] = range;
  const [hover, setHover] = useState<number | null>(null);
  const drag = useRef(false);
  const box = useRef<HTMLDivElement>(null);
  const max = useMemo(() => {
    let a = 0, b = 0;
    s?.bins.forEach((v) => v && ((a = Math.max(a, v[0])), (b = Math.max(b, v[1]))));
    return [a, b];
  }, [s]);
  const scale = useMemo(() => mirrorScale(max[0], max[1]), [max[0], max[1]]);
  const step = s?.stepMs ?? 1000;
  const empty = s && s.bins.every((b) => !b);
  const index = (t: number) => (s ? Math.floor((t - s.startMs) / s.stepMs) : -1);
  /** the middle of the step that holds `t` */
  const settle = (t: number) => (s ? s.startMs + (Math.min(Math.max(index(t), 0), s.bins.length - 1) + 0.5) * s.stepMs : t);
  const choose = (t: number) => {
    const v = Math.min(Math.max(t, from), to);
    // the newest step is the present
    if (r.end == null && v > to - Math.max(step, (to - from) / 200)) goLive();
    else replayAt(Math.min(settle(v), Date.now()), step);
  };
  const frac = (e: PointerEvent) => {
    const el = e.currentTarget as HTMLElement, b = el.getBoundingClientRect();
    return Math.min(1, Math.max(0, (e.clientX - b.left) / b.width));
  };
  const time = (e: PointerEvent) => from + frac(e) * (to - from);

  const shown = hover ?? r.at;
  const inside = shown != null && shown >= from && shown <= to;
  const place = inside ? (shown - from) / (to - from) : 1;
  const bin = inside && s ? (s.bins[index(shown)] ?? null) : null;
  const top = useMemo(() => (hover == null && r.at != null && !iface ? apps.reduce<AppRow | null>((m, a) => (busiest(a) > (m ? busiest(m) : 0) ? a : m), null) : null), [apps, hover, r.at, iface]);
  // where the received bar of the step ends, as a share of the plot's height
  const dot = bin ? (scale.up - Math.min(scale.up, bin[0] / scale.step)) / (scale.up + scale.down) : scale.up / (scale.up + scale.down);
  // words of the axis that the time stamp would touch
  const wide = box.current ? box.current.clientWidth / Math.max(11, box.current.clientHeight / 12) : 70;
  const skip = !inside ? "" : axisTicks([from, to], wide).filter((k) => Math.abs(k.t - shown) / (to - from) < (to - from > 2 * DAY ? 0.075 : 0.045)).map((k) => k.t).join("|");
  const seconds = to - from <= 600_000;
  const long = to - from > 2 * DAY;
  const stamp = shown == null ? "" : long ? `${fmtDate(shown)} ${fmtTime(shown)}` : fmtTime(shown, seconds);

  const key = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const cur = r.at ?? to, big = e.shiftKey ? 10 : 1;
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
      if (cur - big * step < from) shift(-0.5);
      choose(Math.max(cur - big * step, from));
    } else if (e.key === "ArrowRight" || e.key === "ArrowUp") {
      if (r.at == null) return;
      if (cur + big * step > to) goLive();
      else choose(cur + big * step);
    } else if (e.key === "Home") choose(from);
    else if (e.key === "End" || e.key === "Escape") {
      if (e.key === "Escape" && r.at == null) return;
      goLive();
    } else if (e.key === "PageUp") shift(-1);
    else if (e.key === "PageDown") shift(1);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  const thumb = r.at == null ? 1 : Math.min(1, Math.max(0, (r.at - from) / (to - from)));
  const name = monitored ?? "Monitored connection";
  const others = interfaces.filter((i) => i.name !== monitored && i.detail !== monitored);
  const sends = !!top && (top.netOutBps ?? 0) > (top.netInBps ?? 0);
  const [tipN, tipU] = top ? bits(busiest(top)) : ["", ""];
  return (
    <section className="dk-panel dk-activity" aria-label="Network activity">
      <header>
        <h2 className="dk-title">Network activity</h2>
        <i className="dk-sep" />
        {r.at == null ? (
          paused ? (
            <button className="dk-live off" onClick={onResume} title="Packet capture is paused. Click to resume">
              Paused · Resume
            </button>
          ) : (
            <span className="dk-live">Live</span>
          )
        ) : (
          <button className="dk-live past" onClick={goLive} title="Back to live (End or Escape)">
            Replay
          </button>
        )}
        <i className="dk-sep" />
        <span className="dk-select">
          <select value={iface ?? ""} onChange={(e) => setIface(e.target.value || null)} aria-label="Connection" title={iface ? "This connection's own counters, read every 15 seconds and stored in steps of 5 minutes" : "The connection whose packets are monitored"}>
            <option value="">{name}</option>
            {others.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name}
              </option>
            ))}
          </select>
        </span>
        {r.at != null && (
          <span className="dk-shift">
            <button onClick={() => shift(-1)} aria-label="Earlier period" title="Earlier period (Page Up)">
              ‹
            </button>
            <button onClick={() => shift(1)} aria-label="Later period" title="Later period (Page Down)">
              ›
            </button>
            <span className="dk-dim">{fmtRange(from, to)}</span>
          </span>
        )}
        <div className="dk-spans" role="radiogroup" aria-label="Period">
          {SPANS.map((x) => (
            <button key={x.id} role="radio" aria-checked={x.id === r.span} onClick={() => setSpan(x.id)}>
              {x.id}
            </button>
          ))}
        </div>
      </header>
      <div className="dk-chart">
        <Plot s={s} range={range} scale={scale} skip={skip} />
        {empty && <p className="dk-empty">Nothing was recorded in this period</p>}
        {error && !s && <p className="dk-empty">The traffic history can't be read: {error}</p>}
        <div
          ref={box}
          className="dk-hit"
          role="group"
          tabIndex={0}
          aria-label={`Traffic, ${fmtRange(from, to)}. ${bin ? `${fmtDateTime(shown, true)}: received ${fmtBits(bin[0])}, sent ${fmtBits(bin[1])}` : ""} Arrow keys choose a moment, End returns to live`}
          onKeyDown={key}
          onPointerDown={(e) => {
            if (e.button) return;
            e.currentTarget.setPointerCapture(e.pointerId);
            drag.current = true;
            setHover(null);
            choose(time(e));
          }}
          onPointerMove={(e) => (drag.current ? choose(time(e)) : setHover(time(e)))}
          onPointerUp={() => (drag.current = false)}
          onPointerCancel={() => (drag.current = false)}
          onPointerLeave={() => setHover(null)}
          onWheel={(e) => {
            const i = SPANS.findIndex((x) => x.id === r.span) + (e.deltaY > 0 ? 1 : -1);
            if (e.ctrlKey && SPANS[i]) setSpan(SPANS[i].id);
          }}
        >
          {inside && (
            <>
              <i className={hover != null ? "dk-line faint" : "dk-line"} style={{ left: `${place * 100}%` }} />
              {bin && <i className="dk-dot" style={{ left: `${place * 100}%`, top: `${dot * 100}%` }} />}
              <span className="dk-stamp" style={{ left: `${place * 100}%` }}>
                {stamp}
              </span>
              {bin && (
                <svg className={place > 0.72 ? "dk-lead left" : "dk-lead"} style={{ left: `${place * 100}%`, height: `max(0px, calc(${(dot * 100).toFixed(2)}% - 50 * var(--u)))` }} viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
                  <path d="M100 0 24 100" vectorEffect="non-scaling-stroke" />
                </svg>
              )}
              {!(empty && hover == null) && <div className={place > 0.72 ? "dk-tip left" : "dk-tip"} style={{ left: `${place * 100}%` }}>
                {top && bin ? (
                  <button onPointerDown={(e) => e.stopPropagation()} onClick={() => onApp?.(top.id)} title={`${sends ? "Sent" : "Received"} by the busiest program. Open ${top.name}`}>
                    {icon?.(top.id) && <img src={icon(top.id)!} alt="" />}
                    {top.name} · {sends && <b className="out">↑ </b>}{tipN} {tipU}
                  </button>
                ) : (
                  <span>
                    {bin ? (
                      <>
                        <b className="in">↓</b> {fmtBits(bin[0])} <b className="out">↑</b> {fmtBits(bin[1])}
                      </>
                    ) : (
                      "Not recorded"
                    )}
                  </span>
                )}
              </div>}
            </>
          )}
        </div>
      </div>
      <div className="dk-replay">
        <span id="dk-replay">Time Replay</span>
        <div
          className="dk-track"
          role="slider"
          tabIndex={0}
          aria-labelledby="dk-replay"
          aria-valuemin={Math.round(from)}
          aria-valuemax={Math.round(to)}
          aria-valuenow={Math.round(r.at ?? to)}
          aria-valuetext={r.at == null ? "Live" : fmtDateTime(r.at, true)}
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
          <i className="dk-thumb" style={{ left: `${thumb * 100}%` }} />
        </div>
      </div>
    </section>
  );
}
