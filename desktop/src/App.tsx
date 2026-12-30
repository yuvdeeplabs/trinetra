import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { fetchIcon, fetchNow, serviceLabel, setPaused, type NowSnapshot } from "./api";
import About from "./About";
import AppDetail from "./AppDetail";
import { AppRow, displayName, totalOf, useStableRanking } from "./apps";
import { fetchFingerprints, sigilBins } from "./cosmos/sigils";
import { isShown, useLivePoll } from "./glance/live";
import mark from "./assets/mark.png";
import { CaptureNotice, GapNotice } from "./Now";
import Intel from "./Intel";
import Welcome from "./Welcome";
import { History, Networks, ServicePage } from "./Sections";
import ServicesView from "./cosmos/ServicesView";
import { NavContext, type Frame, type Nav, type Section } from "./nav";
import Metro from "./metro/Metro";
import Bindu from "./bindu/Bindu";
import River from "./river/River";
import Atlas from "./atlas/Atlas";
import Lab from "./lab/Lab";
import AI from "./ai/AI";
import Pulse from "./pulse/Pulse";
import { useLive } from "./live/useLive";
import { useConditions } from "./live/Instruments";
import Monitor, { type NetMode, type ResId } from "./simple/Monitor";
import { DESTS, destOf, HaloPage, InstrumentsPage, LensBar, PAGE_NAMES, Settings, Timeline } from "./simple/Simple";
import Traces from "./pulse/Traces";
import Mosaic from "./mosaic/Mosaic";
import V2Page, { V2_SECTIONS } from "./v2/Views";
import { DeckFoot, DeckTop } from "./v2/deck/Shell";
import { ReplayBar } from "./v2/deck/ReplayBar";
import { useReplay } from "./v2/deck/replay";
import { appLink } from "./v2/api";
import Tools from "./tools/Tools";
import Sessions from "./tools/Sessions";
import Explorer from "./usage/Explorer";
import FocusBar from "./ui/FocusBar";
import { FocusContext, loadFocus, saveFocus, type Focus, type FocusApi } from "./focus";
import { aiStatus } from "./ai/aiApi";
import { ContextMenuHost } from "./ui/ContextMenu";
import { SearchHost } from "./ui/Search";
import { targetLabel } from "./ui/target";

const SECTIONS: { id: Section; label: string; glyph: string }[] = [
  { id: "metro", label: "Metro", glyph: "M5 6a2 2 0 1 0 0 .1M19 18a2 2 0 1 0 0 .1M5 6h7l4 12h3M12 6v12" },
  { id: "bindu", label: "Bindu", glyph: "M2 12c4-6.5 16-6.5 20 0-4 6.5-16 6.5-20 0zM12 8.5c1.2 1 1.2 6 0 7-1.2-1-1.2-6 0-7z" },
  { id: "river", label: "River", glyph: "M3 8c3-3 6 3 9 0s6 3 9 0M3 16c3-3 6 3 9 0s6 3 9 0" },
  { id: "atlas", label: "Atlas", glyph: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18" },
  { id: "lab", label: "Packets", glyph: "M9 3h6M10 3v6l-5 10a1 1 0 0 0 1 2h12a1 1 0 0 0 1-2l-5-10V3" },
  { id: "apps", label: "Apps", glyph: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z" },
  { id: "services", label: "Services", glyph: "M4 6h16M4 12h16M4 18h10" },
  { id: "networks", label: "Networks", glyph: "M5 6a2 2 0 1 0 0 .1M19 6a2 2 0 1 0 0 .1M12 18a2 2 0 1 0 0 .1M6.5 7.5l4.5 9M17.5 7.5l-4.5 9M7 6h10" },
  { id: "history", label: "History", glyph: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2" },
];
const ABOUT = { id: "about" as const, label: "About", glyph: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v6M12 7.5v.5" };
const AI_SECTION: { id: Section; label: string; glyph: string } = { id: "ai", label: "AI", glyph: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM18 15l.8 2.2L21 18l-2.2.8L18 21l-.8-2.2L15 18l2.2-.8z" };
const PULSE_SECTION: { id: Section; label: string; glyph: string } = { id: "pulse", label: "Pulse", glyph: "M2 12h4l2-5 4 10 3-7 2 2h5" };
const NOW_SECTION: { id: Section; label: string; glyph: string } = { id: "now", label: "Now", glyph: "M4 13a8 8 0 0 1 16 0M12 13l4-4M3 17h18" };
const MOSAIC_SECTION: { id: Section; label: string; glyph: string } = { id: "mosaic", label: "Mosaic", glyph: "M3 3h10v11H3zM15 3h6v6h-6zM15 11h6v10h-6zM3 16h10v5H3z" };
const TRACES_SECTION: { id: Section; label: string; glyph: string } = { id: "traces", label: "Waterfall", glyph: "M4 5h9M7 9h10M10 13h6M8 17h12M4 5v14" };
const NAV = [NOW_SECTION, PULSE_SECTION, MOSAIC_SECTION, TRACES_SECTION, ...SECTIONS, AI_SECTION, ABOUT];

/** The sidebar in groups: watch (the computer now), investigate (dig into one thing), inventory
 * (what exists) and records (what happened). Pulse and AI only in builds with AI observability. */
function navGroups(ai: boolean): { label: string; items: (typeof NAV)[number][] }[] {
  const by = (id: Section) => NAV.find((s) => s.id === id)!;
  return [
    { label: "Watch", items: [...(ai ? [by("now"), by("mosaic"), by("pulse")] : []), by("metro"), by("bindu")] },
    { label: "Investigate", items: [...(ai ? [by("traces")] : []), by("river"), by("atlas"), by("lab")] },
    { label: "Inventory", items: [by("apps"), by("services"), by("networks"), ...(ai ? [by("ai")] : [])] },
    { label: "Records", items: [by("history")] },
  ];
}

function AllApps({ s, icons, onOpenApp }: { s: NowSnapshot; icons: Record<string, string>; onOpenApp: (id: string) => void }) {
  const apps = useStableRanking(s.apps.filter((a) => totalOf(a) > 0), totalOf);
  const max = Math.max(1, ...apps.map(totalOf));
  // the shape changes at most once per 5-minute bucket, so a slow poll is enough
  const prints = useLivePoll(() => fetchFingerprints(4), [], 60_000).value;
  const byApp = new Map((prints ?? []).map((f) => [f.app, f]));
  return (
    <>
      <header className="page-header">
        <h1 tabIndex={-1}>Apps</h1>
        <p className="subtle">
          Network use since Trinetra was opened. Each app’s sigil is drawn from its last 4 hours of traffic and glows
          while it is active.
        </p>
      </header>
      <CaptureNotice s={s} />
      {apps.length === 0 ? (
        <p className="subtle">No app has used the network since monitoring started.</p>
      ) : (
        <ul className="app-list" role="list">
          {apps.map((a) => (
            <AppRow
              key={a.id}
              app={a}
              icon={a.iconKey ? icons[a.iconKey] : undefined}
              share={totalOf(a) / max}
              totals
              onOpen={onOpenApp}
              sigil={prints ? sigilBins(a.id, byApp.get(a.id)) : undefined}
            />
          ))}
        </ul>
      )}
    </>
  );
}

const HOME_NAMES: Partial<Record<Section, string>> = {};
/** Pages of the shell that draw their own full-width layout */
const HOMES = new Set<Section>([...V2_SECTIONS, "monitor", "timeline", "halo", "instruments", "tools", "sessions", "usage"]);

/** Monitor with its live feed; the selected resource is remembered between visits */
function MonitorPage({ snapshot, appName, onOpen, onResume }: { snapshot: NowSnapshot; appName: (id: string) => string; onOpen: (where: string) => void; onResume: () => void }) {
  const s = useLive(2000, 120_000, true);
  const conditions = useConditions(s);
  const [sel, setSelState] = useState<ResId>(() => (localStorage.getItem("trinetra.monitor.sel") as ResId | null) ?? "cpu");
  const setSel = (r: ResId) => {
    localStorage.setItem("trinetra.monitor.sel", r);
    setSelState(r);
  };
  const net: NetMode =
    snapshot.state === "failed" ? { state: "off", why: snapshot.message ?? "packet capture is not running." } : snapshot.paused ? { state: "paused", resume: onResume } : { state: "on" };
  return (
    <>
      <h1 className="sr-only" tabIndex={-1}>
        Now
      </h1>
      <GapNotice s={snapshot} />
      <Monitor s={s} conditions={conditions} appName={appName} onOpen={onOpen} sel={sel} setSel={setSel} net={net} />
    </>
  );
}

function InstrumentsLive({ appName, onApp }: { appName: (id: string) => string; onApp: (id: string) => void }) {
  const s = useLive(2000, 120_000, true);
  return <InstrumentsPage s={s} appName={appName} onApp={onApp} />;
}

/** Apps, services and countries reached, as one tool with three views */
function Connections({ s, icons, appName, onOpenApp, onOpenService }: { s: NowSnapshot; icons: Record<string, string>; appName: (id: string) => string; onOpenApp: (id: string) => void; onOpenService: (name: string) => void }) {
  const [v, setV] = useState<"apps" | "services" | "networks">("apps");
  return (
    <>
      <div className="sm-seg sm-connseg" role="group" aria-label="Show">
        {(
          [
            ["apps", "Apps"],
            ["services", "Services"],
            ["networks", "Countries and networks"],
          ] as const
        ).map(([k, t]) => (
          <button key={k} aria-pressed={v === k} onClick={() => setV(k)}>
            {t}
          </button>
        ))}
      </div>
      {v === "apps" ? <AllApps s={s} icons={icons} onOpenApp={onOpenApp} /> : v === "services" ? <ServicesView appName={appName} onOpenService={onOpenService} /> : <Networks appName={appName} />}
    </>
  );
}

export default function App() {
  const [snapshot, setSnapshot] = useState<NowSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const [stack, setStack] = useState<Frame[]>([{ section: "metro" }]);
  // the AI section exists only in builds that include AI observability
  const [aiBuilt, setAiBuilt] = useState(false);
  // which shell to draw is known only after the first answer (a network-only build keeps the sidebar)
  const [shellKnown, setShellKnown] = useState(false);
  const aiRef = useRef(false);
  const [settings, setSettings] = useState(false);
  useEffect(() => {
    aiStatus()
      .then((s) => {
        setAiBuilt(s.built);
        aiRef.current = s.built;
        if (s.built) document.documentElement.dataset.shell = "deck";
        // AI builds open on Now (unless the user already moved)
        if (s.built) setStack((st) => (st.length === 1 && st[0].section === "metro" ? [{ section: "now" }] : st));
      })
      .catch(() => setAiBuilt(false))
      .finally(() => setShellKnown(true));
  }, []);
  const [focus, setFocusState] = useState<Focus>(loadFocus);
  // the shared focus belongs to the observatory (AI builds); elsewhere nothing writes it, so a
  // build without AI keeps the shipped behaviour (no focus bar, no carried selection)
  const focusApi: FocusApi = {
    focus,
    set: (patch) =>
      aiBuilt &&
      setFocusState((f) => {
        // another program without its other name: the old one's must not stay
        const n = { ...f, ...("app" in patch && patch.app !== f.app && !("appId" in patch) ? { appId: undefined, appLabel: undefined } : {}), ...patch };
        saveFocus(n);
        return n;
      }),
    clear: () =>
      setFocusState((f) => {
        const n = { range: null, liveSpan: f.liveSpan };
        saveFocus(n);
        return n;
      }),
  };
  // the selected program under the name the application pages know it by
  useEffect(() => {
    if (!aiBuilt || !focus.app || focus.appId !== undefined) return;
    const app = focus.app;
    appLink(app).then((l) => setFocusState((f) => (f.app === app && f.appId === undefined ? { ...f, appId: l.id, appLabel: l.name ?? f.appLabel } : f)), () => {});
  }, [aiBuilt, focus.app, focus.appId]);
  // a selected period belongs to the moment replayed: moving elsewhere, or back to live, ends it
  const { at } = useReplay();
  const wasAt = useRef(at);
  useEffect(() => {
    if (wasAt.current === at) return;
    wasAt.current = at;
    // (decided on the newest state: the page that moved the moment may have selected a new period with it)
    setFocusState((f) => {
      if (!f.range || (at != null && at >= f.range.from && at <= f.range.to)) return f;
      const n = { ...f, range: null };
      saveFocus(n);
      return n;
    });
  }, [at]);
  const [onboarded, setOnboarded] = useState(() => localStorage.getItem("trinetra.onboarded") === "1");
  const requested = useRef(new Set<string>());
  const content = useRef<HTMLElement>(null);
  const top = stack[stack.length - 1];

  useEffect(() => {
    let busy = false;
    const poll = async () => {
      // nothing to show while hidden or minimised: the backend keeps recording regardless
      if (busy || !isShown()) return;
      busy = true;
      try {
        setSnapshot(await fetchNow());
        setError(null);
      } catch (e) {
        setError(String(e));
      } finally {
        busy = false;
      }
    };
    poll();
    const timer = setInterval(poll, 1000);
    return () => clearInterval(timer);
  }, []);

  // fetch each executable icon once the backend has it
  useEffect(() => {
    for (const app of snapshot?.apps ?? []) {
      const key = app.iconKey;
      if (!key || requested.current.has(key)) continue;
      requested.current.add(key);
      fetchIcon(key).then((url) => {
        if (url) setIcons((m) => ({ ...m, [key]: url }));
        else setTimeout(() => requested.current.delete(key), 3000);
      });
    }
  }, [snapshot]);

  // move focus to the new page's heading so keyboard and screen-reader users follow navigation
  const viewKey = JSON.stringify(top) + stack.length;
  useLayoutEffect(() => {
    content.current?.scrollTo(0, 0);
    const t = setTimeout(() => content.current?.querySelector<HTMLElement>("h1, h2[tabindex]")?.focus(aiRef.current ? { preventScroll: true } : undefined), 0);
    return () => clearTimeout(t);
  }, [viewKey]);

  const push = (f: Omit<Frame, "section">) => setStack((s) => [...s, { section: s[s.length - 1].section, ...f }]);
  const back = () => setStack((s) => (s.length > 1 ? s.slice(0, -1) : s));

  // Glance (tray, flyout, hotkey) asks the main window to show a section: event "navigate", payload a Section
  useEffect(() => {
    const off = listen<Section>("navigate", (e) => {
      // the old names of pages that have a V2 counterpart
      const to = aiRef.current && e.payload === "apps" ? "programs" : aiRef.current && e.payload === "history" ? "explore" : e.payload;
      // AI builds: the widget's "now" is Now's overview; a tool opens over Tools, so Back leads there
      if (!aiRef.current) setStack([{ section: to }]);
      else if (to === "now" || to === "monitor") setStack([{ section: "now" }]);
      else if (V2_SECTIONS.has(to) || DESTS.some((d) => d.id === to)) setStack([{ section: to }]);
      else setStack([{ section: destOf(to) ?? "network" }, { section: to }]);
    });
    return () => {
      off.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.key === "Escape" || (e.altKey && e.key === "ArrowLeft")) && stack.length > 1) {
        e.preventDefault();
        back();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const appName = (id: string) => {
    const a = snapshot?.apps.find((x) => x.id === id);
    if (a) return displayName(a);
    if (id === "unattributed") return "Unidentified apps";
    return snapshot?.appNames.find(([k]) => k === id)?.[1] ?? id;
  };
  // every way of choosing something also makes it the shared focus, so the next lens keeps it
  const openApp = (id: string) => {
    focusApi.set({ app: id });
    push({ app: id });
  };
  const openService = (name: string) => push({ service: name });
  const resume = () => {
    setPaused(false).then(() => fetchNow().then(setSnapshot));
  };
  const nav: Nav = {
    push: (f) => setStack((s) => [...s, f]),
    go: (section) => setStack([{ section }]),
    back,
    openApp,
    openService,
    investigate: (target, atlasTab) => {
      focusApi.set({ target });
      setStack((s) => [...s, { section: "atlas", target, atlasTab }]);
    },
    filterRiver: (filter) => {
      if (filter.app) focusApi.set({ app: filter.app });
      setStack((s) => [...s, { section: "river", filter }]);
    },
    inspectPackets: (filter, startCapture) => setStack((s) => [...s, { section: "lab", filter, startCapture }]),
  };
  const label = (f: Frame) =>
    f.target
      ? targetLabel(f.target)
      : f.intel
      ? "Network intelligence"
      : f.connection
      ? "Connection"
      : f.place
        ? f.place
        : f.app
          ? appName(f.app)
          : f.service !== undefined
            ? serviceLabel(f.service)
            : ((aiBuilt ? (HOME_NAMES[f.section] ?? PAGE_NAMES[f.section]) : undefined) ?? NAV.find((s) => s.id === f.section)?.label ?? f.section);

  // the tools to look closer: part of Network, and a page of their own to come back to
  const tools = (
    <Tools
      appName={appName}
      onOpen={(section, usage) => nav.push({ section, usage })}
    />
  );
  let page;
  const lensBar = (inPage?: boolean) => lensTop && <LensBar tab={dest!} section={top.section} floating={immersive} inPage={inPage} onLens={(k) => setStack([{ section: k as Section }])} />;
  const immersive = onboarded && !!snapshot && top.section === "bindu";
  // the destination of the page at the bottom of the stack, and whether its lenses are showing
  // (Labs belong to Settings, whatever page they were opened from)
  const dest = aiBuilt && !stack.some((f) => f.section === "labs") ? destOf(stack[0].section) : null;
  // (a destination with a single lens, River, has nothing to switch: its page names itself)
  const lensTop = !!dest && stack.length === 1 && onboarded && !!snapshot && DESTS.find((d) => d.id === dest)!.lenses.length > 1;
  if (!onboarded) {
    page = (
      <Welcome
        simple={aiBuilt}
        snapshot={snapshot}
        onDone={() => {
          localStorage.setItem("trinetra.onboarded", "1");
          setOnboarded(true);
          setStack([{ section: aiBuilt ? "now" : "metro" }]);
        }}
      />
    );
  } else if (!snapshot) {
    page = (
      <>
        <h1 tabIndex={-1}>Overview</h1>
        <p className="summary" role="status">
          {error ? `The monitoring service isn’t responding (${error}).` : "Loading…"}
        </p>
      </>
    );
  } else if (aiBuilt && V2_SECTIONS.has(top.section)) {
    page = <V2Page frame={top} net={{ interface: snapshot.interface, paused: snapshot.paused, resume }} notice={top.section === "now" && <GapNotice s={snapshot} />} tools={top.section === "network" && tools} />;
  } else if (top.section === "atlas") {
    page = <Atlas target={top.target} tab={top.atlasTab} />;
  } else if (top.section === "bindu") {
    page = <Bindu appName={appName} icons={icons} />;
  } else if (top.section === "river") {
    page = <River filter={top.filter} deck={aiBuilt} icon={aiBuilt ? (id) => icons[snapshot.apps.find((a) => a.id === id)?.iconKey ?? ""] : undefined} />;
  } else if (top.section === "lab") {
    page = <Lab filter={top.filter} startCapture={top.startCapture} guided={aiBuilt} />;
  } else if (top.intel) {
    page = <Intel address={top.intel} port={top.port ?? null} appName={appName} />;
  } else if (top.app) {
    page = (
      <AppDetail
        id={top.app}
        snapshot={snapshot}
        icons={icons}
        place={top.place ?? null}
        connectionId={top.connection ?? null}
        appName={appName}
        onOpenPlace={(p) => push({ app: top.app, place: p })}
        onOpenConnection={(c) => c && push({ app: top.app, place: top.place, connection: c })}
        onOpenService={openService}
        onIntel={(address, port) => push({ intel: address, port })}
      />
    );
  } else if (top.service !== undefined) {
    page = <ServicePage name={top.service} appName={appName} onOpenApp={openApp} />;
  } else if (top.section === "about") {
    page = <About onWelcome={() => setOnboarded(false)} />;
  } else if (top.section === "apps") {
    page = <AllApps s={snapshot} icons={icons} onOpenApp={openApp} />;
  } else if (top.section === "services") {
    page = <ServicesView appName={appName} onOpenService={openService} />;
  } else if (top.section === "networks") {
    page = <Networks appName={appName} />;
  } else if (top.section === "history") {
    page = <History appName={appName} daily={aiBuilt} />;
  } else if (top.section === "ai") {
    page = <AI />;
  } else if (top.section === "monitor" && aiBuilt) {
    page = <MonitorPage snapshot={snapshot} appName={appName} onResume={resume} onOpen={(w) => (w.startsWith("app:") ? openApp(w.slice(4)) : nav.push({ section: w as Section }))} />;
  } else if (top.section === "halo" && aiBuilt) {
    page = (
      <HaloPage
        onDetail={(r) => {
          focusApi.set({ range: r });
          nav.push({ section: "pulse" });
        }}
      />
    );
  } else if (top.section === "timeline" && aiBuilt) {
    page = (
      <Timeline
        onDetail={(r) => {
          focusApi.set({ range: r });
          nav.push({ section: "pulse" });
        }}
        onUsage={() => nav.push({ section: "history" })}
      />
    );
  } else if (top.section === "tools" && aiBuilt) {
    page = tools;
  } else if (top.section === "sessions" && aiBuilt) {
    page = <Sessions appName={appName} icon={(id) => icons[snapshot.apps.find((a) => a.id === id)?.iconKey ?? ""]} />;
  } else if (top.section === "usage" && aiBuilt) {
    page = <Explorer preset={top.usage} appName={appName} />;
  } else if (top.section === "instruments" && aiBuilt) {
    page = <InstrumentsLive appName={appName} onApp={openApp} />;
  } else if (top.section === "connections") {
    page = <Connections s={snapshot} icons={icons} appName={appName} onOpenApp={openApp} onOpenService={openService} />;
  } else if (top.section === "pulse" && aiBuilt) {
    page = <Pulse appName={appName} />;
  } else if (top.section === "mosaic" && aiBuilt) {
    page = <Mosaic appName={appName} />;
  } else if (top.section === "traces" && aiBuilt) {
    page = <Traces appName={appName} />;
  } else {
    page = <Metro snapshot={snapshot} icons={icons} />;
  }

  if (!shellKnown) return <div className="shell" />;
  if (aiBuilt) {
    const home = onboarded && !!snapshot && HOMES.has(top.section) && !top.app && top.service === undefined && !top.intel;
    const deck = home && (top.section === "now" || top.section === "network");
    return (
      <NavContext.Provider value={nav}>
        <FocusContext.Provider value={focusApi}>
          <div className="sm-app dk">
            {onboarded ? (
              <DeckTop
                items={DESTS}
                tab={dest}
                onTab={(t) => {
                  // the selection and the replayed moment go along; the bar below the tabs shows and clears them
                  setStack([t === "river" ? { section: t, filter: { app: focus.app, ...(focus.range ? { from: Math.floor(focus.range.from / 1000), to: Math.ceil(focus.range.to / 1000) } : {}) } } : { section: DESTS.find((d) => d.id === t)!.lenses[0][0] as Section }]);
                }}
                settingsOpen={settings}
                onSettings={() => setSettings(!settings)}
              />
            ) : (
              <DeckTop items={[]} tab={null} onTab={() => {}} settingsOpen={false} />
            )}
            {onboarded && snapshot ? <FocusBar here={top.section} aiBuilt deck program={top.section === "programs" && !!top.v2} appName={appName} /> : null}
            <main className={deck ? "dk-main" : immersive ? "dk-main content immersive" : "dk-main content"} ref={content}>
              {deck ? (
                page
              ) : (
                <div className={immersive ? "dk-full" : "dk-panel dk-page"}>
                  {lensBar(!immersive)}
                  {stack.length > 1 && (
                    <button type="button" className={immersive ? "back sm-floatback" : "back"} onClick={back}>
                      <span aria-hidden="true">‹ </span>
                      {label(stack[stack.length - 2])}
                    </button>
                  )}
                  {page}
                  {immersive && <ReplayBar />}
                </div>
              )}
            </main>
            {onboarded && snapshot ? <DeckFoot onUsage={() => nav.push({ section: "history" })} paused={snapshot.paused} onResume={resume} /> : <span />}
            {settings && (
              <Settings
                onClose={() => setSettings(false)}
                paused={snapshot ? snapshot.paused : null}
                setPaused={(v) => setPaused(v).then(() => fetchNow().then(setSnapshot))}
                open={(sec) => {
                  setSettings(false);
                  setStack(sec === "about" || sec === "labs" || sec === "history" || sec === "aisettings" ? [{ section: stack[0].section }, { section: sec }] : [{ section: sec }]);
                }}
              />
            )}
            <ContextMenuHost />
            <SearchHost />
          </div>
        </FocusContext.Provider>
      </NavContext.Provider>
    );
  }

  return (
    <NavContext.Provider value={nav}>
    <FocusContext.Provider value={focusApi}>
    <div className="shell">
      <nav className="sidebar" aria-label="Sections">
        <div className="brand">
          <img src={mark} alt="" width={22} height={22} />
          Trinetra
        </div>
        <ul role="list">
          {[...navGroups(aiBuilt).flatMap((g) => [{ group: g.label }, ...g.items]), ABOUT].map((s) =>
            "group" in s ? (
              <li key={`g-${s.group}`} className="nav-group" aria-hidden="true">
                {s.group}
              </li>
            ) : (
            <li key={s.id} className={s.id === "about" ? "nav-end" : undefined}>
              <button
                type="button"
                className="nav-item"
                aria-current={top.section === s.id && stack.length === 1 ? "page" : undefined}
                data-active={top.section === s.id || undefined}
                onClick={() =>
                  // River opens on the shared focus: its app, and its range when one is pinned
                  setStack([
                    s.id === "river" && (focus.app || focus.range)
                      ? { section: s.id, filter: { app: focus.app, ...(focus.range ? { from: Math.floor(focus.range.from / 1000), to: Math.ceil(focus.range.to / 1000) } : {}) } }
                      : { section: s.id },
                  ])
                }
              >
                <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
                  <path d={s.glyph} />
                </svg>
                {s.label}
              </button>
            </li>
            ),
          )}
        </ul>
        {snapshot && snapshot.state !== "failed" && (
          <div className="status">
            <span className={snapshot.paused ? "pulse paused" : "pulse"} aria-hidden="true" />
            <span role="status">{snapshot.paused ? "Paused" : "Monitoring"}</span>
            <button
              type="button"
              className="link"
              onClick={() => setPaused(!snapshot.paused).then(() => fetchNow().then(setSnapshot))}
            >
              {snapshot.paused ? "Resume" : "Pause"}
            </button>
          </div>
        )}
        {snapshot && <GapNotice s={snapshot} />}
      </nav>
      <main className={immersive ? "content immersive" : "content"} ref={content}>
        {immersive ? (
          <>
            <FocusBar here={top.section} aiBuilt={aiBuilt} appName={appName} floating />
            {page}
          </>
        ) : (
          <div className="page">
            {stack.length > 1 && (
              <button type="button" className="back" onClick={back}>
                <span aria-hidden="true">‹ </span>
                {label(stack[stack.length - 2])}
              </button>
            )}
            {onboarded && snapshot && top.section !== "pulse" && top.section !== "now" && top.section !== "mosaic" && <FocusBar here={top.section} aiBuilt={aiBuilt} appName={appName} />}
            {page}
          </div>
        )}
      </main>
      <ContextMenuHost />
      <SearchHost />
    </div>
    </FocusContext.Provider>
    </NavContext.Provider>
  );
}
