// What the deck shows, live or at the replayed moment, in one shape.
import { useEffect, useMemo, useRef, useState } from "react";
import { useLivePoll, useVisible } from "../../glance/live";
import { acctReport, type AcctReport } from "../../history/acctApi";
import { appIcon, moment, trafficSeries, type AppRow, type Moment, type SystemNow, type TrafficSeries } from "../api";
import { useSystem } from "../now/useSystem";
import { spanOf, useReplay, type Replay } from "./replay";

export interface Deck {
  /** what is shown: a moment, or null for live */
  at: number | null;
  live: SystemNow | null;
  past: Moment | null;
  error: string | null;
  cpu: number | null;
  mem: { used: number | null; total: number | null };
  gpus: SystemNow["gpus"];
  netIn: number | null;
  netOut: number | null;
  apps: AppRow[];
}

/** The state at `r.at`, asked for one at a time while the slider moves: the newest wish wins */
export function useMoment(r: Pick<Replay, "at" | "stepMs">): { value: Moment | null; error: string | null } {
  const [got, setGot] = useState<{ value: Moment | null; error: string | null }>({ value: null, error: null });
  const want = useRef(r);
  want.current = r;
  const busy = useRef(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => void (alive.current = false);
  }, []);
  useEffect(() => {
    if (r.at == null) return setGot({ value: null, error: null });
    if (busy.current) return;
    busy.current = true;
    (async () => {
      let done: number | null = null;
      while (alive.current && want.current.at != null && want.current.at !== done) {
        const { at, stepMs } = want.current;
        done = at;
        try {
          const value = await moment(at!, stepMs);
          if (alive.current && want.current.at != null) setGot({ value, error: null });
        } catch (e) {
          if (alive.current) setGot((g) => ({ ...g, error: String(e) }));
        }
      }
      busy.current = false;
    })();
  }, [r.at, r.stepMs]);
  return got;
}

export function useDeck(): Deck {
  const r = useReplay();
  const live = useSystem(r.at == null);
  const past = useMoment(r);
  const s = live.value ?? null, m = r.at == null ? null : past.value;
  return useMemo(() => {
    if (r.at != null)
      return { at: r.at, live: s, past: m, error: past.error, cpu: m?.cpuPct ?? null, mem: { used: m?.memMb ?? null, total: m?.memTotalMb ?? null }, gpus: m?.gpus ?? [], netIn: m?.netInBps ?? null, netOut: m?.netOutBps ?? null, apps: m?.apps ?? [] };
    return { at: null, live: s, past: null, error: live.error, cpu: s?.cpuPct ?? null, mem: { used: s?.memory?.inUseMb ?? null, total: s?.memory?.totalMb ?? null }, gpus: s?.gpus ?? [], netIn: s?.netInBps ?? null, netOut: s?.netOutBps ?? null, apps: s?.apps ?? [] };
  }, [r.at, s, m, live.error, past.error]);
}

/** The traffic of the period shown; `iface`: an interface's own counters instead of the capture */
export function useTraffic(iface: string | null): { series: TrafficSeries | null; range: [number, number]; error: string | null } {
  const r = useReplay();
  const sp = spanOf(r.span);
  const key = `${r.span} ${r.end ?? "live"} ${iface ?? ""}`;
  const { value, error } = useLivePoll(
    async () => {
      const to = r.end ?? Date.now();
      return { key, to, s: await trafficSeries({ fromMs: to - sp.ms, toMs: to, bins: sp.bins, interface: iface }) };
    },
    [key],
    r.end == null ? sp.every : 3_600_000,
  );
  const to = value?.key === key ? value.to : (r.end ?? value?.to ?? Date.now());
  return { series: value?.key === key || (value && r.end == null && value.key.startsWith(`${r.span} live`)) ? value.s : null, range: [to - sp.ms, to], error };
}

const EQ_BINS = 56;
/** The last 112 seconds in steps of 2, or those before the replayed moment (null: no recording) */
export function useEqualizer(): (number | null)[] {
  const r = useReplay();
  const { value } = useLivePoll(
    async () => {
      const to = r.at ?? Date.now();
      const s = await trafficSeries({ fromMs: to - EQ_BINS * 2000, toMs: to, bins: EQ_BINS, interface: null });
      return s.bins.map((b) => b && b[0] + b[1]);
    },
    [r.at],
    r.at == null ? 2000 : 3_600_000,
  );
  return value ?? [];
}

const midnight = (t: number) => new Date(t).setHours(0, 0, 0, 0);
/** The day's traffic by the interfaces' own counters, up to the moment shown */
export function useDay(): { report: AcctReport | null; error: string | null } {
  const { at } = useReplay();
  const { value, error } = useLivePoll(
    () => {
      const t = at ?? Date.now();
      return acctReport({ from: Math.floor(midnight(t) / 1000), to: Math.floor(t / 1000) + 1, granularity: at == null ? "hour" : "fivemin", interface: null });
    },
    [at],
    at == null ? 15_000 : 3_600_000,
  );
  return { report: value ?? null, error };
}

// one request per program file and session of the window; a missing icon isn't asked for again
const icons = new Map<string, string | null>();
const asked = new Set<string>();
export function useIcons(ids: string[]): (id: string) => string | null {
  const [, turn] = useState(0);
  const visible = useVisible();
  const key = ids.join("\n");
  useEffect(() => {
    if (!visible) return;
    let on = true;
    for (const id of ids.filter((i) => !asked.has(i))) {
      asked.add(id);
      appIcon(id).then(
        (url) => {
          icons.set(id, url);
          if (on && url) turn((n) => n + 1);
        },
        () => icons.set(id, null),
      );
    }
    return () => void (on = false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, visible]);
  return (id) => icons.get(id) ?? null;
}
