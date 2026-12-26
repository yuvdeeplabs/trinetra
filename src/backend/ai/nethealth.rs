//! Network health: is the connection working, and how well? Lightweight, configurable probes that
//! the user can see and control.
//!
//! - **Gateway** (on by default; stays inside the local network): one ICMP echo to the default
//!   gateway the routing table would use.
//! - **Internet targets** (off until the user turns them on): one ICMP echo per target. When ICMP
//!   gets no answer, one TCP connection attempt (port 443; for the gateway 53, 80, 443) tells
//!   "ICMP is filtered but the host is reachable" from "unreachable".
//! - **DNS** (off until the user turns it on): one query for a name the user chooses, sent to each
//!   resolver the operating system is configured with, timed to the answer.
//!
//! Probes run every [`FAST`] while someone is watching live resources (`hw::watching`), every
//! [`SLOW`] otherwise. Each sends one small packet; nothing runs while the app is stopping. Results
//! keep the last [`RING`] probes per target (loss, jitter, latency over the last minute) and a
//! per-minute history (`net_minute`, same store and retention as the hardware history).
//!
//! The probes themselves (unprivileged ICMP echo, the routing table's gateway) are in
//! `trinetra_ifstats::probe`; nothing here is platform-specific.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use trinetra_ifstats::probe::{self, Echo};

const FAST: Duration = Duration::from_secs(2);
const SLOW: Duration = Duration::from_secs(15);
/// DNS is slower-moving and each query reaches a server outside the computer
const DNS_FAST: Duration = Duration::from_secs(10);
const DNS_SLOW: Duration = Duration::from_secs(60);
const ECHO_TIMEOUT: Duration = Duration::from_millis(1500);
const TCP_TIMEOUT: Duration = Duration::from_millis(1200);
const DNS_TIMEOUT: Duration = Duration::from_secs(2);
/// A TCP fallback check per target at most this often
const TCP_EVERY: Duration = Duration::from_secs(30);
const RING: usize = 120;
/// Statistics window
const WINDOW_NS: i64 = 60_000_000_000;
const MAX_TARGETS: usize = 8;
const CONFIG_FILE: &str = "network-health.json";

/// What the user chose to probe. Stored as JSON in the data directory.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub gateway: bool,
    /// Internet targets are probed only when this is on
    pub internet: bool,
    /// Addresses or host names (at most [`MAX_TARGETS`])
    pub targets: Vec<String>,
    pub dns: bool,
    /// The name asked of the resolvers
    pub dns_name: String,
}

impl Default for Config {
    fn default() -> Self {
        Self { gateway: true, internet: false, targets: vec!["1.1.1.1".into(), "8.8.8.8".into()], dns: false, dns_name: "example.com".into() }
    }
}

/// One probe's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "ms")]
pub enum Outcome {
    /// Answered after this many milliseconds
    Reply(f64),
    /// No answer in time (lost, or filtered on the way)
    Timeout,
    /// A router said the destination can't be reached
    Unreachable,
    /// ICMP got no answer but a TCP connection succeeded: the host is reachable, ICMP is filtered
    IcmpBlocked,
    /// This program may not send ICMP on this system
    NotPermitted,
    /// The probe could not be sent (no route, name not found, ...)
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeStatus {
    /// "gateway", "target" or "dns"
    pub kind: &'static str,
    /// What the user sees ("Default gateway", "1.1.1.1", "DNS 192.168.0.1")
    pub label: String,
    /// The address probed, when known
    pub address: Option<String>,
    /// How it is probed, in words (transparency)
    pub method: String,
    /// "good", "degraded", "down", "icmpBlocked", "unknown"
    pub state: &'static str,
    pub last: Option<Outcome>,
    pub last_ns: Option<i64>,
    /// Over the last minute: probes sent and answered (ICMP-blocked probes count as answered)
    pub sent: u32,
    pub lost: u32,
    pub loss_pct: Option<f64>,
    pub rtt_ms: Option<f64>,
    pub rtt_min_ms: Option<f64>,
    pub rtt_max_ms: Option<f64>,
    /// Mean difference between consecutive round trips (RFC 3550 style, without smoothing)
    pub jitter_ms: Option<f64>,
    /// Round trips of the last minute, oldest first: [time ms, round trip ms or null]
    pub recent: Vec<(i64, Option<f64>)>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub config: Config,
    /// One sentence: the overall verdict
    pub verdict: String,
    /// "good", "degraded", "down", "unknown"
    pub state: &'static str,
    pub gateway: Option<String>,
    pub resolvers: Vec<String>,
    pub probes: Vec<ProbeStatus>,
    pub period_ms: u64,
}

/// (minute, sent, lost, round-trip sum, round trips, round-trip max, jitter sum, jitter pairs)
type MinuteAcc = (i64, u32, u32, f64, u32, f64, f64, u32);
/// (key, kind, label, address, outcome, TCP check result, note)
type ProbeResult = (String, &'static str, String, Option<IpAddr>, Outcome, Option<bool>, Option<String>);

struct Track {
    kind: &'static str,
    label: String,
    address: Option<IpAddr>,
    ring: VecDeque<(i64, Outcome)>,
    last_tcp: Option<Instant>,
    /// last TCP fallback said reachable
    tcp_ok: Option<bool>,
    note: Option<String>,
    /// per-minute accumulation: (minute, sent, lost, rtt sum, rtt n, rtt max, jitter sum, jitter n)
    minute: Option<MinuteAcc>,
}

impl Track {
    fn new(kind: &'static str, label: String) -> Self {
        Self { kind, label, address: None, ring: VecDeque::new(), last_tcp: None, tcp_ok: None, note: None, minute: None }
    }
}

#[derive(Default)]
struct Shared {
    config: Config,
    tracks: HashMap<String, Track>,
    gateway: Option<IpAddr>,
    resolvers: Vec<IpAddr>,
    period: Duration,
    dir: Option<PathBuf>,
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ns() -> i64 {
    super::hw::now_ns()
}

/// Reads the stored configuration (defaults when absent or unreadable).
#[must_use]
pub fn load_config(dir: Option<&Path>) -> Config {
    dir.and_then(|d| std::fs::read_to_string(d.join(CONFIG_FILE)).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Validates, stores and applies a new configuration.
///
/// # Errors
/// When a target is not an address or a host name, or the file can't be written.
#[allow(clippy::assigning_clones)]
pub fn set_config(mut c: Config) -> Result<Config, String> {
    c.targets.retain(|t| !t.trim().is_empty());
    c.targets.truncate(MAX_TARGETS);
    for t in &mut c.targets {
        *t = t.trim().to_owned();
        if t.len() > 253 || !t.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':')) {
            return Err(format!("\"{t}\" is not an address or a host name"));
        }
    }
    c.dns_name = c.dns_name.trim().trim_end_matches('.').to_owned();
    if c.dns_name.is_empty() || c.dns_name.len() > 253 || !c.dns_name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-')) {
        return Err("the DNS test name must be a host name such as example.com".into());
    }
    let mut s = shared();
    if let Some(d) = &s.dir {
        std::fs::write(d.join(CONFIG_FILE), serde_json::to_vec_pretty(&c).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    // drop the tracks the new configuration no longer has
    let keep: Vec<String> = keys(&c, s.gateway.is_some(), &s.resolvers);
    s.tracks.retain(|k, _| keep.contains(k));
    s.config = c.clone();
    Ok(c)
}

fn keys(c: &Config, _gateway: bool, resolvers: &[IpAddr]) -> Vec<String> {
    let mut k = vec![];
    if c.gateway {
        k.push("gateway".to_owned());
    }
    if c.internet {
        k.extend(c.targets.iter().map(|t| format!("target:{t}")));
    }
    if c.dns {
        k.extend(resolvers.iter().map(|r| format!("dns:{r}")));
    }
    k
}

/// Starts the probe thread once. `dir`: the data directory (configuration and history).
pub fn start(dir: Option<PathBuf>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    {
        let mut s = shared();
        s.config = load_config(dir.as_deref());
        s.dir.clone_from(&dir);
        s.period = SLOW;
    }
    let db = dir.map(|d| d.join("ai.sqlite"));
    super::spawn_resource("net-health", move || run(db.as_deref()));
}

/// Per-minute history table.
///
/// # Errors
/// When the table can't be created.
pub fn schema(c: &rusqlite::Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "create table if not exists net_minute(minute integer not null, probe text not null, sent integer, lost integer,
           rtt_avg_ms real, rtt_max_ms real, jitter_ms real, primary key(minute, probe));",
    )
}

#[allow(clippy::too_many_lines)]
fn run(db: Option<&Path>) {
    let store = db.and_then(|p| rusqlite::Connection::open(p).ok());
    if let Some(c) = &store {
        let _ = c.busy_timeout(Duration::from_secs(2));
        let _ = schema(c);
    }
    let mut last_round: Option<Instant> = None;
    let mut last_dns: Option<Instant> = None;
    let mut last_env: Option<Instant> = None;
    let mut last_prune = 0i64;
    // a clock jumping forward must not delete history early (see `hw::prune_cutoff`)
    let newest_at_start = store.as_ref().and_then(|c| super::hw::newest_minute(c, &["net_minute"]));
    let mut prune_anchor = None;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        if super::resources_stopping() {
            flush(store.as_ref(), i64::MAX);
            return;
        }
        let watched = super::hw::is_watched();
        let period = if watched { FAST } else { SLOW };
        shared().period = period;
        if last_round.is_some_and(|t| t.elapsed() < period) {
            continue;
        }
        last_round = Some(Instant::now());
        // the gateway and the resolvers change with the network: look again every 30 s
        if last_env.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
            last_env = Some(Instant::now());
            let gw = probe::default_gateway();
            let res: Vec<IpAddr> = crate::backend::atlas::dns::system_resolvers().into_iter().filter(IpAddr::is_ipv4).take(2).collect();
            let mut s = shared();
            s.gateway = gw;
            if s.resolvers != res {
                s.tracks.retain(|k, _| !k.starts_with("dns:"));
                s.resolvers = res;
            }
        }
        let (config, gateway, resolvers) = {
            let s = shared();
            (s.config.clone(), s.gateway, s.resolvers.clone())
        };
        let dns_due = config.dns && last_dns.is_none_or(|t| t.elapsed() >= if watched { DNS_FAST } else { DNS_SLOW });
        if dns_due {
            last_dns = Some(Instant::now());
        }
        // every due probe in parallel, each bounded by its own timeout
        let mut jobs: Vec<(String, &'static str, String, Option<IpAddr>)> = vec![];
        if config.gateway {
            jobs.push(("gateway".into(), "gateway", "Default gateway".into(), gateway));
        }
        if config.internet {
            for t in &config.targets {
                jobs.push((format!("target:{t}"), "target", t.clone(), t.parse().ok()));
            }
        }
        if dns_due {
            for r in &resolvers {
                jobs.push((format!("dns:{r}"), "dns", format!("DNS {r}"), Some(*r)));
            }
        }
        let tcp_due: HashMap<String, bool> = {
            let s = shared();
            jobs.iter().map(|(k, ..)| (k.clone(), s.tracks.get(k).is_none_or(|t| t.last_tcp.is_none_or(|i| i.elapsed() >= TCP_EVERY)))).collect()
        };
        let results: Vec<ProbeResult> = std::thread::scope(|sc| {
            let hs: Vec<_> = jobs
                .into_iter()
                .map(|(key, kind, label, addr)| {
                    let tcp = tcp_due.get(&key).copied().unwrap_or(false);
                    let name = config.dns_name.clone();
                    sc.spawn(move || {
                        let (addr, out, tcp_ok, note) = if kind == "dns" {
                            let (o, n) = addr.map_or((Outcome::Failed, Some("no resolver".to_owned())), |a| dns_query(a, &name));
                            (addr, o, None, n)
                        } else {
                            match addr.or_else(|| resolve(&label)) {
                                None if kind == "gateway" => (None, Outcome::Failed, None, Some("no default gateway: not connected to a network".to_owned())),
                                None => (None, Outcome::Failed, None, Some(format!("can't resolve {label}"))),
                                Some(a) => {
                                    let (o, t, n) = echo_with_fallback(a, kind, tcp);
                                    (Some(a), o, t, n)
                                }
                            }
                        };
                        (key, kind, label, addr, out, tcp_ok, note)
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let ts = now_ns();
        let m = ts / 60_000_000_000;
        {
            let mut s = shared();
            for (key, kind, label, addr, out, tcp_ok, note) in results {
                let t = s.tracks.entry(key).or_insert_with(|| Track::new(kind, label.clone()));
                t.label = label;
                t.address = addr;
                t.note = note;
                if tcp_ok.is_some() {
                    t.last_tcp = Some(Instant::now());
                    t.tcp_ok = tcp_ok;
                }
                let prev = t.ring.iter().rev().find_map(|(_, o)| if let Outcome::Reply(ms) = o { Some(*ms) } else { None });
                if t.ring.len() >= RING {
                    t.ring.pop_front();
                }
                t.ring.push_back((ts, out));
                // per-minute accumulation
                if t.minute.is_some_and(|x| x.0 != m) {
                    // written by flush below
                }
                let e = t.minute.get_or_insert((m, 0, 0, 0.0, 0, 0.0, 0.0, 0));
                if e.0 == m {
                    e.1 += 1;
                    match out {
                        Outcome::Reply(ms) => {
                            e.3 += ms;
                            e.4 += 1;
                            e.5 = e.5.max(ms);
                            if let Some(p) = prev {
                                e.6 += (ms - p).abs();
                                e.7 += 1;
                            }
                        }
                        Outcome::IcmpBlocked | Outcome::NotPermitted => {}
                        _ => e.2 += 1,
                    }
                }
            }
        }
        flush(store.as_ref(), m);
        if let Some(c) = &store
            && m - last_prune >= 60
        {
            last_prune = m;
            let now = Instant::now();
            let cutoff = super::hw::prune_cutoff(prune_anchor, m, newest_at_start, now);
            prune_anchor.get_or_insert((cutoff, now));
            let _ = c.execute("delete from net_minute where minute < ?1", [cutoff]);
        }
    }
}

/// Writes finished minutes (before `before`) and starts the current one afresh.
fn flush(store: Option<&rusqlite::Connection>, before: i64) {
    let mut done = vec![];
    {
        let mut s = shared();
        for (k, t) in &mut s.tracks {
            if let Some(x) = t.minute
                && x.0 < before
            {
                done.push((k.clone(), x));
                t.minute = None;
            }
        }
    }
    let Some(c) = store else { return };
    for (k, (m, sent, lost, rs, rn, rmax, js, jn)) in done {
        let _ = c.execute(
            "insert or replace into net_minute values (?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![m, k, sent, lost, (rn > 0).then(|| rs / f64::from(rn)), (rn > 0).then_some(rmax), (jn > 0).then(|| js / f64::from(jn))],
        );
    }
}

fn resolve(host: &str) -> Option<IpAddr> {
    // the system resolver (the user named this host as a target)
    (host, 0).to_socket_addrs().ok()?.map(|a| a.ip()).find(IpAddr::is_ipv4)
}

/// One ICMP echo; when it gets no answer and a TCP check is due, one TCP connection attempt.
fn echo_with_fallback(a: IpAddr, kind: &str, tcp_due: bool) -> (Outcome, Option<bool>, Option<String>) {
    let IpAddr::V4(v4) = a else { return (Outcome::Failed, None, Some("IPv6 targets are not probed yet".into())) };
    let out = match probe::echo(v4, ECHO_TIMEOUT) {
        Ok(Echo::Reply(d)) => return (Outcome::Reply(d.as_secs_f64() * 1e3), None, None),
        Ok(Echo::Unreachable) => return (Outcome::Unreachable, None, Some("a router reported the destination unreachable".into())),
        Ok(Echo::Timeout) => Outcome::Timeout,
        Ok(Echo::NotPermitted) => Outcome::NotPermitted,
        Err(e) => return (Outcome::Failed, None, Some(e)),
    };
    if !tcp_due {
        return (out, None, None);
    }
    let ports: &[u16] = if kind == "gateway" { &[53, 80, 443] } else { &[443] };
    let ok = ports.iter().any(|p| TcpStream::connect_timeout(&SocketAddr::new(a, *p), TCP_TIMEOUT).is_ok());
    if ok {
        let what = if out == Outcome::NotPermitted { "ICMP is not available to this program" } else { "no answer to ping" };
        (Outcome::IcmpBlocked, Some(true), Some(format!("{what}, but a TCP connection succeeded: reachable")))
    } else {
        (out, Some(false), None)
    }
}

/// One DNS query (A record, recursion desired) to `server`, timed to the matching answer.
fn dns_query(server: IpAddr, name: &str) -> (Outcome, Option<String>) {
    use simple_dns::{CLASS, Name, Packet, PacketFlag, Question, QCLASS, QTYPE, TYPE};
    let id = u16::try_from(now_ns().rem_euclid(65_536)).unwrap_or(1);
    let mut p = Packet::new_query(id);
    p.set_flags(PacketFlag::RECURSION_DESIRED);
    let Ok(qname) = Name::new(name) else { return (Outcome::Failed, Some("invalid test name".into())) };
    p.questions.push(Question::new(qname, QTYPE::TYPE(TYPE::A), QCLASS::CLASS(CLASS::IN), false));
    let Ok(bytes) = p.build_bytes_vec() else { return (Outcome::Failed, None) };
    let bind = if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let Ok(sock) = UdpSocket::bind(bind) else { return (Outcome::Failed, Some("no UDP socket".into())) };
    let t0 = Instant::now();
    if sock.send_to(&bytes, SocketAddr::new(server, 53)).is_err() {
        return (Outcome::Failed, Some("could not send the query".into()));
    }
    let mut buf = [0u8; 1500];
    loop {
        let left = DNS_TIMEOUT.saturating_sub(t0.elapsed());
        if left.is_zero() || sock.set_read_timeout(Some(left)).is_err() {
            return (Outcome::Timeout, Some("the resolver did not answer".into()));
        }
        match sock.recv_from(&mut buf) {
            Ok((n, from)) if from.ip() == server => {
                let ms = t0.elapsed().as_secs_f64() * 1e3;
                match Packet::parse(&buf[..n]) {
                    Ok(r) if r.id() == id => {
                        let rc = r.rcode();
                        return if matches!(rc, simple_dns::RCODE::NoError | simple_dns::RCODE::NameError) {
                            (Outcome::Reply(ms), None)
                        } else {
                            (Outcome::Failed, Some(format!("the resolver answered {rc:?}")))
                        };
                    }
                    _ => {}
                }
            }
            Ok(_) => {}
            Err(_) => return (Outcome::Timeout, Some("the resolver did not answer".into())),
        }
    }
}

/// Statistics of one track over the last minute. Pure.
#[allow(clippy::cast_precision_loss)]
fn summarise(t: &Track, now: i64) -> ProbeStatus {
    let win: Vec<&(i64, Outcome)> = t.ring.iter().filter(|(ts, _)| now - ts <= WINDOW_NS).collect();
    let sent = u32::try_from(win.len()).unwrap_or(u32::MAX);
    let lost = u32::try_from(win.iter().filter(|(_, o)| matches!(o, Outcome::Timeout | Outcome::Unreachable | Outcome::Failed)).count()).unwrap_or(0);
    let rtts: Vec<f64> = win.iter().filter_map(|(_, o)| if let Outcome::Reply(ms) = o { Some(*ms) } else { None }).collect();
    let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    let jit: Vec<f64> = rtts.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let latest = t.ring.back().map(|x| x.1);
    let blocked = win.iter().any(|(_, o)| *o == Outcome::IcmpBlocked) && rtts.is_empty();
    let loss_pct = (sent > 0 && !blocked).then(|| f64::from(lost) * 100.0 / f64::from(sent));
    let rtt = mean(&rtts);
    let jitter = mean(&jit);
    let state = if sent == 0 {
        "unknown"
    } else if blocked {
        "icmpBlocked"
    } else if latest.is_some_and(|o| matches!(o, Outcome::NotPermitted)) {
        "unknown"
    } else if rtts.is_empty() || matches!(latest, Some(Outcome::Unreachable | Outcome::Failed)) && lost * 2 >= sent {
        "down"
    } else if loss_pct.is_some_and(|l| l >= 2.0) || jitter.is_some_and(|j| j >= 30.0) || rtt.is_some_and(|r| r >= if t.kind == "gateway" { 50.0 } else { 150.0 }) {
        "degraded"
    } else {
        "good"
    };
    let method = match t.kind {
        "gateway" => "ICMP echo to the default gateway (stays on the local network); a TCP check on ports 53, 80, 443 when it gets no answer".to_owned(),
        "dns" => "one DNS query (A record) to this resolver, timed to the answer".to_owned(),
        _ => "ICMP echo; a TCP connection to port 443 when it gets no answer".to_owned(),
    };
    let note = t.note.clone().or_else(|| {
        (state == "unknown" && latest == Some(Outcome::NotPermitted)).then(|| "this system does not let standard programs send ICMP; latency is unknown".to_owned())
    });
    ProbeStatus {
        kind: t.kind,
        label: t.label.clone(),
        address: t.address.map(|a| a.to_string()),
        method,
        state,
        last: latest,
        last_ns: t.ring.back().map(|x| x.0),
        sent,
        lost,
        loss_pct,
        rtt_ms: rtt,
        rtt_min_ms: rtts.iter().copied().reduce(f64::min),
        rtt_max_ms: rtts.iter().copied().reduce(f64::max),
        jitter_ms: jitter,
        recent: win.iter().map(|(ts, o)| (ts / 1_000_000, if let Outcome::Reply(ms) = o { Some(*ms) } else { None })).collect(),
        note,
    }
}

/// The current health of every configured probe, with an overall verdict.
#[must_use]
pub fn status() -> Health {
    let s = shared();
    let now = now_ns();
    let order = keys(&s.config, s.gateway.is_some(), &s.resolvers);
    let probes: Vec<ProbeStatus> = order.iter().filter_map(|k| s.tracks.get(k)).map(|t| summarise(t, now)).collect();
    let (state, verdict) = verdict(&s.config, &probes);
    Health {
        config: s.config.clone(),
        verdict,
        state,
        gateway: s.gateway.map(|g| g.to_string()),
        resolvers: s.resolvers.iter().map(ToString::to_string).collect(),
        probes,
        period_ms: u64::try_from(s.period.as_millis()).unwrap_or(0),
    }
}

/// One sentence over all probes. Pure.
fn verdict(c: &Config, p: &[ProbeStatus]) -> (&'static str, String) {
    let gw = p.iter().find(|x| x.kind == "gateway");
    let targets: Vec<&ProbeStatus> = p.iter().filter(|x| x.kind == "target").collect();
    let dns: Vec<&ProbeStatus> = p.iter().filter(|x| x.kind == "dns").collect();
    let up = |x: &&ProbeStatus| matches!(x.state, "good" | "degraded" | "icmpBlocked");
    if p.is_empty() {
        return ("unknown", if c.gateway || c.internet || c.dns { "Measuring…".into() } else { "Network checks are off".into() });
    }
    if gw.is_some_and(|g| g.state == "down") && !targets.iter().any(up) {
        return ("down", "The local network is not responding".into());
    }
    if !targets.is_empty() && !targets.iter().any(up) {
        return ("down", "Connected to the local network, but the internet is not reachable".into());
    }
    if !dns.is_empty() && !dns.iter().any(up) {
        return ("down", "Name resolution (DNS) is failing".into());
    }
    if let Some(x) = p.iter().find(|x| x.state == "degraded") {
        let why = if x.loss_pct.is_some_and(|l| l >= 2.0) {
            format!("{:.0} % packet loss", x.loss_pct.unwrap_or(0.0))
        } else if x.jitter_ms.is_some_and(|j| j >= 30.0) {
            format!("jitter {:.0} ms", x.jitter_ms.unwrap_or(0.0))
        } else {
            format!("latency {:.0} ms", x.rtt_ms.unwrap_or(0.0))
        };
        return ("degraded", format!("Connection degraded: {why} to {}", x.label.to_lowercase().replace("default gateway", "the gateway")));
    }
    if p.iter().all(|x| x.state == "unknown") {
        return ("unknown", "Latency is unknown on this system".into());
    }
    let scope = if targets.is_empty() { "Local network healthy" } else { "Connection healthy" };
    ("good", scope.into())
}

/// Per-minute history between two minutes (inclusive): (minute, probe, sent, lost, rtt avg, rtt max, jitter).
#[must_use]
#[allow(clippy::type_complexity)]
pub fn minutes(db: &Path, m0: i64, m1: i64) -> Vec<(i64, String, u32, u32, Option<f64>, Option<f64>, Option<f64>)> {
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return vec![] };
    let Ok(mut st) = c.prepare("select minute, probe, sent, lost, rtt_avg_ms, rtt_max_ms, jitter_ms from net_minute where minute >= ?1 and minute <= ?2 order by minute limit 20000") else {
        return vec![];
    };
    st.query_map([m0, m1], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).map_or_else(|_| vec![], |rows| rows.flatten().collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)]
mod tests {
    use super::*;

    fn track(kind: &'static str, outs: &[Outcome]) -> Track {
        let mut t = Track::new(kind, "x".into());
        for (i, o) in outs.iter().enumerate() {
            t.ring.push_back((1_000_000_000 * i as i64, *o));
        }
        t
    }

    #[test]
    fn loss_jitter_and_states() {
        let t = track("target", &[Outcome::Reply(10.0), Outcome::Reply(14.0), Outcome::Timeout, Outcome::Reply(12.0)]);
        let s = summarise(&t, 3_000_000_000);
        assert_eq!((s.sent, s.lost), (4, 1));
        assert_eq!(s.loss_pct, Some(25.0));
        assert_eq!(s.rtt_ms, Some(12.0));
        assert_eq!(s.jitter_ms, Some(3.0)); // |14-10|, |12-14|
        assert_eq!(s.state, "degraded");
        let good = summarise(&track("target", &[Outcome::Reply(10.0), Outcome::Reply(11.0)]), 1_000_000_000);
        assert_eq!(good.state, "good");
    }

    #[test]
    fn blocked_icmp_is_not_loss_or_down() {
        let s = summarise(&track("target", &[Outcome::IcmpBlocked, Outcome::Timeout]), 1_000_000_000);
        assert_eq!(s.state, "icmpBlocked");
        assert_eq!(s.loss_pct, None);
        assert_eq!(s.rtt_ms, None);
    }

    #[test]
    fn no_icmp_is_unknown_not_zero() {
        let s = summarise(&track("gateway", &[Outcome::NotPermitted]), 0);
        assert_eq!(s.state, "unknown");
        assert_eq!(s.rtt_ms, None);
        assert!(s.note.is_some());
    }

    #[test]
    fn verdicts() {
        let c = Config { internet: true, ..Config::default() };
        let mk = |kind: &'static str, outs: &[Outcome]| summarise(&track(kind, outs), 0);
        let gw_ok = mk("gateway", &[Outcome::Reply(2.0)]);
        let t_down = mk("target", &[Outcome::Timeout]);
        assert_eq!(verdict(&c, &[gw_ok.clone(), t_down]).0, "down");
        assert_eq!(verdict(&c, &[gw_ok.clone(), mk("target", &[Outcome::Reply(12.0)])]), ("good", "Connection healthy".into()));
        assert_eq!(verdict(&Config::default(), &[gw_ok]).1, "Local network healthy");
    }

    #[test]
    fn config_validation() {
        assert!(set_config(Config { targets: vec!["1.1.1.1; rm".into()], ..Config::default() }).is_err());
        assert!(set_config(Config { dns_name: String::new(), ..Config::default() }).is_err());
    }
}
