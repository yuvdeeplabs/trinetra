// Settings of the live surfaces: landing screen, desktop widget, gaming overlay.
import { useEffect, useState } from "react";
import { setWidget } from "../glance/platform";
import { glanceWindows, setOverlay, setOverlayCorner, type GlanceWindows } from "./api";
import { spanLabel } from "./Chart";
import { METRICS, usePrefs, type Landing, type Metric, type SurfacePrefs } from "./prefs";

function MetricPicker({ value, onChange }: { value: Metric[]; onChange: (m: Metric[]) => void }) {
  return (
    <fieldset className="metric-pick">
      <legend>Show</legend>
      {METRICS.map((m) => (
        <label key={m.id} className="check">
          <input
            type="checkbox"
            checked={value.includes(m.id)}
            onChange={(e) => onChange(e.target.checked ? METRICS.map((x) => x.id).filter((id) => id === m.id || value.includes(id)) : value.filter((x) => x !== m.id))}
          />
          {m.label}
        </label>
      ))}
    </fieldset>
  );
}

function Choice<T extends string | number>({ label, value, options, onChange }: { label: string; value: T; options: [T, string][]; onChange: (v: T) => void }) {
  return (
    <div className="choice" role="radiogroup" aria-label={label}>
      <span className="choice-label">{label}</span>
      {options.map(([v, l]) => (
        <button key={String(v)} type="button" role="radio" aria-checked={v === value} className="seg" onClick={() => onChange(v)}>
          {l}
        </button>
      ))}
    </div>
  );
}

function SurfaceControls({ p, set, history }: { p: SurfacePrefs; set: (patch: Partial<SurfacePrefs>) => void; history: boolean }) {
  return (
    <>
      <MetricPicker value={p.metrics} onChange={(metrics) => set({ metrics })} />
      <Choice label="Refresh" value={p.refreshMs} options={[[1000, "1 s"], [2000, "2 s"], [5000, "5 s"]]} onChange={(refreshMs) => set({ refreshMs })} />
      {history && <Choice label="History" value={p.historyMs} options={[[30_000, "30 s"], [60_000, "1 min"], [300_000, "5 min"]]} onChange={(historyMs) => set({ historyMs })} />}
      <Choice label="Size" value={p.scale} options={[[0.85, "Small"], [1, "Medium"], [1.25, "Large"]]} onChange={(scale) => set({ scale })} />
      <label className="field range">
        Background opacity <span className="num">{Math.round(p.opacity * 100)} %</span>
        <input type="range" min={0} max={1} step={0.05} value={p.opacity} onChange={(e) => set({ opacity: Number(e.target.value) })} />
      </label>
    </>
  );
}

export default function Customize({ onClose }: { onClose: () => void }) {
  const [prefs, update] = usePrefs();
  const [win, setWin] = useState<GlanceWindows | null>(null);
  const refresh = () => glanceWindows().then(setWin).catch(() => {});
  useEffect(() => {
    refresh();
  }, []);
  return (
    <aside className="customize" aria-label="Customize live views">
      <header>
        <h2>Customize</h2>
        <button type="button" className="link" onClick={onClose}>
          Close
        </button>
      </header>
      <section>
        <h3>Start Trinetra on</h3>
        <Choice<Landing> label="Start on" value={prefs.landing} options={[["now", "Now"], ["pulse", "Pulse"], ["metro", "Metro"]]} onChange={(landing) => update((p) => ({ ...p, landing }))} />
        <Choice label="This page’s history" value={prefs.now.historyMs} options={[[60_000, "1 min"], [120_000, "2 min"], [300_000, "5 min"], [900_000, "15 min"]]} onChange={(historyMs) => update((p) => ({ ...p, now: { ...p.now, historyMs } }))} />
      </section>
      <section>
        <header className="sec-head">
          <h3>Desktop widget</h3>
          <label className="check toggle">
            <input type="checkbox" checked={!!win?.widget} onChange={(e) => setWidget(e.target.checked).then(refresh)} />
            Show
          </label>
        </header>
        <p className="subtle">A small always-on-top panel. Drag it anywhere; it remembers where.</p>
        <SurfaceControls p={prefs.widget} set={(patch) => update((p) => ({ ...p, widget: { ...p.widget, ...patch } }))} history />
      </section>
      {win?.liveWindows && (
        <section>
          <header className="sec-head">
            <h3>Gaming overlay</h3>
            <label className="check toggle">
              <input type="checkbox" checked={!!win?.overlay} onChange={(e) => setOverlay(e.target.checked).then(refresh, refresh)} />
              Show
            </label>
          </header>
          <p className="subtle">
            Transparent and click-through: the mouse goes to the game underneath. It is a separate window; nothing is injected into
            games. Games in exclusive full screen draw over it: use borderless or windowed mode.
          </p>
          <Choice
            label="Corner"
            value={win.overlayCorner}
            options={[["top-left", "Top left"], ["top-right", "Top right"], ["bottom-left", "Bottom left"], ["bottom-right", "Bottom right"]]}
            onChange={(c) => setOverlayCorner(c).then(refresh)}
          />
          <Choice label="Layout" value={prefs.overlay.horizontal ? "row" : "column"} options={[["column", "Column"], ["row", "Row"]]} onChange={(v) => update((p) => ({ ...p, overlay: { ...p.overlay, horizontal: v === "row" } }))} />
          <SurfaceControls p={prefs.overlay} set={(patch) => update((p) => ({ ...p, overlay: { ...p.overlay, ...patch } }))} history={false} />
        </section>
      )}
      <p className="subtle small">History shown is up to {spanLabel(15 * 60_000)} of in-memory samples; Pulse keeps 14 days per minute.</p>
    </aside>
  );
}
