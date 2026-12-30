// The V2 pages as the shell mounts them: loaded when first opened, so the start isn't slower.
import { Suspense, lazy, useEffect, useState, type ReactNode } from "react";
import { useNav, type Frame, type Section } from "../nav";
import { parseTarget } from "../ui/target";
import { useFocus } from "../focus";
import { appLink } from "./api";
import Now from "./deck/Now";
import "./deck/pages.css";

const AppExplore = lazy(() => import("./apps/Explore"));
const AppsList = lazy(() => import("./apps/AppsList"));
const Resource = lazy(() => import("./now/Now"));
const Network = lazy(() => import("./network/Network"));
const Tokens = lazy(() => import("./tokens/Tokens"));
const Session = lazy(() => import("./tokens/Session"));
const Insights = lazy(() => import("./insights/Insights"));
const AiIntegration = lazy(() => import("./settings/AiIntegration"));
const History = lazy(() => import("./history/History"));
const Labs = lazy(() => import("./labs/Labs"));

export const V2_SECTIONS = new Set<Section>(["now", "resource", "network", "programs", "tokens", "explore", "insights", "labs", "aisettings"]);

function Program({ id, period, tab }: { id: string; period?: [number, number]; tab?: string }) {
  const nav = useNav();
  const { focus, set } = useFocus();
  // opening a program selects it: the other views open on it, under the name they know it by
  useEffect(() => {
    if (focus.appId === id || focus.app === id) return;
    let on = true;
    appLink(id).then((l) => on && set({ app: l.net ?? undefined, appId: l.id ?? id, appLabel: l.name ?? undefined }), () => {});
    return () => void (on = false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);
  const [p, setP] = useState<[number, number]>(() => period ?? [Date.now() - 3_600_000, Date.now()]);
  const live = Math.abs(p[1] - Date.now()) < 120_000;
  // a period that ends now keeps ending now
  useEffect(() => {
    if (!live) return;
    const t = setInterval(() => document.visibilityState === "visible" && setP(([a, b]) => [a + Date.now() - b, Date.now()]), 60_000);
    return () => clearInterval(t);
  }, [live]);
  return (
    <AppExplore
      id={id}
      tab={tab}
      fromMs={p[0]}
      toMs={p[1]}
      onApp={(v2) => nav.push({ section: "programs", v2 })}
      onSession={(v2) => nav.push({ section: "tokens", v2 })}
      onHistory={(a, b) => nav.push({ section: "explore", period: [a, b] })}
      onRange={(a, b) => setP([a, b])}
      onAddress={(a) => {
        const t = parseTarget(a);
        if (t) nav.investigate(t);
      }}
    />
  );
}

/** What the pages need from the network monitor */
export interface Monitored {
  interface: string | null;
  paused: boolean;
  resume: () => void;
}

export default function V2Page({ frame, notice, net, tools }: { frame: Frame; notice?: ReactNode; net: Monitored; tools?: ReactNode }) {
  const nav = useNav();
  const app = (v2: string) => nav.push({ section: "programs", v2 });
  const session = (v2: string) => nav.push({ section: "tokens", v2 });
  let page: ReactNode;
  switch (frame.section) {
    case "programs":
      page = frame.v2 ? <Program key={`${frame.v2} ${frame.tab ?? ""}`} id={frame.v2} period={frame.period} tab={frame.tab} /> : <AppsList onApp={app} />;
      break;
    case "resource":
      page = <Resource key={frame.v2} initial={frame.v2} onApp={app} onSession={session} onConnections={() => nav.push({ section: "sessions" })} onHistory={(a, b) => nav.push({ section: "explore", period: [a, b] })} />;
      break;
    case "network":
      page = <Network net={net} onApp={app} tools={tools} />;
      break;
    case "tokens":
      page = frame.v2 ? <Session id={frame.v2} onApp={app} /> : <Tokens onSession={session} onApp={app} />;
      break;
    case "explore":
      page = <History from={frame.period} onApp={(v2, a, b) => nav.push({ section: "programs", v2, period: [a, b] })} onProject={() => nav.push({ section: "tokens" })} onInsight={() => nav.push({ section: "insights" })} />;
      break;
    case "insights":
      page = (
        <Insights
          onLink={(l) => {
            if (l.view === "app") nav.push({ section: "programs", v2: l.id, period: [l.fromMs, l.toMs] });
            else if (l.view === "session") session(l.id);
            else if (l.view === "history") nav.push({ section: "explore", period: [l.fromMs, l.toMs] });
            else {
              const t = parseTarget(l.id);
              if (t) nav.investigate(t);
            }
          }}
        />
      );
      break;
    case "aisettings":
      page = <AiIntegration />;
      break;
    case "labs":
      page = <Labs onOpen={(section) => nav.push({ section })} />;
      break;
    default:
      page = <Now monitored={net.interface} paused={net.paused} onResume={net.resume} onApp={app} onTokens={() => nav.push({ section: "tokens" })} onResource={(v2) => nav.push({ section: "resource", v2 })} />;
  }
  if (frame.section === "now" || frame.section === "network")
    return (
      <>
        {notice}
        <Suspense fallback={null}>{page}</Suspense>
      </>
    );
  return (
    <div className="v2-page">
      {notice}
      <Suspense fallback={<p className="v2-dim">Opening…</p>}>{page}</Suspense>
    </div>
  );
}
