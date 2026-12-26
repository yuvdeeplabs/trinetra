//! Capability-detected hardware telemetry for AI work. Collectors are probed at start and used only
//! if present; a missing collector is reported with its reason and its metrics stay unknown.
//!
//! * GPUs: the platform collectors in `gpu` (Windows counters for any vendor, Linux DRM, macOS
//!   `IOAccelerator` statistics, nvidia-smi on any OS), composed here without platform code.
//! * AI processes (engines and agents): CPU and resident memory from the OS process table.
//!
//! Always on: every [`PERIOD`] while someone watches (Now, Pulse, widget, overlay) or AI activity
//! was seen in the last [`ACTIVE_WINDOW`]; every [`BACKGROUND_PERIOD`] otherwise. The period is fixed:
//! a GPU source whose reads cost more than [`SLOW_SOURCE_MS`] (a counter set under a heavy game) is
//! read on fewer ticks by itself ([`source_every`]), so one slow sensor never slows the CPU, memory
//! or other GPU readings. Process scans run on their own schedules. Ring of [`MAX_SAMPLES`] samples in memory; per-minute rows in `ai.sqlite`
//! (`hw_minute` per GPU, `sys_minute` for CPU and memory), kept [`HISTORY_DAYS`] days. GPU power is
//! the whole board: energy attributed to AI from it is an estimate that includes any other GPU work.

#![allow(clippy::cast_precision_loss, clippy::map_unwrap_or, clippy::type_complexity)]

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const PERIOD: Duration = Duration::from_secs(2);
/// Period when nobody watches and no AI activity was seen
pub const BACKGROUND_PERIOD: Duration = Duration::from_secs(10);
/// A GPU source whose mean read costs more than this is read on fewer ticks (measured on a laptop
/// with two GPUs: Windows GPU counters 3 to 7 ms, NVML 1 to 2 ms, CPU and memory totals 0.14 ms)
pub const SLOW_SOURCE_MS: f64 = 15.0;
/// A slow source is still read at least every this many ticks
const MAX_SKIP: u32 = 8;
/// Per-minute history kept this long
pub const HISTORY_DAYS: i64 = 14;
/// A watcher (Pulse) keeps fast sampling this long after its last request
const WATCH_NS: i64 = 30_000_000_000;
pub const ACTIVE_WINDOW: Duration = Duration::from_secs(120);
pub const MAX_SAMPLES: usize = 1_800;
const PERIOD_NS: i64 = 2_000_000_000;
/// Full process-table scan for new AI processes
const SCAN_PERIOD: Duration = Duration::from_secs(15);
/// Known AI processes are refreshed at most this often: on Windows even a refresh of a few
/// processes walks the whole process table (about 15 ms, measured by `sample_cost_breakdown`).
/// In between, the last measured values stand (CPU is an average since the previous refresh).
/// Temperatures change slowly: read the processor sensors this often
const TEMP_PERIOD: Duration = Duration::from_secs(10);

/// The hottest processor sensor in the OS's list (labels as Linux hwmon and macOS name them).
fn cpu_temp(c: &sysinfo::Components) -> Option<f64> {
    c.iter()
        .filter(|x| {
            let l = x.label().to_ascii_lowercase();
            ["cpu", "tctl", "tdie", "package", "k10temp", "coretemp", "soc"].iter().any(|k| l.contains(k))
        })
        .filter_map(sysinfo::Component::temperature)
        .filter(|t| t.is_finite() && *t > 0.0)
        .map(f64::from)
        .reduce(f64::max)
}

const PROC_PERIOD: Duration = Duration::from_secs(10);
const ACTIVE_NS: i64 = 120_000_000_000;
/// Process names treated as AI engines or agents (lower case, no extension).
const AI_PROCESSES: &[&str] = &[
    "ollama", "ollama app", "ollama-exp", "llama-server", "lm studio", "lms", "vllm", "claude", "codex", "aider", "cursor", "gemini",
];

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    /// `pci:vvvv:dddd` when known (matches devices across collectors without serial numbers)
    pub hwid: Option<String>,
    pub name: String,
    pub collector: String,
    /// Windows adapter LUID (this boot)
    pub luid: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct GpuSample {
    pub ts_ns: i64,
    pub device: usize,
    pub util_pct: Option<f64>,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    /// Whole-board power (W), None if the collector does not report it
    pub power_w: Option<f64>,
    /// GPU temperature (°C) as the driver reports it; None = not reported
    pub temp_c: Option<f64>,
    /// Graphics clock (MHz)
    pub clock_mhz: Option<f64>,
    /// Fan speed, % of maximum
    pub fan_pct: Option<f64>,
    /// Enforced board power limit (W)
    pub power_limit_w: Option<f64>,
}

/// Whole-system CPU and memory, and the share of the AI processes (observed, per process), taken
/// with the GPU samples.
#[derive(Clone, Debug, Serialize)]
pub struct SysSample {
    pub ts_ns: i64,
    /// All CPUs, 0..100; None on the first sample (CPU use needs two readings)
    pub cpu_pct: Option<f64>,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    /// AI processes' CPU as a share of all CPUs, 0..100; None on the first sample
    pub ai_cpu_pct: Option<f64>,
    pub ai_rss_mb: f64,
    pub ai_processes: usize,
    /// Hottest processor sensor (°C) the operating system exposes; None = not exposed
    #[serde(default)]
    pub cpu_temp_c: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProcSample {
    pub ts_ns: i64,
    pub pid: u32,
    pub name: String,
    /// Name of the parent process (an engine's model runner is started by the engine)
    pub parent: Option<String>,
    pub cpu_pct: f64,
    pub rss_mb: f64,
    /// Uses a GPU: from per-process GPU counters (Windows) or a vendor tool's list; None = unknown
    pub on_gpu: Option<bool>,
    /// Per GPU: utilization and dedicated memory of this process (where the OS reports it)
    pub gpu: Vec<ProcGpu>,
}

/// A program from the full process scan, for "who holds this machine" (Mosaic): its processes
/// grouped by executable (a browser's twenty processes are one program). Observed; CPU is the
/// average since the previous full scan.
#[derive(Clone, Debug, Serialize)]
pub struct TopProc {
    pub name: String,
    /// Executable path when the OS gives it (the network view's app id is the same path)
    pub exe: Option<String>,
    pub processes: usize,
    /// Share of all CPUs, 0..100; None after the first scan (CPU use needs two readings)
    pub cpu_pct: Option<f64>,
    pub rss_mb: f64,
    /// Per GPU, summed over the program's processes (where the OS reports per-process use)
    pub gpu: Vec<ProcGpu>,
}

/// Programs kept per scan: the busiest by CPU, the largest by memory, the largest GPU users
const TOP_EACH: usize = 12;
const TOP_MAX: usize = 24;

/// `caps`: memory capacity per GPU device (MB); a per-process reading above it is not a reading
/// (Windows' per-process counter has been seen reporting 766,617 MB on a 12 GB card): unknown.
fn top_programs(sys: &sysinfo::System, proc_gpu: &HashMap<u32, Vec<ProcGpu>>, ncpu: usize, cpu_known: bool, caps: &HashMap<usize, f64>) -> Vec<TopProc> {
    let mut by: HashMap<String, TopProc> = HashMap::new();
    for (pid, p) in sys.processes() {
        if pid.as_u32() == 0 {
            continue; // the idle process is not a program
        }
        let exe = p.exe().map(|e| e.to_string_lossy().into_owned()).filter(|e| !e.is_empty());
        let name = p.name().to_string_lossy();
        let stem = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(&name).to_owned();
        let key = exe.as_ref().map_or_else(|| stem.to_ascii_lowercase(), |e| e.to_ascii_lowercase());
        let e = by.entry(key).or_insert_with(|| TopProc { name: stem, exe, processes: 0, cpu_pct: cpu_known.then_some(0.0), rss_mb: 0.0, gpu: vec![] });
        e.processes += 1;
        if let Some(c) = e.cpu_pct.as_mut() {
            *c += f64::from(p.cpu_usage()) / ncpu.max(1) as f64;
        }
        e.rss_mb += p.memory() as f64 / 1_048_576.0;
        for g in proc_gpu.get(&pid.as_u32()).into_iter().flatten() {
            let mut g = g.clone();
            if g.dedicated_mb.zip(caps.get(&g.device)).is_some_and(|(m, cap)| m > cap * 1.05) {
                g.dedicated_mb = None;
            }
            let g = &g;
            if let Some(x) = e.gpu.iter_mut().find(|x| x.device == g.device) {
                x.util_pct += g.util_pct;
                x.dedicated_mb = match (x.dedicated_mb, g.dedicated_mb) {
                    (Some(a), Some(b)) => Some(a + b),
                    (a, b) => a.or(b),
                };
            } else {
                e.gpu.push(g.clone());
            }
        }
    }
    let all: Vec<TopProc> = by.into_values().collect();
    let pick = |key: &dyn Fn(&TopProc) -> f64| {
        let mut i: Vec<usize> = (0..all.len()).filter(|&i| key(&all[i]) > 0.0).collect();
        i.sort_by(|a, b| key(&all[*b]).total_cmp(&key(&all[*a])));
        i.truncate(TOP_EACH);
        i
    };
    let mut keep = pick(&|t| t.cpu_pct.unwrap_or(0.0));
    keep.extend(pick(&|t| t.rss_mb));
    keep.extend(pick(&|t| t.gpu.iter().map(|g| g.dedicated_mb.unwrap_or(0.0) + g.util_pct * 100.0).sum()));
    keep.sort_unstable();
    keep.dedup();
    let mut out: Vec<TopProc> = keep.into_iter().map(|i| all[i].clone()).collect();
    out.sort_by(|a, b| b.rss_mb.total_cmp(&a.rss_mb));
    out.truncate(TOP_MAX);
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct ProcGpu {
    /// Index into `Status::devices`
    pub device: usize,
    pub util_pct: f64,
    pub dedicated_mb: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub devices: Vec<Device>,
    pub available: Vec<String>,
    pub unavailable: Vec<String>,
    pub sampling: bool,
    /// Why the current period: "watched", "AI active" or "background" (+ "backed off")
    pub mode: String,
    pub period_ms: u64,
    pub samples: usize,
    pub sample_ms_mean: Option<f64>,
    pub latest: Vec<GpuSample>,
    pub ai_processes: Vec<ProcSample>,
    /// Programs holding the most CPU, memory or GPU at the last full scan (bounded, see `TOP_MAX`)
    pub top: Vec<TopProc>,
    /// When that scan ran (Unix ns) and the time its CPU figures average over (ms)
    pub top_ts_ns: i64,
    pub top_window_ms: u64,
    /// Why the processor temperature is unknown, when it is
    pub cpu_temp_note: Option<String>,
}

/// An AI process seen using a GPU, from per-process counters or a vendor's list of GPU processes
/// (observed). Kept per process name and device while the app runs (bounded).
#[derive(Clone, Debug, Serialize)]
pub struct Residency {
    pub name: String,
    /// Its parent process, when known (an engine's model runner)
    pub parent: Option<String>,
    pub pid: u32,
    /// Index into `Status::devices`; None when the source lists GPU processes without the device
    pub device: Option<usize>,
    pub first_ns: i64,
    pub last_ns: i64,
    /// Highest utilization of this process seen on the device; None when not reported
    pub max_util_pct: Option<f64>,
    pub max_dedicated_mb: Option<f64>,
    /// Where it comes from: per-process GPU counters or a vendor's process list
    pub basis: &'static str,
}

const MAX_RESIDENCY: usize = 64;

#[derive(Default)]
struct Shared {
    status: Status,
    ring: VecDeque<GpuSample>,
    sys_ring: VecDeque<SysSample>,
    sample_ms_total: f64,
    residency: Vec<Residency>,
}

/// AI processes seen on a GPU since the app started (most recent first).
#[must_use]
pub fn residency() -> Vec<Residency> {
    let mut v = shared().residency.clone();
    v.sort_by_key(|r| std::cmp::Reverse(r.last_ns));
    v
}

/// GPU samples between two times (the in-memory ring: about an hour at the sampling period while AI
/// is active). Empty when none cover the interval.
#[must_use]
pub fn samples_between(t0_ns: i64, t1_ns: i64) -> Vec<GpuSample> {
    shared().ring.iter().filter(|g| g.ts_ns >= t0_ns && g.ts_ns <= t1_ns).cloned().collect()
}

/// System samples between two times (in memory only; about an hour while AI is active).
#[must_use]
pub fn sys_between(t0_ns: i64, t1_ns: i64) -> Vec<SysSample> {
    shared().sys_ring.iter().filter(|g| g.ts_ns >= t0_ns && g.ts_ns <= t1_ns).cloned().collect()
}

fn note_residency(list: &mut Vec<Residency>, p: &ProcSample) {
    let mut seen: Vec<(Option<usize>, Option<f64>, Option<f64>, &'static str)> = p
        .gpu
        .iter()
        .filter(|g| g.util_pct > 0.0 || g.dedicated_mb.is_some_and(|m| m > 0.0))
        .map(|g| (Some(g.device), Some(g.util_pct), g.dedicated_mb, "per-process GPU counters"))
        .collect();
    if seen.is_empty() && p.gpu.is_empty() && p.on_gpu == Some(true) {
        seen.push((None, None, None, "the GPU driver's list of compute processes"));
    }
    for (device, util, mb, basis) in seen {
        if let Some(r) = list.iter_mut().find(|r| r.name == p.name && r.device == device) {
            r.last_ns = p.ts_ns;
            r.pid = p.pid;
            r.max_util_pct = match (r.max_util_pct, util) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            r.max_dedicated_mb = match (r.max_dedicated_mb, mb) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        } else {
            if list.len() >= MAX_RESIDENCY
                && let Some(i) = list.iter().enumerate().min_by_key(|(_, r)| r.last_ns).map(|(i, _)| i)
            {
                list.swap_remove(i);
            }
            list.push(Residency { name: p.name.clone(), parent: p.parent.clone(), pid: p.pid, device, first_ns: p.ts_ns, last_ns: p.ts_ns, max_util_pct: util, max_dedicated_mb: mb, basis });
        }
    }
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
/// Unix ns of the last AI activity (network answer, AI traffic, telemetry or task).
static LAST_ACTIVITY: AtomicI64 = AtomicI64::new(0);

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn now_ns() -> i64 {
    i64::try_from(jiff::Timestamp::now().as_nanosecond()).unwrap_or(i64::MAX)
}

/// When the computer last started (Unix seconds), if the OS says.
#[must_use]
pub fn boot_unix() -> Option<i64> {
    sysinfo::System::boot_time().ok().and_then(|b| i64::try_from(b).ok()).filter(|b| *b > 0)
}

/// Marks AI activity now: fast sampling for the next [`ACTIVE_WINDOW`].
pub fn activity() {
    LAST_ACTIVITY.store(now_ns(), Ordering::Relaxed);
}

static LAST_WATCH: AtomicI64 = AtomicI64::new(0);

/// Someone is looking at live resources (Pulse): fast sampling for the next 30 s.
pub fn watching() {
    LAST_WATCH.store(now_ns(), Ordering::Relaxed);
}

/// Someone looked at live resources within the last 30 s.
#[must_use]
pub fn is_watched() -> bool {
    now_ns() - LAST_WATCH.load(Ordering::Relaxed) < WATCH_NS
}

/// Every how many ticks a GPU source is read, from its mean read cost: doubles while over
/// [`SLOW_SOURCE_MS`], halves when well under it. Pure.
#[must_use]
pub fn source_every(cost_ms: f64, every: u32) -> u32 {
    let e = every.max(1);
    if cost_ms > SLOW_SOURCE_MS {
        (e * 2).min(MAX_SKIP)
    } else if e > 1 && cost_ms < SLOW_SOURCE_MS / 2.0 {
        e / 2
    } else {
        e
    }
}

#[must_use]
pub fn snapshot() -> Status {
    let s = shared();
    let mut st = s.status.clone();
    st.samples = s.ring.len();
    st.sample_ms_mean = (st.samples > 0).then(|| s.sample_ms_total / st.samples as f64);
    st
}

/// GPU energy (J) over `[t0, t1]` from power samples, trapezoidal; None without power samples
/// covering the interval. Whole board: includes any other GPU work.
#[must_use]
pub fn energy_j(t0_ns: i64, t1_ns: i64) -> Option<f64> {
    integrate(shared().ring.iter(), t0_ns, t1_ns)
}

fn integrate<'a>(samples: impl Iterator<Item = &'a GpuSample>, t0_ns: i64, t1_ns: i64) -> Option<f64> {
    let mut by_dev: HashMap<usize, Vec<(i64, f64)>> = HashMap::new();
    for g in samples {
        if let Some(p) = g.power_w
            && g.ts_ns >= t0_ns - PERIOD_NS * 2
            && g.ts_ns <= t1_ns + PERIOD_NS * 2
        {
            by_dev.entry(g.device).or_default().push((g.ts_ns, p));
        }
    }
    let mut total = None;
    for pts in by_dev.values() {
        if pts.len() < 2 || pts[0].0 > t0_ns + PERIOD_NS * 2 || pts[pts.len() - 1].0 < t1_ns - PERIOD_NS * 2 {
            continue; // the interval is not covered
        }
        let mut j = 0.0;
        for w in pts.windows(2) {
            let (a, b) = (w[0].0.max(t0_ns), w[1].0.min(t1_ns));
            if b > a {
                j += f64::midpoint(w[0].1, w[1].1) * (b - a) as f64 / 1e9;
            }
        }
        if t1_ns > t0_ns && (t1_ns - t0_ns) < PERIOD_NS {
            // shorter than one period: mean power of the nearest samples × duration
            let mean = pts.iter().map(|p| p.1).sum::<f64>() / pts.len() as f64;
            j = mean * (t1_ns - t0_ns) as f64 / 1e9;
        }
        total = Some(total.unwrap_or(0.0) + j);
    }
    total
}

/// Per-minute hardware averages table.
///
/// # Errors
/// When the table can't be created.
pub fn schema(c: &rusqlite::Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "create table if not exists hw_minute(minute integer not null, hwid text, name text, samples integer,
           util_avg real, mem_max_mb real, power_avg_w real, primary key(minute, name));
         create table if not exists sys_minute(minute integer primary key, samples integer, cpu_avg real, cpu_max real,
           mem_used_avg_mb real, mem_total_mb real, ai_cpu_avg real, ai_rss_avg_mb real);",
    )?;
    // added after the first release of these tables: a no-op error when the column exists
    let _ = c.execute("alter table hw_minute add column temp_max_c real", []);
    let _ = c.execute("alter table sys_minute add column cpu_temp_max_c real", []);
    Ok(())
}

/// Deletes per-minute rows before `cutoff` (a minute, from [`prune_cutoff`]).
fn prune_minutes(c: &rusqlite::Connection, cutoff: i64) {
    let _ = c.execute("delete from hw_minute where minute < ?1", [cutoff]);
    let _ = c.execute("delete from sys_minute where minute < ?1", [cutoff]);
}

/// The newest minute stored in any of `tables` (each with a `minute` column), if any.
pub(super) fn newest_minute(c: &rusqlite::Connection, tables: &[&str]) -> Option<i64> {
    tables
        .iter()
        .filter_map(|t| c.query_row(&format!("select max(minute) from {t}"), [], |r| r.get::<_, Option<i64>>(0)).ok().flatten())
        .max()
}

/// Where pruning may cut (minutes): keep [`HISTORY_DAYS`] before the wall clock, but never cut
/// further than real elapsed time allows, so a clock that jumps forward can't delete history
/// early. The first cut of a run (`anchor` `None`) is limited by the newest minute stored before
/// the run (`newest_at_start`), against a jump while Trinetra was off; later cuts advance at
/// most by the monotonic time since that first cut, against a jump while it runs. A clock set
/// back only cuts less. Remember the first result with its time as the anchor.
pub(super) fn prune_cutoff(anchor: Option<(i64, std::time::Instant)>, now_minute: i64, newest_at_start: Option<i64>, now: std::time::Instant) -> i64 {
    let keep = HISTORY_DAYS * 1_440;
    let wall = now_minute.saturating_sub(keep);
    let bound = match anchor {
        None => newest_at_start.map_or(wall, |n| n.saturating_sub(keep)),
        Some((cut, at)) => cut.saturating_add(i64::try_from(now.saturating_duration_since(at).as_secs() / 60).unwrap_or(i64::MAX)),
    };
    wall.min(bound)
}

/// Per-minute CPU and memory rows between two minutes (inclusive), oldest first.
#[must_use]
pub fn sys_minutes(db: &std::path::Path, m0: i64, m1: i64) -> Vec<(i64, SysSample)> {
    let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return vec![] };
    let Ok(mut st) = c.prepare("select minute, cpu_avg, mem_used_avg_mb, mem_total_mb, ai_cpu_avg, ai_rss_avg_mb, cpu_temp_max_c from sys_minute where minute >= ?1 and minute <= ?2 order by minute limit 3000") else {
        return vec![];
    };
    st.query_map([m0, m1], |r| {
        let m: i64 = r.get(0)?;
        Ok((m, SysSample { ts_ns: m * 60_000_000_000 + 30_000_000_000, cpu_pct: r.get(1)?, mem_used_mb: r.get(2)?, mem_total_mb: r.get(3)?, ai_cpu_pct: r.get(4)?, ai_rss_mb: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0), ai_processes: 0, cpu_temp_c: r.get(6)? }))
    })
    .map_or_else(|_| vec![], |rows| rows.flatten().collect())
}

/// Running per-minute sums of the system samples.
#[derive(Default)]
struct SysMinute {
    n: u32,
    cpu: (f64, u32, f64),
    mem: (f64, u32),
    total: Option<f64>,
    ai_cpu: (f64, u32),
    ai_rss: f64,
    temp: Option<f64>,
}

fn flush_sys(store: Option<&rusqlite::Connection>, acc: &mut Option<(i64, SysMinute)>, before: i64) {
    if acc.as_ref().is_none_or(|(m, _)| *m >= before) {
        return;
    }
    if let (Some((m, a)), Some(c)) = (acc.take(), store) {
        let avg = |(sum, n): (f64, u32)| (n > 0).then(|| sum / f64::from(n));
        let _ = c.execute(
            "insert or replace into sys_minute(minute, samples, cpu_avg, cpu_max, mem_used_avg_mb, mem_total_mb, ai_cpu_avg, ai_rss_avg_mb, cpu_temp_max_c) values (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            rusqlite::params![m, a.n, avg((a.cpu.0, a.cpu.1)), (a.cpu.1 > 0).then_some(a.cpu.2), avg(a.mem), a.total, avg(a.ai_cpu), (a.n > 0).then(|| a.ai_rss / f64::from(a.n)), a.temp],
        );
    }
}

/// Starts the collector thread once. `db`: where per-minute averages are kept.
pub fn start(db: Option<PathBuf>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    super::spawn_resource("ai-hw", move || collect(db));
}

#[allow(clippy::too_many_lines)]
fn collect(db: Option<PathBuf>) {
    let (opened, mut unavailable) = super::gpu::open_all();
    let mut devices: Vec<Device> = vec![];
    let mut has_power: Vec<bool> = vec![];
    let mut available = vec![];
    // each source's device index -> device index here (None: can't be matched, not used)
    let mut sources: Vec<(Box<dyn super::gpu::GpuSource>, Vec<Option<usize>>)> = vec![];
    for src in opened {
        available.push(src.describe());
        let mut map = vec![];
        for (i, d) in src.devices().iter().enumerate() {
            let same_here = src.devices().iter().filter(|x| x.hwid == d.hwid).count();
            let known: Vec<usize> = d.hwid.as_ref().map(|h| (0..devices.len()).filter(|&j| devices[j].hwid.as_ref() == Some(h)).collect()).unwrap_or_default();
            match (known.as_slice(), same_here) {
                ([], _) => {
                    devices.push(d.clone());
                    has_power.push(src.power(i));
                    map.push(Some(devices.len() - 1));
                }
                // a later source (vendor tool) adds what the OS counters lack to the same GPU
                ([j], 1) => {
                    devices[*j].collector = format!("{} + {}", devices[*j].collector, d.collector);
                    has_power[*j] |= src.power(i);
                    map.push(Some(*j));
                }
                _ => {
                    unavailable.push(format!("{} from {}: identical GPUs can't be told apart, readings not used (unknown)", d.name, d.collector));
                    map.push(None);
                }
            }
        }
        sources.push((src, map));
    }
    if devices.is_empty() {
        unavailable.push("GPU: none found or none readable (CPU-only system or no collector)".into());
    }
    for (d, p) in devices.iter().zip(&has_power) {
        if !p {
            unavailable.push(format!("power of {}: not exposed without administrator rights or a vendor tool (unknown)", d.name));
        }
    }
    available.push("process CPU and memory (OS process table)".into());
    {
        let mut s = shared();
        s.status.devices = devices;
        s.status.available = available;
        s.status.unavailable = unavailable;
    }
    let store = db.and_then(|p| rusqlite::Connection::open(p).ok());
    if let Some(c) = &store {
        let _ = c.busy_timeout(Duration::from_secs(5));
        let _ = schema(c);
    }
    let newest_at_start = store.as_ref().and_then(|c| newest_minute(c, &["sys_minute", "hw_minute"]));
    let mut prune_anchor = None;
    let mut system = sysinfo::System::new().ok();
    let mut minute: HashMap<(i64, usize), (u32, f64, u32, f64, Option<f64>, u32, Option<f64>)> = HashMap::new();
    let mut names: Vec<(Option<String>, String)> = vec![];
    let (mut last_scan, mut ai_pids): (Option<std::time::Instant>, Vec<sysinfo::Pid>) = (None, vec![]);
    let mut last_proc = std::time::Instant::now();
    // processor temperature: the OS's sensor list, read every TEMP_PERIOD; dropped when it is empty
    // (Windows exposes no sensors to standard programs; Linux hwmon and macOS SMC do)
    let mut sensors = sysinfo::Components::new_with_refreshed_list().ok().filter(|c| cpu_temp(c).is_some());
    let mut last_temp: (Option<std::time::Instant>, Option<f64>) = (None, None);
    if sensors.is_none() {
        shared().status.cpu_temp_note =
            Some("this operating system exposes no processor temperature sensor to standard programs".into());
    }
    let mut sys_acc: Option<(i64, SysMinute)> = None;
    let mut period = BACKGROUND_PERIOD;
    // per GPU source: mean read cost (ms; None until its second read: the first sets counters up),
    // every how many ticks it is read, ticks since its last read
    let mut pace: Vec<(Option<f64>, u32, u32)> = vec![(None, 1, 0); sources.len()];
    let mut first_read = vec![true; sources.len()];
    let mut last_prune = None;
    loop {
        let slept = std::time::Instant::now();
        // wake early when someone starts watching or AI starts, so the period adapts at once
        while slept.elapsed() < period && !super::resources_stopping() {
            std::thread::sleep(Duration::from_millis(250));
            let n = now_ns();
            let urgent = n - LAST_WATCH.load(Ordering::Relaxed) < WATCH_NS || n - LAST_ACTIVITY.load(Ordering::Relaxed) < ACTIVE_NS;
            if urgent && period > PERIOD && slept.elapsed() >= PERIOD {
                break;
            }
        }
        if super::resources_stopping() {
            flush_minutes(store.as_ref(), &mut minute, &names, i64::MAX);
            flush_sys(store.as_ref(), &mut sys_acc, i64::MAX);
            return;
        }
        let active = now_ns() - LAST_ACTIVITY.load(Ordering::Relaxed) < ACTIVE_NS;
        let watched = now_ns() - LAST_WATCH.load(Ordering::Relaxed) < WATCH_NS;
        let t0 = std::time::Instant::now();
        let ts = now_ns();
        let mut gs: Vec<GpuSample> = vec![];
        let mut proc_gpu: HashMap<u32, Vec<ProcGpu>> = HashMap::new();
        let mut per_process = false;
        let mut holders: Option<Vec<u32>> = None;
        for (i, (src, map)) in sources.iter_mut().enumerate() {
            let (cost, every, since) = &mut pace[i];
            *since += 1;
            if *since < *every {
                continue; // a slow source: its devices have no reading this tick (a gap, not a repeat)
            }
            *since = 0;
            let t = std::time::Instant::now();
            let r = src.read(ts, per_process);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            if std::mem::take(&mut first_read[i]) {
                // the first read sets the counters up and is not representative
            } else {
                let c = cost.map_or(ms, |c| c * 0.8 + ms * 0.2);
                *cost = Some(c);
                *every = source_every(c, *every);
            }
            for g in r.gpus {
                let Some(Some(device)) = map.get(g.device).copied() else { continue };
                if let Some(e) = gs.iter_mut().find(|x| x.device == device) {
                    // earlier sources win; a later one fills only what is still unknown
                    e.util_pct = e.util_pct.or(g.util_pct);
                    e.mem_used_mb = e.mem_used_mb.or(g.mem_used_mb);
                    e.mem_total_mb = e.mem_total_mb.or(g.mem_total_mb);
                    e.power_w = e.power_w.or(g.power_w);
                    e.temp_c = e.temp_c.or(g.temp_c);
                    e.clock_mhz = e.clock_mhz.or(g.clock_mhz);
                    e.fan_pct = e.fan_pct.or(g.fan_pct);
                    e.power_limit_w = e.power_limit_w.or(g.power_limit_w);
                } else {
                    gs.push(GpuSample { device, ..g });
                }
            }
            if let Some(list) = r.procs {
                per_process = true;
                for (pid, mut pg) in list {
                    if let Some(Some(d)) = map.get(pg.device).copied() {
                        pg.device = d;
                        proc_gpu.entry(pid).or_default().push(pg);
                    }
                }
            }
            if let Some(h) = r.holders {
                holders.get_or_insert_with(Vec::new).extend(h);
            }
        }
        let mut procs = vec![];
        let mut sys_sample = None;
        if let Some(sys) = system.as_mut() {
            use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
            let first = sys.cpus().is_empty();
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let mb = |b: u64| b as f64 / 1_048_576.0;
            sys_sample = Some(SysSample {
                ts_ns: ts,
                cpu_pct: (!first).then(|| f64::from(sys.global_cpu_usage())),
                mem_used_mb: (sys.total_memory() > 0).then(|| mb(sys.used_memory())),
                mem_total_mb: (sys.total_memory() > 0).then(|| mb(sys.total_memory())),
                ai_cpu_pct: None,
                ai_rss_mb: 0.0,
                ai_processes: 0,
                cpu_temp_c: None,
            });
            if let Some(c) = sensors.as_mut()
                && last_temp.0.is_none_or(|t| t.elapsed() >= TEMP_PERIOD)
            {
                c.refresh(false);
                last_temp = (Some(std::time::Instant::now()), cpu_temp(c));
            }
            if let Some(x) = sys_sample.as_mut() {
                x.cpu_temp_c = last_temp.1;
            }
            let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
            // the whole process table only every SCAN_PERIOD (finds new AI processes); in between,
            // only the AI processes already found
            // (without AI activity the full scan runs only every 4 SCAN_PERIODs)
            // (also every SCAN_PERIOD while a live view is open: its owner view reads the scan)
            let scan_every = if active || watched { SCAN_PERIOD } else { SCAN_PERIOD * 4 };
            if last_scan.is_none_or(|t: std::time::Instant| t.elapsed() >= scan_every) {
                let window = last_scan.map(|t| t.elapsed());
                last_scan = Some(std::time::Instant::now());
                sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind.with_exe(sysinfo::UpdateKind::OnlyIfNotSet));
                let ncpu = sys.cpus().len();
                // a GPU's own memory, or for one that shares system memory, the system's
                let sys_mb = sys.total_memory() as f64 / 1_048_576.0;
                let caps: HashMap<usize, f64> = gs.iter().map(|g| (g.device, g.mem_total_mb.unwrap_or(sys_mb))).collect();
                let list = top_programs(sys, &proc_gpu, ncpu, window.is_some(), &caps);
                let mut s = shared();
                s.status.top = list;
                s.status.top_ts_ns = ts;
                s.status.top_window_ms = window.map_or(0, |w| u64::try_from(w.as_millis()).unwrap_or(u64::MAX));
                drop(s);
                ai_pids = sys
                    .processes()
                    .iter()
                    .filter(|(_, p)| AI_PROCESSES.contains(&p.name().to_string_lossy().to_ascii_lowercase().trim_end_matches(".exe")))
                    .map(|(pid, _)| *pid)
                    .collect();
                last_proc = std::time::Instant::now();
            } else if !ai_pids.is_empty() && last_proc.elapsed() >= PROC_PERIOD {
                last_proc = std::time::Instant::now();
                sys.refresh_processes_specifics(ProcessesToUpdate::Some(&ai_pids), true, kind);
            }
            for (pid, p) in ai_pids.iter().filter_map(|pid| sys.process(*pid).map(|p| (pid, p))) {
                let name = p.name().to_string_lossy().to_ascii_lowercase();
                let stem = name.trim_end_matches(".exe");
                let parent = p.parent().and_then(|pp| sys.process(pp)).map(|pp| pp.name().to_string_lossy().to_ascii_lowercase().trim_end_matches(".exe").to_owned());
                {
                    procs.push(ProcSample {
                        ts_ns: ts,
                        pid: pid.as_u32(),
                        name: stem.to_owned(),
                        parent,
                        cpu_pct: f64::from(p.cpu_usage()),
                        rss_mb: p.memory() as f64 / 1_048_576.0,
                        on_gpu: if per_process {
                            Some(proc_gpu.get(&pid.as_u32()).is_some_and(|g| g.iter().any(|x| x.util_pct > 0.0 || x.dedicated_mb.is_some_and(|m| m > 0.0))))
                        } else {
                            holders.as_ref().map(|h| h.contains(&pid.as_u32()))
                        },
                        gpu: proc_gpu.remove(&pid.as_u32()).unwrap_or_default(),
                    });
                }
            }
        }
        {
            let mut s = shared();
            for g in &gs {
                if s.ring.len() >= MAX_SAMPLES {
                    s.ring.pop_front();
                }
                s.ring.push_back(g.clone());
            }
            s.status.latest.clone_from(&gs);
            if let Some(mut x) = sys_sample {
                let ncpu = system.as_ref().map_or(0, |y| y.cpus().len()).max(1);
                x.ai_processes = procs.len();
                x.ai_rss_mb = procs.iter().map(|p| p.rss_mb).sum();
                // a process's CPU is per core (up to 100 per core): divide by the cores for a share of all CPUs
                x.ai_cpu_pct = x.cpu_pct.map(|_| procs.iter().map(|p| p.cpu_pct).sum::<f64>() / ncpu as f64);
                if s.sys_ring.len() >= MAX_SAMPLES / 2 {
                    s.sys_ring.pop_front();
                }
                let m = x.ts_ns / 60_000_000_000;
                if sys_acc.as_ref().is_some_and(|(am, _)| *am != m) {
                    flush_sys(store.as_ref(), &mut sys_acc, m);
                }
                let a = &mut sys_acc.get_or_insert_with(|| (m, SysMinute::default())).1;
                a.n += 1;
                if let Some(c) = x.cpu_pct {
                    a.cpu = (a.cpu.0 + c, a.cpu.1 + 1, a.cpu.2.max(c));
                }
                if let Some(u) = x.mem_used_mb {
                    a.mem = (a.mem.0 + u, a.mem.1 + 1);
                }
                a.total = x.mem_total_mb.or(a.total);
                if let Some(c) = x.ai_cpu_pct {
                    a.ai_cpu = (a.ai_cpu.0 + c, a.ai_cpu.1 + 1);
                }
                a.ai_rss += x.ai_rss_mb;
                if let Some(t) = x.cpu_temp_c {
                    a.temp = Some(a.temp.map_or(t, |y: f64| y.max(t)));
                }
                s.sys_ring.push_back(x);
            }
            for p in &procs {
                note_residency(&mut s.residency, p);
            }
            s.status.ai_processes = procs;
            let cost = t0.elapsed().as_secs_f64() * 1e3;
            s.sample_ms_total += cost;
            period = if watched || active { PERIOD } else { BACKGROUND_PERIOD };
            let why = if watched { "watched" } else if active { "AI active" } else { "background" };
            let slow: Vec<String> = sources
                .iter()
                .zip(&pace)
                .filter(|(_, (_, e, _))| *e > 1)
                .map(|((src, _), (c, e, _))| format!("{} every {} ticks (read {:.0} ms)", src.describe(), e, c.unwrap_or(0.0)))
                .collect();
            s.status.sampling = true;
            s.status.mode = if slow.is_empty() { why.to_owned() } else { format!("{why}; slow: {}", slow.join(", ")) };
            s.status.period_ms = u64::try_from(period.as_millis()).unwrap_or(u64::MAX);
            names = s.status.devices.iter().map(|d| (d.hwid.clone(), d.name.clone())).collect();
        }
        let m = ts / 60_000_000_000;
        for g in &gs {
            let e = minute.entry((m, g.device)).or_default();
            e.0 += 1;
            e.1 += g.util_pct.unwrap_or(0.0);
            if let Some(mb) = g.mem_used_mb {
                e.4 = Some(e.4.map_or(mb, |x: f64| x.max(mb)));
            }
            if let Some(p) = g.power_w {
                e.3 += p;
                e.5 += 1;
            }
            e.2 += u32::from(g.util_pct.is_some());
            if let Some(t) = g.temp_c {
                e.6 = Some(e.6.map_or(t, |x: f64| x.max(t)));
            }
        }
        flush_minutes(store.as_ref(), &mut minute, &names, m);
        if let Some(c) = &store
            && prune_due(last_prune, m)
        {
            last_prune = Some(m);
            let now = std::time::Instant::now();
            let cutoff = prune_cutoff(prune_anchor, m, newest_at_start, now);
            prune_anchor.get_or_insert((cutoff, now));
            prune_minutes(c, cutoff);
        }
    }
}

/// Old minutes are deleted at start and then hourly (`last` and `now` in minutes).
fn prune_due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|l| now - l >= 60)
}

/// Writes the per-minute averages of minutes before `before`; unknown values stay NULL.
fn flush_minutes(
    store: Option<&rusqlite::Connection>,
    minute: &mut HashMap<(i64, usize), (u32, f64, u32, f64, Option<f64>, u32, Option<f64>)>,
    names: &[(Option<String>, String)],
    before: i64,
) {
    let done: Vec<(i64, usize)> = minute.keys().filter(|k| k.0 < before).copied().collect();
    for k in done {
        if let (Some((n, util, nu, pw, mem, np, temp)), Some(c)) = (minute.remove(&k), store) {
            let (hwid, name) = names.get(k.1).cloned().unwrap_or((None, "?".into()));
            let _ = c.execute(
                "insert or replace into hw_minute(minute, hwid, name, samples, util_avg, mem_max_mb, power_avg_w, temp_max_c) values (?1,?2,?3,?4,?5,?6,?7,?8)",
                rusqlite::params![k.0, hwid, name, n, (nu > 0).then(|| util / f64::from(nu)), mem, (np > 0).then(|| pw / f64::from(np)), temp],
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn at(t_s: f64, w: Option<f64>) -> GpuSample {
        #[allow(clippy::cast_possible_truncation)]
        GpuSample { ts_ns: (t_s * 1e9) as i64, power_w: w, ..GpuSample::default() }
    }

    #[test]
    fn old_minutes_are_pruned_at_start_and_hourly() {
        let now = 29_970_000; // minutes since 1970, December 2026
        assert!(prune_due(None, now), "at start");
        assert!(!prune_due(Some(now), now + 59));
        assert!(prune_due(Some(now), now + 60));
        // clock set back a day: no pruning until an hour past the last one, then it resumes
        assert!(!prune_due(Some(now), now - 1_440));
        assert!(prune_due(Some(now - 1_440), now - 1_440 + 60));
    }

    #[test]
    fn a_clock_jumping_forward_does_not_delete_history_early() {
        let keep = HISTORY_DAYS * 1_440;
        let (now, t) = (29_970_000, Instant::now());
        // normal: the wall clock's cutoff
        assert_eq!(prune_cutoff(None, now, Some(now - 5), t), now - 5 - keep);
        assert_eq!(prune_cutoff(None, now, None, t), now - keep, "nothing stored yet");
        // the clock jumped a year forward while Trinetra was off: limited by what is stored
        assert_eq!(prune_cutoff(None, now + 525_600, Some(now), t), now - keep);
        // a jump while running: the cut advances only by the time that really passed
        let anchor = Some((now - keep, t));
        assert_eq!(prune_cutoff(anchor, now + 60, None, t + Duration::from_secs(3_600)), now - keep + 60);
        assert_eq!(prune_cutoff(anchor, now + 525_600, None, t + Duration::from_secs(3_600)), now - keep + 60);
        // the clock set back: it cuts less, never more
        assert_eq!(prune_cutoff(anchor, now - 1_440, None, t + Duration::from_secs(3_600)), now - 1_440 - keep);
        // a long run: the anchor's elapsed time doesn't drift
        assert_eq!(prune_cutoff(anchor, now + 20_160, None, t + Duration::from_secs(20_160 * 60 + 59)), now - keep + 20_160);
    }

    /// On a database file of its own: only resource minutes older than the retention go; the
    /// other tables of `ai.sqlite` and a separate bandwidth database are not touched.
    #[test]
    fn pruning_deletes_only_expired_resource_minutes() {
        let dir = std::env::temp_dir().join(format!("trinetra-hw-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = 29_970_000;
        let keep_from = now - HISTORY_DAYS * 1_440;
        let c = rusqlite::Connection::open(dir.join("ai.sqlite")).unwrap();
        schema(&c).unwrap();
        c.execute_batch("create table other(minute integer); insert into other values (1), (2);").unwrap();
        for m in [1, keep_from - 1, keep_from, now - 60, now] {
            c.execute("insert into sys_minute(minute, samples) values (?1, 1)", [m]).unwrap();
            c.execute("insert into hw_minute(minute, hwid, name, samples) values (?1, 'g', 'gpu', 1)", [m]).unwrap();
        }
        let bandwidth = rusqlite::Connection::open(dir.join("accounting.sqlite")).unwrap();
        bandwidth.execute_batch("create table five_min(minute integer); insert into five_min values (1), (2);").unwrap();
        assert!(prune_due(None, now));
        assert_eq!(newest_minute(&c, &["sys_minute", "hw_minute"]), Some(now));
        prune_minutes(&c, prune_cutoff(None, now, Some(now), Instant::now()));
        let minutes = |t: &str| -> Vec<i64> {
            let mut st = c.prepare(&format!("select minute from {t} order by minute")).unwrap();
            st.query_map([], |r| r.get(0)).unwrap().flatten().collect()
        };
        assert_eq!(minutes("sys_minute"), [keep_from, now - 60, now]);
        assert_eq!(minutes("hw_minute"), [keep_from, now - 60, now]);
        assert_eq!(minutes("other"), [1, 2]);
        let n: i64 = bandwidth.query_row("select count(*) from five_min", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        drop((c, bandwidth));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slow_source_is_read_less_often_by_itself() {
        assert_eq!(source_every(3.0, 1), 1);
        assert_eq!(source_every(20.0, 1), 2);
        let mut e = 1;
        for _ in 0..10 {
            e = source_every(100.0, e);
        }
        assert_eq!(e, MAX_SKIP);
        assert_eq!(source_every(10.0, 4), 4, "between the thresholds: unchanged");
        assert_eq!(source_every(5.0, 4), 2);
    }

    #[test]
    fn minute_history_is_written_and_pruned() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        schema(&c).unwrap();
        let mut acc = Some((100, SysMinute { n: 2, cpu: (30.0, 2, 20.0), mem: (8_000.0, 2), total: Some(16_000.0), ai_cpu: (0.0, 0), ai_rss: 0.0, temp: None }));
        flush_sys(Some(&c), &mut acc, 101);
        assert!(acc.is_none());
        let (avg, max, ai): (f64, f64, Option<f64>) = c.query_row("select cpu_avg, cpu_max, ai_cpu_avg from sys_minute where minute = 100", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((avg, max), (15.0, 20.0));
        assert_eq!(ai, None, "no AI share measured stays unknown, not 0");
        prune_minutes(&c, 101);
        let n: i64 = c.query_row("select count(*) from sys_minute", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn top_programs_are_grouped_and_bounded() {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
        let mut sys = sysinfo::System::new().expect("process table");
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory().with_exe(UpdateKind::OnlyIfNotSet));
        let t = top_programs(&sys, &HashMap::new(), 4, false, &HashMap::new());
        // an impossible per-process reading (above the device's capacity) becomes unknown
        let mut pg = HashMap::new();
        let me = sys.processes().keys().next().expect("a process").as_u32();
        pg.insert(me, vec![ProcGpu { device: 0, util_pct: 1.0, dedicated_mb: Some(766_617.0) }]);
        let caps = HashMap::from([(0, 12_000.0)]);
        let odd = top_programs(&sys, &pg, 4, false, &caps);
        assert!(odd.iter().flat_map(|p| &p.gpu).all(|g| g.dedicated_mb.is_none_or(|m| m <= 12_600.0)));
        assert!(!t.is_empty() && t.len() <= TOP_MAX);
        // CPU is unknown after one reading, never 0
        assert!(t.iter().all(|p| p.cpu_pct.is_none() && p.processes >= 1));
        let mut exes: Vec<_> = t.iter().filter_map(|p| p.exe.as_ref().map(|e| e.to_ascii_lowercase())).collect();
        let n = exes.len();
        exes.dedup();
        exes.sort();
        exes.dedup();
        assert_eq!(exes.len(), n, "one entry per executable");
    }

    #[test]
    fn energy_integrates_and_refuses_gaps() {
        // 100 W constant from 0 to 10 s: 4 s window = 400 J
        let s: Vec<_> = (0..=5).map(|i| at(f64::from(i) * 2.0, Some(100.0))).collect();
        let j = integrate(s.iter(), 3_000_000_000, 7_000_000_000).unwrap();
        assert!((j - 400.0).abs() < 1e-6, "{j}");
        // ramp 0 -> 200 W over 0..10 s: trapezoid over 0..10 = 1000 J
        let r: Vec<_> = (0..=5).map(|i| at(f64::from(i) * 2.0, Some(f64::from(i) * 40.0))).collect();
        assert!((integrate(r.iter(), 0, 10_000_000_000).unwrap() - 1000.0).abs() < 1e-6);
        // not covered (samples end at 10 s, answer runs to 30 s): unknown, not 0
        assert_eq!(integrate(s.iter(), 0, 30_000_000_000), None);
        // power unknown in every sample: unknown
        let n: Vec<_> = (0..=5).map(|i| at(f64::from(i) * 2.0, None)).collect();
        assert_eq!(integrate(n.iter(), 3_000_000_000, 7_000_000_000), None);
        // shorter than a period: mean power x duration
        assert!((integrate(s.iter(), 4_000_000_000, 4_500_000_000).unwrap() - 50.0).abs() < 1e-6);
    }
}

#[cfg(test)]
mod live {
    /// What the portable sensor API reports on this machine, and what it costs.
    #[test]
    #[ignore = "reads this machine's sensors"]
    #[allow(clippy::print_stdout)]
    fn components_live() {
        let t = std::time::Instant::now();
        let Ok(mut c) = sysinfo::Components::new_with_refreshed_list() else { println!("no sensor API"); return };
        println!("list: {:?}", t.elapsed());
        let t = std::time::Instant::now();
        c.refresh(false);
        println!("refresh: {:?}", t.elapsed());
        for x in &c {
            println!("{} = {:?} (max {:?}, critical {:?})", x.label(), x.temperature(), x.max(), x.critical());
        }
    }

    /// The collector on this machine: devices, sources and one sample.
    #[test]
    #[ignore = "reads this machine's GPUs"]
    #[allow(clippy::print_stdout)]
    fn hw_live() {
        super::activity();
        super::start(None);
        std::thread::sleep(std::time::Duration::from_secs(5));
        let s = super::snapshot();
        println!("available {:?}\nunavailable {:?}", s.available, s.unavailable);
        for (i, d) in s.devices.iter().enumerate() {
            println!("device {i}: {} {:?} {} luid {:?}", d.name, d.hwid, d.collector, d.luid);
        }
        for g in &s.latest {
            println!("sample device {} util {:?} mem {:?}/{:?} MB power {:?} W", g.device, g.util_pct, g.mem_used_mb.map(f64::round), g.mem_total_mb.map(f64::round), g.power_w);
        }
        for p in &s.ai_processes {
            println!("ai process {} cpu {:.1}% rss {:.0} MB on_gpu {:?} gpu {:?}", p.name, p.cpu_pct, p.rss_mb, p.on_gpu, p.gpu);
        }
        println!("sample mean {:?} ms", s.sample_ms_mean);
        assert!(!s.devices.is_empty() || !s.unavailable.is_empty());
    }

    /// Where a sample's time goes on this machine (diagnostic, run on demand):
    /// `cargo test -p sniffnet --lib --features ai sample_cost_breakdown -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the real GPUs and process table"]
    #[allow(clippy::print_stdout)]
    fn sample_cost_breakdown() {
        use std::time::Instant;
        const N: u32 = 20;
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let (mut sources, unavailable) = super::super::gpu::open_all();
        println!("open GPU sources: {:.1} ms; unavailable: {unavailable:?}", ms(t));
        // at the spacing the app uses: counters whose instances changed in between cost more
        for gap_ms in [50_u64, 2_000, 16_000] {
            let reads = if gap_ms > 2_000 { 4 } else { 8 };
            for src in &mut sources {
                let mut worst = 0.0_f64;
                let mut total = 0.0;
                for _ in 0..reads {
                    std::thread::sleep(std::time::Duration::from_millis(gap_ms));
                    let t = Instant::now();
                    let _ = src.read(crate::backend::ai::hw::now_ns(), false);
                    let d = ms(t);
                    total += d;
                    worst = worst.max(d);
                }
                println!("{} every {gap_ms} ms: {:.2} ms mean, {worst:.2} ms worst", src.describe(), total / f64::from(reads));
            }
        }
        let Ok(mut sys) = sysinfo::System::new() else { return };
        sys.refresh_cpu_usage();
        let t = Instant::now();
        for _ in 0..N {
            sys.refresh_cpu_usage();
            sys.refresh_memory();
        }
        println!("CPU and memory totals: {:.2} ms", ms(t) / f64::from(N));
        let kind = sysinfo::ProcessRefreshKind::nothing().with_cpu().with_memory();
        let t = Instant::now();
        for _ in 0..5 {
            sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, kind);
        }
        println!("full process scan ({} processes): {:.2} ms", sys.processes().len(), ms(t) / 5.0);
        let few: Vec<sysinfo::Pid> = sys.processes().keys().take(3).copied().collect();
        let t = Instant::now();
        for _ in 0..N {
            sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&few), true, kind);
        }
        println!("refresh of 3 known processes: {:.2} ms", ms(t) / f64::from(N));
    }

}
