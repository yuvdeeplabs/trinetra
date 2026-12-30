// Every program that runs now, searchable, with what it uses.
import { useMemo, useRef, useState } from "react";
import { useLivePoll } from "../../glance/live";
import { systemNow } from "../api";
import { Consumers } from "../now/Consumers";
import { Health } from "../now/Now";
import { Empty } from "../parts";

export default function AppsList({ onApp }: { onApp: (id: string) => void }) {
  const since = useRef(0); // the points aren't needed here: after the first call only new ones are sent
  const { value: s, error } = useLivePoll(
    async () => {
      const n = await systemNow(since.current);
      since.current = n.nowMs;
      return n;
    },
    [],
    3000,
  );
  const [q, setQ] = useState("");
  const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const rows = useMemo(
    () => (s?.apps ?? []).filter((a) => words.every((w) => [a.name, a.publisher, a.exe, a.what].some((t) => t?.toLowerCase().includes(w)))),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [s, words.join(" ")],
  );
  return (
    <div className="v2">
      <div className="v2-row">
        <h1>Programs</h1>
        {s && <span className="v2-dim">{words.length ? `${rows.length} of ${s.apps.length}` : `${s.apps.length} running`}</span>}
        <span className="v2-grow" />
        <input className="v2-input" type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Name, publisher or path" aria-label="Search programs" style={{ width: 260 }} />
      </div>
      {error && <div className="v2-warnline" role="alert">The last update failed: {error}. Trying again every 3 seconds.</div>}
      {s && <Health list={s.collectors.filter((c) => /process|app/i.test(`${c.id} ${c.name}`))} />}
      {!s ? (
        !error && <p className="v2-dim">Reading the running programs...</p>
      ) : s.apps.length && !rows.length ? (
        <Empty title={`No running program matches "${q.trim()}"`} action={{ label: "Clear the search", onClick: () => setQ("") }}>
          Only programs that run now are listed. History shows the ones that ended.
        </Empty>
      ) : (
        <Consumers apps={rows} sort="cpu" onApp={onApp} who maxHeight="calc(100vh - 170px)" />
      )}
    </div>
  );
}
export { AppsList };
