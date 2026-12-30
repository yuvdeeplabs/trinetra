// A line or area chart over time. Null values and pauses are gaps, never zero. Wheel zooms around
// the pointer, drag selects a period, Shift+drag or Shift+wheel pans. The canvas is redrawn only
// when data, range, size or theme change; the crosshair is a separate layer. Lengths are in units
// of the design: a twentieth of the text size.
import { memo, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type PointerEvent } from "react";
import { drawChart, makeScale, nearest, typicalGap, type Range, type Series } from "./chart";
import { fmtDateTime, fmtRange, fmtTime, fmtUnit, type Unit } from "./fmt";

export interface TimeChartProps {
  /** what the chart shows; also its accessible name */
  title: string;
  /** small text after the title, e.g. "% of all cores" */
  sub?: string;
  hideTitle?: boolean;
  /** sample times in ms, ascending, shared by all series */
  t: number[];
  series: Series[];
  unit: Unit;
  /** the visible period */
  range: Range;
  /** zoomed or panned to this period; null: back to the caller's default period */
  onRange?: (range: Range | null) => void;
  /** dragging selects this period; without it a drag zooms through onRange */
  onSelect?: (from: number, to: number) => void;
  onDoubleClick?: (t: number) => void;
  /** a click, or Enter at the crosshair */
  onPick?: (t: number) => void;
  /** a moment that stays marked: the one being replayed */
  mark?: number | null;
  /** crosshair time shared by several charts; leave both out for a private one */
  cursor?: number | null;
  onCursor?: (t: number | null) => void;
  /** fixed top of the axis (100 for %, the size of the memory); omit to fit the data */
  yMax?: number | null;
  /** the axis reaches at least this when it fits the data */
  minTop?: number;
  /** samples further apart than this are not joined; default: three typical periods */
  gapMs?: number;
  /** shortest period one can zoom to */
  minSpanMs?: number;
  /** furthest period one can zoom or pan to */
  bounds?: Range;
  height?: number;
  /** shown over the plot when no sample is in the period */
  empty?: string;
}

/** For measurements: how often a chart was redrawn and how long the last one took */
export const chartStats = { draws: 0, lastMs: 0, maxMs: 0 };

let theme = 0;
const themeSubs = new Set<() => void>();
let watching = false;
function onTheme(f: () => void) {
  if (!watching) {
    watching = true;
    const bump = () => {
      theme++;
      themeSubs.forEach((g) => g());
    };
    new MutationObserver(bump).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "class", "style"] });
    matchMedia("(prefers-contrast: more)").addEventListener("change", bump);
  }
  themeSubs.add(f);
  return () => void themeSubs.delete(f);
}
const cssColor = (st: CSSStyleDeclaration, c: string) => (c.startsWith("var(") ? st.getPropertyValue(c.slice(4, -1)).trim() || "#888" : c);

function TimeChartImpl(p: TimeChartProps) {
  const { t, series, unit, range, onRange, yMax, minTop, minSpanMs = 10_000 } = p;
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const help = useId();
  const [{ w, h: height, em }, setSize] = useState({ w: 0, h: 0, em: 20 });
  const [own, setOwn] = useState<number | null>(null);
  const [drag, setDrag] = useState<{ x0: number; x: number; pan: Range | null } | null>(null);
  const [keys, setKeys] = useState(false);
  const [fonts, setFonts] = useState(false);
  const themeTick = useSyncExternalStore(onTheme, () => theme);
  const cursor = p.cursor !== undefined ? p.cursor : own;
  const setCursor = p.onCursor ?? setOwn;
  const fmt = fmtUnit[unit];

  useLayoutEffect(() => {
    const el = box.current!;
    // the height is in em, so a change of the text size is a change of the box
    const look = () => setSize({ w: el.clientWidth, h: el.clientHeight, em: parseFloat(getComputedStyle(el).fontSize) || 20 });
    look();
    const ro = new ResizeObserver(look);
    ro.observe(el);
    let on = true;
    document.fonts?.ready.then(() => on && setFonts(true));
    return () => {
      on = false;
      ro.disconnect();
    };
  }, []);

  const gap = useMemo(() => p.gapMs ?? typicalGap(t), [p.gapMs, t]);
  const [from, to] = range;
  const scale = useMemo(() => makeScale(w, height, em, t, series, [from, to], unit, yMax, minTop), [w, height, em, t, series, from, to, unit, yMax, minTop]);
  const PAD = scale.pad;
  // the stamp is centred on the moment, and kept inside the chart
  const stamp = p.mark != null && p.mark >= from && p.mark <= to ? Math.min(scale.x(p.mark), w - em * (to - from < 1_800_000 ? 2.6 : 1.9)) : undefined;

  useLayoutEffect(() => {
    const cv = canvas.current!;
    if (!w) return;
    const t0 = performance.now();
    const dpr = window.devicePixelRatio || 1;
    const W = Math.round(w * dpr), H = Math.round(height * dpr);
    if (cv.width !== W) cv.width = W;
    if (cv.height !== H) cv.height = H;
    const st = getComputedStyle(cv);
    drawChart(cv.getContext("2d")!, dpr, scale, t, series, gap, {
      stamp,
      text: cssColor(st, "var(--v2-text)"),
      axis: cssColor(st, "var(--v2-axis)"),
      grid: cssColor(st, "var(--v2-dots)"),
      font: `500 ${Math.max(11, em * 0.88).toFixed(1)}px ${st.fontFamily}`,
      colors: series.map((s) => cssColor(st, s.color)),
    });
    chartStats.draws++;
    chartStats.lastMs = performance.now() - t0;
    chartStats.maxMs = Math.max(chartStats.maxMs, chartStats.lastMs);
  }, [scale, w, height, t, series, gap, stamp, themeTick, fonts]);

  const clampRange = ([a, b]: Range): Range => {
    const bd = p.bounds;
    if (!bd) return [a, b];
    const span = Math.min(b - a, bd[1] - bd[0]);
    const s = Math.min(Math.max(a, bd[0]), bd[1] - span);
    return [s, s + span];
  };
  /** false when nothing changed: the wheel then scrolls the page */
  const zoom = (f: number, at: number): boolean => {
    if (!onRange) return false;
    const span = to - from;
    const next = Math.min(Math.max(span * f, minSpanMs), p.bounds ? p.bounds[1] - p.bounds[0] : Infinity);
    if (Math.abs(next - span) < 1) return false;
    const a = at - ((at - from) / span) * next;
    onRange(clampRange([a, a + next]));
    return true;
  };
  const pan = (by: number): boolean => {
    if (!onRange) return false;
    const r = clampRange([from + by, to + by]);
    if (Math.abs(r[0] - from) < 1) return false;
    onRange(r);
    return true;
  };
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e) => {
    if (e.ctrlKey) return;
    const x = e.clientX - box.current!.getBoundingClientRect().left;
    const d = e.deltaY || e.deltaX;
    const px = d * (e.deltaMode === 1 ? 30 : 1);
    const sideways = e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY);
    if (sideways ? pan((px / 600) * (to - from)) : zoom(Math.exp(px / 500), scale.time(Math.min(Math.max(x, PAD.l), w - PAD.r)))) e.preventDefault();
  };
  useEffect(() => {
    const el = box.current!;
    const on = (e: WheelEvent) => wheel.current(e);
    el.addEventListener("wheel", on, { passive: false });
    return () => el.removeEventListener("wheel", on);
  }, []);

  const xOf = (e: PointerEvent) => Math.min(Math.max(e.clientX - box.current!.getBoundingClientRect().left, PAD.l), w - PAD.r);
  const snap = (v: number) => {
    const i = nearest(t, v, gap);
    return i < 0 ? v : t[i];
  };
  const canDrag = !!(p.onSelect || onRange);
  const onMove = (e: PointerEvent) => {
    const x = xOf(e);
    if (!drag) return setCursor(snap(scale.time(x)));
    setDrag({ ...drag, x });
    if (drag.pan) {
      const by = ((drag.x0 - x) / (w - PAD.l - PAD.r)) * (drag.pan[1] - drag.pan[0]);
      onRange?.(clampRange([drag.pan[0] + by, drag.pan[1] + by]));
    } else setCursor(snap(scale.time(x)));
  };
  const onUp = () => {
    if (drag && !drag.pan && Math.abs(drag.x - drag.x0) > 5) {
      const [a, b] = [scale.time(Math.min(drag.x0, drag.x)), scale.time(Math.max(drag.x0, drag.x))];
      if (p.onSelect) p.onSelect(a, b);
      else if (b - a >= minSpanMs) onRange?.([a, b]);
      else onRange?.(clampRange([(a + b - minSpanMs) / 2, (a + b + minSpanMs) / 2]));
    } else if (drag && !drag.pan) p.onPick?.(snap(scale.time(drag.x)));
    setDrag(null);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const at = cursor != null && cursor >= from && cursor <= to ? cursor : null;
    const dir = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
    let used = true;
    if (dir && e.shiftKey) pan(dir * (to - from) * 0.15);
    else if (dir) {
      let next = at == null ? (dir < 0 ? to : from) : at + (dir * (to - from)) / Math.max(40, Math.min(240, (to - from) / Math.max(1, Number.isFinite(gap) ? gap / 3 : 1)));
      const i = nearest(t, next, gap);
      if (i >= 0) next = t[i] === at && t[i + dir] != null ? t[i + dir] : t[i];
      setCursor(Math.min(Math.max(next, from), to));
    } else if (e.key === "+" || e.key === "=") zoom(0.6, at ?? (from + to) / 2);
    else if (e.key === "-" || e.key === "_") zoom(1 / 0.6, at ?? (from + to) / 2);
    else if (e.key === "0" && onRange) onRange(null);
    else if (e.key === "Home") setCursor(snap(from));
    else if (e.key === "End") setCursor(snap(to));
    else if (e.key === "Enter" && p.onDoubleClick) p.onDoubleClick(at ?? (from + to) / 2);
    else if (e.key === "Enter" && p.onPick && at != null) p.onPick(at);
    else if (e.key === "Escape" && (drag || at != null)) {
      setDrag(null);
      setCursor(null);
    } else used = false;
    if (used) {
      e.preventDefault();
      e.stopPropagation();
    }
  };

  const inView = cursor != null && w > 0 && cursor >= from && cursor <= to;
  const idx = inView ? nearest(t, cursor, gap) : -1;
  const cx = inView ? scale.x(cursor) : 0;
  const has = useMemo(() => t.some((x, i) => x >= from && x <= to && series.some((s) => s.values[i] != null)), [t, series, from, to]);
  const selecting = drag && !drag.pan && Math.abs(drag.x - drag.x0) > 5;

  return (
    <figure className="v2-chart">
      {(!p.hideTitle || series.length > 1) && (
        <figcaption className="v2-chart-head">
          {!p.hideTitle && <b>{p.title}</b>}
          {!p.hideTitle && p.sub && <span className="v2-dim">{p.sub}</span>}
          {series.length > 1 && (
            <span className="v2-legend">
              {series.map((s) => (
                <span key={s.key}>
                  <i style={{ background: s.color }} aria-hidden="true" />
                  {s.name}
                </span>
              ))}
            </span>
          )}
        </figcaption>
      )}
      <div
        ref={box}
        className="v2-plot"
        style={{ height: `${(p.height ?? 200) / 20}em`, cursor: drag?.pan ? "grabbing" : "crosshair", touchAction: "pan-y" }}
        role="group"
        aria-roledescription="chart"
        aria-label={`${p.title}, ${fmtRange(from, to)}`}
        aria-describedby={help}
        tabIndex={0}
        onKeyDown={onKey}
        onFocus={(e) => setKeys(e.currentTarget.matches(":focus-visible"))}
        onBlur={() => setKeys(false)}
        onPointerMove={onMove}
        onPointerLeave={() => !drag && setCursor(null)}
        onPointerDown={(e) => {
          if (e.button !== 0 || !canDrag) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          const x = xOf(e);
          setDrag({ x0: x, x, pan: e.shiftKey && onRange ? [from, to] : null });
        }}
        onPointerUp={onUp}
        onPointerCancel={() => setDrag(null)}
        onDoubleClick={(e) => p.onDoubleClick?.(scale.time(e.clientX - box.current!.getBoundingClientRect().left))}
      >
        <canvas ref={canvas} style={{ width: "100%", height: "100%" }} aria-hidden="true" />
        {!has && w > 0 && <div className="v2-plot-empty">{p.empty ?? "Nothing recorded in this period"}</div>}
        {selecting && (
          <div className="v2-select" style={{ left: Math.min(drag.x0, drag.x), width: Math.abs(drag.x - drag.x0), top: PAD.t, bottom: PAD.b }}>
            <span>{fmtRange(scale.time(Math.min(drag.x0, drag.x)), scale.time(Math.max(drag.x0, drag.x)))}</span>
          </div>
        )}
        {p.mark != null && w > 0 && p.mark >= from && p.mark <= to && (
          <div className="v2-mark" style={{ left: scale.x(p.mark), top: PAD.t, bottom: PAD.b }}>
            <span style={{ left: stamp! - scale.x(p.mark) }}>{fmtTime(p.mark, to - from < 1_800_000)}</span>
          </div>
        )}
        {inView && !drag?.pan && (
          <>
            <div className="v2-cross" style={{ left: cx, top: PAD.t, bottom: PAD.b }} />
            {idx >= 0 && series.map((s) => s.values[idx] != null && <i key={s.key} className="v2-dot" style={{ left: scale.x(t[idx]), top: scale.y(s.values[idx]!), background: s.color }} />)}
            {!selecting && (
              <div className="v2-tip" style={cx > w / 2 ? { right: w - cx + em * 0.6 } : { left: cx + em * 0.6 }}>
                <span className="v2-dim">{fmtDateTime(cursor, to - from < 2 * 3_600_000)}</span>
                {series.map((s) => (
                  <span key={s.key} className="v2-tip-row">
                    {series.length > 1 && <i style={{ background: s.color }} />}
                    {series.length > 1 && <span>{s.name}</span>}
                    <b>{idx >= 0 && s.values[idx] != null ? fmt(s.values[idx]) : "No data"}</b>
                  </span>
                ))}
              </div>
            )}
          </>
        )}
        <span id={help} className="v2-sr">
          Arrow keys move the crosshair, Shift and arrows pan, plus and minus zoom, 0 resets.{p.onPick && " Enter replays the moment at the crosshair."}
        </span>
        {keys && inView && (
          <span className="v2-sr" aria-live="polite">
            {fmtDateTime(cursor, true)}: {series.map((s) => `${s.name} ${idx >= 0 && s.values[idx] != null ? fmt(s.values[idx]) : "no data"}`).join(", ")}
          </span>
        )}
      </div>
    </figure>
  );
}
export const TimeChart = memo(TimeChartImpl);
