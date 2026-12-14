// Compact desktop widget (the "widget" window, index.html#/widget, AI builds). Always on top,
// draggable anywhere, see-through background at the chosen opacity. Updates at the chosen period;
// stops while hidden. Settings live in Now › Customize.
import { useLayoutEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openMain, setWidget } from "../glance/platform";
import { fitLiveWindow } from "./api";
import { readings } from "./metrics";
import { usePrefs } from "./prefs";
import { useLive } from "./useLive";
import { isLit, useConditions } from "./Instruments";
import "./live.css";

function Spark({ points, now, span, color, max }: { points: [number, number | null][]; now: number; span: number; color: string; max?: number }) {
  const W = 100;
  const H = 22;
  const t0 = now - span;
  const pts = points.filter((p) => p[0] >= t0 && p[1] !== null) as [number, number][];
  if (pts.length < 2) return <span className="spark empty" />;
  const top = max ?? Math.max(1, ...pts.map((p) => p[1]));
  const d = pts.map(([t, v], k) => `${k ? "L" : "M"}${(((t - t0) / span) * W).toFixed(1)},${(H - (Math.min(v, top) / top) * (H - 2) - 1).toFixed(1)}`).join("");
  return (
    <svg className="spark" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" aria-hidden="true">
      <path d={d} fill="none" stroke={color} strokeWidth="1.5" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

export default function Widget() {
  const [prefs] = usePrefs();
  const p = prefs.widget;
  const s = useLive(p.refreshMs, p.historyMs);
  const rows = readings(s, p.metrics);
  const conditions = useConditions(s);
  const lit = conditions.filter(isLit);
  const root = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const r = root.current?.getBoundingClientRect();
    if (r) fitLiveWindow(Math.ceil(r.width), Math.ceil(r.height));
  });
  const now = s.live?.nowMs ?? Date.now();
  return (
    <div
      ref={root}
      className="lwidget"
      data-tauri-drag-region
      style={{ ["--scale" as string]: p.scale, background: `rgba(12, 17, 28, ${p.opacity})` }}
      onDoubleClick={() => openMain("now")}
    >
      <div className="lwidget-tools">
        <button type="button" aria-label="Open Trinetra" title="Open Trinetra" onClick={() => openMain("now")}>
          <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M3 13L13 3M6 3h7v7" /></svg>
        </button>
        <button type="button" aria-label="Close widget" title="Close widget" onClick={() => setWidget(false).then((ok) => ok || invoke("plugin:window|close"))}>
          <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
        </button>
      </div>
      {s.live && p.lamps !== false && (
        <div className="wlamps" role="status" data-tauri-drag-region>
          {lit.length === 0 ? (
            <span className="wlamp normal" data-tauri-drag-region>● normal</span>
          ) : (
            lit.map((c) => (
              <span key={c.id} className={`wlamp ${c.state}`} title={c.why} data-tauri-drag-region>
                <b>{c.word}</b> <span>{c.why}</span>
              </span>
            ))
          )}
        </div>
      )}
      {!s.live && <p className="lwidget-wait">{s.error ? "Not updating" : "Reading…"}</p>}
      {rows.map((r) => (
        <div key={r.key} className={`wrow${r.warn ? ` warn-${r.warn}` : ""}`} data-tauri-drag-region>
          <span className="wlabel" data-tauri-drag-region>{r.label}</span>
          <span className="wvalue num" data-tauri-drag-region>
            {r.value}
            <small>{r.unit}</small>
            {r.extra && <small className="wextra"> {r.extra}</small>}
            {r.warn && <em> {r.warn}</em>}
          </span>
          {r.series && p.historyMs > 0 && <Spark points={r.series} now={now} span={p.historyMs} color={r.color} max={r.max} />}
        </div>
      ))}
    </div>
  );
}
