// Programs and what they use: the table under Now's graph and in the list of apps.
import { useFocus } from "../../focus";
import { useMemo } from "react";
import type { AppRow } from "../api";
import { useIcons } from "../deck/data";
import { AppIcon } from "../deck/TopApps";
import { Empty, Table, fmtBits, fmtMb, fmtPct, fmtRate, type Column } from "../parts";
import { appDisk, appNet } from "./resources";

/** Asked for when the row is shown, once in each session */
function Icon({ app }: { app: AppRow }) {
  return <AppIcon url={useIcons([app.id])(app.id)} app={app} />;
}
const NAME: Column<AppRow> = {
  key: "name",
  label: "Application",
  value: (a) => a.name,
  render: (a) => (
    <span className="v2-app" title={[a.name, a.what, a.exe].filter(Boolean).join("\n")}>
      <Icon app={a} />
      <span>
        {a.name}
        {a.processes > 1 && <span className="v2-dim"> ({a.processes})</span>}
      </span>
    </span>
  ),
  title: "In brackets: how many processes",
};
/** `part`: half of the combined column before it, shown where it matters. `now`: not kept for past moments */
const USE: (Column<AppRow> & { part?: string; now?: true })[] = [
  { key: "cpu", label: "CPU", value: (a) => a.cpuPct, render: (a) => fmtPct(a.cpuPct), title: "% of all cores" },
  { now: true, key: "ram", label: "RAM", value: (a) => a.ramMb, render: (a) => fmtMb(a.ramMb), title: "Physical memory only this program uses. Shared and compressed memory is not in it" },
  { key: "mem", label: "Committed", value: (a) => a.privateMb, render: (a) => fmtMb(a.privateMb), title: "Private memory the program asked for. Part of it may be compressed or in the page file, so it is not its RAM use" },
  { key: "gpu", label: "GPU", value: (a) => a.gpuPct, render: (a) => fmtPct(a.gpuPct), title: "% busy, its busiest GPU engine" },
  { key: "vram", label: "VRAM", value: (a) => a.vramMb, render: (a) => fmtMb(a.vramMb), title: "Dedicated GPU memory. Surfaces that programs share are counted in each of them" },
  { now: true, key: "disk", label: "I/O", value: appDisk, render: (a) => fmtRate(appDisk(a)), title: "Everything the program reads and writes: files, pipes, devices and network together" },
  { part: "disk", key: "read", label: "Read", value: (a) => a.readBps, render: (a) => fmtRate(a.readBps) },
  { part: "disk", key: "write", label: "Write", value: (a) => a.writeBps, render: (a) => fmtRate(a.writeBps) },
  { key: "net", label: "Network", value: appNet, render: (a) => fmtBits(appNet(a)), title: "In and out together" },
  { part: "net", key: "in", label: "Download", value: (a) => a.netInBps, render: (a) => fmtBits(a.netInBps) },
  { part: "net", key: "out", label: "Upload", value: (a) => a.netOutBps, render: (a) => fmtBits(a.netOutBps) },
];
const WHO: Column<AppRow>[] = [
  { key: "publisher", label: "Publisher", value: (a) => a.publisher, render: (a) => <span className="v2-cut" title={a.publisher!}>{a.publisher}</span>, title: "As the program declares it; not verified" },
  { key: "what", label: "What it is", value: (a) => a.what, render: (a) => <span className="v2-cut" title={a.what!}>{a.what}</span> },
];

export function Consumers({ apps, sort, onApp, limit, maxHeight, who, past, empty }: { apps: AppRow[]; sort: string; onApp: (id: string) => void; limit?: number; maxHeight?: number | string; who?: boolean; /** a replayed moment */ past?: boolean; empty?: string }) {
  const columns = useMemo(() => {
    // the list of programs shows traffic both ways, as the deck does
    const both = (k: string) => k === sort || (!!who && k === "net");
    return [NAME, ...USE.filter((c) => (c.part ? both(c.part) : !(who && c.key === "net")) && !(past && (c.now || c.part === "disk"))), ...(who && !past ? WHO : [])];
  }, [who, sort, past]);
  const chosen = useFocus().focus.appId;
  return (
    <Table
      label="Programs by resource use"
      selected={chosen}
      rows={apps}
      rowKey={(a) => a.id}
      columns={columns}
      defaultSort={{ key: sort, dir: sort === "name" ? "asc" : "desc" }}
      onRow={(a) => onApp(a.id)}
      limit={limit}
      maxHeight={maxHeight}
      empty={<Empty compact title={empty ?? "No programs to show"}>{empty ? undefined : "The process collector returned none. If this stays, restart Trinetra."}</Empty>}
    />
  );
}
