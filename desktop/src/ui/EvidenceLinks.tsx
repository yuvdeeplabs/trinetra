// From a light, a lane or a row to what stands behind it: the application, what it used, where its
// traffic went, its AI use, and the same thing in the other views. AI builds; the period goes along.
import { useNav, type TrafficFilter } from "../nav";
import { replayNow } from "../v2/deck/replay";

export type Entity = { kind: "app" | "service" | "network"; key: string };
/** Traffic that belongs to no single program: it has no page of its own */
export const NO_PAGE = new Set(["", "unattributed", "system", "*other"]);

export default function EvidenceLinks({ of, range, here }: { of: Entity; /** Unix ms */ range?: { from: number; to: number } | null; here: "bindu" | "river" }) {
  const nav = useNav();
  const filter: TrafficFilter = { ...(of.kind === "app" ? { app: of.key } : of.kind === "service" ? { service: of.key } : { asn: of.key }), ...(range ? { from: Math.floor(range.from / 1000), to: Math.ceil(range.to / 1000) } : {}) };
  // a page needs at least a quarter of an hour to draw anything
  const now = replayNow();
  const period: [number, number] | undefined = range ? [Math.min(range.from, range.to - 900_000), range.to] : [now - 3_600_000, now];
  const program = (tab?: string) => () => nav.push({ section: "programs", v2: of.key, period, tab });
  const links: [string, string, () => void][] = [];
  if (of.kind === "app" && !NO_PAGE.has(of.key))
    links.push(
      ["Application", "What it is, its processes and dependencies", program()],
      ["CPU and memory", "What it used in this period", program("cpu")],
      ["GPU", "Its GPU use in this period", program("gpu")],
      ["Destinations", "The networks and services it exchanged data with", program("network")],
      ["AI use", "Its tokens and models", program("ai")],
      ["Connections", "Its connections since monitoring started", () => nav.openApp(of.key)],
    );
  if (of.kind === "service") links.push(["Service", "Who used it, and how it is recognised", () => nav.openService(of.key)]);
  if (of.kind === "network" && of.key) links.push([`AS${of.key}`, "Who runs this network", () => nav.investigate({ kind: "asn", value: of.key })]);
  if (here !== "river" && of.key !== "*other") links.push(["River", "Its traffic over time", () => nav.filterRiver(filter)]);
  if (here !== "bindu" && of.kind === "app" && of.key !== "*other") links.push(["Bindu", "What it reached", () => nav.push({ section: "bindu" })]);
  // (River has its own button for them)
  if (here !== "river" && of.key !== "*other") links.push(["Packets", "Its packets, as far as the Packet Laboratory kept them", () => nav.inspectPackets(filter)]);
  if (!links.length) return null;
  return (
    <div className="ev-links" role="group" aria-label="Evidence">
      <span className="caps">Evidence</span>
      {links.map(([name, title, go]) => (
        <button key={name} type="button" className="link" title={title} onClick={go}>
          {name}
        </button>
      ))}
    </div>
  );
}
