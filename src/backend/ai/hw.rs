//! Capability-detected hardware telemetry for AI work. Collectors are probed at start and used only
//! if present; a missing collector is reported with its reason and its metrics stay unknown.
//!
//! * GPUs: the platform collectors in `gpu` (Windows counters for any vendor, Linux DRM, macOS
//!   `IOAccelerator` statistics, nvidia-smi on any OS), composed here without platform code.
//! * AI processes (engines and agents): CPU and resident memory from the OS process table.
//!
//! Sampling runs only while AI activity was seen in the last [`ACTIVE_WINDOW`] (or a task runs),
//! every [`PERIOD`]; idle costs nothing. Ring of [`MAX_SAMPLES`] samples in memory; per-minute
//! averages in `ai.sqlite` (`hw_minute`, same retention as answers). GPU power is the whole board:
//! energy attributed to AI from it is an estimate that includes any other GPU work at the same time.

#![allow(clippy::cast_precision_loss, clippy::map_unwrap_or, clippy::type_complexity)]

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const PERIOD: Duration = Duration::from_secs(2);
pub const ACTIVE_WINDOW: Duration = Duration::from_secs(120);
pub const MAX_SAMPLES: usize = 1_800;
const PERIOD_NS: i64 = 2_000_000_000;
/// Full process-table scan for new AI processes
const SCAN_PERIOD: Duration = Duration::from_secs(15);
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

#[derive(Clone, Debug, Serialize)]
pub struct GpuSample {
    pub ts_ns: i64,
    pub device: usize,
    pub util_pct: Option<f64>,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    /// Whole-board power (W), None if the collector does not report it
    pub power_w: Option<f64>,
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
    pub samples: usize,
    pub sample_ms_mean: Option<f64>,
    pub latest: Vec<GpuSample>,
    pub ai_processes: Vec<ProcSample>,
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

fn now_ns() -> i64 {
    i64::try_from(jiff::Timestamp::now().as_nanosecond()).unwrap_or(i64::MAX)
}

/// Marks AI activity now: sampling runs for the next [`ACTIVE_WINDOW`].
pub fn activity() {
    LAST_ACTIVITY.store(now_ns(), Ordering::Relaxed);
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
           util_avg real, mem_max_mb real, power_avg_w real, primary key(minute, name));",
    )
}

/// Starts the collector thread once. `db`: where per-minute averages are kept.
pub fn start(db: Option<PathBuf>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    super::spawn("ai-hw", move || collect(db));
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
    let mut system = sysinfo::System::new().ok();
    let mut minute: HashMap<(i64, usize), (u32, f64, u32, f64, Option<f64>, u32)> = HashMap::new();
    let mut names: Vec<(Option<String>, String)> = vec![];
    let (mut last_scan, mut ai_pids): (Option<std::time::Instant>, Vec<sysinfo::Pid>) = (None, vec![]);
    loop {
        let slept = std::time::Instant::now();
        while slept.elapsed() < PERIOD && !super::stopping() {
            std::thread::sleep(Duration::from_millis(100));
        }
        if super::stopping() {
            flush_minutes(store.as_ref(), &mut minute, &names, i64::MAX);
            return;
        }
        let active = now_ns() - LAST_ACTIVITY.load(Ordering::Relaxed) < ACTIVE_NS;
        shared().status.sampling = active;
        if !active {
            continue;
        }
        let t0 = std::time::Instant::now();
        let ts = now_ns();
        let mut gs: Vec<GpuSample> = vec![];
        let mut proc_gpu: HashMap<u32, Vec<ProcGpu>> = HashMap::new();
        let mut per_process = false;
        let mut holders: Option<Vec<u32>> = None;
        for (src, map) in &mut sources {
            let r = src.read(ts, per_process);
            for g in r.gpus {
                let Some(Some(device)) = map.get(g.device).copied() else { continue };
                if let Some(e) = gs.iter_mut().find(|x| x.device == device) {
                    // earlier sources win; a later one fills only what is still unknown
                    e.util_pct = e.util_pct.or(g.util_pct);
                    e.mem_used_mb = e.mem_used_mb.or(g.mem_used_mb);
                    e.mem_total_mb = e.mem_total_mb.or(g.mem_total_mb);
                    e.power_w = e.power_w.or(g.power_w);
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
            });
            let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
            // the whole process table only every SCAN_PERIOD (finds new AI processes); in between,
            // only the AI processes already found
            if last_scan.is_none_or(|t: std::time::Instant| t.elapsed() >= SCAN_PERIOD) {
                last_scan = Some(std::time::Instant::now());
                sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
                ai_pids = sys
                    .processes()
                    .iter()
                    .filter(|(_, p)| AI_PROCESSES.contains(&p.name().to_string_lossy().to_ascii_lowercase().trim_end_matches(".exe")))
                    .map(|(pid, _)| *pid)
                    .collect();
            } else {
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
                s.sys_ring.push_back(x);
            }
            for p in &procs {
                note_residency(&mut s.residency, p);
            }
            s.status.ai_processes = procs;
            s.sample_ms_total += t0.elapsed().as_secs_f64() * 1e3;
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
        }
        flush_minutes(store.as_ref(), &mut minute, &names, m);
    }
}

/// Writes the per-minute averages of minutes before `before`; unknown values stay NULL.
fn flush_minutes(
    store: Option<&rusqlite::Connection>,
    minute: &mut HashMap<(i64, usize), (u32, f64, u32, f64, Option<f64>, u32)>,
    names: &[(Option<String>, String)],
    before: i64,
) {
    let done: Vec<(i64, usize)> = minute.keys().filter(|k| k.0 < before).copied().collect();
    for k in done {
        if let (Some((n, util, nu, pw, mem, np)), Some(c)) = (minute.remove(&k), store) {
            let (hwid, name) = names.get(k.1).cloned().unwrap_or((None, "?".into()));
            let _ = c.execute(
                "insert or replace into hw_minute values (?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![k.0, hwid, name, n, (nu > 0).then(|| util / f64::from(nu)), mem, (np > 0).then(|| pw / f64::from(np))],
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn at(t_s: f64, w: Option<f64>) -> GpuSample {
        #[allow(clippy::cast_possible_truncation)]
        GpuSample { ts_ns: (t_s * 1e9) as i64, device: 0, util_pct: None, mem_used_mb: None, mem_total_mb: None, power_w: w }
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
}
