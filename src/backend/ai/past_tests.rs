//! Past periods: every byte once, gaps said as gaps, filters answered or said not to be.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::backend::history::NetworkKey;

const T: u64 = 1_700_000_100 / BUCKET_SECS * BUCKET_SECS;

fn net(asn: &str) -> NetworkKey {
    NetworkKey { asn: asn.into(), organisation: if asn.is_empty() { String::new() } else { format!("Org{asn}") } }
}
fn cell(i: u64, o: u64, observed: bool) -> Cell {
    Cell { bytes_in: i, bytes_out: o, observed }
}
/// Two recorded periods with one unrecorded between them
fn history() -> History {
    let mut h = History::default();
    h.set_retention_hours(72, T);
    for (t, app, svc, asn, c) in [
        (T, "a", Some("S1"), "1", cell(1000, 10, true)),
        (T, "b", Some("S1"), "1", cell(500, 5, false)),
        (T, "b", None, "", cell(70, 7, false)),
        (T + 2 * BUCKET_SECS, "a", Some("S2"), "2", cell(300, 3, false)),
    ] {
        h.record(t, app, svc, net(asn), c);
        h.record_total(t, c.bytes_in, c.bytes_out);
    }
    h
}

#[test]
fn a_past_graph_counts_every_byte_once_on_each_side() {
    let s = history();
    let g = history_graph(&s, T, T + 3 * BUCKET_SECS, T + 9000, &[]);
    let sum = |a: &str| -> u64 { g.graph.edges.iter().filter(|e| e.from.starts_with(a)).map(|e| e.bytes_in + e.bytes_out).sum() };
    assert_eq!((sum("app:"), sum("svc:")), (1895, 1895));
    assert_eq!((g.graph.bytes_in, g.graph.bytes_out), (1870, 25));
    assert_eq!(g.source, "history");
    // one of the three periods was not recorded
    assert!((g.covered - 2.0 / 3.0).abs() < 1e-9);
    let kinds: Vec<&str> = g.graph.nodes.iter().map(|n| n.kind).collect();
    let mut sorted = kinds.clone();
    sorted.sort_by_key(|k| ["app", "service", "network"].iter().position(|x| x == k));
    assert_eq!(kinds, sorted, "columns in order");
    let e = g.graph.edges.iter().find(|e| e.from == "app:a" && e.to == "svc:S1").unwrap();
    assert_eq!(e.evidence, [1010, 0, 0]);
    let e = g.graph.edges.iter().find(|e| e.from == "app:b" && e.to == "svc:").unwrap();
    assert_eq!(e.confidence, "unknown");
}

#[test]
fn nothing_recorded_is_not_a_quiet_network() {
    let s = history();
    let g = history_graph(&s, T + BUCKET_SECS, T + 2 * BUCKET_SECS, T + 9000, &[]);
    assert!(g.graph.nodes.is_empty() && g.covered.abs() < 1e-9);
}

#[test]
fn many_services_fold_without_losing_an_edge() {
    let mut s = history();
    for i in 0..60_u64 {
        s.record(T, "a", Some(&format!("X{i}")), net(&format!("{}", 100 + i)), cell(10_000 + i, 1, false));
    }
    let g = history_graph(&s, T, T + BUCKET_SECS, T + 9000, &[]).graph;
    let ids: Vec<&str> = g.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(g.edges.iter().all(|e| ids.contains(&e.from.as_str()) && ids.contains(&e.to.as_str())));
    let side = |p: &[&str]| -> u64 { g.edges.iter().filter(|e| p.iter().any(|p| e.from.starts_with(p))).map(|e| e.bytes_in + e.bytes_out).sum() };
    assert_eq!(side(&["app:", "more:app"]), side(&["svc:", "more:svc"]));
}

#[test]
fn past_lanes_have_every_program_and_both_directions() {
    let s = history();
    let w = history_window(&s, T + 7, T + 2 * BUCKET_SECS + 8, &TrafficFilter::default());
    assert_eq!((w.from, w.to, w.covered.clone()), (T, T + 3 * BUCKET_SECS, vec![true, false, true]));
    let a = w.lanes.iter().find(|l| l.app == "a").unwrap();
    assert_eq!(a.series, vec![[1000, 10], [0, 0], [300, 3]]);
    assert!(a.split);
    let only = |f: TrafficFilter| history_window(&s, T, T + 3 * BUCKET_SECS, &f);
    let w = only(TrafficFilter { service: Some("S1".into()), ..TrafficFilter::default() });
    assert_eq!(w.lanes.iter().map(|l| (l.app.as_str(), l.bytes_in)).collect::<Vec<_>>(), [("a", 1000), ("b", 500)]);
    let w = only(TrafficFilter { asn: Some("2".into()), ..TrafficFilter::default() });
    assert_eq!(w.lanes.iter().map(|l| (l.app.as_str(), l.bytes_in)).collect::<Vec<_>>(), [("a", 300)]);
    assert!(!w.note.unwrap().contains("not applied"));
    assert!(only(TrafficFilter { port: Some(443), ..TrafficFilter::default() }).note.unwrap().contains("port"));
}

#[test]
fn a_past_interval_names_apps_services_and_networks() {
    let s = history();
    let d = history_interval(&s, T, T + 60, T + 9000, &TrafficFilter { app: Some("b".into()), ..TrafficFilter::default() });
    assert_eq!((d.bytes_in, d.bytes_out, d.covered_secs, d.truncated), (570, 12, 300, true));
    assert_eq!(d.services.iter().map(|x| (x.key.as_str(), x.bytes_in)).collect::<Vec<_>>(), [("S1", 500), ("", 70)]);
    assert_eq!(d.networks.iter().map(|x| (x.key.as_str(), x.label.as_str())).collect::<Vec<_>>(), [("1", "Org1"), ("", "")]);
    assert!(d.connections.is_empty() && d.protocols.is_empty());
}

#[test]
fn traffic_without_a_program_is_said_not_dropped() {
    let mut s = history();
    assert_eq!(untraced(&s, T, T + 3 * BUCKET_SECS), 0);
    s.record_total(T, 40, 2);
    assert_eq!(untraced(&s, T, T + 3 * BUCKET_SECS), 42);
    let w = history_window(&s, T, T + 3 * BUCKET_SECS, &TrafficFilter::default());
    let g = history_graph(&s, T, T + 3 * BUCKET_SECS, T + 9000, &[]);
    let river: u64 = w.total.iter().map(|v| v[0] + v[1]).sum();
    assert_eq!(river, g.graph.bytes_in + g.graph.bytes_out + g.untraced, "River and Bindu agree");
    // counted by the connections a step earlier than by the card: not traffic without a program
    s.record(T, "a", Some("S1"), net("1"), cell(500, 0, true));
    s.record_total(T + 2 * BUCKET_SECS, 500, 0);
    assert_eq!(untraced(&s, T, T + 3 * BUCKET_SECS), 42);
}

#[test]
fn a_name_seen_once_is_not_seen_all_day() {
    let mut h = History::default();
    h.set_retention_hours(72, T);
    h.record(T, "a", Some("S"), net("1"), cell(100, 0, true));
    h.record(T + BUCKET_SECS, "a", Some("S"), net("1"), cell(900, 0, false));
    let g = history_graph(&h, T, T + 2 * BUCKET_SECS, T + 9000, &[]).graph;
    assert_eq!(g.edges.len(), 2);
    for e in &g.edges {
        assert_eq!(e.evidence, [100, 900, 0], "{} to {}", e.from, e.to);
    }
}
