// The shared focus, shown on every screen that takes part in it (OWNER: lead): what is selected
// (app, task, step, address, time range) and where else it can be looked at. Each lens opens with
// the same selection; Back returns. Clearing a chip clears it everywhere.
import { useFocus, type Focus } from "../focus";
import { useNav, type Section } from "../nav";
import { targetLabel } from "./target";
import { formatDuration } from "../pulse/time";
import "./focusbar.css";

const LENSES: { id: Section | "relations"; label: string; title: string; ai?: boolean }[] = [
  { id: "pulse", label: "Pulse", title: "Everything on one clock", ai: true },
  { id: "traces", label: "Waterfall", title: "Agent execution, step by step", ai: true },
  { id: "relations", label: "Relationships", title: "Bindu: what connects to what" },
  { id: "river", label: "Traffic", title: "River: network traffic over time" },
  { id: "atlas", label: "Address", title: "Atlas: the investigated address" },
  { id: "ai", label: "AI details", title: "The detailed AI inspection page", ai: true },
];

export default function FocusBar({ here, aiBuilt, appName, floating }: { here: Section; aiBuilt: boolean; appName: (id: string) => string; floating?: boolean }) {
  const { focus, set, clear } = useFocus();
  const nav = useNav();
  const chips: { k: keyof Focus; label: string }[] = [];
  if (focus.app) chips.push({ k: "app", label: `App · ${appName(focus.app)}` });
  if (focus.task) chips.push({ k: "task", label: `Task · ${focus.taskName ?? focus.task}` });
  if (focus.step) chips.push({ k: "step", label: "Step selected" });
  if (focus.target) chips.push({ k: "target", label: `Address · ${targetLabel(focus.target)}` });
  if (focus.range) chips.push({ k: "range", label: `${new Date(focus.range.from).toLocaleTimeString()} · ${formatDuration(focus.range.to - focus.range.from)}` });
  if (!chips.length) return null;
  const open = (id: (typeof LENSES)[number]["id"]) => {
    if (id === "relations") {
      sessionStorage.setItem("trinetra.bindu.mode", focus.task && aiBuilt ? "ai" : "network");
      nav.push({ section: "bindu" });
    } else if (id === "river") {
      nav.push({ section: "river", filter: { app: focus.app, ...(focus.range ? { from: Math.floor(focus.range.from / 1000), to: Math.ceil(focus.range.to / 1000) } : {}) } });
    } else if (id === "atlas") {
      if (focus.target) nav.investigate(focus.target);
    } else nav.push({ section: id });
  };
  const lenses = LENSES.filter((l) => (!l.ai || aiBuilt) && l.id !== here && !(l.id === "relations" && here === "bindu") && (l.id !== "atlas" || focus.target) && (l.id !== "traces" || focus.task || focus.step));
  return (
    <div className={`focusbar ${floating ? "floating" : ""}`} role="region" aria-label="Shared selection">
      <span className="focusbar-caps">Focus</span>
      <ul>
        {chips.map((c) => (
          <li key={c.k}>
            <span title={c.label}>{c.label}</span>
            <button type="button" aria-label={`Clear ${c.k}`} onClick={() => set({ [c.k]: c.k === "range" ? null : undefined, ...(c.k === "task" ? { step: undefined } : {}) })}>
              ×
            </button>
          </li>
        ))}
      </ul>
      <span className="focusbar-lenses">
        {lenses.map((l) => (
          <button key={l.id} type="button" title={l.title} onClick={() => open(l.id)}>
            {l.label}
          </button>
        ))}
        <button type="button" className="focusbar-clear" onClick={clear} title="Clear the whole selection">
          Clear
        </button>
      </span>
    </div>
  );
}
