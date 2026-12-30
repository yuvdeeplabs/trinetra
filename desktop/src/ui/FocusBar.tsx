// The shared focus, shown on every screen that takes part in it (OWNER: lead): what is selected
// (app, task, step, address, time range) and where else it can be looked at. Each lens opens with
// the same selection; Back returns. Clearing a chip clears it everywhere.
import { useFocus, type Focus } from "../focus";
import { useNav, type Section } from "../nav";
import { targetLabel } from "./target";
import { fmtTime } from "../v2/parts/fmt";
import { formatDuration } from "../pulse/time";
import "./focusbar.css";

/** The same views under the names of the AI builds' navigation */
const DECK: { id: Section | "relations" | "app" | "aiuse"; label: string; title: string }[] = [
  { id: "app", label: "Application", title: "What this program is and what it used" },
  { id: "relations", label: "Bindu", title: "What reaches what" },
  { id: "river", label: "River", title: "Its traffic over time" },
  { id: "aiuse", label: "AI use", title: "The program's tokens and models" },
  { id: "explore", label: "History", title: "Any period, in every measure" },
  { id: "atlas", label: "Address", title: "The investigated address" },
  { id: "pulse", label: "Timeline", title: "Everything on one clock" },
  { id: "traces", label: "Agent run", title: "Agent execution, step by step" },
];
const LENSES: { id: Section | "relations"; label: string; title: string; ai?: boolean }[] = [
  { id: "pulse", label: "Pulse", title: "Everything on one clock", ai: true },
  { id: "traces", label: "Waterfall", title: "Agent execution, step by step", ai: true },
  { id: "relations", label: "Relationships", title: "Bindu: what connects to what" },
  { id: "river", label: "Traffic", title: "River: network traffic over time" },
  { id: "atlas", label: "Address", title: "Atlas: the investigated address" },
  { id: "ai", label: "AI details", title: "The detailed AI inspection page", ai: true },
];

export default function FocusBar({ here, aiBuilt, appName, floating, deck, program }: { here: Section; aiBuilt: boolean; appName: (id: string) => string; floating?: boolean; /** the shell of the AI builds: its names and pages */ deck?: boolean; /** a program page is open already */ program?: boolean }) {
  const { focus, set, clear } = useFocus();
  const nav = useNav();
  const chips: { k: keyof Focus; label: string }[] = [];
  if (focus.app || focus.appId) chips.push({ k: "app", label: `App · ${focus.appLabel ?? appName(focus.app ?? focus.appId!)}` });
  if (focus.task) chips.push({ k: "task", label: `Task · ${focus.taskName ?? focus.task}` });
  if (focus.step) chips.push({ k: "step", label: "Step selected" });
  if (focus.target) chips.push({ k: "target", label: `Address · ${targetLabel(focus.target)}` });
  if (focus.range) chips.push({ k: "range", label: `${deck ? fmtTime(focus.range.from, true) : new Date(focus.range.from).toLocaleTimeString()} · ${formatDuration(focus.range.to - focus.range.from)}` });
  if (!chips.length) return null;
  const open = (id: (typeof LENSES)[number]["id"] | "app" | "aiuse") => {
    const period: [number, number] | undefined = focus.range ? [Math.min(focus.range.from, focus.range.to - 900_000), focus.range.to] : undefined;
    if (id === "app" || id === "aiuse") return nav.push({ section: "programs", v2: focus.appId ?? focus.app, period, tab: id === "aiuse" ? "ai" : undefined });
    if (id === "explore") return nav.push({ section: "explore", period });
    if (id === "relations") {
      sessionStorage.setItem("trinetra.bindu.mode", focus.task && aiBuilt ? "ai" : "network");
      nav.push({ section: "bindu" });
    } else if (id === "river") {
      nav.push({ section: "river", filter: { app: focus.app, ...(focus.range ? { from: Math.floor(focus.range.from / 1000), to: Math.ceil(focus.range.to / 1000) } : {}) } });
    } else if (id === "atlas") {
      if (focus.target) nav.investigate(focus.target);
    } else nav.push({ section: id });
  };
  const some = focus.app || focus.appId;
  const deckLenses = DECK.filter(
    (l) =>
      l.id !== here &&
      !(l.id === "relations" && here === "bindu") &&
      (l.id === "app" || l.id === "aiuse" ? some && !(l.id === "app" && program) : l.id === "atlas" ? focus.target : l.id === "traces" ? focus.task || focus.step : l.id === "pulse" ? focus.task || focus.range : l.id === "river" ? !some || focus.app : true),
  );
  const lenses = deck ? deckLenses : LENSES.filter((l) => (!l.ai || aiBuilt) && l.id !== here && !(l.id === "relations" && here === "bindu") && (l.id !== "atlas" || focus.target) && (l.id !== "traces" || focus.task || focus.step));
  return (
    <div className={`focusbar ${floating ? "floating" : ""}`} role="region" aria-label="Shared selection">
      <span className="focusbar-caps">Focus</span>
      <ul>
        {chips.map((c) => (
          <li key={c.k}>
            <span title={c.label}>{c.label}</span>
            <button type="button" aria-label={`Clear ${c.k}`} onClick={() => set({ [c.k]: c.k === "range" ? null : undefined, ...(c.k === "task" ? { step: undefined } : {}), ...(c.k === "app" ? { appId: undefined, appLabel: undefined } : {}) })}>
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
