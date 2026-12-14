// Execution waterfall: the steps as a tree (turn > model calls, tools, permission waits) on the
// same time axis as the Pulse tracks above it. Rows collapse by turn; clicking selects (shared
// focus), pointing moves the Pulse crosshair. Keyboard: arrows move, Enter selects, Left/Right
// collapse and expand.
import { useMemo, useState } from "react";
import type { Step, StepKind } from "../ai/aiApi";
import { formatDuration } from "./time";

export const KIND_LABEL: Record<StepKind, string> = {
  turn: "Turn",
  model_call: "Model call",
  tool: "Tool",
  waiting: "Permission wait",
  answer: "Network answer",
  outcome: "Outcome",
};

const MAX_ROWS = 400;

interface Node {
  s: Step;
  depth: number;
  kids: number;
}

/** Depth-first order with depths; children by start time. Parents missing from the list make roots. */
export function treeOrder(steps: Step[], collapsed: Set<string>): Node[] {
  const ids = new Set(steps.map((s) => s.id));
  const kids = new Map<string, Step[]>();
  const roots: Step[] = [];
  for (const s of steps) {
    if (s.parent && ids.has(s.parent) && s.parent !== s.id) {
      if (!kids.has(s.parent)) kids.set(s.parent, []);
      kids.get(s.parent)!.push(s);
    } else roots.push(s);
  }
  const byStart = (a: Step, b: Step) => a.start_ms - b.start_ms || a.end_ms - b.end_ms;
  const out: Node[] = [];
  const seen = new Set<string>();
  const walk = (s: Step, depth: number) => {
    if (seen.has(s.id) || out.length >= MAX_ROWS) return;
    seen.add(s.id);
    const k = (kids.get(s.id) ?? []).sort(byStart);
    out.push({ s, depth, kids: k.length });
    if (!collapsed.has(s.id)) k.forEach((c) => walk(c, depth + 1));
  };
  roots.sort(byStart).forEach((r) => walk(r, 0));
  return out;
}

export default function Waterfall({ steps, title, x, W, labelW, selected, onPick, onHover }: {
  steps: Step[];
  title: string;
  x: (t: number) => number;
  W: number;
  labelW: number;
  selected: string | undefined;
  onPick: (s: Step) => void;
  onHover: (t: number | null) => void;
}) {
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const rows = useMemo(() => treeOrder(steps, collapsed), [steps, collapsed]);
  const toggle = (id: string, open?: boolean) =>
    setCollapsed((c) => {
      const n = new Set(c);
      if (open ?? n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  const onKey = (e: React.KeyboardEvent, i: number) => {
    const r = rows[i];
    const go = (j: number) => (e.currentTarget.parentElement?.children[j] as HTMLElement | undefined)?.focus();
    if (e.key === "ArrowDown") go(i + 1);
    else if (e.key === "ArrowUp") go(i - 1);
    else if (e.key === "ArrowRight" && r.kids) toggle(r.s.id, true);
    else if (e.key === "ArrowLeft" && r.kids) toggle(r.s.id, false);
    else if (e.key === "Enter" || e.key === " ") onPick(r.s);
    else return;
    e.preventDefault();
  };
  const total = steps.filter((s) => s.kind === "model_call").reduce((n, s) => n + (s.tokens_in ?? 0) + (s.tokens_out ?? 0), 0);
  return (
    <section className="waterfall" aria-label={title}>
      <header>
        <h2>{title}</h2>
        <span className="subtle mono">
          {steps.length} steps{total ? ` · ${total.toLocaleString()} tokens (reported)` : ""}
          {rows.length >= MAX_ROWS ? ` · first ${MAX_ROWS} rows` : ""}
        </span>
      </header>
      {rows.length === 0 ? (
        <p className="subtle wf-empty">No agent steps in this range. Choose a task above, or widen the range.</p>
      ) : (
        <div className="wf-rows" role="tree" onPointerLeave={() => onHover(null)}>
          {rows.map((r, i) => {
            const a = x(r.s.start_ms),
              b = x(r.s.end_ms);
            const vis = b >= 0 && a <= W;
            return (
              <div
                key={r.s.id}
                role="treeitem"
                aria-level={r.depth + 1}
                aria-expanded={r.kids ? !collapsed.has(r.s.id) : undefined}
                aria-selected={selected === r.s.id}
                tabIndex={0}
                className={`wf-row k-${r.s.kind} ${selected === r.s.id ? "on" : ""} ${r.s.ok === false ? "failed" : ""}`}
                onClick={() => onPick(r.s)}
                onPointerEnter={() => onHover(r.s.start_ms)}
                onKeyDown={(e) => onKey(e, i)}
              >
                <div className="wf-label" style={{ width: labelW, paddingLeft: 8 + r.depth * 14 }}>
                  {r.kids ? (
                    <button
                      className="wf-caret"
                      aria-label={collapsed.has(r.s.id) ? "Expand" : "Collapse"}
                      onClick={(e) => {
                        e.stopPropagation();
                        toggle(r.s.id);
                      }}
                    >
                      {collapsed.has(r.s.id) ? "▸" : "▾"}
                    </button>
                  ) : (
                    <i className="wf-dot" />
                  )}
                  <span title={`${KIND_LABEL[r.s.kind]}: ${r.s.label}`}>{r.s.label}</span>
                </div>
                <svg width={W} height={18} className="wf-bar">
                  {vis && <rect x={Math.max(-2, a)} y={4} width={Math.max(2, Math.min(W + 2, b) - Math.max(-2, a))} height={10} rx={2} />}
                  {vis ? (
                    (() => {
                      // after the bar when it fits, else before it, else at the right edge (outlined)
                      const text = `${formatDuration(r.s.end_ms - r.s.start_ms)}${r.s.tokens_in !== null ? ` · ${(r.s.tokens_in + (r.s.tokens_out ?? 0)).toLocaleString()} tok` : ""}`;
                      const len = text.length * 6.4;
                      const end = Math.max(a, 0) + Math.max(2, b - Math.max(a, 0));
                      const [tx, anchor]: [number, "start" | "end"] = end + 6 + len <= W ? [end + 6, "start"] : a - 6 - len >= 0 ? [a - 6, "end"] : [W - 4, "end"];
                      return (
                        <text x={tx} y={13} textAnchor={anchor}>
                          {text}
                        </text>
                      );
                    })()
                  ) : (
                    <text x={a > W ? W - 4 : 4} y={13} textAnchor={a > W ? "end" : "start"} className="off">
                      {a > W ? "later →" : "← earlier"}
                    </text>
                  )}
                </svg>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
