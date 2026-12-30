// Now: the instrument deck. Everything on it is the collectors' data, live or at the moment chosen
// with Time Replay; every instrument opens what is behind it.
import { useMemo, useState } from "react";
import { friendlyInterface } from "../../api";
import type { GpuDetail } from "../api";
import { shortGpu } from "../now/resources";
import { fmtMb } from "../parts/fmt";
import { Activity } from "./Activity";
import { useDeck, useEqualizer, useIcons, type Deck } from "./data";
import { AnalogGauge, Equalizer, SegmentMeter, Throughput } from "./Instruments";
import { momentNote } from "./note";
import { TokensToday } from "./TokensToday";
import { TopApps } from "./TopApps";
import "./deck.css";

const pct = (a: number | null | undefined, b: number | null | undefined) => (a == null || !b ? null : (a / b) * 100);
const PICK = "trinetra.v2.gpu";

/** The card with the most memory of its own, until another is chosen */
function useGpu(gpus: GpuDetail[]): [GpuDetail | null, number, () => void] {
  const [name, setName] = useState<string | null>(() => localStorage.getItem(PICK));
  const best = gpus.reduce((m, g, i) => ((g.dedicatedTotalMb ?? 0) > (gpus[m]?.dedicatedTotalMb ?? 0) ? i : m), 0);
  const found = gpus.findIndex((g) => g.name === name);
  const i = found >= 0 ? found : best;
  const next = () => {
    const n = gpus[(i + 1) % gpus.length]?.name;
    if (!n) return;
    localStorage.setItem(PICK, n);
    setName(n);
  };
  return [gpus[i] ?? null, i, next];
}

function Panel({ d, onResource }: { d: Deck; onResource: (id: string) => void }) {
  const [gpu, gi, next] = useGpu(d.gpus);
  const eq = useEqualizer();
  const ram = pct(d.mem.used, d.mem.total), vram = pct(gpu?.dedicatedUsedMb, gpu?.dedicatedTotalMb);
  const of = (a: number | null | undefined, b: number | null | undefined) => (a == null ? undefined : b ? `${fmtMb(a)} of ${fmtMb(b)}` : fmtMb(a));
  return (
    <section className="dk-panel dk-inst" aria-label="Instruments">
      <AnalogGauge name="CPU" pct={d.cpu} detail="All cores" onClick={() => onResource("cpu")} />
      <i className="dk-vr" />
      <AnalogGauge name="GPU" pct={gpu?.utilPct ?? null} detail={gpu?.name ?? "No GPU counter"} onClick={() => onResource(`gpu${gi}`)} />
      <i className="dk-vr" />
      <div className="dk-meters">
        <SegmentMeter name="RAM" pct={ram} detail={of(d.mem.used, d.mem.total)} onClick={() => onResource("memory")} />
        <SegmentMeter name="VRAM" pct={vram} detail={of(gpu?.dedicatedUsedMb, gpu?.dedicatedTotalMb)} onClick={() => onResource(`vram${gi}`)} />
        <button className="dk-card" onClick={d.gpus.length > 1 ? next : () => onResource(`gpu${gi}`)} title={d.gpus.length > 1 ? `${gpu?.name}. Click for the other GPU` : gpu?.name}>
          {gpu ? shortGpu(gpu.name) : "No GPU reported"}
          {gpu && <> · {gpu.tempC == null ? <span title="No temperature reported">–</span> : `${Math.round(gpu.tempC)}°C`}</>}
        </button>
      </div>
      <i className="dk-vr" />
      <button className="dk-net" onClick={() => onResource("network")} aria-label="Network">
        <span className="dk-tab">NETWORK</span>
        <span className="dk-tps">
          <Throughput label="Download" bytes={d.netIn} dir="in" />
          <i className="dk-sep" />
          <Throughput label="Upload" bytes={d.netOut} dir="out" />
        </span>
        <Equalizer values={eq} />
      </button>
    </section>
  );
}

export interface NowProps {
  monitored: string | null;
  paused: boolean;
  onResume: () => void;
  onApp: (id: string) => void;
  onTokens: () => void;
  onResource: (id: string) => void;
}

export default function Now({ monitored, paused, onResume, onApp, onTokens, onResource }: NowProps) {
  const d = useDeck();
  const ranked = useMemo(() => [...d.apps].sort((a, b) => (b.netInBps ?? 0) + (b.netOutBps ?? 0) - (a.netInBps ?? 0) - (a.netOutBps ?? 0) || (b.cpuPct ?? 0) - (a.cpuPct ?? 0)).slice(0, 40).map((a) => a.id), [d.apps]);
  const icon = useIcons(ranked);
  const note = momentNote(d);
  const collector = d.live?.collectors.find((c) => c.state === "unavailable" && c.id === "processes");
  return (
    <div className="dk-now">
      <h1 className="sr-only" tabIndex={-1}>
        Now
      </h1>
      {d.error && (
        <p className="dk-alert" role="alert">
          The last update failed: {d.error}. Trying again.
        </p>
      )}
      <Panel d={d} onResource={onResource} />
      <Activity apps={d.apps} icon={icon} onApp={onApp} monitored={monitored && friendlyInterface(monitored)} paused={paused} onResume={onResume} />
      <TopApps apps={d.apps} icon={icon} onApp={onApp} note={note} empty={d.at == null ? (collector ? `The running programs can't be read. ${collector.error ?? ""}` : d.live ? "No program was reported." : "Reading the running programs…") : d.past ? "No program was recorded at this moment." : "Reading…"} />
      <TokensToday onTokens={onTokens} />
    </div>
  );
}
