// The programs that use the most, now or at the replayed moment. While the pointer or the keyboard
// is in the list the rows keep their places; a triangle opens a row, the row itself the program.
import { Fragment, useMemo, useRef, useState } from "react";
import { useFocus } from "../../focus";
import type { AppRow } from "../api";
import { fmtMb, fmtPct, fmtRate, NA, NA_LONG } from "../parts/fmt";
import { bits } from "./units";

type Key = "netInBps" | "netOutBps" | "cpuPct" | "gpuPct";
const COLS: { key: Key; label: string; title: string }[] = [
  { key: "netInBps", label: "Download", title: "Received by the program" },
  { key: "netOutBps", label: "Upload", title: "Sent by the program" },
  { key: "cpuPct", label: "CPU", title: "Share of all cores" },
  { key: "gpuPct", label: "GPU", title: "Its busiest GPU engine" },
];
const LIMIT = 40;

/** A plain sign for programs whose file has no icon or can't be read */
export function AppIcon({ url, app }: { url: string | null; app: Pick<AppRow, "name" | "publisher"> }) {
  if (url) return <img className="dk-icon" src={url} alt="" />;
  if (/^microsoft/i.test(app.publisher ?? "") || /^(desktop window manager|system|windows|service host|client server|registry)/i.test(app.name))
    return (
      <svg className="dk-icon" viewBox="0 0 28 28" aria-hidden="true" fill="#1ea7fd">
        <path d="M1 4.5 12.5 3v10.5H1zM14 2.8 27 1v12.5H14zM1 15h11.5v10.5L1 24zM14 15h13v12.5L14 25.7z" />
      </svg>
    );
  return (
    <span className="dk-icon dk-mono" aria-hidden="true">
      {app.name.slice(0, 1).toUpperCase()}
    </span>
  );
}

function Rate({ v }: { v: number | null }) {
  const [n, u] = bits(v);
  return v == null ? <span title={NA_LONG}>{NA}</span> : <>{n} {u}</>;
}

export function TopApps({ apps, icon, onApp, note, title = "Top applications", empty }: { apps: AppRow[]; icon: (id: string) => string | null; onApp: (id: string) => void; note?: string | null; title?: string; empty: string }) {
  const [sort, setSort] = useState<Key>("netInBps");
  const [open, setOpen] = useState<string | null>(null);
  const [held, setHeld] = useState(false);
  const order = useRef<{ sort: Key; ids: string[] }>({ sort, ids: [] });
  const rows = useMemo(() => {
    const load = (a: AppRow) => (a.netInBps ?? 0) + (a.netOutBps ?? 0);
    const cmp = (a: AppRow, b: AppRow) => (b[sort] ?? -1) - (a[sort] ?? -1) || load(b) - load(a) || (b.cpuPct ?? -1) - (a.cpuPct ?? -1) || a.name.localeCompare(b.name);
    const list = [...apps].sort(cmp);
    if (held && order.current.sort === sort) {
      const at = new Map(order.current.ids.map((k, i) => [k, i]));
      list.sort((a, b) => (at.get(a.id) ?? 1e9) - (at.get(b.id) ?? 1e9));
    }
    order.current = { sort, ids: list.map((a) => a.id) };
    return list.slice(0, LIMIT);
  }, [apps, sort, held]);
  const chosen = useFocus().focus.appId;
  return (
    <section className="dk-panel dk-apps" aria-label={title}>
      <h2 className="dk-title">
        {title}
        {note && <small className="dk-dim">{note}</small>}
      </h2>
      <div className="dk-rows" onPointerEnter={() => setHeld(true)} onPointerLeave={() => setHeld(false)} onFocus={() => setHeld(true)} onBlur={() => setHeld(false)}>
        <table>
          <colgroup>
            <col className="c1" />
            <col className="c2" />
            <col />
            <col className="cn" />
            <col className="cn" />
            <col className="cp" />
            <col className="cp" />
          </colgroup>
          <thead>
            <tr>
              <th colSpan={3} scope="col">Application</th>
              {COLS.map((c) => (
                <th key={c.key} scope="col" aria-sort={sort === c.key ? "descending" : undefined}>
                  <button onClick={() => setSort(c.key)} title={`${c.title}. Click to rank by it`}>
                    {c.label} <i aria-hidden="true">▼</i>
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((a) => (
              <Fragment key={a.id}>
                <tr onClick={() => onApp(a.id)} aria-selected={a.id === chosen || undefined}>
                  <td className="dk-tri">
                    <button
                      aria-expanded={open === a.id}
                      aria-label={`More about ${a.name}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        setOpen(open === a.id ? null : a.id);
                      }}
                    >
                      ▶
                    </button>
                  </td>
                  <td className="dk-ic">
                    <AppIcon url={icon(a.id)} app={a} />
                  </td>
                  <td className="dk-name">
                    <button onClick={(e) => (e.stopPropagation(), onApp(a.id))} title={[a.what, a.exe].filter(Boolean).join("\n") || undefined}>
                      {a.name}
                    </button>
                  </td>
                  <td className="net"><Rate v={a.netInBps} /></td>
                  <td className="net"><Rate v={a.netOutBps} /></td>
                  <td className="pc" title={a.cpuPct == null ? NA_LONG : undefined}>{fmtPct(a.cpuPct)}</td>
                  <td className="pc" title={a.gpuPct == null ? NA_LONG : undefined}>{fmtPct(a.gpuPct)}</td>
                </tr>
                {open === a.id && (
                  <tr className="dk-more">
                    <td colSpan={2} />
                    <td colSpan={5}>
                      <span>RAM <b>{fmtMb(a.ramMb)}</b></span>
                      <span>Committed <b>{fmtMb(a.privateMb)}</b></span>
                      <span>GPU memory <b>{fmtMb(a.vramMb)}</b></span>
                      <span>I/O <b>{fmtRate(a.readBps == null && a.writeBps == null ? null : (a.readBps ?? 0) + (a.writeBps ?? 0))}</b></span>
                      {a.processes > 0 && <span>Processes <b>{a.processes}</b></span>}
                      <button className="dk-link" onClick={() => onApp(a.id)}>Open ›</button>
                    </td>
                  </tr>
                )}
              </Fragment>
            ))}
          </tbody>
        </table>
        {rows.length === 0 && <p className="dk-dim">{empty}</p>}
      </div>
    </section>
  );
}
