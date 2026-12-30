// Live Sessions: every connection on this computer now. Plain by default (which app talks to whom,
// how much, for how long); "Addresses" adds endpoints and ports, and a row opens into everything
// known about it, with the ways to look further.
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { formatBytes } from "../api";
import { useLivePoll } from "../glance/live";
import { useNav, type TrafficFilter } from "../nav";
import { ContextTarget } from "../ui/ContextMenu";
import { CopyValue } from "../ui/CopyValue";
import { isPrivateOrSpecial, type Target } from "../ui/target";
import { useReplay } from "../v2/deck/replay";
import { duration, inDeck, liveSessions, rateText, type Session } from "./api";
import "../usage/usage.css";
import "./tools.css";

type SortId = "app" | "to" | "protocol" | "rate" | "in" | "out" | "age" | "idle";
interface View {
  q: string;
  app: string;
  protocol: string;
  where: "all" | "internet" | "local";
  idle: boolean;
  own: boolean;
  sort: SortId;
  desc: boolean;
}
const KEY = "trinetra.sessions.addresses";
const PAGE = 100;
let last: View = { q: "", app: "", protocol: "", where: "all", idle: false, own: true, sort: "rate", desc: true };

const SOURCE: Record<string, string> = { tls: "from the connection’s handshake", quic: "from the connection’s handshake", dns: "from a DNS answer", browser: "reported by the browser (older record)" };
const port = (a: string, p: number | null) => (p == null ? a : a.includes(":") ? `[${a}]:${p}` : `${a}:${p}`);
const placeOf = (s: Session) => s.hostname ?? s.service ?? (s.organisation || s.remoteAddress);
const total = (s: Session) => s.bytesIn + s.bytesOut;
const rateOf = (s: Session) => s.rateIn + s.rateOut;

export default function Sessions({ appName, icon }: { appName: (id: string) => string; icon: (id: string) => string | undefined }) {
  const replayed = useReplay().at != null;
  const nav = useNav();
  const { value, error } = useLivePoll(liveSessions, [], 1000);
  const [v, setV] = useState(last);
  last = v;
  const up = (p: Partial<View>) => setV((x) => ({ ...x, ...p }));
  const [addresses, setAddresses] = useState(() => localStorage.getItem(KEY) === "1");
  const [open, setOpen] = useState<string | null>(null);
  const [limit, setLimit] = useState(PAGE);

  const all = value?.sessions ?? [];
  const apps = useMemo(() => [...new Set(all.map((s) => s.app))].map((id) => [id, appName(id)] as const).sort((a, b) => a[1].localeCompare(b[1])), [value]);
  const protocols = useMemo(() => [...new Set(all.map((s) => s.protocol))].sort(), [value]);
  const rows = useMemo(() => {
    const words = v.q.toLowerCase().split(/\s+/).filter(Boolean);
    const text = (s: Session) =>
      [appName(s.app), s.hostname, s.service, s.organisation, s.asn && `AS${s.asn.replace(/^AS/i, "")}`, s.remoteAddress, s.localAddress, s.remotePort, s.localPort, s.protocol, s.portProtocol, s.pid].join(" ").toLowerCase();
    return all.filter((s) => {
      if (!v.idle && !s.active) return false;
      if (!v.own && s.own) return false;
      if (v.app && s.app !== v.app) return false;
      if (v.protocol && s.protocol !== v.protocol) return false;
      if (v.where !== "all" && isPrivateOrSpecial(s.remoteAddress) !== (v.where === "local")) return false;
      if (!words.length) return true;
      const t = text(s);
      return words.every((w) => t.includes(w));
    });
  }, [value, v.q, v.app, v.protocol, v.where, v.idle, v.own]);

  // the order is refreshed every three seconds, and held still while the pointer is over the table:
  // a row must not move away from under a click
  const hover = useRef(false);
  const rank = useRef<{ key: string; at: number; ids: Map<string, number> }>({ key: "", at: 0, ids: new Map() });
  const sortKey = JSON.stringify([v]);
  const ordered = useMemo(() => {
    const r = rank.current;
    if (r.key !== sortKey || (!hover.current && Date.now() - r.at > 3000)) {
      const by: Record<SortId, (s: Session) => number | string> = {
        app: (s) => appName(s.app).toLowerCase(), to: (s) => placeOf(s).toLowerCase(), protocol: (s) => s.protocol,
        rate: rateOf, in: (s) => s.bytesIn, out: (s) => s.bytesOut, age: (s) => s.observedSecs, idle: (s) => -s.idleSecs,
      };
      const f = by[v.sort];
      const sorted = [...rows].sort((a, b) => {
        const [x, y] = [f(a), f(b)];
        const c = typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
        return (v.desc ? -c : c) || total(b) - total(a) || a.id.localeCompare(b.id);
      });
      rank.current = { key: sortKey, at: Date.now(), ids: new Map(sorted.map((s, i) => [s.id, i])) };
    }
    const at = (s: Session) => rank.current.ids.get(s.id) ?? Number.MAX_SAFE_INTEGER;
    return [...rows].sort((a, b) => at(a) - at(b));
  }, [rows, sortKey]);

  const sum = (f: (s: Session) => number) => rows.reduce((a, s) => a + f(s), 0);
  const selected = open ? all.find((s) => s.id === open) : undefined;
  const lastSeen = useRef<Session | undefined>(undefined);
  if (selected) lastSeen.current = selected;
  const detail = open && lastSeen.current?.id === open ? lastSeen.current : undefined;

  const Th = ({ id, n, children, title }: { id: SortId; n?: boolean; children: ReactNode; title?: string }) => (
    <th className={n ? "n" : ""} title={title} aria-sort={v.sort === id ? (v.desc ? "descending" : "ascending") : undefined}>
      <button onClick={() => up({ sort: id, desc: v.sort === id ? !v.desc : !["app", "to", "protocol"].includes(id) })}>
        {children}
        {inDeck()
          ? (n || v.sort === id) && <i aria-hidden="true">{v.sort === id && !v.desc ? "▲" : "▼"}</i>
          : v.sort === id && <span aria-hidden="true">{v.desc ? " ↓" : " ↑"}</span>}
      </button>
    </th>
  );
  return (
    <div className="lx">
      <header className="ux-head">
        <div>
          <h1 tabIndex={-1}>Live Sessions</h1>
          <p className="ey-muted" role="status">
            {value
              ? `${rows.length.toLocaleString()} ${v.idle ? "" : "active "}${rows.length === 1 ? "connection" : "connections"} from ${new Set(rows.map((s) => s.app)).size} apps · ↓ ${rateText(sum((s) => s.rateIn))} · ↑ ${rateText(sum((s) => s.rateOut))}`
              : (error ?? "Reading connections…")}
          </p>
          {replayed && <p className="ey-muted">Connections are shown as they are now, not at the replayed moment.</p>}
        </div>
        <label className="ey-check" title="Show local and remote addresses and ports">
          <input
            type="checkbox"
            checked={addresses}
            onChange={(e) => {
              setAddresses(e.target.checked);
              localStorage.setItem(KEY, e.target.checked ? "1" : "0");
            }}
          />
          Addresses and ports
        </label>
      </header>

      <div className="lx-bar">
        <input className="lx-search" type="search" placeholder="Search apps, sites, addresses, ports" aria-label="Search connections" value={v.q} onChange={(e) => up({ q: e.target.value })} />
        <select aria-label="Application" value={v.app} onChange={(e) => up({ app: e.target.value })}>
          <option value="">All apps</option>
          {v.app && !apps.some(([id]) => id === v.app) && <option value={v.app}>{appName(v.app)}</option>}
          {apps.map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
        <select aria-label="Protocol" value={v.protocol} onChange={(e) => up({ protocol: e.target.value })}>
          <option value="">All protocols</option>
          {v.protocol && !protocols.includes(v.protocol) && <option>{v.protocol}</option>}
          {protocols.map((p) => (
            <option key={p}>{p}</option>
          ))}
        </select>
        <div className="ey-seg" role="group" aria-label="Destination">
          {(
            [
              ["all", "Everywhere"],
              ["internet", "Internet"],
              ["local", "Local network"],
            ] as const
          ).map(([k, t]) => (
            <button key={k} aria-pressed={v.where === k} onClick={() => up({ where: k })}>
              {t}
            </button>
          ))}
        </div>
        <label className="ey-check">
          <input type="checkbox" checked={v.idle} onChange={(e) => up({ idle: e.target.checked })} />
          Include quiet ones
        </label>
        <label className="ey-check">
          <input type="checkbox" checked={!v.own} onChange={(e) => up({ own: !e.target.checked })} />
          Hide Trinetra
        </label>
      </div>

      <div className={"lx-main" + (detail ? " split" : "")}>
        <div className="ux-tablewrap" onPointerEnter={() => (hover.current = true)} onPointerLeave={() => (hover.current = false)}>
          <table className="lx-table">
            <thead>
              <tr>
                <Th id="app">Application</Th>
                <Th id="to">Connected to</Th>
                <Th id="protocol">Protocol</Th>
                {addresses && <th>Local</th>}
                {addresses && <th>Remote</th>}
                <Th id="rate" n title="Data in the last second, down and up">
                  Now
                </Th>
                <Th id="in" n>
                  Received
                </Th>
                <Th id="out" n>
                  Sent
                </Th>
                <Th id="age" n title="Since Trinetra first saw it; the connection may be older">
                  Seen for
                </Th>
              </tr>
            </thead>
            <tbody>
              {ordered.slice(0, limit).map((s) => (
                <tr key={s.id} className={(s.active ? "" : "quiet") + (s.id === open ? " on" : "")} onClick={() => setOpen(s.id === open ? null : s.id)}>
                  <td>
                    <span className="lx-app">
                    {icon(s.app) ? <img src={icon(s.app)} alt="" width={16} height={16} /> : <i className="lx-noicon" />}
                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        setOpen(s.id === open ? null : s.id);
                      }}
                      aria-expanded={s.id === open}
                    >
                      {appName(s.app)}
                    </button>
                    </span>
                  </td>
                  <td className="lx-to">
                    <ContextTarget target={{ kind: "ip", value: s.remoteAddress }} filter={filterOf(s)}>
                      <span>{placeOf(s)}</span>
                    </ContextTarget>
                  </td>
                  <td>{s.protocol}</td>
                  {addresses && <td className="mono">{port(s.localAddress, s.localPort)}</td>}
                  {addresses && <td className="mono">{port(s.remoteAddress, s.remotePort)}</td>}
                  <td className="n">{rateOf(s) > 0 ? <Rate s={s} /> : <span className="unk">quiet</span>}</td>
                  <td className="n">{formatBytes(s.bytesIn)}</td>
                  <td className="n">{formatBytes(s.bytesOut)}</td>
                  <td className="n">{duration(s.observedSecs)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {value && rows.length === 0 && (
            <p className="ux-empty">
              {all.length === 0 ? "No connections right now." : "No connection matches."}{" "}
              {all.some((s) => !s.active) && !v.idle && (
                <button className="ey-link" onClick={() => up({ idle: true })}>
                  Include quiet ones
                </button>
              )}
            </p>
          )}
          {ordered.length > limit && (
            <button className="ey-link ux-all" onClick={() => setLimit(limit + PAGE * 2)}>
              Show more ({(ordered.length - limit).toLocaleString()} left)
            </button>
          )}
          {!!value?.more && <p className="ux-notes">{value.more.toLocaleString()} older quiet connections are not listed.</p>}
        </div>
        {detail && <Detail s={detail} gone={!selected} name={appName(detail.app)} onClose={() => setOpen(null)} nav={nav} onOnly={() => up({ app: detail.app })} />}
      </div>
    </div>
  );
}

const Rate = ({ s }: { s: Session }) => (
  <>
    {s.rateIn > 0 && <span className="lx-down">↓ {rateText(s.rateIn)}</span>} {s.rateOut > 0 && <span className="lx-up">↑ {rateText(s.rateOut)}</span>}
  </>
);

const filterOf = (s: Session): TrafficFilter => ({ app: s.app, address: s.remoteAddress, protocol: s.protocol, ...(s.remotePort != null ? { port: s.remotePort } : {}) });

function Detail({ s, gone, name, onClose, nav, onOnly }: { s: Session; gone: boolean; name: string; onClose: () => void; nav: ReturnType<typeof useNav>; onOnly: () => void }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopImmediatePropagation();
      e.preventDefault();
      onClose();
    };
    // before the shell's own Escape (Back)
    window.addEventListener("keydown", k, true);
    return () => window.removeEventListener("keydown", k, true);
  }, [onClose]);
  const asn = s.asn.replace(/^AS/i, "");
  const remote: Target = { kind: "ip", value: s.remoteAddress };
  const Row = ({ k, children }: { k: string; children: ReactNode }) => (
    <div>
      <dt>{k}</dt>
      <dd>{children}</dd>
    </div>
  );
  return (
    <aside className="lx-detail" aria-label="Connection details">
      <header>
        <div>
          <p className="ey-caps">{gone ? "Ended" : s.active ? "Active now" : `Quiet for ${duration(s.idleSecs)}`}</p>
          <h2>{placeOf(s)}</h2>
          <p className="ey-muted">{name}</p>
        </div>
        <button className="ey-x" onClick={onClose} aria-label="Close details">
          ×
        </button>
      </header>
      <dl>
        <Row k="Local">
          <CopyValue value={port(s.localAddress, s.localPort)} label="local address" />
        </Row>
        <Row k="Remote">
          <CopyValue value={port(s.remoteAddress, s.remotePort)} label="remote address" target={remote} />
        </Row>
        <Row k="Protocol">
          {s.protocol}
          {s.portProtocol && s.portProtocol !== "?" && s.portProtocol !== "-" && <small>port usually used for {s.portProtocol}</small>}
        </Row>
        <Row k="Name">
          {s.hostname ? (
            <>
              <CopyValue value={s.hostname} label="host name" target={{ kind: "domain", value: s.hostname }} />
              {s.hostnameSource && <small>{SOURCE[s.hostnameSource]}</small>}
            </>
          ) : (
            <span className="unk">not seen</span>
          )}
        </Row>
        <Row k="Network">
          {s.organisation || asn ? (
            <>
              {s.organisation || "Unnamed"}
              {asn && (
                <small>
                  <CopyValue value={`AS${asn}`} label="AS number" target={{ kind: "asn", value: asn }} />
                </small>
              )}
            </>
          ) : (
            <span className="unk">{isPrivateOrSpecial(s.remoteAddress) ? "your own network" : "not known"}</span>
          )}
        </Row>
        <Row k="Now">{rateOf(s) > 0 && !gone ? <Rate s={s} /> : "quiet"}</Row>
        <Row k="Received">
          {formatBytes(s.bytesIn)} <small>{s.packetsIn.toLocaleString()} packets</small>
        </Row>
        <Row k="Sent">
          {formatBytes(s.bytesOut)} <small>{s.packetsOut.toLocaleString()} packets</small>
        </Row>
        <Row k="Seen for">{duration(s.observedSecs)}</Row>
        <Row k="Process">
          {s.pid ?? <span className="unk">not known</span>}
          <small>{s.attribution === "confirmed" ? "confirmed by the system" : s.attribution === "inferred" ? "inferred" : "app not confirmed"}</small>
        </Row>
      </dl>
      <nav aria-label="Look further">
        <button onClick={() => nav.investigate(remote)}>
          Who is this address?<small>Owner, DNS, routing. Online lookups run only when you start one.</small>
        </button>
        <button onClick={() => nav.inspectPackets(filterOf(s), true)}>
          Look at its packets<small>You start the capture. Headers only, kept in memory on this computer.</small>
        </button>
        <button onClick={() => nav.filterRiver(filterOf(s))}>
          See it in River<small>The last 15 minutes of this conversation.</small>
        </button>
        <button onClick={onOnly}>
          Only {name}<small>Every connection of this app.</small>
        </button>
        <button onClick={() => nav.openApp(s.app)}>
          Open {name}<small>Destinations, services and totals.</small>
        </button>
      </nav>
    </aside>
  );
}
