//! Flow-level process attribution shared by all platform collectors.
//!
//! A platform collector (Windows: ETW; Linux: eBPF, outgoing TCP) observes socket activity with the
//! owning process and records it in a [`FlowTable`] keyed by protocol + both socket endpoints.
//! `ProgramLookup` correlates captured flows against this table (confirmed attribution) and
//! falls back to the existing port-based `listeners` lookup (inferred attribution).

#[cfg(target_os = "linux")]
#[cfg_attr(test, allow(dead_code))]
pub mod ebpf;
#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
mod etw;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use listeners::Process;
use sniffnet_packet_parser::Protocol;

use crate::networking::types::address_port_pair::AddressPortPair;

/// How a connection's owning process was determined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Confidence {
    /// Kernel socket event matched on protocol, both endpoints, time and PID.
    Confirmed,
    /// Port-based socket-table lookup (may be stale or ambiguous).
    Inferred,
    /// Owner not determined.
    #[default]
    Unknown,
}

impl Confidence {
    pub fn symbol(self) -> &'static str {
        match self {
            Confidence::Confirmed => "✓",
            Confidence::Inferred => "~",
            Confidence::Unknown => "?",
        }
    }
}

/// Attribution attached to a connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attribution {
    pub confidence: Confidence,
    pub pid: Option<u32>,
}

impl Attribution {
    pub fn confirmed(pid: u32) -> Self {
        Self {
            confidence: Confidence::Confirmed,
            pid: Some(pid),
        }
    }

    pub fn inferred(pid: u32) -> Self {
        Self {
            confidence: Confidence::Inferred,
            pid: Some(pid),
        }
    }
}

/// Transport protocol + unordered pair of socket endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowKey {
    tcp: bool,
    a: SocketAddr,
    b: SocketAddr,
}

impl FlowKey {
    pub fn new(tcp: bool, x: SocketAddr, y: SocketAddr) -> Self {
        let x = SocketAddr::new(unmap(x.ip()), x.port());
        let y = SocketAddr::new(unmap(y.ip()), y.port());
        let (a, b) = if x <= y { (x, y) } else { (y, x) };
        Self { tcp, a, b }
    }

    pub fn from_pair(key: &AddressPortPair) -> Option<Self> {
        let tcp = match key.protocol {
            Protocol::Tcp => true,
            Protocol::Udp => false,
            _ => return None,
        };
        Some(Self::new(
            tcp,
            SocketAddr::new(key.src_ip, key.src_port?),
            SocketAddr::new(key.dst_ip, key.dst_port?),
        ))
    }
}

fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

// filled only by platform collectors (ETW on Windows, eBPF on Linux)
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
struct FlowEntry {
    process: Process,
    first_seen: Instant,
    last_seen: Instant,
    closed: bool,
}

/// Max distance between kernel observation and captured activity for a match.
const MATCH_WINDOW: Duration = Duration::from_secs(30);
/// Entries idle for longer are purged.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const RETENTION: Duration = Duration::from_secs(300);
/// In a table fed only by connect events, an open TCP flow is kept this long without news: a
/// long-lived connection keeps its owner, and an entry whose close was never seen still goes.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const CONNECT_RETENTION: Duration = Duration::from_secs(24 * 3600);
/// Hard bound on the table: past it the least recently seen entries go first.
pub const MAX_FLOWS: usize = 50_000;
/// Stale entries are purged at most this often (and whenever the table is full).
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const PURGE_EVERY: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Flows {
    map: HashMap<FlowKey, FlowEntry>,
    last_purge: Option<Instant>,
}

/// Socket activity observed by a platform collector.
#[derive(Default)]
pub struct FlowTable {
    flows: Mutex<Flows>,
    /// The collector reports only connections being made (Linux eBPF), not every send and
    /// receive: an open TCP flow stays attributed until it is closed or its tuple reused
    connect_only: bool,
}

impl FlowTable {
    /// A table fed only by connect (and close) events.
    #[must_use]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn connect_only() -> Self {
        Self { connect_only: true, ..Self::default() }
    }

    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    /// Record socket activity (send/receive/connect/accept) or a disconnect.
    pub fn record(&self, key: FlowKey, process: Process, closed: bool) {
        self.record_at(key, process, closed, Instant::now());
    }

    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    fn record_at(&self, key: FlowKey, process: Process, closed: bool, now: Instant) {
        let Ok(mut flows) = self.flows.lock() else {
            return;
        };
        let due = flows.last_purge.is_none_or(|t| now.duration_since(t) >= PURGE_EVERY);
        if due || flows.map.len() >= MAX_FLOWS {
            self.purge(&mut flows, now);
        }
        match flows.map.get_mut(&key) {
            // same 5-tuple reused by another process after a close: replace
            Some(e) if e.process.pid == process.pid || !e.closed => {
                e.last_seen = now;
                e.closed |= closed;
                if e.process.pid != process.pid {
                    // a new connection on the same tuple by another process (PID reuse or a
                    // missed close): the new owner, from now
                    e.process = process;
                    e.first_seen = now;
                }
            }
            _ => {
                flows.map.insert(
                    key,
                    FlowEntry {
                        process,
                        first_seen: now,
                        last_seen: now,
                        closed,
                    },
                );
            }
        }
    }

    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    fn purge(&self, flows: &mut Flows, now: Instant) {
        flows.last_purge = Some(now);
        let connect_only = self.connect_only;
        flows.map.retain(|k, e| {
            let keep = if connect_only && k.tcp && !e.closed { CONNECT_RETENTION } else { RETENTION };
            now.saturating_duration_since(e.last_seen) < keep
        });
        if flows.map.len() >= MAX_FLOWS {
            // still full of live entries: drop the least recently seen tenth
            let mut seen: Vec<Instant> = flows.map.values().map(|e| e.last_seen).collect();
            let cut = MAX_FLOWS / 10;
            seen.select_nth_unstable(cut);
            let limit = seen[cut];
            flows.map.retain(|_, e| e.last_seen > limit);
        }
    }

    /// Owner of the flow, if kernel activity for these endpoints overlaps `activity` in time.
    pub fn lookup(&self, key: &FlowKey, activity: Instant) -> Option<Process> {
        let flows = self.flows.lock().ok()?;
        let e = flows.map.get(key)?;
        let started = e.first_seen <= activity + MATCH_WINDOW;
        // a connect-only collector sees nothing while a connection carries traffic: an open
        // TCP flow it reported is still that process's
        let open_connection = self.connect_only && key.tcp && !e.closed;
        let overlaps = started && (open_connection || e.last_seen + MATCH_WINDOW >= activity);
        overlaps.then(|| e.process.clone())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.flows.lock().map(|f| f.map.len()).unwrap_or(0)
    }
}

/// State of the platform collector.
#[derive(Clone, Debug)]
#[cfg_attr(test, allow(dead_code))]
pub enum CollectorStatus {
    Active(&'static str),
    Unavailable(String),
}

/// Platform collector, started once per process on first use.
pub fn collector() -> &'static (Option<Arc<FlowTable>>, CollectorStatus) {
    static COLLECTOR: OnceLock<(Option<Arc<FlowTable>>, CollectorStatus)> = OnceLock::new();
    COLLECTOR.get_or_init(|| {
        #[cfg(windows)]
        {
            let table = Arc::new(FlowTable::default());
            match etw::start(table.clone()) {
                Ok(()) => (Some(table), CollectorStatus::Active("ETW Kernel-Network")),
                Err(e) => (None, CollectorStatus::Unavailable(e)),
            }
        }
        #[cfg(target_os = "linux")]
        {
            let table = Arc::new(FlowTable::connect_only());
            match ebpf::start(table.clone()) {
                Ok(()) => (Some(table), CollectorStatus::Active("eBPF (outgoing TCP connections)")),
                Err(e) => (None, CollectorStatus::Unavailable(e)),
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            (
                None,
                CollectorStatus::Unavailable("no kernel collector on this platform".into()),
            )
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn proc(pid: u32) -> Process {
        Process {
            pid,
            name: format!("p{pid}"),
            path: String::new(),
        }
    }

    #[test]
    fn flow_key_is_direction_independent() {
        let x: SocketAddr = "10.0.0.1:5000".parse().unwrap();
        let y: SocketAddr = "1.1.1.1:443".parse().unwrap();
        assert_eq!(FlowKey::new(true, x, y), FlowKey::new(true, y, x));
        assert_ne!(FlowKey::new(true, x, y), FlowKey::new(false, x, y));
    }

    #[test]
    fn lookup_matches_only_overlapping_activity() {
        let t = FlowTable::default();
        let k = FlowKey::new(
            true,
            "10.0.0.1:5000".parse().unwrap(),
            "1.1.1.1:443".parse().unwrap(),
        );
        t.record(k, proc(42), false);
        assert_eq!(t.lookup(&k, Instant::now()).map(|p| p.pid), Some(42));
        let stale = Instant::now() + Duration::from_secs(120);
        assert!(t.lookup(&k, stale).is_none());
        let other = FlowKey::new(
            true,
            "10.0.0.1:5001".parse().unwrap(),
            "1.1.1.1:443".parse().unwrap(),
        );
        assert!(t.lookup(&other, Instant::now()).is_none());
    }

    #[test]
    fn closed_flow_reused_by_other_process_is_replaced() {
        let t = FlowTable::default();
        let k = FlowKey::new(
            false,
            "10.0.0.1:5353".parse().unwrap(),
            "224.0.0.251:5353".parse().unwrap(),
        );
        t.record(k, proc(1), true);
        t.record(k, proc(2), false);
        assert_eq!(t.lookup(&k, Instant::now()).map(|p| p.pid), Some(2));
    }

    // --- stabilization rc.4 ---

    fn key(port: u16) -> FlowKey {
        FlowKey::new(true, "10.0.0.2:40000".parse().unwrap(), SocketAddr::new("93.184.216.34".parse().unwrap(), port))
    }

    #[test]
    fn a_long_lived_connection_keeps_its_owner_with_a_connect_only_collector() {
        let t = FlowTable::connect_only();
        let t0 = Instant::now();
        t.record_at(key(443), proc(7), false, t0);
        let later = t0 + Duration::from_secs(3 * 3600);
        assert_eq!(t.lookup(&key(443), later).map(|p| p.pid), Some(7), "hours later, still open");
        // a table that sees every send and receive keeps its 30 s window
        let w = FlowTable::default();
        w.record_at(key(443), proc(7), false, t0);
        assert!(w.lookup(&key(443), later).is_none());
        // closed: the window applies again
        t.record_at(key(443), proc(7), true, t0);
        assert!(t.lookup(&key(443), later).is_none());
    }

    #[test]
    fn a_reused_tuple_belongs_to_the_new_process_from_its_connect() {
        let t = FlowTable::connect_only();
        let t0 = Instant::now();
        t.record_at(key(443), proc(7), false, t0);
        let t1 = t0 + Duration::from_secs(600);
        t.record_at(key(443), proc(9), false, t1); // PID 7 exited, its tuple reused (no close seen)
        assert_eq!(t.lookup(&key(443), t1 + Duration::from_secs(5)).map(|p| p.pid), Some(9));
        assert!(t.lookup(&key(443), t0 + Duration::from_secs(5)).is_none(), "earlier activity is not given to the new owner");
    }

    #[test]
    fn the_table_stays_bounded_under_sustained_activity() {
        let t = FlowTable::connect_only();
        let t0 = Instant::now();
        for i in 0..(MAX_FLOWS as u32 + 20_000) {
            let k = FlowKey::new(
                true,
                SocketAddr::new(IpAddr::from((i | 0x0a00_0000).to_be_bytes()), 1000),
                "1.1.1.1:443".parse().unwrap(),
            );
            t.record_at(k, proc(1), false, t0 + Duration::from_millis(u64::from(i)));
        }
        assert!(t.len() <= MAX_FLOWS, "{}", t.len());
        // stale entries go with the periodic purge
        t.record_at(key(1), proc(1), true, t0 + CONNECT_RETENTION + Duration::from_secs(3600));
        assert!(t.len() <= 1, "{}", t.len());
    }
}
