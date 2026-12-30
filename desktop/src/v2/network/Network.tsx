// Network: the traffic of the period and who caused it, live or at the replayed moment, then the
// tools to look closer.
import { useMemo, type ReactNode } from "react";
import { friendlyInterface } from "../../api";
import { Activity } from "../deck/Activity";
import { useDeck, useIcons } from "../deck/data";
import { TopApps } from "../deck/TopApps";
import { momentNote } from "../deck/note";
import type { Monitored } from "../Views";
import "../deck/deck.css";

export default function Network({ net, onApp, tools }: { net: Monitored; onApp: (id: string) => void; tools: ReactNode }) {
  const d = useDeck();
  const apps = useMemo(() => d.apps.filter((a) => (a.netInBps ?? 0) + (a.netOutBps ?? 0) > 0).sort((a, b) => (b.netInBps ?? 0) + (b.netOutBps ?? 0) - (a.netInBps ?? 0) - (a.netOutBps ?? 0)), [d.apps]);
  const icon = useIcons(useMemo(() => apps.slice(0, 40).map((a) => a.id), [apps]));
  return (
    <div className="dk-now dk-network">
      <h1 className="sr-only" tabIndex={-1}>
        Network
      </h1>
      <Activity apps={d.apps} icon={icon} onApp={onApp} monitored={net.interface && friendlyInterface(net.interface)} paused={net.paused} onResume={net.resume} />
      <TopApps apps={apps} icon={icon} onApp={onApp} title="Programs with traffic" note={momentNote(d)} empty={d.error ? `The programs can't be read: ${d.error}` : !d.live && !d.past ? "Reading…" : d.at == null ? "No program has traffic right now." : "No traffic of programs was recorded at this moment."} />
      <section className="dk-panel dk-tools">{tools}</section>
    </div>
  );
}
