// Programs and what they use: the table under Now's graph and in the list of apps.
import { useMemo } from "react";
import type { AppRow } from "../api";
import { Empty, Table, fmtMb, fmtPct, fmtRate, type Column } from "../parts";
import { appDisk, appNet } from "./resources";

const NAME: Column<AppRow> = {
  key: "name",
  label: "Program",
  value: (a) => a.name,
  render: (a) => (
    <span title={[a.what, a.exe].filter(Boolean).join("\n") || undefined}>
      {a.name}
      {a.processes > 1 && <span className="v2-dim"> ({a.processes})</span>}
    </span>
  ),
  title: "In brackets: how many processes",
};
/** `part`: half of the combined column before it, shown where it matters or there is room */
const USE: (Column<AppRow> & { part?: string })[] = [
  { key: "cpu", label: "CPU", value: (a) => a.cpuPct, render: (a) => fmtPct(a.cpuPct), title: "% of all cores" },
  { key: "ram", label: "RAM", value: (a) => a.ramMb, render: (a) => fmtMb(a.ramMb), title: "Physical memory only this program uses. Shared and compressed memory is not in it" },
  { key: "mem", label: "Committed", value: (a) => a.privateMb, render: (a) => fmtMb(a.privateMb), title: "Private memory the program asked for. Part of it may be compressed or in the page file, so it is not its RAM use" },
  { key: "gpu", label: "GPU", value: (a) => a.gpuPct, render: (a) => fmtPct(a.gpuPct), title: "% busy, its busiest GPU engine" },
  { key: "vram", label: "GPU mem.", value: (a) => a.vramMb, render: (a) => fmtMb(a.vramMb), title: "Dedicated GPU memory. Surfaces that programs share are counted in each of them" },
  { key: "disk", label: "I/O", value: appDisk, render: (a) => fmtRate(appDisk(a)), title: "Everything the program reads and writes: files, pipes, devices and network together" },
  { part: "disk", key: "read", label: "Read", value: (a) => a.readBps, render: (a) => fmtRate(a.readBps) },
  { part: "disk", key: "write", label: "Write", value: (a) => a.writeBps, render: (a) => fmtRate(a.writeBps) },
  { key: "net", label: "Network", value: appNet, render: (a) => fmtRate(appNet(a)), title: "In and out together" },
  { part: "net", key: "in", label: "Net in", value: (a) => a.netInBps, render: (a) => fmtRate(a.netInBps) },
  { part: "net", key: "out", label: "Net out", value: (a) => a.netOutBps, render: (a) => fmtRate(a.netOutBps) },
];
const WHO: Column<AppRow>[] = [
  { key: "publisher", label: "Publisher", value: (a) => a.publisher, title: "As the program declares it; not verified" },
  { key: "what", label: "What it is", value: (a) => a.what },
];

export function Consumers({ apps, sort, onApp, limit, maxHeight, who, empty }: { apps: AppRow[]; sort: string; onApp: (id: string) => void; limit?: number; maxHeight?: number | string; who?: boolean; empty?: string }) {
  const columns = useMemo(() => [NAME, ...USE.filter((c) => !c.part || c.part === sort), ...(who ? WHO : [])], [who, sort]);
  return (
    <Table
      label="Programs by resource use"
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
