// Gaming overlay (the "overlay" window, index.html#/overlay, AI builds): a few numbers on a
// transparent, click-through, never-focused window above the game. Text only, no charts, no
// animation; one repaint per update. It is a separate desktop window: nothing is injected into
// the game, so anti-cheat software has nothing to see, and exclusive full screen draws over it.
import { useLayoutEffect, useRef } from "react";
import { fitLiveWindow } from "./api";
import { readings } from "./metrics";
import { usePrefs } from "./prefs";
import { useLive } from "./useLive";
import "./live.css";

export default function Overlay() {
  const [prefs] = usePrefs();
  const p = prefs.overlay;
  const s = useLive(p.refreshMs, 60_000);
  const rows = readings(s, p.metrics);
  const root = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const r = root.current?.getBoundingClientRect();
    if (r) fitLiveWindow(Math.ceil(r.width) + 2, Math.ceil(r.height) + 2);
  });
  return (
    <div ref={root} className={`loverlay${p.horizontal ? " row" : ""}`} style={{ ["--scale" as string]: p.scale, background: `rgba(0, 0, 0, ${p.opacity})` }}>
      {!s.live && <span className="orow">{s.error ? "Trinetra: not updating" : "Trinetra"}</span>}
      {rows.map((r) => (
        <span key={r.key} className={`orow${r.warn ? ` warn-${r.warn}` : ""}`}>
          <span className="olabel">{r.label}</span>
          <span className="ovalue num">
            {r.value}
            <small>{r.unit}</small>
          </span>
        </span>
      ))}
    </div>
  );
}
