//! Live Sessions: every connection Trinetra is tracking now, both directions of one conversation in
//! one row. Read from the state the monitor already keeps; nothing extra is collected or stored.
//! Also the network side of Usage Explorer, summed from the stored history.

use super::{ACTIVE_SECS, Monitor, State, evidence, history, identify_connection, intel, own_process_tree, program_id, started_at};
use crate::networking::attribution::Confidence;
use crate::networking::types::traffic_direction::TrafficDirection;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Rows returned; the least recently active are counted in `more` beyond it.
pub const MAX_SESSIONS: usize = 1_500;
const OWN_TREE_TTL: Duration = Duration::from_secs(30);

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// Protocol, local and remote endpoint
    pub id: String,
    /// App id as in `AppSummary`
    pub app: String,
    pub pid: Option<u32>,
    pub protocol: String,
    pub local_address: IpAddr,
    pub local_port: Option<u16>,
    pub remote_address: IpAddr,
    pub remote_port: Option<u16>,
    /// Server name seen in the connection or a DNS answer
    pub hostname: Option<String>,
    pub hostname_source: Option<&'static str>,
    pub service: Option<String>,
    pub service_confidence: &'static str,
    pub organisation: String,
    pub asn: String,
    /// Protocol conventionally served on the port; not an identification
    pub port_protocol: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub packets_in: u64,
    pub packets_out: u64,
    /// Bytes in the last monitor interval (about a second)
    pub rate_in: u64,
    pub rate_out: u64,
    /// Seconds between the first and last packet Trinetra saw (the connection may be older)
    pub observed_secs: u64,
    pub idle_secs: u64,
    pub active: bool,
    pub attribution: &'static str,
    /// Belongs to Trinetra or the `WebView2` runtime it hosts
    pub own: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Sessions {
    pub sessions: Vec<Session>,
    pub more: usize,
}

/// Trinetra's own processes, looked up at most every [`OWN_TREE_TTL`] (it lists every process).
fn own_tree() -> HashSet<u32> {
    static CACHE: Mutex<Option<(Instant, HashSet<u32>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, t)) = c.as_ref()
        && at.elapsed() < OWN_TREE_TTL
    {
        return t.clone();
    }
    let t = own_process_tree();
    *c = Some((Instant::now(), t.clone()));
    t
}

/// Protocol, local endpoint, remote endpoint.
type Key = (String, IpAddr, Option<u16>, IpAddr, Option<u16>);

fn collect(s: &State, own: &HashSet<u32>) -> Sessions {
    let n = |v: u128| u64::try_from(v).unwrap_or(u64::MAX);
    let ev = s.evidence.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // the row, and when its first and last packets were seen
    let mut by: HashMap<Key, (Session, Instant, Instant)> = HashMap::new();
    for (k, v) in &s.info_traffic.map {
        let outgoing = v.traffic_direction == TrafficDirection::Outgoing;
        let (src, dst) = ((k.src_ip, k.src_port), (k.dst_ip, k.dst_port));
        let (local, remote) = if outgoing { (src, dst) } else { (dst, src) };
        let protocol = k.protocol.to_string();
        let (first, last) = (started_at(v), v.final_instant);
        let (bytes, packets, rate) = (n(v.bytes), n(v.packets), n(v.bytes.saturating_sub(v.previous_bytes)));
        let e = by.entry((protocol.clone(), local.0, local.1, remote.0, remote.1)).or_insert_with(|| {
            let (organisation, asn) = s.addresses_resolved.get(&remote.0).map_or_else(
                || {
                    let (asn, org) = intel::local_asn(remote.0).unwrap_or_default();
                    (org, asn)
                },
                |(_, h)| (h.asn.name.clone(), h.asn.code.clone()),
            );
            let (hostname, id) = identify_connection(s, &ev, k, v);
            let end = |(ip, port): (IpAddr, Option<u16>)| port.map_or_else(|| ip.to_string(), |p| std::net::SocketAddr::new(ip, p).to_string());
            let row = Session {
                id: format!("{protocol} {} {}", end(local), end(remote)),
                app: program_id(&v.program),
                pid: v.attribution.pid,
                protocol,
                local_address: local.0,
                local_port: local.1,
                remote_address: remote.0,
                remote_port: remote.1,
                hostname_source: hostname.as_ref().map(|h| match h.source {
                    evidence::HostnameSource::Tls => "tls",
                    evidence::HostnameSource::Quic => "quic",
                    evidence::HostnameSource::Dns => "dns",
                    evidence::HostnameSource::Browser => "browser",
                }),
                hostname: hostname.map(|h| h.name),
                service: id.service.map(str::to_string).or_else(|| id.website.clone()),
                service_confidence: id.confidence,
                organisation,
                asn,
                port_protocol: v.service.to_string(),
                bytes_in: 0,
                bytes_out: 0,
                packets_in: 0,
                packets_out: 0,
                rate_in: 0,
                rate_out: 0,
                observed_secs: 0,
                idle_secs: 0,
                active: false,
                attribution: match v.attribution.confidence {
                    Confidence::Confirmed => "confirmed",
                    Confidence::Inferred => "inferred",
                    Confidence::Unknown => "unknown",
                },
                own: v.attribution.pid.is_some_and(|p| own.contains(&p)),
            };
            (row, first, last)
        });
        if outgoing {
            e.0.bytes_out += bytes;
            e.0.packets_out += packets;
            e.0.rate_out += rate;
        } else {
            e.0.bytes_in += bytes;
            e.0.packets_in += packets;
            e.0.rate_in += rate;
        }
        // one direction may have been attributed before the other
        if e.0.pid.is_none() && v.attribution.pid.is_some() {
            e.0.pid = v.attribution.pid;
            e.0.app = program_id(&v.program);
            e.0.own = v.attribution.pid.is_some_and(|p| own.contains(&p));
        }
        e.1 = e.1.min(first);
        e.2 = e.2.max(last);
    }
    drop(ev);
    let mut sessions: Vec<Session> = by
        .into_values()
        .map(|(mut x, first, last)| {
            x.observed_secs = last.saturating_duration_since(first).as_secs();
            x.idle_secs = last.elapsed().as_secs();
            x.active = x.idle_secs < ACTIVE_SECS;
            x
        })
        .collect();
    let total = |x: &Session| x.bytes_in + x.bytes_out;
    sessions.sort_by(|a, b| a.idle_secs.cmp(&b.idle_secs).then_with(|| total(b).cmp(&total(a))).then_with(|| a.id.cmp(&b.id)));
    let more = sessions.len().saturating_sub(MAX_SESSIONS);
    sessions.truncate(MAX_SESSIONS);
    Sessions { sessions, more }
}

impl Monitor {
    /// Connections tracked now, most recently active first.
    #[must_use]
    pub fn sessions(&self) -> Sessions {
        let own = own_tree(); // before the lock: it lists processes
        collect(&self.lock(), &own)
    }

    /// Stored traffic of the bins between `bounds` (unix seconds) by two dimensions.
    #[must_use]
    pub fn net_usage(&self, pair: history::Pair, bounds: &[i64]) -> history::NetUsage {
        self.lock().history.usage(pair, bounds)
    }
}
