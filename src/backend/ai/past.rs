//! Bindu and River in the past: who reached what, from the per-second activity while it is kept
//! (15 minutes), then from the 5-minute history, then from the day's totals. Every answer says
//! which of them it used, how much of the period was recorded and which period it really covers.
//! A period without a recording is unknown, never "quiet".

#![allow(clippy::many_single_char_names)]

use super::system::readable;
use crate::backend::activity::metro::{self, Edge, Flow, Limits, MetroGraph, Node};
use crate::backend::activity::queries::{app_label, running};
use crate::backend::activity::{ActivityWindow, IntervalDetail, Lane, RATE_SECS, RETAIN_SECS, Share, TrafficFilter};
use crate::backend::{Monitor, State, app_summaries, history, unix_now};
use history::{BUCKET_SECS, Cell, History, Pair, PastBucket};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

/// Longest period one graph or window covers: nothing finer than days is kept longer.
const MAX_SECS: u64 = history::MAX_RETENTION_HOURS * 3600;
const MAX_LANES: usize = 24;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PastGraph {
    #[serde(flatten)]
    pub graph: MetroGraph,
    /// "seconds" (activity ring), "history" (5-minute steps) or "day" (the day's totals)
    pub source: &'static str,
    /// Share of the period that was recorded; 0: nothing was, which isn't "no traffic"
    pub covered: f64,
    /// Bytes of the network interface that weren't traced to a program (see [`untraced`])
    pub untraced: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PastInterval {
    #[serde(flatten)]
    pub detail: IntervalDetail,
    pub source: &'static str,
    pub untraced: u64,
    /// What of the filter this answer leaves out
    pub note: Option<String>,
}

/// The same application in the network view (`net`) and in the application pages (`id`).
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppLink {
    pub id: Option<String>,
    pub net: Option<String>,
    pub name: Option<String>,
}

/// What the network interface carried in the recorded periods of [from, to) beyond what was traced to
/// programs: the lanes' total has it, the programs don't, and the difference is said.
fn untraced(h: &History, from: u64, to: u64) -> u64 {
    let (from, to) = bucket_range(from, to);
    // over the whole period: the card and the connections are read a moment apart, so a single step may
    // have a little more of either
    let (mut all, mut traced) = (Cell::default(), Cell::default());
    for b in h.past(from, to) {
        all.add(b.total);
        b.app_service.values().for_each(|c| traced.add(*c));
    }
    all.bytes_in.saturating_sub(traced.bytes_in) + all.bytes_out.saturating_sub(traced.bytes_out)
}

const fn floor(t: u64) -> u64 {
    t - t % BUCKET_SECS
}

/// Whole buckets that hold [from, to).
fn bucket_range(from: u64, to: u64) -> (u64, u64) {
    let from = floor(from);
    (from, floor(to.max(from + 1) + BUCKET_SECS - 1).min(from + MAX_SECS))
}

fn in_ring(from: u64, now: u64) -> bool {
    from >= now.saturating_sub(RETAIN_SECS)
}

fn some(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

/// Traffic, and the bytes of the steps in which a server name was seen in the connection itself (the
/// history notes that per pair and step, not per byte).
type Seen = (Cell, u64);

fn see(s: &mut Seen, c: Cell, observed: bool) {
    s.0.add(c);
    s.1 += if observed { c.bytes_in + c.bytes_out } else { 0 };
}

fn flow(app: &str, service: &str, asn: &str, organisation: &str, (c, observed_bytes): Seen, secs: u64) -> Flow {
    Flow {
        app: app.to_owned(),
        service: some(service),
        asn: asn.to_owned(),
        organisation: organisation.to_owned(),
        bytes_in: c.bytes_in,
        bytes_out: c.bytes_out,
        observed_bytes,
        rate_in: c.bytes_in / secs.max(1),
        rate_out: c.bytes_out / secs.max(1),
        folded: false,
    }
}

/// Joins the two halves the history keeps: programs with services, and services with networks.
fn join(programs: &[Flow], networks: &[Flow], limits: Limits, expand: &[String]) -> MetroGraph {
    let mut g = metro::build(programs, limits, expand);
    let b = metro::build(networks, limits, expand);
    // no network belongs to the first half, no program to the second
    g.nodes.retain(|n| n.kind != "network");
    g.edges.retain(|e| !e.to.starts_with("net:") && e.to != "more:net");
    let known = |g: &MetroGraph, id: &str| g.nodes.iter().any(|n| n.id == id);
    let more = known(&g, "more:svc");
    let mut edges: HashMap<(String, String), Edge> = HashMap::new();
    for mut e in b.edges.into_iter().filter(|e| e.to.starts_with("net:") || e.to == "more:net") {
        if !known(&g, &e.from) {
            if more {
                e.from = "more:svc".into();
            } else if let Some(n) = b.nodes.iter().find(|n| n.id == e.from) {
                let at = g.nodes.iter().filter(|n| n.kind != "network").count();
                g.nodes.insert(at, n.clone());
            }
        }
        if let Some(x) = edges.get_mut(&(e.from.clone(), e.to.clone())) {
            x.bytes_in += e.bytes_in;
            x.bytes_out += e.bytes_out;
            x.rate_in += e.rate_in;
            x.rate_out += e.rate_out;
            for (a, v) in x.evidence.iter_mut().zip(e.evidence) {
                *a += v;
            }
        } else {
            edges.insert((e.from.clone(), e.to.clone()), e);
        }
    }
    g.edges.extend(edges.into_values());
    g.edges.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
    g.nodes.extend(b.nodes.into_iter().filter(|n| n.kind == "network"));
    g
}

fn name_apps(s: &State, nodes: &mut [Node]) {
    let live = app_summaries(s);
    for n in nodes.iter_mut().filter(|n| n.kind == "app") {
        if let Some(grp) = n.group.as_mut() {
            grp.member_labels = grp.members.iter().map(|m| app_label(s, &live, m).0).collect();
        } else {
            let (label, kind, icon) = app_label(s, &live, &n.key);
            (n.label, n.app_kind, n.icon_key) = (label, Some(kind), icon);
        }
    }
}

/// Local midnight at or before `t`, and the next one.
fn day_of(t: u64) -> Option<(i64, i64)> {
    let z = jiff::Timestamp::from_second(i64::try_from(t).ok()?).ok()?.to_zoned(jiff::tz::TimeZone::system());
    let start = z.start_of_day().ok()?;
    Some((start.timestamp().as_second(), start.tomorrow().ok()?.start_of_day().ok()?.timestamp().as_second()))
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn history_graph(h: &History, from: u64, to: u64, now: u64, expand: &[String]) -> PastGraph {
    let (from, to) = bucket_range(from, to);
    let mut programs: HashMap<(&str, &str), Seen> = HashMap::new();
    let mut networks: HashMap<(&str, &history::NetworkKey), Seen> = HashMap::new();
    let mut seen = 0;
    for b in h.past(from, to) {
        seen += 1;
        for ((app, svc), c) in b.app_service {
            see(programs.entry((app, svc)).or_default(), *c, c.observed);
        }
        // the half with the networks doesn't note it: seen only if every program's part was
        let inferred: HashSet<&str> = b.app_service.iter().filter(|(_, c)| !c.observed && c.bytes_in + c.bytes_out > 0).map(|((_, svc), _)| svc.as_str()).collect();
        for ((svc, net), c) in b.service_network {
            see(networks.entry((svc, net)).or_default(), *c, !inferred.contains(svc.as_str()));
        }
    }
    let steps = (to.min(now + 1).max(from + 1) - from).div_ceil(BUCKET_SECS);
    let mut secs = (seen * BUCKET_SECS).min(now.saturating_sub(from));
    let mut out = PastGraph { graph: MetroGraph::default(), source: "history", covered: (seen as f64 / steps as f64).min(1.0), untraced: untraced(h, from, to) };
    let (mut a, mut b, mut span): (Vec<Flow>, Vec<Flow>, (u64, u64)) = (
        programs.into_iter().map(|((app, svc), c)| flow(app, svc, "", "", c, secs)).collect(),
        networks.into_iter().map(|((svc, n), c)| flow("", svc, &n.asn, &n.organisation, c, secs)).collect(),
        (from, to),
    );
    // older than the 5-minute history: what is kept of that day
    if seen == 0
        && h.usage(Pair::AppService, &[]).oldest.is_none_or(|o| to <= o)
        && let Some((d0, d1)) = day_of(to - 1)
    {
        let of = |pair| h.usage(pair, &[d0, d1]);
        let u = of(Pair::AppService);
        let share = u.covered.first().copied().unwrap_or(0.0);
        if share > 0.0 {
            secs = (share * (d1 - d0) as f32) as u64;
            let cell = |c: &history::UsageCell| (Cell { bytes_in: c.bytes_in, bytes_out: c.bytes_out, observed: false }, 0);
            a = u.cells.iter().map(|c| flow(&c.a, &c.b, "", "", cell(c), secs)).collect();
            b = of(Pair::ServiceNetwork).cells.iter().map(|c| flow("", &c.a, &c.b, &c.label, cell(c), secs)).collect();
            (out.source, out.covered) = ("day", f64::from(share));
            span = (u64::try_from(d0).unwrap_or(0), u64::try_from(d1).unwrap_or(0));
        }
    }
    // a stable order: the picture must not depend on how a table was walked
    a.sort_by(|x, y| (&x.app, &x.service).cmp(&(&y.app, &y.service)));
    b.sort_by(|x, y| (&x.service, &x.asn, &x.organisation).cmp(&(&y.service, &y.asn, &y.organisation)));
    out.graph = join(&a, &b, Limits::default(), expand);
    (out.graph.from, out.graph.to) = span;
    out
}

/// Whether one stored pair matches, and which program it belongs to.
struct Matcher<'a> {
    f: &'a TrafficFilter,
}
impl Matcher<'_> {
    /// The pairs that carry programs and can answer the filter: by network, or else by service.
    fn by_network(&self) -> bool {
        self.f.asn.is_some() && self.f.service.is_none()
    }
    fn app(&self, a: &str) -> bool {
        self.f.app.as_deref().is_none_or(|x| x == a)
    }
    fn service(&self, v: &str) -> bool {
        self.f.service.as_deref().is_none_or(|x| x == v)
    }
    fn network(&self, v: &str) -> bool {
        self.f.asn.as_deref().is_none_or(|x| x == v)
    }
    fn programs<'b>(&self, b: &PastBucket<'b>) -> Vec<(&'b str, Cell)> {
        if self.by_network() {
            b.app_network.iter().filter(|((a, n), _)| self.app(a) && self.network(&n.asn)).map(|((a, _), c)| (a.as_str(), *c)).collect()
        } else {
            b.app_service.iter().filter(|((a, v), _)| self.app(a) && self.service(v)).map(|((a, _), c)| (a.as_str(), *c)).collect()
        }
    }
    fn none(&self) -> bool {
        self.f.app.is_none() && self.f.service.is_none() && self.f.asn.is_none()
    }
    /// What of the filter the history can't answer
    fn unanswered(&self) -> Option<String> {
        let mut v = vec![];
        if self.f.service.is_some() && self.f.asn.is_some() {
            v.push("network (together with a service)");
        }
        if self.f.protocol.is_some() {
            v.push("protocol");
        }
        if self.f.address.is_some() {
            v.push("address");
        }
        if self.f.port.is_some() {
            v.push("port");
        }
        (!v.is_empty()).then(|| format!("The history doesn't keep what is needed to filter by {}: that part of the filter is not applied.", v.join(", ")))
    }
}

fn history_window(h: &History, from: u64, to: u64, filter: &TrafficFilter) -> ActivityWindow {
    let (from, to) = bucket_range(from, to);
    let n = usize::try_from((to - from) / BUCKET_SECS).unwrap_or(0);
    let m = Matcher { f: filter };
    let mut covered = vec![false; n];
    let mut total = vec![[0u64; 2]; n];
    let mut lanes: HashMap<&str, Vec<[u64; 2]>> = HashMap::new();
    for b in h.past(from, to) {
        let Some(i) = usize::try_from((b.start - from) / BUCKET_SECS).ok().filter(|i| *i < n) else { continue };
        covered[i] = true;
        for (app, c) in m.programs(&b) {
            let x = &mut lanes.entry(app).or_insert_with(|| vec![[0, 0]; n])[i];
            x[0] += c.bytes_in;
            x[1] += c.bytes_out;
            total[i][0] += c.bytes_in;
            total[i][1] += c.bytes_out;
        }
        if m.none() {
            total[i] = [b.total.bytes_in, b.total.bytes_out];
        }
    }
    let mut lanes: Vec<Lane> = lanes
        .into_iter()
        .map(|(app, series)| Lane {
            app: app.to_owned(),
            bytes_in: series.iter().map(|v| v[0]).sum(),
            bytes_out: series.iter().map(|v| v[1]).sum(),
            series,
            split: true,
        })
        .collect();
    lanes.sort_by(|a, b| (b.bytes_in + b.bytes_out).cmp(&(a.bytes_in + a.bytes_out)).then_with(|| a.app.cmp(&b.app)));
    crate::backend::activity::fold_lanes(&mut lanes, n);
    debug_assert!(lanes.len() <= MAX_LANES);
    let mut note = format!("Steps of {} minutes, the finest kept beyond the last {} minutes; the history holds {} hours.", BUCKET_SECS / 60, RETAIN_SECS / 60, h.retention_hours());
    if let Some(u) = m.unanswered() {
        note.push(' ');
        note.push_str(&u);
    }
    ActivityWindow {
        from,
        to,
        resolution: BUCKET_SECS,
        source: "history",
        note: Some(note),
        covered,
        total,
        lanes,
        undetermined_bytes: 0,
        ring_start: None,
        latest: None,
        paused: false,
    }
}

fn shares(map: HashMap<(&str, &str), Cell>) -> Vec<Share> {
    let mut v: Vec<Share> = map
        .into_iter()
        .filter(|(_, c)| c.bytes_in + c.bytes_out > 0)
        .map(|((key, label), c)| Share {
            key: key.to_owned(),
            label: label.to_owned(),
            bytes_in: c.bytes_in,
            bytes_out: c.bytes_out,
            observed_bytes: if c.observed { c.bytes_in + c.bytes_out } else { 0 },
        })
        .collect();
    v.sort_by(|a, b| (b.bytes_in + b.bytes_out).cmp(&(a.bytes_in + a.bytes_out)).then_with(|| a.key.cmp(&b.key)));
    v
}

fn history_interval(h: &History, from: u64, to: u64, now: u64, filter: &TrafficFilter) -> IntervalDetail {
    let (from, to) = bucket_range(from, to);
    let m = Matcher { f: filter };
    let (mut apps, mut services, mut networks) = (HashMap::new(), HashMap::new(), HashMap::new());
    let mut seen = 0;
    let mut sum = Cell::default();
    for b in h.past(from, to) {
        seen += 1;
        for (app, c) in m.programs(&b) {
            apps.entry((app, "")).or_insert_with(Cell::default).add(c);
            sum.add(c);
        }
        // the history keeps pairs: with a program its services and networks, else those of each other
        if m.f.app.is_some() || m.f.asn.is_none() {
            for ((a, v), c) in b.app_service {
                if m.app(a) && m.service(v) && m.f.asn.is_none() {
                    services.entry((v.as_str(), "")).or_insert_with(Cell::default).add(*c);
                }
            }
        } else {
            for ((v, n), c) in b.service_network {
                if m.service(v) && m.network(&n.asn) {
                    services.entry((v.as_str(), "")).or_insert_with(Cell::default).add(*c);
                }
            }
        }
        if m.f.service.is_none() {
            for ((a, n), c) in b.app_network {
                if m.app(a) && m.network(&n.asn) {
                    networks.entry((n.asn.as_str(), n.organisation.as_str())).or_insert_with(Cell::default).add(*c);
                }
            }
        } else if m.f.app.is_none() {
            for ((v, n), c) in b.service_network {
                if m.service(v) && m.network(&n.asn) {
                    networks.entry((n.asn.as_str(), n.organisation.as_str())).or_insert_with(Cell::default).add(*c);
                }
            }
        }
    }
    IntervalDetail {
        from,
        to,
        bytes_in: sum.bytes_in,
        bytes_out: sum.bytes_out,
        connections: vec![],
        more_connections: 0,
        apps: shares(apps),
        services: shares(services),
        networks: shares(networks),
        protocols: vec![],
        covered_secs: (seen * BUCKET_SECS).min(now.saturating_sub(from)),
        undetermined_bytes: 0,
        endpointless_bytes: 0,
        truncated: true,
        ring_start: None,
    }
}

impl Monitor {
    /// Applications, services and networks of [from, to), at the finest detail that is kept.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn past_graph(&self, from: u64, to: u64, expand: &[String]) -> PastGraph {
        let now = unix_now();
        let to = to.min(now + 1).max(1);
        let from = from.min(to - 1).max(to.saturating_sub(MAX_SECS));
        let s = self.lock();
        let mut g = if in_ring(from, now) {
            // the speed is that of the last seconds of the period, as live
            let flows = metro::flows(&s.activity, from, to, to.saturating_sub(RATE_SECS));
            let seen = (from..to).filter(|t| s.activity.is_covered(*t)).count();
            let mut graph = metro::build(&flows, Limits::default(), expand);
            (graph.from, graph.to) = (from, to);
            PastGraph { graph, source: "seconds", covered: seen as f64 / (to - from) as f64, untraced: 0 }
        } else {
            history_graph(&s.history, from, to, now, expand)
        };
        name_apps(&s, &mut g.graph.nodes);
        g.graph.window_secs = g.graph.to - g.graph.from;
        g.graph.ring_start = s.activity.ring_start();
        (g.graph.paused, g.graph.live) = (s.paused.load(Ordering::Relaxed), running(&s));
        g
    }

    /// River's lanes: as [`Monitor::activity_window`] while the seconds are kept; before that every
    /// application of the 5-minute history, in both directions.
    #[must_use]
    pub fn river_window(&self, from: u64, to: u64, filter: &TrafficFilter) -> ActivityWindow {
        let now = unix_now();
        let to = to.min(now + 1).max(from);
        // a window that only just reaches past the kept seconds still shows seconds; what is no longer
        // kept in them is a gap (two spare seconds: the clock may move on before the next line)
        if in_ring(from + 60, now) {
            let start = from.max(now.saturating_sub(RETAIN_SECS) + 2).min(to);
            let mut w = self.activity_window(start, to, filter);
            if w.resolution == 1 && w.from > from {
                let gap = usize::try_from(w.from - from).unwrap_or(0);
                w.covered.splice(0..0, std::iter::repeat_n(false, gap));
                w.total.splice(0..0, std::iter::repeat_n([0, 0], gap));
                for l in &mut w.lanes {
                    l.series.splice(0..0, std::iter::repeat_n([0, 0], gap));
                }
                w.from = from;
            }
            return w;
        }
        let s = self.lock();
        let mut w = history_window(&s.history, from, to, filter);
        (w.ring_start, w.latest, w.paused) = (s.activity.ring_start(), s.activity.latest(), s.paused.load(Ordering::Relaxed));
        w
    }

    /// What happened in [from, to), for River's side panel.
    #[must_use]
    pub fn river_interval(&self, from: u64, to: u64, filter: &TrafficFilter) -> PastInterval {
        let now = unix_now();
        if in_ring(from, now) {
            return PastInterval { detail: self.interval_detail(from, to, filter), source: "seconds", untraced: 0, note: None };
        }
        let s = self.lock();
        let m = Matcher { f: filter };
        let mut note = m.unanswered();
        if filter.app.is_some() && filter.asn.is_some() && filter.service.is_none() {
            note = Some(format!("{}Which services a program used in one network isn't kept.", note.map_or_else(String::new, |n| n + " ")));
        }
        let untraced = if m.none() { untraced(&s.history, from, to.min(now + 1)) } else { 0 };
        PastInterval { detail: history_interval(&s.history, from, to.min(now + 1), now, filter), source: "history", untraced, note }
    }

    /// The other name of an application: the network view and the application pages identify
    /// programs differently. Unknown stays unknown: a name shared by two programs links to neither.
    #[must_use]
    pub fn app_link(&self, id: &str) -> AppLink {
        let ids = self.app_ids();
        let name = |net: &str| self.lock().history.app_meta().get(net).map(|m| readable(&m.0, None, None));
        if let Some(own) = ids.get(id) {
            return AppLink { id: Some(own.clone()), net: Some(id.to_owned()), name: name(id) };
        }
        if let Some(net) = ids.iter().find(|(_, own)| own.as_str() == id).map(|(net, _)| net.clone()) {
            return AppLink { id: Some(id.to_owned()), name: name(&net), net: Some(net) };
        }
        // it doesn't run now: by the only stored program of the same name
        let stored = |q: &str, v: &str| -> Option<(String, String)> {
            let db = super::tokens::query::read_only(&super::tokens::db_path()?).ok()?;
            let mut st = db.prepare(q).ok()?;
            let mut rows = st.query_map([v], |r| Ok((r.get(0)?, r.get(1)?))).ok()?.flatten();
            let first = rows.next()?;
            rows.next().is_none().then_some(first)
        };
        if let Some(n) = name(id) {
            let own = stored("select key, name from app where lower(name) = lower(?1) limit 2", &n);
            return AppLink { id: own.map(|o| o.0), net: Some(id.to_owned()), name: Some(n) };
        }
        let Some((own, n)) = stored("select key, name from app where key = ?1 limit 2", id) else { return AppLink::default() };
        let s = self.lock();
        let mut same = s.history.app_meta().iter().filter(|(k, m)| **k == own || m.0 == n || readable(&m.0, None, None) == n).map(|(k, _)| k.clone());
        let first = same.next();
        AppLink { net: first.filter(|_| same.next().is_none()), id: Some(own), name: Some(n) }
    }
}

#[cfg(test)]
#[path = "past_tests.rs"]
mod tests;
