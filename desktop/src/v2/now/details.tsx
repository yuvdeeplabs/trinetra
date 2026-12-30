// What stands behind the selected resource: GPU engines and models, memory explained, local links.
import { useMemo } from "react";
import type { GpuDetail, LoadedModel, LocalLink, MemoryDetail, SystemNow } from "../api";
import { BarRow, Empty, Evidence, Facts, NA, Table, Val, fmtAgo, fmtMb, fmtNum, fmtPct, fmtTime, type Column } from "../parts";

export const SHARED_VRAM = "Windows counts GPU memory that programs share (window surfaces, for example) in each of them, so these figures can add up to more than the card has.";
const ENGINE: Record<string, string> = { VideoDecode: "Video decode", VideoEncode: "Video encode", VideoProcessing: "Video processing" };
export const engineName = (n: string) => ENGINE[n.replace(/[\s_]/g, "")] ?? n;

export function GpuPanel({ gpu, models, gpus, past, onApp }: { gpu: GpuDetail; models: LoadedModel[]; gpus: number; /** a replayed moment */ past?: boolean; onApp: (id: string) => void }) {
  return (
    <>
      <div className="v2-two">
        <section className="v2-section">
          <h2>{gpu.name}</h2>
          <Facts
            items={[
              ["GPU use", fmtPct(gpu.utilPct)],
              ["Dedicated memory", gpu.dedicatedUsedMb == null ? NA : `${fmtMb(gpu.dedicatedUsedMb)}${gpu.dedicatedTotalMb ? ` of ${fmtMb(gpu.dedicatedTotalMb)}` : ""}`],
              ["Shared memory", fmtMb(gpu.sharedUsedMb)],
              ["Temperature", gpu.tempC == null ? NA : `${Math.round(gpu.tempC)} °C`],
              ["Power", gpu.powerW == null ? NA : `${gpu.powerW < 10 ? gpu.powerW.toFixed(1) : Math.round(gpu.powerW)} W`],
            ]}
          />
        </section>
        <section className="v2-section">
          <h2>Engines</h2>
          {gpu.engines.length ? (
            <div>
              {[...gpu.engines].sort((a, b) => b.pct - a.pct || a.name.localeCompare(b.name)).map((e) => (
                <BarRow key={e.name} label={engineName(e.name)} value={e.pct} max={100} text={fmtPct(e.pct)} />
              ))}
            </div>
          ) : (
            <p className="v2-note">{past ? "The use of each engine isn't kept for this moment." : "The driver states no engine counters for this GPU."}</p>
          )}
        </section>
      </div>
      {!past && <Models models={models} onApp={onApp} note={gpus > 1 ? "The engine doesn't state which GPU holds a model." : undefined} />}
    </>
  );
}

export function Models({ models, onApp, note, none }: { models: LoadedModel[]; onApp: (id: string) => void; note?: string; none?: string }) {
  const cols = useMemo<Column<LoadedModel>[]>(
    () => [
      { key: "model", label: "Model", value: (m) => m.model },
      { key: "engine", label: "Engine", value: (m) => m.engine },
      { key: "vram", label: "GPU memory", value: (m) => m.vramMb, render: (m) => fmtMb(m.vramMb), title: "As stated by the engine" },
      { key: "size", label: "Total size", value: (m) => m.sizeMb, render: (m) => fmtMb(m.sizeMb), title: "GPU and system memory together, as stated by the engine" },
      { key: "ctx", label: "Context", value: (m) => m.contextLength, render: (m) => fmtNum(m.contextLength), title: "Tokens" },
      { key: "exp", label: "Unloads", value: (m) => m.expiresMs, render: (m) => fmtTime(m.expiresMs), title: "When the engine frees it if it stays unused" },
      {
        key: "pid",
        label: "Worker",
        align: "left",
        value: (m) => m.workerPid,
        render: (m) => (
          <>
            PID {m.workerPid} <Evidence kind={m.workerBasis} />
          </>
        ),
        title: "The process that holds the model",
      },
      {
        key: "clients",
        label: "Programs connected",
        value: (m) => m.clients.length || null,
        align: "left",
        always: true,
        render: (m) =>
          m.clients.length ? (
            <span className="v2-wrap">
              {m.clients.map((c, i) => (
                <span key={`${c.appId} ${c.pid}`}>
                  {i > 0 && ", "}
                  <button className="v2-link" onClick={(e) => (e.stopPropagation(), onApp(c.appId))} title={`PID ${c.pid}, ${c.open ? "connected now" : `last seen ${fmtTime(c.lastMs)}`}`}>
                    {c.name}
                  </button>
                  <span className="v2-dim"> {c.open ? "now" : fmtAgo(c.lastMs)}</span>
                </span>
              ))}
            </span>
          ) : (
            <span className="v2-dim">None seen</span>
          ),
      },
    ],
    [onApp],
  );
  const shared = models.some((m) => m.clients.length > 1);
  return (
    <section className="v2-section">
      <h2>Loaded AI models</h2>
      {models.length ? (
        <>
          <Table label="Loaded AI models" rows={models} rowKey={(m) => `${m.engine} ${m.model}`} columns={cols} defaultSort={{ key: "vram", dir: "desc" }} />
          <p className="v2-note">
            {shared ? "The connected programs share one worker process, and the GPU counts the worker only. So GPU use isn't split between them." : "GPU use is counted for the worker process, not for the program that sent the request."} {note}
          </p>
        </>
      ) : (
        <p className="v2-note">{none ?? "No local AI engine reports a loaded model."}</p>
      )}
    </section>
  );
}

interface MemLine { key: string; name: string; mb: number | null; text: string }
/** The lines that, taken from "in use", leave residualMb; largest first */
const memParts = (m: MemoryDetail): MemLine[] =>
  [
    { key: "ws", name: "Programs, private", mb: m.processPrivateWsMb, text: "Held in RAM by one program each. Memory that programs share isn't in it." },
    { key: "comp", name: "Compressed by Windows", mb: m.compressedMb, text: "Memory of programs that Windows squeezed to save room. It doesn't say whose it is." },
    { key: "np", name: "Kernel, always in RAM", mb: m.kernelNonpagedMb, text: "Windows and drivers." },
    { key: "pp", name: "Kernel, pageable", mb: m.kernelPagedMb, text: "Windows and drivers; part of it may be in the page file." },
    { key: "mod", name: "Modified", mb: m.modifiedMb, text: "Waits to be written to disk, then becomes available." },
  ].sort((a, b) => (b.mb ?? -1) - (a.mb ?? -1));

export function MemoryPanel({ m }: { m: MemoryDetail | null }) {
  if (!m) return <Empty compact title="Memory details are not available">The memory collector returned nothing. Its state is shown at the top of this page.</Empty>;
  const parts = memParts(m);
  const line = (l: MemLine, of = m.totalMb, bar = true) => (
    <tr key={l.key}>
      <td>{l.name}</td>
      <td data-num>
        <Val>{fmtMb(l.mb)}</Val>
      </td>
      <td className="v2-mem-bar">
        {bar && (
          <span className="v2-bar" aria-hidden="true">
            {l.mb != null && l.mb > 0 && <i style={{ width: `${Math.min(100, (l.mb / Math.max(1, of)) * 100)}%` }} />}
          </span>
        )}
      </td>
      <td className="v2-dim">{l.text}</td>
    </tr>
  );
  const head = (title: string) => (
    <tr>
      <th colSpan={4} scope="colgroup">
        {title}
      </th>
    </tr>
  );
  const missing = parts.filter((l) => l.mb == null).map((l) => l.name.toLowerCase());
  const gpu = m.gpuSharedMb == null ? "" : ` GPU memory in system RAM (${fmtMb(m.gpuSharedMb)}) belongs here.`;
  const rest = m.residualMb == null ? "Can't be calculated while the programs' figure is missing." : m.residualMb < 0 ? "In use minus the lines above. Below zero because those lines overlap." : `In use minus the lines above; not measured.${gpu}`;
  const share = (mb: number) => fmtPct((mb / Math.max(1, m.inUseMb)) * 100);
  return (
    <section className="v2-section">
      <h2>Where the memory is</h2>
      {(parts[0].mb != null || m.compressedMb != null) && (
        <p>
          {parts[0].mb != null && (
            <>
              Largest item: <b>{parts[0].name.toLowerCase()}, {fmtMb(parts[0].mb)}</b> ({share(parts[0].mb)} of what is in use).{" "}
            </>
          )}
          {parts[0].key !== "comp" && m.compressedMb != null && (
            <>
              Compressed by Windows: <b>{fmtMb(m.compressedMb)}</b> ({share(m.compressedMb)}); no program's own figure shows it.
            </>
          )}
        </p>
      )}
      <table className="v2-mem">
        <tbody>
          {head(`Total: ${fmtMb(m.totalMb)}`)}
          {line({ key: "use", name: "In use", mb: m.inUseMb, text: "Total minus available. Task Manager shows the same figure." })}
          {line({ key: "avail", name: "Available", mb: m.availableMb, text: "Free, or freed at once when a program asks for it." })}
          {head("What is in use")}
          {parts.map((l) => line(l))}
          {line({ key: "rest", name: "Shared, driver and other (not itemised)", mb: m.residualMb, text: rest })}
          {head("Kept for speed, already counted as available or above")}
          {line({ key: "stand", name: "Standby", mb: m.standbyMb, text: "File data kept in case it is needed again. Counted as available." })}
          {line({ key: "cache", name: "File cache", mb: m.cacheMb, text: "Overlaps standby and modified." })}
          {head(`Promised to programs: not RAM in use. Limit: ${fmtMb(m.commitLimitMb)} (RAM plus page file)`)}
          {line({ key: "commit", name: "Committed, everything", mb: m.commitMb, text: "What Windows has promised to provide. The bar is its share of the limit." }, m.commitLimitMb)}
          {line({ key: "priv", name: "Committed, programs", mb: m.processPrivateMb, text: "What programs asked for. One can commit many gigabytes and hold little of it in RAM." }, m.commitLimitMb)}
        </tbody>
      </table>
      <p className="v2-note">
        These figures come from separate counters and overlap in places, so they aren't made to add up.
        {missing.length > 0 && ` Not available: ${missing.join(", ")}.`}
        {m.processesUnreadable > 0 && ` ${m.processesUnreadable} protected ${m.processesUnreadable === 1 ? "process couldn't be read and is" : "processes couldn't be read and are"} missing from the programs' figures.`}
      </p>
      {m.notes.length > 0 && (
        <details className="v2-note">
          <summary>More about these figures</summary>
          <ul className="v2-list">
            {m.notes.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}

export function Links({ links, onApp, self }: { links: LocalLink[]; onApp: (id: string) => void; self?: string }) {
  const cols = useMemo<Column<LocalLink>[]>(() => {
    const who = (id: string, name: string, pid: number) =>
      id === self ? (
        <span title={`PID ${pid}`}>{name}</span>
      ) : (
        <button className="v2-link" title={`PID ${pid}`} onClick={() => onApp(id)}>
          {name}
        </button>
      );
    return [
      { key: "client", label: "Client", value: (l) => l.clientName, render: (l) => who(l.clientId, l.clientName, l.clientPid), title: "Opened the connection" },
      { key: "server", label: "Server", value: (l) => l.serverName, render: (l) => <>→ {who(l.serverId, l.serverName, l.serverPid)}</>, title: "Accepts connections on the port" },
      { key: "port", label: "Port", value: (l) => l.port },
      { key: "n", label: "Connections", value: (l) => l.connections, render: (l) => fmtNum(l.connections) },
      { key: "state", label: "State", value: (l) => (l.open ? "Open" : "Closed") },
      { key: "first", label: "First seen", align: "right", value: (l) => l.firstMs, render: (l) => fmtTime(l.firstMs) },
      { key: "last", label: "Last seen", align: "right", value: (l) => l.lastMs, render: (l) => fmtTime(l.lastMs) },
    ];
  }, [onApp, self]);
  return <Table label="Connections between programs of this computer" rows={links} rowKey={(l) => `${l.clientId} ${l.clientPid} ${l.serverId} ${l.serverPid} ${l.port}`} columns={cols} defaultSort={{ key: "last", dir: "desc" }} limit={12} />;
}

export function NetworkPanel({ s, onApp, onConnections }: { s: SystemNow; onApp: (id: string) => void; onConnections: () => void }) {
  return (
    <section className="v2-section">
      <p>
        <button className="v2-btn" onClick={onConnections}>Every connection now</button> <span className="v2-dim">Or select a program above: its Network tab lists the networks and services it reached.</span>
      </p>
      <h2>Programs talking to each other on this computer</h2>
      {s.links.length ? <Links links={s.links} onApp={onApp} /> : <p className="v2-note">No connection between two programs has been seen.</p>}
    </section>
  );
}
