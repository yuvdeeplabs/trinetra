//! Capability-detected hardware telemetry for AI work. Collectors are probed at start and used only
//! if present; a missing collector is reported with its reason and its metrics stay unknown.
//!
//! * Windows, any vendor (AMD, Intel, NVIDIA): the WDDM GPU performance counters and the DirectX
//!   adapter registry (`trinetra-gpustats`): utilization, memory, and utilization and memory per
//!   process. These counters carry no power.
//! * NVIDIA GPUs: `nvidia-smi` (installed with the driver; no SDK linked): board power (and, where
//!   the WDDM counters are absent, utilization, memory and which processes hold a GPU context).
//! * Linux AMD/Intel GPUs: DRM sysfs (`gpu_busy_percent`, hwmon `power1_average`), plain file reads.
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
use std::process::Command;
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
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// nvidia-smi's process list (only without the WDDM counters) changes slowly: read it this often
const SMI_PIDS_PERIOD: Duration = Duration::from_secs(10);
/// Process names treated as AI engines or agents (lower case, no extension).
const AI_PROCESSES: &[&str] = &[
    "ollama", "ollama app", "ollama-exp", "llama-server", "lm studio", "lms", "vllm", "claude", "codex", "aider", "cursor", "gemini",
];

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    /// `pci:vvvv:dddd` when known (matches devices across collectors without serial numbers)
    pub hwid: Option<String>,
    pub name: String,
    pub collector: &'static str,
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

#[derive(Clone, Debug, Serialize)]
pub struct ProcSample {
    pub ts_ns: i64,
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f64,
    pub rss_mb: f64,
    /// Uses a GPU: from the WDDM counters (any vendor) or nvidia-smi's process list; None = unknown
    pub on_gpu: Option<bool>,
    /// Per GPU: utilization and dedicated memory of this process (WDDM counters only)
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

#[derive(Default)]
struct Shared {
    status: Status,
    ring: VecDeque<GpuSample>,
    sample_ms_total: f64,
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

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(cmd);
    c.args(args);
    let (code, out) = super::telemetry::tasks::run_bounded(c, PROBE_TIMEOUT);
    (code == 0).then_some(out)
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse().ok()
}

const SMI_GPU: &str = "--query-gpu=index,pci.device_id,name,utilization.gpu,memory.used,memory.total,power.draw";

fn smi_devices() -> Result<Vec<Device>, String> {
    let out = run("nvidia-smi", &[SMI_GPU, "--format=csv,noheader,nounits"]).ok_or("nvidia-smi not found or failed")?;
    Ok(out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            // pci.device_id is 0xDDDDVVVV
            let hwid = f.get(1).and_then(|d| u32::from_str_radix(d.trim_start_matches("0x"), 16).ok()).map(|v| format!("pci:{:04x}:{:04x}", v & 0xffff, v >> 16));
            Device { hwid, name: f.get(2).map_or_else(String::new, |s| (*s).to_owned()), collector: "nvidia-smi", luid: None }
        })
        .collect())
}

/// One sample per GPU line; "[N/A]" or unparsable fields stay unknown.
fn parse_smi(out: &str, base: usize, ts: i64) -> Vec<GpuSample> {
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            let f: Vec<&str> = l.split(',').collect();
            GpuSample {
                ts_ns: ts,
                device: base + i,
                util_pct: f.get(3).and_then(|s| num(s)),
                mem_used_mb: f.get(4).and_then(|s| num(s)),
                mem_total_mb: f.get(5).and_then(|s| num(s)),
                power_w: f.get(6).and_then(|s| num(s)),
            }
        })
        .collect()
}

fn smi_sample(ts: i64) -> Vec<GpuSample> {
    run("nvidia-smi", &[SMI_GPU, "--format=csv,noheader,nounits"]).map(|o| parse_smi(&o, 0, ts)).unwrap_or_default()
}

fn smi_pids() -> Vec<u32> {
    run("nvidia-smi", &["--query-compute-apps=pid", "--format=csv,noheader,nounits"])
        .map(|o| o.lines().filter_map(|l| l.trim().parse().ok()).collect())
        .unwrap_or_default()
}

/// Windows adapters that are live in the counters (registry entries can be left from an earlier
/// boot), without the software renderer.
fn wddm_devices(c: &mut trinetra_gpustats::Counters) -> Vec<(trinetra_gpustats::Adapter, Device)> {
    let live: Vec<u64> = c.sample().map(|s| s.adapters.iter().map(|a| a.luid).collect()).unwrap_or_default();
    trinetra_gpustats::adapters()
        .into_iter()
        .filter(|a| live.contains(&a.luid) && !a.software)
        .map(|a| {
            let d = Device { hwid: Some(format!("pci:{:04x}:{:04x}", a.vendor_id, a.device_id)), name: a.name.clone(), collector: "WDDM counters", luid: Some(a.luid) };
            (a, d)
        })
        .collect()
}

/// nvidia-smi line index -> device index, only where the PCI id is unique on both sides (a PCI
/// vendor/device pair names a model, not a board: identical GPUs are not matched).
fn match_smi(smi: &[Device], devices: &[Device]) -> Vec<(usize, usize)> {
    let count = |list: &[Device], h: &Option<String>| list.iter().filter(|d| d.hwid == *h).count();
    smi.iter()
        .enumerate()
        .filter(|(_, d)| d.hwid.is_some() && count(smi, &d.hwid) == 1 && count(devices, &d.hwid) == 1)
        .filter_map(|(i, d)| devices.iter().position(|x| x.hwid == d.hwid).map(|j| (i, j)))
        .collect()
}

#[cfg(target_os = "linux")]
fn drm_cards() -> Vec<(PathBuf, Device)> {
    let mut out = vec![];
    for e in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if !n.starts_with("card") || n.contains('-') {
            continue;
        }
        let dev = e.path().join("device");
        let rd = |f: &str| std::fs::read_to_string(dev.join(f)).ok().map(|s| s.trim().trim_start_matches("0x").to_owned());
        let (Some(v), Some(d)) = (rd("vendor"), rd("device")) else { continue };
        if v == "10de" {
            continue; // NVIDIA: nvidia-smi
        }
        if dev.join("gpu_busy_percent").exists() || hwmon(&dev).is_some() {
            out.push((dev, Device { hwid: Some(format!("pci:{v}:{d}")), name: format!("GPU {v}:{d}"), collector: "drm sysfs" }));
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn hwmon(dev: &std::path::Path) -> Option<PathBuf> {
    std::fs::read_dir(dev.join("hwmon")).ok()?.flatten().map(|e| e.path().join("power1_average")).find(|p| p.exists())
}

#[cfg(not(target_os = "linux"))]
fn drm_cards() -> Vec<(PathBuf, Device)> {
    vec![]
}

#[allow(unused_variables)]
fn drm_sample(cards: &[(PathBuf, Device)], base: usize, ts: i64) -> Vec<GpuSample> {
    #[cfg(target_os = "linux")]
    {
        cards
            .iter()
            .enumerate()
            .map(|(i, (dev, _))| GpuSample {
                ts_ns: ts,
                device: base + i,
                util_pct: std::fs::read_to_string(dev.join("gpu_busy_percent")).ok().and_then(|s| num(&s)),
                mem_used_mb: std::fs::read_to_string(dev.join("mem_info_vram_used")).ok().and_then(|s| num(&s)).map(|b| b / 1_048_576.0),
                mem_total_mb: std::fs::read_to_string(dev.join("mem_info_vram_total")).ok().and_then(|s| num(&s)).map(|b| b / 1_048_576.0),
                power_w: hwmon(dev).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| num(&s)).map(|uw| uw / 1e6),
            })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    vec![]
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
    let mut devices: Vec<Device> = vec![];
    let (mut available, mut unavailable) = (vec![], vec![]);
    // Windows: vendor-neutral counters first
    let mut wddm = None;
    let mut adapters: Vec<trinetra_gpustats::Adapter> = vec![];
    if cfg!(windows) {
        match trinetra_gpustats::Counters::open() {
            Ok(mut c) => {
                let found = wddm_devices(&mut c);
                available.push(format!("WDDM GPU counters ({} GPU, any vendor; utilization and memory, per process too)", found.len()));
                for (a, d) in found {
                    adapters.push(a);
                    devices.push(d);
                }
                wddm = Some(c);
            }
            Err(e) => unavailable.push(format!("Windows GPU counters: {e}")),
        }
    }
    let smi_devs = smi_devices();
    let mut smi_map: Vec<(usize, usize)> = vec![];
    let smi = match smi_devs {
        Ok(d) if !d.is_empty() => {
            if wddm.is_some() {
                smi_map = match_smi(&d, &devices);
                for &(_, j) in &smi_map {
                    devices[j].collector = "WDDM counters + nvidia-smi (power)";
                }
                if smi_map.len() < d.len() {
                    unavailable.push("nvidia-smi power for identical NVIDIA GPUs: can't be matched to an adapter (unknown)".into());
                }
                available.push(format!("nvidia-smi board power ({} GPU)", smi_map.len()));
            } else {
                smi_map = (0..d.len()).map(|i| (i, devices.len() + i)).collect();
                available.push(format!("nvidia-smi ({} GPU)", d.len()));
                devices.extend(d);
            }
            true
        }
        Ok(_) => false,
        Err(e) => {
            unavailable.push(format!("NVIDIA power: {e}"));
            false
        }
    };
    if wddm.is_some() && devices.iter().any(|d| !d.collector.contains("nvidia-smi")) {
        unavailable.push("power of GPUs without a vendor tool: not exposed by the OS counters (unknown)".into());
    }
    let drm_base = devices.len();
    let cards = drm_cards();
    if cfg!(target_os = "linux") {
        if cards.is_empty() {
            unavailable.push("DRM sysfs: no AMD/Intel GPU counters".into());
        } else {
            available.push(format!("DRM sysfs ({} GPU)", cards.len()));
        }
    } else if wddm.is_none() {
        unavailable.push("non-NVIDIA GPUs: no collector on this OS (utilization and power unknown)".into());
    }
    devices.extend(cards.iter().map(|c| c.1.clone()));
    available.push("process CPU and memory (OS process table)".into());
    let luid_index: HashMap<u64, usize> = devices.iter().enumerate().filter_map(|(i, d)| d.luid.map(|l| (l, i))).collect();
    let dedicated_total: HashMap<usize, f64> =
        adapters.iter().filter(|a| a.dedicated_bytes > 0).filter_map(|a| luid_index.get(&a.luid).map(|&i| (i, a.dedicated_bytes as f64 / 1_048_576.0))).collect();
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
    let (mut gpu_pids, mut last_pids): (Vec<u32>, Option<std::time::Instant>) = (vec![], None);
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
        if let Some(Ok(w)) = wddm.as_mut().map(trinetra_gpustats::Counters::sample) {
            for a in &w.adapters {
                if let Some(&device) = luid_index.get(&a.luid) {
                    gs.push(GpuSample {
                        ts_ns: ts,
                        device,
                        util_pct: a.util_pct,
                        mem_used_mb: a.dedicated_used.map(|b| b as f64 / 1_048_576.0),
                        mem_total_mb: dedicated_total.get(&device).copied(),
                        power_w: None,
                    });
                }
            }
            for p in &w.processes {
                if let Some(&device) = luid_index.get(&p.luid) {
                    proc_gpu.entry(p.pid).or_default().push(ProcGpu { device, util_pct: p.util_pct, dedicated_mb: p.dedicated_used.map(|b| b as f64 / 1_048_576.0) });
                }
            }
        }
        if smi {
            for line in smi_sample(ts) {
                let Some(&(_, device)) = smi_map.iter().find(|(i, _)| *i == line.device) else { continue };
                if let Some(g) = gs.iter_mut().find(|g| g.device == device) {
                    g.power_w = line.power_w; // the WDDM sample keeps utilization and memory
                } else {
                    gs.push(GpuSample { device, ..line });
                }
            }
            if wddm.is_none() && last_pids.is_none_or(|t: std::time::Instant| t.elapsed() >= SMI_PIDS_PERIOD) {
                last_pids = Some(std::time::Instant::now());
                gpu_pids = smi_pids();
            }
        }
        gs.extend(drm_sample(&cards, drm_base, ts));
        let mut procs = vec![];
        if let Some(sys) = system.as_mut() {
            use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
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
                {
                    procs.push(ProcSample {
                        ts_ns: ts,
                        pid: pid.as_u32(),
                        name: stem.to_owned(),
                        cpu_pct: f64::from(p.cpu_usage()),
                        rss_mb: p.memory() as f64 / 1_048_576.0,
                        on_gpu: if wddm.is_some() {
                            Some(proc_gpu.get(&pid.as_u32()).is_some_and(|g| g.iter().any(|x| x.util_pct > 0.0 || x.dedicated_mb.is_some_and(|m| m > 0.0))))
                        } else {
                            smi.then(|| gpu_pids.contains(&pid.as_u32()))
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
    fn smi_unknown_fields_stay_unknown() {
        let g = parse_smi("0, 0x27E010DE, NVIDIA GeForce RTX 4080 Laptop GPU, 43, 4913, 12282, 65.12\n1, 0x1, X, [N/A], 10, 20, [N/A]\n", 0, 7);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].util_pct, g[0].power_w, g[0].mem_total_mb), (Some(43.0), Some(65.12), Some(12_282.0)));
        assert_eq!((g[1].device, g[1].util_pct, g[1].power_w), (1, None, None));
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
