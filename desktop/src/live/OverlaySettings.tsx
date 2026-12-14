// Gaming overlay settings (in Now › Customize): what it shows and in which order, how it looks,
// where it sits, its shortcut, and whether it steps aside while Trinetra is in front. A live
// preview over a bright, busy backdrop shows the result without the real overlay on screen.
import { useEffect, useState } from "react";
import { listMonitors, overlayOptions, placeOverlay, setOverlay, type GlanceWindows, type MonitorInfo } from "./api";
import { OverlayView } from "./Overlay";
import { OVERLAY_ITEMS, usePrefs, type OverlayLayout, type OverlayPrefs } from "./prefs";
import type { LiveState } from "./useLive";

const POSITIONS: [string, string][] = [
  ["top-left", "Top left"],
  ["top-center", "Top centre"],
  ["top-right", "Top right"],
  ["bottom-left", "Bottom left"],
  ["bottom-center", "Bottom centre"],
  ["bottom-right", "Bottom right"],
];
const SWATCHES = ["#f4f6fa", "#8cc4d4", "#eec27e", "#7fd8a4", "#b79cf2", "#ffffff"];

function Seg<T extends string | number>({ label, value, options, onChange }: { label: string; value: T; options: [T, string][]; onChange: (v: T) => void }) {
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

function Colour({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  return (
    <div className="choice colour" role="group" aria-label={label}>
      <span className="choice-label">{label}</span>
      {SWATCHES.map((c) => (
        <button key={c} type="button" className="swatch" aria-label={c} aria-pressed={value.toLowerCase() === c} style={{ background: c }} onClick={() => onChange(c)} />
      ))}
      <input type="color" value={value} onChange={(e) => onChange(e.target.value)} aria-label={`${label}: custom`} />
    </div>
  );
}

export default function OverlaySettings({ win, refresh, live }: { win: GlanceWindows; refresh: () => void; live?: LiveState }) {
  const [prefs, update] = usePrefs();
  const p = prefs.overlay;
  const set = (patch: Partial<OverlayPrefs>) => update((x) => ({ ...x, overlay: { ...x.overlay, ...patch } }));
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [hotkey, setHotkey] = useState(win.overlayHotkey);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    listMonitors().then(setMonitors).catch(() => {});
  }, []);
  const place = (corner: string, monitor: string | null, dx: number, dy: number) =>
    placeOverlay(corner, monitor, dx, dy)
      .then(() => setErr(null))
      .catch((e) => setErr(String(e)))
      .finally(refresh);
  const move = (k: number, d: number) => {
    const items = [...p.items];
    const j = k + d;
    if (j < 0 || j >= items.length) return;
    [items[k], items[j]] = [items[j], items[k]];
    set({ items });
  };
  const [dx, dy] = win.overlayOffset;

  return (
    <section className="overlay-settings">
      <header className="sec-head">
        <h3>Gaming overlay</h3>
        <label className="check toggle">
          <input type="checkbox" checked={win.overlay} onChange={(e) => setOverlay(e.target.checked).then(refresh, refresh)} />
          Show
        </label>
      </header>
      <p className="subtle">
        A thin readout above games: no panel, click-through, never takes focus. It is a separate window; nothing is injected into games. Games in
        exclusive full screen draw over it: use borderless or windowed mode.
      </p>
      {live?.live && (
        <div className="overlay-preview" aria-label="Preview">
          <OverlayView s={live} p={p} />
        </div>
      )}

      <Seg<OverlayLayout> label="Layout" value={p.layout} options={[["line", "One line"], ["stack", "Stack"], ["graph", "With traces"]]} onChange={(layout) => set({ layout })} />

      <fieldset className="order-pick">
        <legend>Readings, in order</legend>
        {p.items.map((it, k) => {
          const meta = OVERLAY_ITEMS.find((m) => m.id === it.id);
          return (
            <div key={it.id} className="order-row">
              <label className="check" title={meta?.hint}>
                <input type="checkbox" checked={it.on} onChange={(e) => set({ items: p.items.map((x) => (x.id === it.id ? { ...x, on: e.target.checked } : x)) })} />
                {meta?.label ?? it.id}
              </label>
              <span className="order-btns">
                <button type="button" aria-label={`Move ${meta?.label} earlier`} disabled={k === 0} onClick={() => move(k, -1)}>
                  ↑
                </button>
                <button type="button" aria-label={`Move ${meta?.label} later`} disabled={k === p.items.length - 1} onClick={() => move(k, 1)}>
                  ↓
                </button>
              </span>
            </div>
          );
        })}
      </fieldset>
      <Seg label="GPUs" value={p.gpus} options={[["all", "Each GPU"], ["busiest", "Busiest only"]]} onChange={(gpus) => set({ gpus })} />

      <label className="field range">
        Text size <span className="num">{p.fontPx} px</span>
        <input type="range" min={10} max={24} step={1} value={p.fontPx} onChange={(e) => set({ fontPx: Number(e.target.value) })} />
      </label>
      <Colour label="Values" value={p.valueColor} onChange={(valueColor) => set({ valueColor })} />
      <Colour label="Labels" value={p.labelColor} onChange={(labelColor) => set({ labelColor })} />
      <label className="check">
        <input type="checkbox" checked={p.shadow} onChange={(e) => set({ shadow: e.target.checked })} />
        Dark outline behind text (readable on bright scenes)
      </label>
      <Seg label="Backing" value={p.panel} options={[[0, "None"], [0.3, "Light"], [0.6, "Dark"]]} onChange={(panel) => set({ panel })} />
      <Seg label="Refresh" value={p.refreshMs} options={[[1000, "1 s"], [2000, "2 s"], [5000, "5 s"]]} onChange={(refreshMs) => set({ refreshMs })} />

      <div className="choice pos-grid" role="radiogroup" aria-label="Position">
        <span className="choice-label">Position</span>
        {POSITIONS.map(([v, l]) => (
          <button key={v} type="button" role="radio" aria-checked={win.overlayCorner === v} className="seg" onClick={() => place(v, win.overlayMonitor, dx, dy)}>
            {l}
          </button>
        ))}
      </div>
      {monitors.length > 1 && (
        <label className="field">
          Display
          <select value={win.overlayMonitor ?? ""} onChange={(e) => place(win.overlayCorner, e.target.value || null, dx, dy)}>
            <option value="">Primary display</option>
            {monitors.map((m) => (
              <option key={m.name} value={m.name}>
                {m.primary ? "Primary: " : ""}
                {m.width}×{m.height} ({m.name.replace(/^\\\\\.\\/, "")})
              </option>
            ))}
          </select>
        </label>
      )}
      <div className="offset-row">
        <label className="field">
          Inset across (px)
          <input type="number" min={0} max={2000} step={4} defaultValue={dx} onBlur={(e) => place(win.overlayCorner, win.overlayMonitor, Number(e.target.value) || 0, dy)} />
        </label>
        <label className="field">
          Inset down/up (px)
          <input type="number" min={0} max={2000} step={4} defaultValue={dy} onBlur={(e) => place(win.overlayCorner, win.overlayMonitor, dx, Number(e.target.value) || 0)} />
        </label>
      </div>

      <form
        className="field hotkey"
        onSubmit={(e) => {
          e.preventDefault();
          overlayOptions({ hotkey })
            .then(() => setErr(null))
            .catch((x) => setErr(String(x)))
            .finally(refresh);
        }}
      >
        <label htmlFor="ov-hotkey">Show/hide shortcut (works in any app)</label>
        <span className="hotkey-row">
          <input id="ov-hotkey" value={hotkey} onChange={(e) => setHotkey(e.target.value)} placeholder={win.defaultOverlayHotkey} spellCheck={false} />
          <button type="submit" className="lbutton">
            Apply
          </button>
        </span>
        <span className="subtle">
          {win.overlayHotkeyActive ? "Active." : win.overlayHotkey ? "Not registered." : "Off."} Empty turns it off. Default {win.defaultOverlayHotkey.replace("CommandOrControl", "Ctrl")}.
        </span>
      </form>
      <label className="check">
        <input type="checkbox" checked={win.overlayHideOverTrinetra} onChange={(e) => overlayOptions({ hideOverTrinetra: e.target.checked }).finally(refresh)} />
        Hide while Trinetra’s window is in front
      </label>
      {win.overlayHideOverTrinetra && win.overlay && <p className="subtle">So it is hidden while you change these settings; the preview above shows the result.</p>}
      {(err ?? win.overlayHotkeyError) && (
        <p className="error" role="alert">
          {err ?? win.overlayHotkeyError}
        </p>
      )}
    </section>
  );
}
