// Shared navigation contract (OWNER: lead). Every surface navigates through `useNav()`, so a
// click anywhere (Metro, River, Atlas, Lab, a context menu, search) opens the same views.
import { createContext, useContext } from "react";
import type { Target } from "./ui/target";
import type { Preset } from "./usage/model";

export type Section =
  | "programs" // every program, and one program in depth (AI builds)
  | "network" // traffic, connections and the tools for them (AI builds)
  | "resource" // one resource in depth: its graph, what stands behind it (AI builds)
  | "tokens" // AI and tokens, and one session (AI builds)
  | "explore" // the history explorer (AI builds)
  | "insights" // what was out of the ordinary (AI builds)
  | "labs" // experimental views (AI builds)
  | "aisettings" // AI integration: sources, gateway, file activity (AI builds)
  | "monitor" // Monitor: pick a resource, see it (AI builds; their home)
  | "timeline" // Halo's Timeline lens: every measure as a strip, hours to 14 days (AI builds)
  | "instruments" // gauges and warning lamps (AI builds)
  | "halo" // Halo: the rhythm of the computer as a clock face (AI builds)
  | "tools" // Tools: engineering depth, the fifth destination (AI builds)
  | "sessions" // Live Sessions: every connection now (AI builds)
  | "usage" // Usage Explorer: network and AI use over time (AI builds)
  | "connections" // apps, services and countries reached, as one tool (AI builds)
  | "traces" // Waterfall: agent execution traces (AI builds)
  | "now" // Now: the live system (AI builds; their default home screen)
  | "pulse" // Pulse: everything on one clock, for investigating history (AI builds)
  | "mosaic" // Mosaic: which programs hold the processor, memory, GPUs and network (AI builds)
  | "metro" // Network Metro, the home screen of network-only builds
  | "bindu" // the observatory
  | "river" // Packet River
  | "atlas" // Internet Atlas
  | "lab" // Packet Laboratory
  | "apps"
  | "services"
  | "networks"
  | "history"
  | "ai" // AI observability (experimental; only in builds that include it)
  | "about";

/** What a traffic view is narrowed to. Every field is optional; all given fields must match. */
export interface TrafficFilter {
  app?: string; // app id as in AppSummary.id
  service?: string; // service key ("" = not identified)
  asn?: string; // digits only
  protocol?: string; // "TCP" | "UDP" | ...
  address?: string; // remote IP
  port?: number;
  /** Unix seconds, inclusive start / exclusive end */
  from?: number;
  to?: number;
}

/** Atlas tabs, so a context-menu action can open the right part directly. */
export type AtlasTab = "overview" | "registration" | "dns" | "routing" | "trace";

/** One page in the navigation stack. Exactly one of the page-specific fields is set (or none for a section root). */
export interface Frame {
  section: Section;
  app?: string;
  place?: string;
  connection?: string;
  service?: string;
  /** Legacy v0.2 intel page (kept until Atlas replaces it) */
  intel?: string;
  port?: number | null;
  /** Atlas investigation */
  target?: Target;
  atlasTab?: AtlasTab;
  /** River or Lab narrowed to a filter */
  filter?: TrafficFilter;
  /** Lab: offer to start a targeted capture for `filter` */
  startCapture?: boolean;
  /** Usage Explorer: what to open on */
  usage?: Preset;
  /** V2 pages: the program or session shown, and its period (Unix ms) */
  v2?: string;
  period?: [number, number];
  /** V2 program page: the section to open on */
  tab?: string;
}

export interface Nav {
  /** Open a page on top of the current one (Back returns) */
  push: (f: Frame) => void;
  /** Replace the stack with a section root */
  go: (section: Section) => void;
  back: () => void;
  // convenience actions used by context menus, search and visualisations
  openApp: (id: string) => void;
  openService: (name: string) => void;
  investigate: (target: Target, tab?: AtlasTab) => void;
  filterRiver: (filter: TrafficFilter) => void;
  inspectPackets: (filter: TrafficFilter, startCapture?: boolean) => void;
}

export const NavContext = createContext<Nav | null>(null);

export function useNav(): Nav {
  const nav = useContext(NavContext);
  if (!nav) throw new Error("useNav outside NavContext");
  return nav;
}
