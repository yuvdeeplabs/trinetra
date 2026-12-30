//! AI activity engine (experimental, `ai` feature). Standalone: it uses Trinetra's own capture and
//! service identification, with no browser extension, TLS interception or content.
//!
//! * Usage: every second the monitor tick reports each connection's app, host name and bytes;
//!   connections to catalogued AI services (cloud, or inference engines on this or another machine)
//!   are aggregated per app and service. Observed: bytes and the host name or listening process;
//!   inferred: a service identified by a port alone.
//! * Answers: the capture loop copies the headers of each frame (at most [`HEADER_COPY`] bytes)
//!   into a bounded queue; a worker keeps per-connection packet timing for AI connections and
//!   infers answers ([`detect`]). Timing, duration and counts are inferred. Tokens, models and costs
//!   are never derived from the network: they stay unknown unless native telemetry reports them.
//!   Cloud answer detection is not validated and runs only when enabled
//!   ([`set_cloud_answers`], or `TRINETRA_AI_CLOUD_ANSWERS=1`).
//!
//! Bounds: queue [`QUEUE_FRAMES`] frames; [`MAX_CONNS`] connections; [`SEGMENT_CAP`] packets per
//! connection segment; [`PREBUFFER`] packets per not-yet-identified connection; [`MAX_USAGE_KEYS`]
//! usage rows and [`RECENT_ANSWERS`] answers in memory; `ai.sqlite` pruned (see [`store`]).

pub mod catalog;
pub mod detect;
pub mod hw;
pub mod live;
pub mod nethealth;
pub mod graph;
pub mod pulse;
mod gpu;
mod loopback;
pub mod past;
pub mod replay;
pub mod report;
mod store;
pub mod telemetry;
pub mod tokens;
pub mod files;
pub mod gateway;
pub mod insights;
pub mod system;
pub mod usage;

use catalog::{AiService, Location};
use detect::{Answer, Ev, Params, Segment};
use pcap::PacketHeader;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Bytes copied per frame: enough for link + IPv6 + TCP headers with options. Payload is not kept.
pub const HEADER_COPY: usize = 160;
pub const QUEUE_FRAMES: usize = 16_384;
pub const MAX_CONNS: usize = 2_048;
pub const SEGMENT_CAP: usize = 8_192;
pub const PREBUFFER: usize = 256;
pub const MAX_USAGE_KEYS: usize = 1_024;
pub const RECENT_ANSWERS: usize = 500;
/// A connection idle this long is forgotten (its segment is analysed first).
const IDLE_US: i64 = 120_000_000;
/// A TCP connection that sent FIN or RST is released this long after its last packet
const CLOSED_US: i64 = 2_000_000;
/// The worker processes queued frames at most once per this period
const BATCH_PERIOD: Duration = Duration::from_millis(20);
const BATCH: usize = 4096;
/// A connection the tick has not labelled within this time is treated as not AI.
const LABEL_WAIT_US: i64 = 10_000_000;

const BASIS: &str = "inferred from packet timing";

/// Local socket, remote socket, UDP.
pub type ConnKey = (IpAddr, u16, IpAddr, u16, bool);

struct Frame {
    ts_us: i64,
    link: i32,
    from_local: bool,
    /// From the loopback source: direction is decided by the engine port, not by addresses
    loopback: bool,
    len: u16,
    buf: [u8; HEADER_COPY],
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct UsageKey {
    pub app: String,
    pub service: AiService,
}

/// AI usage of one app with one service since the engine started.
#[derive(Clone, Debug, Serialize)]
pub struct Usage {
    #[serde(flatten)]
    pub key: UsageKey,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub first_unix: u64,
    pub last_unix: u64,
    /// The host name was seen in the connection (else identified by a port alone, inferred)
    pub observed: bool,
}

/// An inferred answer with what is known about who produced it.
#[derive(Clone, Debug, Serialize)]
pub struct AnswerRecord {
    pub app: String,
    pub service: AiService,
    #[serde(flatten)]
    pub answer: Answer,
    pub basis: &'static str,
    /// From a detector that is not validated for this kind of service
    pub experimental: bool,
    /// Native telemetry that reported the same model call (service name), if any: then the
    /// tokens, model and cost below are observed from it; otherwise they are unknown (None)
    pub corroborated_by: Option<String>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub model: Option<String>,
    pub cost_usd: Option<f64>,
    pub cost_basis: Option<String>,
    /// GPU energy during the answer (engines on this machine only), estimated
    pub gpu_energy_j: Option<f64>,
    pub energy_basis: &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub frames: u64,
    pub queue_dropped: u64,
    pub conns_tracked: usize,
    pub conns_refused: u64,
    pub segments_cut: u64,
    pub events_buffered: usize,
    pub answers: u64,
    pub store_error: Option<String>,
    /// Loopback source status (engines on this machine)
    pub loopback: Option<String>,
    /// The engine's own cost (wall time spent working, ms since start)
    pub cost: Cost,
}

/// Time the AI engine spends on its own work, per component (ms since start; wall time of
/// CPU-bound sections, so it approximates CPU time).
#[derive(Clone, Debug, Default, Serialize)]
pub struct Cost {
    pub worker_ms: f64,
    pub worker_wakeups: u64,
    /// Labelling in the monitor tick (`note`)
    pub labelling_ms: f64,
    /// OS socket table reads for loopback attribution
    pub socket_table_ms: f64,
    pub socket_table_reads: u64,
}

static NOTE_NS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub enabled: bool,
    pub cloud_answers: bool,
    pub usage: Vec<Usage>,
    pub answers: Vec<AnswerRecord>,
    pub stats: Stats,
    pub limits: serde_json::Value,
    /// What this engine cannot see, stated rather than shown as zero
    pub notes: Vec<&'static str>,
}

#[derive(Clone)]
struct Label {
    app: String,
    service: Option<AiService>,
}

#[derive(Default)]
struct Shared {
    labels: HashMap<ConnKey, Label>,
    usage: HashMap<UsageKey, Usage>,
    usage_pending: HashMap<UsageKey, (u64, u64, bool)>,
    answers: VecDeque<AnswerRecord>,
    stats: Stats,
}

struct Engine {
    tx: SyncSender<Frame>,
    shared: Mutex<Shared>,
    frames: AtomicU64,
    dropped: AtomicU64,
    cloud_answers: AtomicBool,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn lock(e: &Engine) -> std::sync::MutexGuard<'_, Shared> {
    e.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A private-network peer (another machine of the LAN), not this machine.
#[must_use]
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1])),
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

fn unix_us() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

/// Starts the engine once per process. `data_dir`: where `ai.sqlite` is written (None: memory only).
/// User settings (`ai.json` in the data directory). AI observability is off until the user turns
/// it on, even in a build that includes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Unvalidated answer detection for cloud services (experimental)
    pub cloud_answers: bool,
}

fn settings_file(dir: &std::path::Path) -> PathBuf {
    dir.join("ai.json")
}

/// Settings from the data directory (defaults when absent or unreadable). `TRINETRA_AI=1` turns AI
/// observability on regardless (tests, headless use).
#[must_use]
pub fn settings(dir: Option<&std::path::Path>) -> Settings {
    let mut s: Settings = dir.and_then(|d| std::fs::read(settings_file(d)).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    s.enabled |= std::env::var_os("TRINETRA_AI").is_some_and(|v| v == "1");
    s
}

/// Saves the settings. Turning AI observability on starts it now; turning it off stops it now
/// (turning it on again in the same session needs a restart, because its threads have ended).
///
/// # Errors
/// When the settings can't be written.
pub fn set_settings(dir: &std::path::Path, s: &Settings) -> Result<(), String> {
    let tmp = dir.join("ai.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, settings_file(dir)).map_err(|e| e.to_string())?;
    if let Some(e) = ENGINE.get() {
        e.cloud_answers.store(s.cloud_answers, Ordering::Relaxed);
    }
    if s.enabled {
        init(Some(dir.to_path_buf()));
    } else if running() {
        let _ = shutdown(Duration::from_secs(3));
    }
    Ok(())
}

/// The engine is running (started and not stopped).
#[must_use]
pub fn running() -> bool {
    ENGINE.get().is_some() && !stopping()
}

/// The engine was stopped in this session and can't start again until the app restarts.
#[must_use]
pub fn restart_needed() -> bool {
    ENGINE.get().is_some() && stopping()
}

static DB_PATH: OnceLock<PathBuf> = OnceLock::new();

/// `ai.sqlite`, when the engine runs with a data directory.
#[must_use]
pub fn db_path() -> Option<PathBuf> {
    DB_PATH.get().cloned()
}

/// Starts the engine if the user turned it on (see [`settings`]).
pub fn init_if_enabled(data_dir: Option<PathBuf>) {
    let s = settings(data_dir.as_deref());
    if s.enabled {
        init(data_dir);
        if let Some(e) = ENGINE.get() {
            e.cloud_answers.fetch_or(s.cloud_answers, Ordering::Relaxed);
        }
    } else {
        init_resources(data_dir.as_deref());
    }
}

/// Resource monitoring (CPU, memory, GPU) on its own: it never depends on AI observability being
/// on. Collects no AI data; keeps its per-minute history in the same store.
pub fn init_resources(data_dir: Option<&std::path::Path>) {
    let db_path = data_dir.as_ref().map(|d| d.join("ai.sqlite"));
    if let Some(p) = &db_path {
        let _ = DB_PATH.set(p.clone());
    }
    hw::start(db_path);
    nethealth::start(data_dir.map(std::path::Path::to_path_buf));
    observe(data_dir.map(std::path::Path::to_path_buf));
}

/// Usage records, processes and file activity: each has its own consent or needs none, so they run
/// whether or not AI observability is on.
fn observe(data_dir: Option<PathBuf>) {
    if let Some(d) = data_dir {
        tokens::start(d);
        files::start();
        gateway::start();
    }
    system::start();
}

pub fn init(data_dir: Option<PathBuf>) {
    if ENGINE.get().is_some() {
        return;
    }
    let db_path = data_dir.as_ref().map(|d| d.join("ai.sqlite"));
    if let Some(p) = &db_path {
        let _ = DB_PATH.set(p.clone());
    }
    let data_dir_for_health = data_dir.clone();
    let tokens_dir = data_dir.clone();
    // one schema initialisation (WAL switch and tables) before any writer thread opens the file
    let schema_error = db_path.as_ref().and_then(|p| init_schema(p).err());
    let (tx, rx) = sync_channel(QUEUE_FRAMES);
    let cloud = std::env::var_os("TRINETRA_AI_CLOUD_ANSWERS").is_some_and(|v| v == "1");
    if ENGINE
        .set(Engine {
            tx,
            shared: Mutex::default(),
            frames: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            cloud_answers: AtomicBool::new(cloud),
        })
        .is_ok()
    {
        if let (Some(err), Some(e)) = (schema_error, ENGINE.get()) {
            lock(e).stats.store_error = Some(err);
        }
        spawn("ai", move || worker(&rx, data_dir));
        loopback::start();
        hw::start(db_path.clone());
        nethealth::start(data_dir_for_health);
        observe(tokens_dir);
        telemetry::otlp::start(db_path, otlp_port());
    }
}

static STOP: AtomicBool = AtomicBool::new(false);
static THREADS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// True once shutdown was requested: every AI thread exits its loop.
pub(crate) fn stopping() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Registers a thread that `shutdown` waits for.
pub(crate) fn adopt(h: std::thread::JoinHandle<()>) {
    THREADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(h);
}

/// Spawns a named AI thread that `shutdown` waits for.
pub(crate) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Ok(h) = std::thread::Builder::new().name(name.into()).spawn(f) {
        THREADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(h);
    }
}

// Resource monitoring (CPU, memory, GPU sampler and network health probes) has its own stop flag:
// turning AI observability off must not stop it; only the app's exit does.
static RES_STOP: AtomicBool = AtomicBool::new(false);
static RES_THREADS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// True once the app is exiting: resource monitoring threads exit their loops.
pub(crate) fn resources_stopping() -> bool {
    RES_STOP.load(Ordering::Relaxed)
}

/// Spawns a named resource-monitoring thread that only `shutdown_all` stops.
pub(crate) fn spawn_resource(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Ok(h) = std::thread::Builder::new().name(name.into()).spawn(f) {
        RES_THREADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(h);
    }
}

/// Stops every AI observability thread (capture worker flushes usage, receiver drains its store
/// queue) and waits up to `timeout`; resource monitoring keeps running. Returns the names of
/// threads still running when it gave up.
pub fn shutdown(timeout: Duration) -> Vec<String> {
    STOP.store(true, Ordering::Relaxed);
    join(&THREADS, Instant::now() + timeout)
}

/// The app is exiting: stops AI observability and resource monitoring, waiting up to `timeout`.
pub fn shutdown_all(timeout: Duration) -> Vec<String> {
    let deadline = Instant::now() + timeout;
    STOP.store(true, Ordering::Relaxed);
    RES_STOP.store(true, Ordering::Relaxed);
    let mut late = join(&THREADS, deadline);
    late.extend(join(&RES_THREADS, deadline));
    late
}

fn join(list: &Mutex<Vec<std::thread::JoinHandle<()>>>, deadline: Instant) -> Vec<String> {
    let threads: Vec<_> = std::mem::take(&mut *list.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    let mut late = vec![];
    for h in threads {
        while !h.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if h.is_finished() {
            let _ = h.join();
        } else {
            late.push(h.thread().name().unwrap_or("?").to_owned());
        }
    }
    late
}

fn init_schema(p: &std::path::Path) -> Result<(), String> {
    drop(store::Store::open(p).map_err(|e| e.to_string())?);
    let t = telemetry::Store::open(p).map_err(|e| e.to_string())?;
    hw::schema(&t.db).map_err(|e| e.to_string())
}

/// Port of the in-process OTLP/HTTP receiver: `TRINETRA_OTLP_PORT`, else the OTLP default 4318.
#[must_use]
pub fn otlp_port() -> u16 {
    std::env::var("TRINETRA_OTLP_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(4318)
}

/// Enables or disables the unvalidated answer detector on cloud AI connections.
pub fn set_cloud_answers(on: bool) {
    if let Some(e) = ENGINE.get() {
        e.cloud_answers.store(on, Ordering::Relaxed);
    }
}

/// Called by the capture loop for each frame. Cheap and never blocks: one bounded copy.
pub fn tap(header: &PacketHeader, data: &[u8], link: i32, from_local: bool) {
    push(header, data, link, from_local, false);
}

fn push(header: &PacketHeader, data: &[u8], link: i32, from_local: bool, loopback: bool) {
    let Some(e) = ENGINE.get() else { return };
    e.frames.fetch_add(1, Ordering::Relaxed);
    let n = data.len().min(HEADER_COPY);
    let mut buf = [0u8; HEADER_COPY];
    buf[..n].copy_from_slice(&data[..n]);
    #[allow(clippy::useless_conversion)]
    let ts_us = i64::from(header.ts.tv_sec) * 1_000_000 + i64::from(header.ts.tv_usec);
    let f = Frame { ts_us, link, from_local, loopback, len: u16::try_from(n).unwrap_or(0), buf };
    if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = e.tx.try_send(f) {
        e.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

/// Called by the monitor tick once per connection with traffic in that second.
#[allow(clippy::too_many_arguments)]
pub fn note(
    key: ConnKey,
    app: &str,
    host: Option<&str>,
    remote_private: bool,
    bytes_in: u64,
    bytes_out: u64,
    now_unix: u64,
) {
    let Some(e) = ENGINE.get() else { return };
    let t0 = Instant::now();
    note_inner(e, key, app, host, remote_private, bytes_in, bytes_out, now_unix);
    #[allow(clippy::cast_possible_truncation)]
    NOTE_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn note_inner(e: &Engine, key: ConnKey, app: &str, host: Option<&str>, remote_private: bool, bytes_in: u64, bytes_out: u64, now_unix: u64) {
    let (_, _, remote, rport, _) = key;
    let service = host
        .and_then(catalog::by_host)
        .or_else(|| (remote_private && !remote.is_loopback()).then(|| catalog::engine(None, rport, true)).flatten())
        .or_else(|| remote.is_loopback().then(|| catalog::engine(None, rport, false)).flatten());
    let mut s = lock(e);
    if s.labels.len() < MAX_CONNS * 4 || s.labels.contains_key(&key) {
        s.labels.insert(key, Label { app: app.to_owned(), service: service.clone() });
    }
    let Some(service) = service else { return };
    add_usage(&mut s, app, service, bytes_in, bytes_out, now_unix);
}

fn add_usage(s: &mut Shared, app: &str, service: AiService, bytes_in: u64, bytes_out: u64, now_unix: u64) {
    hw::activity();
    let observed = service.observed;
    let uk = UsageKey { app: app.to_owned(), service };
    if s.usage.len() < MAX_USAGE_KEYS || s.usage.contains_key(&uk) {
        let u = s.usage.entry(uk.clone()).or_insert_with(|| Usage {
            key: uk.clone(),
            bytes_in: 0,
            bytes_out: 0,
            first_unix: now_unix,
            last_unix: now_unix,
            observed,
        });
        u.bytes_in += bytes_in;
        u.bytes_out += bytes_out;
        u.last_unix = now_unix;
        u.observed |= observed;
        let p = s.usage_pending.entry(uk).or_default();
        p.0 += bytes_in;
        p.1 += bytes_out;
        p.2 |= observed;
    }
}

/// Current state of the engine (None when it was not started).
#[must_use]
pub fn snapshot() -> Option<Snapshot> {
    let e = ENGINE.get()?;
    let s = lock(e);
    let mut usage: Vec<Usage> = s.usage.values().cloned().collect();
    usage.sort_by_key(|u| std::cmp::Reverse(u.bytes_in + u.bytes_out));
    let mut stats = s.stats.clone();
    stats.frames = e.frames.load(Ordering::Relaxed);
    stats.queue_dropped = e.dropped.load(Ordering::Relaxed);
    #[allow(clippy::cast_precision_loss)]
    {
        stats.cost.labelling_ms = NOTE_NS.load(Ordering::Relaxed) as f64 / 1e6;
    }
    Some(Snapshot {
        enabled: true,
        cloud_answers: e.cloud_answers.load(Ordering::Relaxed),
        usage,
        answers: correlate(s.answers.iter().cloned().collect(), &telemetry::recent_calls()),
        stats,
        limits: serde_json::json!({
            "header_copy_bytes": HEADER_COPY, "queue_frames": QUEUE_FRAMES, "max_connections": MAX_CONNS,
            "segment_packets": SEGMENT_CAP, "prebuffer_packets": PREBUFFER, "usage_rows": MAX_USAGE_KEYS,
            "recent_answers": RECENT_ANSWERS, "store_retention_days": store::RETENTION_DAYS,
            "store_answers": store::MAX_ANSWERS, "store_usage_rows": store::MAX_USAGE,
        }),
        notes: vec![
            "answers, time to first response and durations are inferred from packet timing",
            "tokens, models and costs are unknown unless native telemetry reports the same call (corroborated_by)",
            "GPU energy is estimated from whole-board power (engines on this machine only)",
            "engines on this machine are seen through the loopback source (see stats.loopback); if it is unavailable they are unknown, not absent",
            "the app using an engine on this machine is read from the OS socket table (inferred; short connections may be unattributed)",
        ],
    })
}

/// Joins network-inferred answers with native model calls and hardware samples. A native call that
/// starts within 2 s with a compatible billing class corroborates an answer: its observed tokens,
/// model and cost are attached (and counted once, from the native record). Engines on this machine
/// get an estimated GPU energy; anything else stays unknown.
#[must_use]
pub fn correlate(mut answers: Vec<AnswerRecord>, native: &[telemetry::attrib::ModelCall]) -> Vec<AnswerRecord> {
    use telemetry::attrib::{Billing, ModelCall};
    let compatible = |a: &AnswerRecord, n: &ModelCall| match a.service.location {
        Location::Local | Location::Remote => n.billing == Billing::Local,
        Location::Cloud if a.service.kind == catalog::Kind::Web => n.billing == Billing::Web,
        Location::Cloud => matches!(n.billing, Billing::Charged | Billing::Subscription | Billing::Unknown),
    };
    // every compatible pair within 2 s, assigned nearest first so each side is used at most once
    let mut pairs: Vec<(i64, usize, usize)> = vec![];
    for (i, a) in answers.iter().enumerate() {
        let start_ns = a.answer.start_us * 1000;
        for (j, n) in native.iter().enumerate() {
            let d = (n.ts - start_ns).abs();
            if d <= 2_000_000_000 && compatible(a, n) {
                pairs.push((d, i, j));
            }
        }
    }
    pairs.sort_unstable();
    let (mut a_used, mut n_used) = (vec![false; answers.len()], vec![false; native.len()]);
    for (_, i, j) in pairs {
        if a_used[i] || n_used[j] {
            continue;
        }
        (a_used[i], n_used[j]) = (true, true);
        let (a, n) = (&mut answers[i], &native[j]);
        a.corroborated_by = Some(n.service.clone());
        a.tokens_in = n.known_in();
        a.tokens_out = n.known_out();
        a.model.clone_from(&n.model);
        a.cost_usd = n.cost;
        a.cost_basis = Some(n.how.clone());
    }
    for a in &mut answers {
        let start_ns = a.answer.start_us * 1000;
        if a.service.location == Location::Local {
            #[allow(clippy::cast_possible_truncation)]
            let end_ns = start_ns + (a.answer.duration_ms * 1e6) as i64;
            a.gpu_energy_j = hw::energy_j(start_ns, end_ns);
            a.energy_basis = if a.gpu_energy_j.is_some() {
                "estimated: whole-GPU board power during the answer (includes any other GPU work)"
            } else {
                "unknown: no GPU power samples for that interval"
            };
        } else {
            a.energy_basis = "unknown: inference ran on another machine";
        }
    }
    answers
}

struct Conn {
    seg: Segment,
    last_us: i64,
    first_us: i64,
    /// FIN or RST seen
    closing: bool,
    /// Loopback payload bytes (in, out) not yet added to usage (the tick never sees loopback)
    unreported: (u64, u64),
    label: State,
}

enum State {
    /// Not labelled by the monitor tick yet: a short pre-buffer is kept
    Pending,
    /// Not AI, or AI that is not analysed (cloud with the unvalidated detector off)
    Ignored,
    /// Analysed; `bool`: inference engine (non-streamed answers are detected too)
    Analyse(Label, bool),
}

/// Addresses, ports and transport payload length from the copied headers. Allocation-free; only
/// link types the capture uses. Never reads payload bytes.
#[allow(clippy::many_single_char_names)]
/// Connection key, event, and whether the segment carries TCP FIN or RST.
fn decode_frame(f: &Frame) -> Option<(ConnKey, Ev, bool)> {
    let d = &f.buf[..usize::from(f.len)];
    let be16 = |o: usize| d.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    // link layer -> (offset of the IP header, ethertype or IP version hint)
    let mut off = match f.link {
        1 => {
            let mut o = 12;
            while matches!(be16(o)?, 0x8100 | 0x88a8) {
                o += 4;
            }
            if !matches!(be16(o)?, 0x0800 | 0x86dd) {
                return None;
            }
            o + 2
        }
        0 | 108 => 4,                 // BSD loopback / Npcap loopback
        12 | 14 | 101 | 228 | 229 => 0, // raw IP
        113 => 16,                    // Linux cooked v1
        276 => 20,                    // Linux cooked v2
        _ => return None,
    };
    let (src, dst, proto, ip_payload): (IpAddr, IpAddr, u8, u32) = match d.get(off)? >> 4 {
        4 => {
            let ihl = usize::from(d[off] & 0x0f) * 4;
            let total = u32::from(be16(off + 2)?);
            if be16(off + 6)? & 0x1fff != 0 {
                return None; // non-first fragment
            }
            let a: [u8; 4] = d.get(off + 12..off + 16)?.try_into().ok()?;
            let b: [u8; 4] = d.get(off + 16..off + 20)?.try_into().ok()?;
            let r = (a.into(), b.into(), *d.get(off + 9)?, total.saturating_sub(u32::try_from(ihl).ok()?));
            off += ihl;
            r
        }
        6 => {
            let a: [u8; 16] = d.get(off + 8..off + 24)?.try_into().ok()?;
            let b: [u8; 16] = d.get(off + 24..off + 40)?.try_into().ok()?;
            let r = (a.into(), b.into(), *d.get(off + 6)?, u32::from(be16(off + 4)?));
            off += 40; // extension headers: not followed (rare for TCP/UDP flows)
            r
        }
        _ => return None,
    };
    let (sp, dp) = (be16(off)?, be16(off + 2)?);
    let (len, udp, closing) = match proto {
        6 => (ip_payload.saturating_sub(u32::from(d.get(off + 12)? >> 4) * 4), false, d.get(off + 13)? & 0x05 != 0),
        17 => (u32::from(be16(off + 4)?).saturating_sub(8), true, false),
        _ => return None,
    };
    let up = if f.loopback {
        // client -> engine is upstream; the key's remote side is the engine
        let ports = catalog::engine_ports();
        if ports.contains(&dp) {
            true
        } else if ports.contains(&sp) {
            false
        } else {
            return None;
        }
    } else {
        f.from_local
    };
    let key = if up { (src, sp, dst, dp, udp) } else { (dst, dp, src, sp, udp) };
    Some((key, Ev { t_us: f.ts_us, up, len }, closing))
}

fn apply_label(c: &mut Conn, label: Option<&Label>, cloud: bool) {
    let Some(l) = label else { return };
    c.label = match &l.service {
        Some(svc) if svc.location != Location::Cloud || cloud => State::Analyse(l.clone(), svc.location != Location::Cloud),
        _ => {
            c.seg = Segment::new();
            State::Ignored
        }
    };
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
fn worker(rx: &Receiver<Frame>, data_dir: Option<PathBuf>) {
    let Some(e) = ENGINE.get() else { return };
    let p = Params::default();
    let mut store = data_dir.map(|d| store::Store::open(&d.join("ai.sqlite")).map_err(|x| x.to_string()));
    if let Some(Err(err)) = &store {
        lock(e).stats.store_error = Some(err.clone());
    }
    let mut conns: HashMap<ConnKey, Conn> = HashMap::new();
    let mut procs = loopback::Procs::default();
    // the label travels with the answer: the connection may be released before it is recorded
    let mut found: Vec<(Label, Answer)> = vec![];
    let mut refused = 0u64;
    let mut last_maint = Instant::now();
    let mut last_flush = Instant::now();
    let mut batch: Vec<Frame> = Vec::with_capacity(BATCH);
    let mut last_batch = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(f) => batch.push(f),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // frames carry capture timestamps, so batching them costs no timing accuracy: wake at most
        // once per BATCH_PERIOD instead of once per frame
        if let Some(rest) = BATCH_PERIOD.checked_sub(last_batch.elapsed()) {
            std::thread::sleep(rest);
        }
        last_batch = Instant::now();
        let stop = stopping();
        let busy = Instant::now();
        while batch.len() < BATCH {
            match rx.try_recv() {
                Ok(f) => batch.push(f),
                Err(_) => break,
            }
        }
        let cloud = e.cloud_answers.load(Ordering::Relaxed);
        {
            let s = lock(e);
            for (key, ev, closing) in batch.drain(..).filter_map(|f| decode_frame(&f)) {
                if ev.len == 0 && !conns.contains_key(&key) {
                    continue;
                }
                if !conns.contains_key(&key) && conns.len() >= MAX_CONNS {
                    refused += 1;
                    continue;
                }
                let c = conns.entry(key).or_insert_with(|| Conn { seg: Segment::new(), last_us: ev.t_us, first_us: ev.t_us, closing: false, unreported: (0, 0), label: State::Pending });
                c.last_us = ev.t_us;
                c.closing |= closing;
                if matches!(c.label, State::Pending) {
                    apply_label(c, s.labels.get(&key), cloud);
                }
                match &c.label {
                    State::Analyse(l, engine) => {
                        if key.2.is_loopback() && l.service.is_some() {
                            // the tick never sees loopback: payload bytes are counted here (added to usage
                            // once per second, in maintenance)
                            if ev.up {
                                c.unreported.1 += u64::from(ev.len);
                            } else {
                                c.unreported.0 += u64::from(ev.len);
                            }
                        }
                        for a in c.seg.push(ev, &p, *engine, SEGMENT_CAP) {
                            found.push((l.clone(), a));
                        }
                    }
                    State::Ignored => {}
                    State::Pending => {
                        if c.seg.len() < PREBUFFER {
                            c.seg.push(ev, &p, false, usize::MAX);
                        }
                    }
                }
            }
        }
        // on stop too: the last loopback bytes, answers and usage are written before the thread ends
        if stop || last_maint.elapsed() >= Duration::from_secs(1) {
            last_maint = Instant::now();
            let now = unix_us();
            {
                // connections that ended before the monitor labelled them get no further packets
                let mut s = lock(e);
                for (key, c) in conns.iter_mut().filter(|(_, c)| matches!(c.label, State::Pending)) {
                    if key.2.is_loopback() && !s.labels.contains_key(key) {
                        let l = procs.label(key);
                        s.labels.insert(*key, l);
                    }
                    apply_label(c, s.labels.get(key), cloud);
                }
            }
            let mut loop_usage: Vec<(Label, u64, u64)> = vec![];
            conns.retain(|_, c| {
                if c.unreported != (0, 0)
                    && let State::Analyse(l, _) = &c.label
                {
                    loop_usage.push((l.clone(), c.unreported.0, c.unreported.1));
                    c.unreported = (0, 0);
                }
                if let State::Analyse(l, engine) = &c.label {
                    for a in c.seg.poll(now, &p, *engine) {
                        found.push((l.clone(), a));
                    }
                } else if matches!(c.label, State::Pending) && now - c.first_us > LABEL_WAIT_US {
                    c.label = State::Ignored;
                    c.seg = Segment::new();
                }
                // closed connections go once labelled (an unlabelled one waits: its answer may still count)
                let closed = c.closing && now - c.last_us > CLOSED_US && !matches!(c.label, State::Pending);
                let keep = now - c.last_us <= IDLE_US && !closed;
                if !keep && let State::Analyse(l, engine) = &c.label {
                    for a in c.seg.close(&p, *engine) {
                        found.push((l.clone(), a));
                    }
                }
                keep
            });
            let mut s = lock(e);
            let now_unix = u64::try_from(now / 1_000_000).unwrap_or(0);
            for (l, bi, bo) in loop_usage {
                if let Some(svc) = l.service {
                    add_usage(&mut s, &l.app, svc, bi, bo, now_unix);
                }
            }
            s.labels.retain(|k, _| conns.contains_key(k));
            let records: Vec<AnswerRecord> = found
                .drain(..)
                .filter_map(|(l, a)| {
                    let svc = l.service?;
                    Some(AnswerRecord {
                        app: l.app,
                        experimental: svc.location == Location::Cloud,
                        service: svc,
                        answer: a,
                        basis: BASIS,
                        corroborated_by: None,
                        tokens_in: None,
                        tokens_out: None,
                        model: None,
                        cost_usd: None,
                        cost_basis: None,
                        gpu_energy_j: None,
                        energy_basis: "unknown",
                    })
                })
                .collect();
            s.stats.answers += records.len() as u64;
            s.stats.conns_tracked = conns.len();
            s.stats.conns_refused = refused;
            s.stats.segments_cut = conns.values().map(|c| c.seg.cuts).sum();
            s.stats.events_buffered = conns.values().map(|c| c.seg.len()).sum();
            for r in &records {
                if s.answers.len() >= RECENT_ANSWERS {
                    s.answers.pop_front();
                }
                s.answers.push_back(r.clone());
            }
            let flush = stop || last_flush.elapsed() >= Duration::from_secs(60);
            let usage: Vec<(UsageKey, u64, u64, bool)> = if flush {
                s.usage_pending.drain().map(|(k, v)| (k, v.0, v.1, v.2)).collect()
            } else {
                vec![]
            };
            drop(s);
            if let Some(Ok(st)) = store.as_mut() {
                let mut res = if records.is_empty() { Ok(()) } else { st.add_answers(&records) };
                if flush {
                    last_flush = Instant::now();
                    let now_unix = now / 1_000_000;
                    res = res.and_then(|()| st.add_usage(now_unix / 3600, &usage)).and_then(|()| st.prune(now_unix));
                }
                if let Err(err) = res {
                    lock(e).stats.store_error = Some(err.to_string());
                }
            } else if flush {
                last_flush = Instant::now();
            }
        }
        {
            let mut s = lock(e);
            s.stats.cost.worker_ms += busy.elapsed().as_secs_f64() * 1e3;
            s.stats.cost.worker_wakeups += 1;
            (s.stats.cost.socket_table_ms, s.stats.cost.socket_table_reads) = (procs.cost_ms, procs.reads);
        }
        if stop {
            return;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unreachable)]
mod tests {
    use super::*;

    fn call(ts_s: i64, billing: telemetry::attrib::Billing, service: &str) -> telemetry::attrib::ModelCall {
        telemetry::attrib::ModelCall {
            ts: ts_s * 1_000_000_000,
            te: ts_s * 1_000_000_000 + 1,
            model: Some("m".into()),
            inp: 100,
            out: 10,
            cached: 0,
            stated: (true, true, false),
            new_inp: 100,
            cost: Some(0.0),
            how: "local ($0 API)".into(),
            attempt: 1,
            ok: true,
            query_source: None,
            span: None,
            parent: None,
            service: service.into(),
            prompt: None,
            billing,
            billing_detail: String::new(),
            provider: "p".into(),
            session: None,
            task: None,
            agent: "main".into(),
            answer: "a1".into(),
            after_tools: vec![],
            ignored_cost: None,
        }
    }

    fn answer(start_s: i64, location: Location, kind: catalog::Kind) -> AnswerRecord {
        AnswerRecord {
            app: "a".into(),
            service: AiService { service: "Ollama".into(), provider: "Ollama".into(), kind, location, basis: "test", observed: true },
            answer: Answer { kind: detect::AnswerKind::Streamed, start_us: start_s * 1_000_000, ttfb_ms: 50.0, duration_ms: 500.0, request_bytes: 300, down_bytes: 3000, bursts: 9 },
            basis: BASIS,
            experimental: false,
            corroborated_by: None,
            tokens_in: None,
            tokens_out: None,
            model: None,
            cost_usd: None,
            cost_basis: None,
            gpu_energy_j: None,
            energy_basis: "unknown",
        }
    }

    #[test]
    fn correlation_matches_once_and_keeps_unknowns() {
        use telemetry::attrib::Billing;
        let answers = vec![
            answer(100, Location::Remote, catalog::Kind::Engine),
            answer(101, Location::Remote, catalog::Kind::Engine),
            answer(200, Location::Cloud, catalog::Kind::Api),
            answer(300, Location::Remote, catalog::Kind::Engine),
        ];
        // one local call near both 100 and 101 (closer to 101), one charged call far from 200, none at 300
        let native = vec![call(101, Billing::Local, "claude-code"), call(203, Billing::Charged, "codex")];
        let out = correlate(answers, &native);
        assert_eq!(out[0].corroborated_by, None, "a native call is used once");
        assert_eq!(out[1].corroborated_by.as_deref(), Some("claude-code"));
        assert_eq!((out[1].tokens_in, out[1].tokens_out), (Some(100), Some(10)));
        assert_eq!(out[2].corroborated_by, None, "3 s away: not the same call");
        for a in [&out[0], &out[2], &out[3]] {
            assert_eq!((a.tokens_in, a.model.as_ref(), a.cost_usd), (None, None, None), "unknown stays unknown");
            assert!(a.energy_basis.starts_with("unknown"));
        }
        // a local network answer never matches a charged cloud call
        let out = correlate(vec![answer(203, Location::Local, catalog::Kind::Engine)], &native);
        assert_eq!(out[0].corroborated_by, None);
    }

    #[test]
    fn decodes_direction_and_payload() {
        // Ethernet + IPv4 + TCP (20-byte header) with 100 bytes of payload, from 10.0.0.2:50000 to 10.0.0.9:11434
        let mut f = vec![0u8; 14 + 20 + 20];
        f[12] = 0x08;
        let ip = &mut f[14..34];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&140u16.to_be_bytes());
        ip[8] = 64;
        ip[9] = 6;
        ip[12..16].copy_from_slice(&[10, 0, 0, 2]);
        ip[16..20].copy_from_slice(&[10, 0, 0, 9]);
        let tcp = &mut f[34..54];
        tcp[0..2].copy_from_slice(&50000u16.to_be_bytes());
        tcp[2..4].copy_from_slice(&11434u16.to_be_bytes());
        tcp[12] = 0x50;
        let mut buf = [0u8; HEADER_COPY];
        buf[..f.len()].copy_from_slice(&f);
        let fr = Frame { ts_us: 5, link: 1, from_local: true, loopback: false, len: 54, buf };
        let (k, ev, _) = decode_frame(&fr).unwrap_or_else(|| unreachable!());
        assert_eq!(k, ("10.0.0.2".parse().unwrap_or_else(|_| unreachable!()), 50000, "10.0.0.9".parse().unwrap_or_else(|_| unreachable!()), 11434, false));
        assert_eq!((ev.up, ev.len), (true, 100));
    }

    #[test]
    fn decodes_ipv6_udp_over_vlan() {
        let mut f = vec![0u8; 14 + 4 + 40 + 8];
        f[12..14].copy_from_slice(&0x8100u16.to_be_bytes());
        f[16..18].copy_from_slice(&0x86ddu16.to_be_bytes());
        let ip = &mut f[18..58];
        ip[0] = 0x60;
        ip[4..6].copy_from_slice(&(8u16 + 1200).to_be_bytes());
        ip[6] = 17;
        ip[23] = 1; // src ::1 style address ending in 1
        ip[39] = 2;
        let udp = &mut f[58..66];
        udp[0..2].copy_from_slice(&443u16.to_be_bytes());
        udp[2..4].copy_from_slice(&50001u16.to_be_bytes());
        udp[4..6].copy_from_slice(&(8u16 + 1200).to_be_bytes());
        let mut buf = [0u8; HEADER_COPY];
        buf[..f.len()].copy_from_slice(&f);
        let fr = Frame { ts_us: 1, link: 1, from_local: false, loopback: false, len: u16::try_from(f.len()).unwrap_or(0), buf };
        let (k, ev, _) = decode_frame(&fr).unwrap_or_else(|| unreachable!());
        assert_eq!((k.1, k.3, k.4, ev.up, ev.len), (50001, 443, true, false, 1200));
    }

    /// Cost per frame on the capture thread (copy + enqueue) and in the worker (decode).
    /// `cargo test --release -p sniffnet --lib --features ai ai_bench -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-benchmark"]
    #[allow(clippy::print_stdout, clippy::cast_precision_loss)]
    fn ai_bench() {
        let mut f = vec![0u8; 1514];
        f[12] = 0x08;
        f[14] = 0x45;
        f[16..18].copy_from_slice(&1500u16.to_be_bytes());
        f[23] = 6;
        f[46] = 0x50;
        let (tx, rx) = sync_channel::<Frame>(QUEUE_FRAMES);
        let n = 2_000_000u32;
        let t = Instant::now();
        let mut buf = [0u8; HEADER_COPY];
        for i in 0..n {
            buf.copy_from_slice(&f[..HEADER_COPY]);
            let _ = tx.try_send(Frame { ts_us: i64::from(i), link: 1, from_local: false, loopback: false, len: 160, buf });
            if i % 8192 == 0 {
                while rx.try_recv().is_ok() {}
            }
        }
        let tap_ns = t.elapsed().as_nanos() as f64 / f64::from(n);
        let fr = Frame { ts_us: 0, link: 1, from_local: false, loopback: false, len: 160, buf };
        let t = Instant::now();
        let mut k = 0usize;
        for _ in 0..n {
            k += usize::from(decode_frame(std::hint::black_box(&fr)).is_some());
        }
        let dec_ns = t.elapsed().as_nanos() as f64 / f64::from(n);
        println!("capture thread {tap_ns:.0} ns/frame; worker decode {dec_ns:.0} ns/frame ({k} decoded); at 50k frames/s: {:.2}% + {:.2}% of one core", tap_ns * 5e4 / 1e7, dec_ns * 5e4 / 1e7);
    }
}

#[cfg(test)]
mod live_tests;
