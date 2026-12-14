// Visual exploration (prototypes for review; not routed in the app). Harness: ?view=explore&c=…
import { useState } from "react";
import Cockpit from "./Cockpit";
import Mosaic from "./Mosaic";
import Spectrum from "./Spectrum";
import "./explore.css";

const CONCEPTS = [
  { id: "cockpit", name: "Cockpit", C: Cockpit, cue: "Gaming, overheating, slow machine: is anything wrong right now, and how close to the limit?" },
  { id: "mosaic", name: "Mosaic", C: Mosaic, cue: "Slow machine, AI inference: who is holding the processor, memory, GPU memory, network and tokens?" },
  { id: "spectrum", name: "Spectrum", C: Spectrum, cue: "Troubleshooting after the fact: when did it get hot, lose packets or run AI, and what else happened then?" },
];

export default function Explore() {
  const q = new URLSearchParams(location.search);
  const [id, setId] = useState(q.get("c") ?? "cockpit");
  const cur = CONCEPTS.find((c) => c.id === id) ?? CONCEPTS[0];
  const busy = q.get("load") === "busy";
  const go = (c: string) => {
    setId(c);
    q.set("c", c);
    history.replaceState(null, "", "?" + q.toString());
  };
  return (
    <div className="xp">
      <nav className="xp-tabs" aria-label="Concepts">
        {CONCEPTS.map((c) => (
          <button key={c.id} type="button" aria-current={c.id === cur.id ? "page" : undefined} onClick={() => go(c.id)}>{c.name}</button>
        ))}
        <span className="xp-cue">{cur.cue}</span>
        <a className="xp-load" href={`?${new URLSearchParams({ view: "explore", c: cur.id, ...(busy ? {} : { load: "busy" }) })}`}>{busy ? "Switch to quiet" : "Switch to busy (game + AI)"}</a>
      </nav>
      <cur.C />
    </div>
  );
}
