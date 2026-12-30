// Every program that runs now, or ran at the replayed moment, searchable, with what it uses.
import { useMemo, useRef, useState } from "react";
import { useLivePoll } from "../../glance/live";
import { systemNow } from "../api";
import { useMoment } from "../deck/data";
import { momentNote } from "../deck/note";
import { useReplay } from "../deck/replay";
import { Consumers } from "../now/Consumers";
import { Health } from "../now/Now";
import { Empty } from "../parts";
import "./apps.css";

export default function AppsList({ onApp }: { onApp: (id: string) => void }) {
  const replay = useReplay();
  const { at } = replay;
  const moment = useMoment(replay);
  const since = useRef(0); // the points aren't needed here: after the first call only new ones are sent
  const { value: s, error: liveError } = useLivePoll(
    async () => {
      const n = await systemNow(since.current);
      since.current = n.nowMs;
      return n;
    },
    [],
    3000,
    at == null,
  );
  const apps = at == null ? s?.apps : moment.value?.apps;
  const error = at == null ? liveError : moment.error;
  const [q, setQ] = useState("");
  const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const rows = useMemo(
    () => (apps ?? []).filter((a) => words.every((w) => [a.name, a.publisher, a.exe, a.what, at == null ? null : a.id].some((t) => t?.toLowerCase().includes(w)))),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [apps, words.join(" ")],
  );
  const total = apps && (apps.length > 0 || at != null) && (at == null ? `${apps.length} running` : `${apps.length} recorded`);
  return (
    <div className="v2">
      <div className="v2-row v2-head">
        <h1 tabIndex={-1}>Applications</h1>
        {apps && total && <span className="v2-dim">{words.length ? `${rows.length} of ${apps.length}` : total}</span>}
        {at != null && moment.value && <span className="v2-dim">{momentNote({ at, past: moment.value })}</span>}
        <span className="v2-grow" />
        <input className="v2-input ap-search" type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={at == null ? "Name, publisher or path" : "Name or path"} aria-label="Search programs" />
      </div>
      {error && <div className="v2-warnline" role="alert">{at == null ? `The last update failed: ${error}. Trying again every 3 seconds.` : `The replayed moment can't be read: ${error}`}</div>}
      {at == null && s && <Health list={s.collectors.filter((c) => /process|app/i.test(`${c.id} ${c.name}`))} />}
      {!apps ? (
        !error && <p className="v2-dim">{at == null ? "Reading the running programs..." : "Reading the programs of this moment..."}</p>
      ) : apps.length && !rows.length ? (
        <Empty title={`No ${at == null ? "running" : "recorded"} program matches "${q.trim()}"`} action={{ label: "Clear the search", onClick: () => setQ("") }}>
          {at == null ? "Only programs that run now are listed. History shows the ones that ended." : "Only the programs recorded at this moment are listed."}
        </Empty>
      ) : (
        <Consumers apps={rows} sort="cpu" onApp={onApp} who past={at != null} empty={at == null ? undefined : "No program was recorded at this moment"} />
      )}
      {at != null && apps && apps.length > 0 && <p className="v2-note">Of past moments, only the processor, committed memory, GPU and traffic of each program are kept.</p>}
    </div>
  );
}
export { AppsList };
