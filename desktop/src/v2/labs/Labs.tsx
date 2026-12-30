// Labs: views that are explorations. They work on the same data but aren't needed for any task.
import type { Section } from "../../nav";
import "../parts";
import "./labs.css";

const LABS: [Section, string, string][] = [
  ["mosaic", "Mosaic", "Programs as tiles, sized by what they hold"],
  ["bindu", "Bindu", "Programs, services and networks as one picture"],
  ["halo", "Halo", "The rhythm of the last days as a clock face"],
  ["timeline", "Timeline", "Every measure as a strip, up to 14 days"],
  ["river", "River", "Packets as they flow"],
  ["metro", "Metro", "Network traffic as a transit map"],
  ["instruments", "Instruments", "Gauges and warning lamps"],
  ["monitor", "Monitor", "The earlier Now screen"],
];

export default function Labs({ onOpen }: { onOpen: (s: Section) => void }) {
  return (
    <div className="v2 labs">
      <div className="v2-row v2-head"><h1 tabIndex={-1}>Labs</h1></div>
      <p className="v2-dim">Experimental views of the same data. They may change or go away.</p>
      <ul>
        {LABS.map(([id, name, what]) => (
          <li key={id}>
            <button onClick={() => onOpen(id)}>
              <b>{name}</b>
              <span className="v2-dim">{what}</span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
