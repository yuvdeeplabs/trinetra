// One program: what it is, its processes, what it depends on, what it used, its files, AI use and
// findings, all for the same period.
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { useLivePoll } from "../../glance/live";
import { appExplore, type AppExplore as Data, type Destination, type FileEvent, type Insight, type ProcRow, type Tok } from "../api";
import { useIcons, useMoment } from "../deck/data";
import { momentNote } from "../deck/note";
import { useReplay } from "../deck/replay";
import { AppIcon } from "../deck/TopApps";
import { Links, Models, SHARED_VRAM } from "../now/details";
import { appDisk } from "../now/resources";
import { BarRow, Empty, Evidence, Facts, Segments, Table, TimeChart, fmtBits, fmtBytes, fmtDateTime, fmtDuration, fmtMb, fmtNum, fmtPct, fmtRange, fmtRate, fmtTokens, fmtUsd, NA, type Column, type Range, type Series, type Unit } from "../parts";
import "./apps.css";

export interface AppExploreProps {
  id: string;
  /** the section to open on */
  tab?: string;
  fromMs: number;
  toMs: number;
  onApp: (id: string) => void;
  onSession: (id: string) => void;
  onHistory: (fromMs: number, toMs: number) => void;
  onRange: (fromMs: number, toMs: number) => void;
  onAddress: (address: string) => void;
}
const TABS = ["overview", "processes", "links", "network", "cpu", "gpu", "files", "ai", "insights"] as const;
type Tab = (typeof TABS)[number];
const SPANS = [
  { id: "900000", label: "15 min" },
  { id: "3600000", label: "1 h" },
  { id: "21600000", label: "6 h" },
  { id: "86400000", label: "24 h" },
];

export default function AppExplore(p: AppExploreProps) {
  const [tab, setTab] = useState<Tab>(() => TABS.find((t) => t === p.tab) ?? "overview");
  const icon = useIcons([p.id]);
  const poll = useLivePoll(() => appExplore(p.id, p.fromMs, p.toMs).then((d) => ({ id: p.id, d })), [p.id, p.fromMs, p.toMs], 5000);
  const d = poll.value?.id === p.id ? poll.value.d : null;

  // zooming moves the charts at once; the caller hears of it when the hand rests
  const [range, setRange] = useState<Range>([p.fromMs, p.toMs]);
  const home = useRef<Range>([p.fromMs, p.toMs]);
  const sent = useRef("");
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const props = useRef(p);
  props.current = p;
  useEffect(() => {
    if (sent.current !== `${p.fromMs} ${p.toMs}`) home.current = [p.fromMs, p.toMs];
    clearTimeout(timer.current);
    setRange([p.fromMs, p.toMs]);
  }, [p.id, p.fromMs, p.toMs]);
  useEffect(() => () => clearTimeout(timer.current), []);
  const zoom = useCallback((r: Range | null) => {
    const [a, b] = (r ?? home.current).map(Math.round) as Range;
    setRange([a, b]);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      sent.current = `${a} ${b}`;
      props.current.onRange(a, b);
    }, 300);
  }, []);
  // while a moment is replayed, a period that would end now ends there
  const { at } = useReplay();
  const was = useRef(at);
  const end = at ?? Date.now();
  useEffect(() => {
    const [a, b] = [props.current.fromMs, props.current.toMs];
    const anchor = at == null ? was.current : Date.now();
    was.current = at;
    const to = at ?? Date.now();
    if (anchor != null && Math.abs(b - anchor) < 120_000 && Math.abs(b - to) > 500) props.current.onRange(to - (b - a), to);
  }, [at, p.toMs]);
  const openApp = useCallback((id: string) => props.current.onApp(id), []);

  if (!d)
    return (
      <div className="v2">
        {poll.error ? <Empty title="This program can't be shown" action={{ label: "Try again", onClick: poll.refresh }}>{poll.error}. It may have ended before anything was recorded.</Empty> : <p className="v2-dim">Reading this program...</p>}
      </div>
    );
  const span = p.toMs - p.fromMs;
  const n = (k: number) => (k ? ` ${k}` : "");
  const tabs: { id: Tab; label: ReactNode }[] = [
    { id: "overview", label: "Overview" },
    { id: "processes", label: `Processes${n(d.procs.length)}` },
    { id: "links", label: `Dependencies${n(d.links.length)}` },
    { id: "network", label: "Network" },
    { id: "cpu", label: "CPU and memory" },
    { id: "gpu", label: "GPU" },
    { id: "files", label: `Files${n(d.files.length)}` },
    { id: "ai", label: "AI usage" },
    { id: "insights", label: `Insights${n(d.insights.length)}` },
  ];
  return (
    <div className="v2">
      <div className="v2-section">
        <div className="v2-row v2-head">
          <AppIcon url={icon(p.id)} app={d.app} />
          <h1 tabIndex={-1}>{d.app.name}</h1>
          <span className="v2-dim">{d.app.what}</span>
          <span className="v2-grow" />
          <span className="v2-row v2-tight">
          <Segments label="Period" options={SPANS} value={Math.abs(p.toMs - end) < 120_000 && SPANS.some((s) => +s.id === span) ? String(span) : null} onChange={(v) => p.onRange((at ?? Date.now()) - +v, at ?? Date.now())} />
          <button className="v2-btn" onClick={() => p.onHistory(p.fromMs, p.toMs)} title="The whole computer in this period">
            History
          </button>
          </span>
        </div>
        <p className="v2-dim">{fmtRange(range[0], range[1])}</p>
        {poll.error && <div className="v2-warnline" role="alert">The last update failed: {poll.error}. Trying again every 5 seconds.</div>}
      </div>
      <Segments tabs label="Sections" options={tabs} value={tab} onChange={setTab} />
      <div role="tabpanel" aria-label={tab} className="v2-section ap-panel">
        {tab === "overview" && <Overview d={d} />}
        {tab === "processes" && <Processes procs={d.procs} />}
        {tab === "links" && <Dependencies d={d} onApp={openApp} />}
        {tab === "network" && <Network list={d.destinations} onAddress={p.onAddress} />}
        {tab === "cpu" && <Minutes d={d} range={range} onRange={zoom} onHistory={p.onHistory} which="cpu" />}
        {tab === "gpu" && <Minutes d={d} range={range} onRange={zoom} onHistory={p.onHistory} which="gpu" />}
        {tab === "files" && <Files files={d.files} onSession={p.onSession} />}
        {tab === "ai" && <AiUse tok={d.tokens} />}
        {tab === "insights" && <Insights list={d.insights} go={p} />}
      </div>
    </div>
  );
}

const USED = { cpuPct: null, ramMb: null, privateMb: null, gpuPct: null, vramMb: null, readBps: null, writeBps: null, netInBps: null, netOutBps: null };
function Overview({ d }: { d: Data }) {
  const replay = useReplay();
  const moment = useMoment(replay);
  const { at } = replay;
  // of a past moment only its own figures are shown, never those of now
  const a = at == null ? d.app : { ...d.app, ...USED, processes: null, ...moment.value?.apps.find((x) => x.id === d.app.id), publisher: d.app.publisher, version: d.app.version, exe: d.app.exe, what: d.app.what };
  // without a running process a missing value says nothing about the program
  const why = (text: string) => <span className="v2-dim">{d.procs.length ? text : "Not known: the program isn't running now."}</span>;
  const services = [...new Set(d.procs.flatMap((p) => p.services))];
  return (
    <>
      <Facts items={[["CPU", fmtPct(a.cpuPct)], ["RAM of its own", fmtMb(a.ramMb)], ["Memory, committed", fmtMb(a.privateMb)], ["GPU", fmtPct(a.gpuPct)], ["GPU memory", fmtMb(a.vramMb)], ["Input and output", fmtRate(appDisk(a))], ["Download", fmtBits(a.netInBps)], ["Upload", fmtBits(a.netOutBps)], ["Processes", at == null ? fmtNum(a.processes) : NA]]} />
      {at != null && <p className="v2-note">Figures {momentNote({ at, past: moment.value }) ?? ""}. A dash: not recorded then.</p>}
      <section className="v2-section">
        <h2>Identity</h2>
        <dl className="v2-props">
          <dt>What it is</dt>
          <dd>{a.what ?? <span className="v2-dim">Not a component Trinetra knows.</span>}</dd>
          <dt>Publisher</dt>
          <dd>{a.publisher ? <>{a.publisher} <span className="v2-dim">(declared by the program, not verified)</span></> : why("Not available: the program declares none, or its file can't be read.")}</dd>
          <dt>Version</dt>
          <dd>{a.version ?? why("Not available: the program declares none, or its file can't be read.")}</dd>
          <dt>Program file</dt>
          <dd>{d.path ?? a.exe ?? why("Hidden by the system. Protected and system processes don't show their path to a normal user.")}</dd>
          <dt>Runs as</dt>
          <dd>{d.users.length ? d.users.join(", ") : why("The system doesn't say, which is usual for protected processes.")}</dd>
          <dt>Started</dt>
          <dd>{d.startedMs == null ? <span className="v2-dim">Not available</span> : `${fmtDateTime(d.startedMs)} (${fmtDuration(Math.floor((Date.now() - d.startedMs) / 60_000) * 60_000)} ago)`}</dd>
          <dt>Windows services</dt>
          <dd>{services.length ? services.join(", ") : why("None seen in its processes.")}</dd>
        </dl>
      </section>
    </>
  );
}

const PROC: Column<ProcRow>[] = [
  { key: "name", label: "Process", value: (p) => p.name, render: (p) => <span title={[p.exe, p.user && `Runs as ${p.user}`].filter(Boolean).join("\n") || undefined}>{p.name}</span> },
  { key: "pid", label: "PID", value: (p) => p.pid },
  { key: "cpu", label: "CPU", value: (p) => p.cpuPct, render: (p) => fmtPct(p.cpuPct), title: "% of all cores" },
  { key: "mem", label: "Committed", value: (p) => p.privateMb, render: (p) => fmtMb(p.privateMb), title: "Private memory it asked for; not the same as RAM" },
  { key: "ws", label: "In RAM", value: (p) => p.wsMb, render: (p) => fmtMb(p.wsMb), title: "What it holds in RAM now, including memory it shares with others" },
  { key: "gpu", label: "GPU", value: (p) => p.gpuPct, render: (p) => fmtPct(p.gpuPct) },
  { key: "vram", label: "GPU mem.", value: (p) => p.vramMb, render: (p) => fmtMb(p.vramMb), title: "Dedicated GPU memory. Shared surfaces are counted in each process" },
  { key: "read", label: "Read", value: (p) => p.readBps, render: (p) => fmtRate(p.readBps) },
  { key: "write", label: "Write", value: (p) => p.writeBps, render: (p) => fmtRate(p.writeBps) },
  { key: "start", label: "Started", align: "right", value: (p) => p.startedMs, render: (p) => fmtDateTime(p.startedMs) },
  { key: "svc", label: "Services", value: (p) => p.services.join(", ") || null, always: true, render: (p) => p.services.join(", ") },
];
const procKey = (p: ProcRow) => p.id;
const procParent = (p: ProcRow) => p.parentId;
function Processes({ procs }: { procs: ProcRow[] }) {
  const inside = new Set(procs.map(procKey));
  const outside = procs.filter((p) => p.parentId && !inside.has(p.parentId)).length;
  const lost = procs.filter((p) => !p.parentId).length;
  const { at } = useReplay();
  return (
    <>
      {at != null && <p className="v2-note">These are the processes of now: those of past moments aren't kept.</p>}
      <Table label="Processes" rows={procs} rowKey={procKey} parent={procParent} columns={PROC} defaultSort={{ key: "cpu", dir: "desc" }} empty={<Empty compact title="No process of this program runs now">What it used earlier is under CPU and memory.</Empty>} />
      {procs.length > 0 && (
        <p className="v2-note">
          Indented processes were started by the one above them.
          {outside > 0 && ` ${outside} ${outside === 1 ? "was" : "were"} started by another program.`}
          {lost > 0 && ` For ${lost} the starting process is unknown: it ended or can't be read.`}
          {procs.filter((p) => p.vramMb).length > 1 && ` ${SHARED_VRAM}`}
        </p>
      )}
    </>
  );
}

const destName = (d: Destination) => d.name || (d.asn ? `AS${d.asn}` : "Not identified");
const DEST: Column<Destination>[] = [
  { key: "name", label: "Name", value: destName, render: (d) => <>{destName(d)}{d.name && d.asn ? <span className="v2-dim"> AS{d.asn}</span> : null}</> },
  { key: "in", label: "Received", value: (d) => d.bytesIn, render: (d) => fmtBytes(d.bytesIn) },
  { key: "out", label: "Sent", value: (d) => d.bytesOut, render: (d) => fmtBytes(d.bytesOut) },
];

function Network({ list, onAddress }: { list: Destination[] | null; onAddress: (a: string) => void }) {
  if (!list)
    return <Empty compact title="This program's traffic can't be told apart">Several applications share its program file, or none of its traffic has been recorded. Live Sessions in Tools lists every connection.</Empty>;
  const of = (kind: Destination["kind"]) => list.filter((d) => d.kind === kind);
  const key = (d: Destination) => `${d.kind} ${d.asn} ${d.name}`;
  return (
    <>
      <section className="v2-section">
        <h2>Networks it exchanged data with</h2>
        <Table label="Networks" rows={of("network")} rowKey={key} onRow={(r) => r.asn && onAddress(`AS${r.asn}`)} columns={DEST} defaultSort={{ key: "in", dir: "desc" }} empty={<Empty compact title="No traffic recorded in this period">Traffic is stored in steps of 5 minutes.</Empty>} />
      </section>
      <section className="v2-section">
        <h2>Services</h2>
        <Table label="Services" rows={of("service")} rowKey={key} columns={DEST} defaultSort={{ key: "in", dir: "desc" }} empty={<Empty compact title="No service recognised in this period">The networks above still show where the traffic went.</Empty>} />
        <p className="v2-note">Stored in steps of 5 minutes. A network is who the address belongs to; it isn't proof of who runs the service, and says nothing about intent.</p>
      </section>
    </>
  );
}

function Dependencies({ d, onApp }: { d: Data; onApp: (id: string) => void }) {
  return (
    <>
      <section className="v2-section">
        <h2>Connections to programs on this computer</h2>
        {d.links.length ? (
          <Links links={d.links} onApp={onApp} self={d.app.id} />
        ) : (
          <p className="v2-note">
            None was seen in this period. Trinetra looks for network connections between two programs. It can't see programs that talk through pipes, shared memory or files, and may miss very short connections, so a dependency may still exist.
          </p>
        )}
      </section>
      <Models models={d.models} onApp={onApp} none="No loaded AI model is linked to this program. A link needs a local AI engine that lists its models, and a connection from this program to it." />
    </>
  );
}

function Minutes({ d, range, onRange, onHistory, which }: { d: Data; range: Range; onRange: (r: Range | null) => void; onHistory: (a: number, b: number) => void; which: "cpu" | "gpu" }) {
  const [cursor, setCursor] = useState<number | null>(null);
  const { t, list } = useMemo(() => {
    const make = (title: string, sub: string, unit: Unit, col: number, color: string, minTop: number) => ({ title, sub, unit, minTop, series: [{ key: "v", name: title, color, values: d.minutes.map((m) => m[col]) }] as Series[] });
    return {
      t: d.minutes.map((m) => m[0]!),
      list: which === "cpu" ? [make("CPU", "% of all cores", "pct", 1, "var(--v2-c1)", 5), make("Committed memory", "what it asked for; not all of it is in RAM", "mb", 2, "var(--v2-c1)", 64), make("Input and output", "files, pipes, devices and network together", "rate", 5, "var(--v2-c1)", 1e5)] : [make("GPU use", "% busy", "pct", 3, "var(--v2-c1)", 5), make("GPU memory", "dedicated", "mb", 4, "var(--v2-c1)", 64)],
    };
  }, [d.minutes, which]);
  if (!d.minutes.length)
    return (
      <Empty compact title="Nothing was recorded for this program in this period">
        One value a minute is kept while Trinetra runs. Choose a longer period, or wait a minute if the program has just started.
      </Empty>
    );
  const step = Math.min(...t.slice(1).map((x, i) => x - t[i]), Infinity);
  const none = list.every((c) => c.series[0].values.every((v) => v == null));
  if (none && which === "gpu") return <Empty compact title="GPU use of this program is not available">The driver stated no value for it in this period. That isn't the same as zero.</Empty>;
  return (
    <>
      {list.map((c) => (
        <TimeChart key={c.title} title={c.title} sub={c.sub} t={t} series={c.series} unit={c.unit} minTop={c.minTop} range={range} onRange={onRange} minSpanMs={5 * 60_000} cursor={cursor} onCursor={setCursor} onDoubleClick={(x) => onHistory(Math.round(x - 1_800_000), Math.round(Math.min(x + 1_800_000, Date.now())))} height={which === "cpu" ? 200 : 260} empty="Not available for this program in this period" />
      ))}
      <p className="v2-note">
        {Number.isFinite(step) && step > 90_000 ? `Averages of ${fmtDuration(step)}` : "One value a minute"}; a gap means nothing was recorded. {which === "gpu" && `${SHARED_VRAM} `}{which === "gpu" && d.models.length > 0 && "Work that this program asks a local AI engine to do is counted for the engine's worker process, not here. "}Drag to zoom, double-click for the whole computer at that time.
      </p>
    </>
  );
}

const OP = { create: "Created", modify: "Changed", rename: "Renamed", delete: "Deleted", read: "Read" };
function Files({ files, onSession }: { files: FileEvent[]; onSession: (id: string) => void }) {
  const cols = useMemo<Column<FileEvent>[]>(
    () => [
      { key: "path", label: "File", value: (f) => f.path, render: (f) => <span className="v2-wrap">{f.path}{f.from && <span className="v2-dim"> (was {f.from})</span>}</span> },
      { key: "op", label: "What", value: (f) => OP[f.op] },
      { key: "t", label: "When", align: "right", value: (f) => f.t, render: (f) => fmtDateTime(f.t, true) },
      {
        key: "how",
        label: "How the program is known",
        value: (f) => f.how,
        render: (f) => (
          <span className="v2-wrap">
            <Evidence kind={f.basis} label={f.basis === "inferred" ? "correlated" : undefined} title={f.basis === "inferred" ? "The change and the program's activity happened together" : undefined} /> {f.how}
          </span>
        ),
      },
      { key: "session", label: "AI session", value: (f) => f.session, render: (f) => <button className="v2-link" onClick={() => onSession(f.session!)}>Open</button> },
    ],
    [onSession],
  );
  if (!files.length)
    return (
      <Empty compact title="No file activity is linked to this program in this period">
        File activity is recorded only in the folders you choose in Settings. A change is linked when the program reports it itself, or when it clearly coincides with the program's activity; other changes stay without a program.
      </Empty>
    );
  const guess = files.filter((f) => f.basis === "inferred").length;
  return (
    <>
      <Table label="Files" rows={files} rowKey={(f) => `${f.t} ${f.op} ${f.path}`} columns={cols} defaultSort={{ key: "t", dir: "desc" }} limit={100} />
      {guess > 0 && <p className="v2-note">{guess} of {files.length} are correlated: the change happened while this program was active, but the system didn't name the program.</p>}
    </>
  );
}

function AiUse({ tok }: { tok: Tok | null }) {
  if (!tok)
    return (
      <Empty compact title="No AI tokens are known for this program in this period">
        Tokens are known only when the program keeps usage records Trinetra can read, or sends its requests through the local gateway. Both are set in Settings. Network traffic alone doesn't show token counts.
      </Empty>
    );
  const row = (label: string, v: number, color: string | undefined, title: string) => <BarRow label={label} value={v} max={tok.total} text={`${fmtTokens(v)}  (${fmtPct(tok.total ? (v / tok.total) * 100 : null)})`} color={color} title={title} />;
  return (
    <>
      <Facts items={[["Tokens", fmtTokens(tok.total)], ["Calls", fmtNum(tok.calls)], ["At public API prices", fmtUsd(tok.apiEquivUsd)], ["Reported cost", fmtUsd(tok.reportedUsd)], ["Failed calls", fmtNum(tok.failed)], ["Average time per call", fmtDuration(tok.latencyMsAvg)]]} />
      <section className="v2-section">
        <h2>Where the tokens went</h2>
        <div style={{ maxWidth: "50em", "--v2-bar-val": "8em" } as CSSProperties}>
          {row("Input read from cache", tok.cacheRead, undefined, "Context the provider had already stored")}
          {row("Input written to cache", tok.cacheWrite, undefined, "Context stored for later calls")}
          {row("Other input", tok.uncached, undefined, "Neither read from nor written to a cache")}
          {row("Output", tok.output, "var(--v2-c2)", "Includes reasoning")}
        </div>
        <p className="v2-note">
          {tok.reasoning != null && `Output includes ${fmtTokens(tok.reasoning)} of reasoning. `}
          {tok.unknownCalls > 0 && `${fmtNum(tok.unknownCalls)} calls stated no token counts and are missing from the sums. `}
          {tok.apiEquivUsd != null && "The API price is a comparison, not money spent under a plan."}
          {tok.unpricedCalls > 0 && ` ${fmtNum(tok.unpricedCalls)} calls use a model without a known price.`}
        </p>
      </section>
    </>
  );
}

function Insights({ list, go }: { list: Insight[]; go: AppExploreProps }) {
  const shown = list.filter((i) => !i.dismissed);
  if (!shown.length) return <Empty compact title="Nothing unusual was found for this program in this period">Findings compare the program with its own past, so a new program has none until there is enough history.</Empty>;
  const open = (l: NonNullable<Insight["link"]>) => (l.view === "app" ? go.onApp(l.id) : l.view === "session" ? go.onSession(l.id) : l.view === "address" ? go.onAddress(l.id) : go.onHistory(l.fromMs, l.toMs));
  const NAME = { app: "Open the program", session: "Open the session", address: "Open the address", history: "Show in History" };
  return (
    <ul className="v2-insights">
      {shown.map((i) => (
        <li key={i.id}>
          <div className="v2-row">
            <h3>{i.title}</h3>
            <Evidence kind={i.evidence} />
            <span className="v2-dim">{i.confidence} confidence</span>
            <span className="v2-grow" />
            <span className="v2-dim">{fmtDateTime(i.t)}{i.endMs != null && ` to ${fmtDateTime(i.endMs)}`}</span>
          </div>
          <p>{i.what}</p>
          <p className="v2-dim">{i.why}</p>
          {i.link && <button className="v2-link" onClick={() => open(i.link!)}>{NAME[i.link.view]}</button>}
        </li>
      ))}
    </ul>
  );
}
export { AppExplore };
