// Small shared pieces: evidence tag, gauge, bar row, empty state, value with a "not available" title.
import type { KeyboardEvent, ReactNode, Ref } from "react";
import type { Evidence as Kind } from "../api";
import { NA, NA_LONG } from "./fmt";

const MEANS: Record<Kind, string> = {
  measured: "Measured: an operating system or driver counter",
  reported: "Reported: stated by the program or the provider itself",
  inferred: "Inferred: concluded from other observations; it can be wrong",
  estimated: "Estimated: calculated, not measured",
  unavailable: "Unavailable: nothing on this computer states it",
};
/** Where a value comes from, in one small word. `label` names it more exactly ("correlated"). */
export function Evidence({ kind, label, title }: { kind: Kind; label?: string; title?: string }) {
  return (
    <span className="v2-evidence" data-kind={kind} title={title ? `${MEANS[kind]}. ${title}` : MEANS[kind]}>
      {label ?? kind}
    </span>
  );
}

/** Text of a formatter, with "Not available" as tooltip and for screen readers when it is a dash */
export function Val({ children }: { children: string }) {
  return children === NA ? (
    <span className="v2-na" title={NA_LONG}>
      <span aria-hidden="true">{NA}</span>
      <span className="v2-sr">{NA_LONG}</span>
    </span>
  ) : (
    <>{children}</>
  );
}

export function Empty({ title, children, action, compact }: { /** why nothing is shown */ title: string; /** what to do */ children?: ReactNode; action?: { label: string; onClick: () => void }; compact?: boolean }) {
  return (
    <div className="v2-empty" data-compact={compact || undefined}>
      <b>{title}</b>
      {children && <p>{children}</p>}
      {action && (
        <button className="v2-btn" onClick={action.onClick}>
          {action.label}
        </button>
      )}
    </div>
  );
}

export interface GaugeProps {
  name: string;
  /** number and unit apart, so the unit can be small; null value: not available */
  value: string | null;
  unit?: string;
  /** 0..1, how far the arc goes; null: no arc fill */
  frac: number | null;
  sub?: string;
  /** what the full arc stands for, and anything else worth a tooltip */
  title?: string;
  color?: string;
  selected?: boolean;
  shortcut?: string;
  onClick?: () => void;
  onKeyDown?: (e: KeyboardEvent<HTMLButtonElement>) => void;
  tabIndex?: number;
  ref?: Ref<HTMLButtonElement>;
}
// 240 degrees around (40,38), radius 32
const ARC = "M12.29 54A32 32 0 1 1 67.71 54";
const LEN = (240 / 360) * 2 * Math.PI * 32;
/** A small dial that is a button */
export function Gauge({ name, value, unit, frac, sub, title, color = "var(--v2-c1)", selected, shortcut, ...btn }: GaugeProps) {
  const f = frac == null ? null : Math.max(0, Math.min(1, frac));
  return (
    <button type="button" className="v2-gauge" aria-pressed={selected} aria-keyshortcuts={shortcut} title={title} aria-label={`${name}: ${value == null ? NA_LONG : `${value} ${unit ?? ""}`}${sub ? `, ${sub}` : ""}`} {...btn}>
      <span className="v2-gauge-dial">
        <svg viewBox="0 0 80 60" aria-hidden="true">
          <path d={ARC} className="v2-gauge-track" strokeDasharray={f == null ? "2 5" : undefined} />
          {f != null && f > 0.004 && <path d={ARC} className="v2-gauge-fill" style={{ stroke: color }} strokeDasharray={`${f * LEN} 400`} />}
        </svg>
        <span className="v2-gauge-num">
          {value ?? NA}
          {value != null && unit && <small>{unit}</small>}
        </span>
      </span>
      <span className="v2-gauge-name">{name}</span>
      <span className="v2-gauge-sub">{sub || "\u00a0"}</span>
    </button>
  );
}

/** Name, bar, value. A null value draws no bar. */
export function BarRow({ label, value, max, text, color = "var(--v2-c1)", sub, title, onClick }: { label: ReactNode; value: number | null; max: number; text: string; color?: string; sub?: ReactNode; title?: string; onClick?: () => void }) {
  return (
    <div className="v2-barrow" title={title}>
      {onClick ? (
        <button className="v2-link v2-barrow-name" onClick={onClick}>
          {label}
        </button>
      ) : (
        <span className="v2-barrow-name">{label}</span>
      )}
      <span className="v2-bar" aria-hidden="true">
        {value != null && value > 0 && max > 0 && <i style={{ width: `${Math.max(0.5, Math.min(100, (value / max) * 100))}%`, background: color }} />}
      </span>
      <span className="v2-barrow-val">
        <Val>{text}</Val>
      </span>
      {sub && <span className="v2-barrow-sub">{sub}</span>}
    </div>
  );
}

/** Label and value pairs in columns */
export function Facts({ items }: { items: ([string, ReactNode] | null | false | undefined)[] }) {
  return (
    <dl className="v2-facts">
      {items.map(
        (i) =>
          i && (
            <div key={i[0]}>
              <dt>{i[0]}</dt>
              <dd>{typeof i[1] === "string" ? <Val>{i[1]}</Val> : (i[1] ?? <Val>{NA}</Val>)}</dd>
            </div>
          ),
      )}
    </dl>
  );
}

/** One of several: buttons in a row, arrow keys move. `role="tab"` for page sections. */
export function Segments<T extends string>({ label, options, value, onChange, tabs }: { label: string; options: { id: T; label: ReactNode; title?: string }[]; value: T | null; onChange: (id: T) => void; tabs?: boolean }) {
  const move = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = options.findIndex((o) => o.id === value);
    const n = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : e.key === "Home" ? 0 : e.key === "End" ? options.length - 1 : null;
    if (n == null) return;
    e.preventDefault();
    const k = (n + options.length) % options.length;
    onChange(options[k].id);
    (e.currentTarget.children[k] as HTMLElement).focus();
  };
  return (
    <div className={tabs ? "v2-tabs" : "v2-segments"} role={tabs ? "tablist" : "radiogroup"} aria-label={label} onKeyDown={move}>
      {options.map((o, i) => {
        const on = o.id === value;
        return (
          <button key={o.id} type="button" title={o.title} role={tabs ? "tab" : "radio"} {...(tabs ? { "aria-selected": on } : { "aria-checked": on })} tabIndex={on || (value == null && i === 0) ? 0 : -1} onClick={() => onChange(o.id)}>
            {o.label}
          </button>
        );
      })}
    </div>
  );
}
