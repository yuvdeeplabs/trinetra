//! Processes, applications, memory, GPUs and local client/server links, live and per minute.
//! Readings come from `trinetra-procinfo` (documented OS counters, no administrator rights); this
//! module joins them: which processes form an application, which program talks to which local engine,
//! which model is loaded. It runs beside the older sampler ([`super::hw`]), whose history it extends.
//!
//! Cost: one reading every 2 s while someone looks, every 10 s otherwise. Bounds: 15 minutes of
//! points in memory; per minute the [`APPS_PER_MINUTE`] heaviest applications in `observatory.sqlite`
//! for [`MINUTE_DAYS`] days, then hourly for [`HOUR_DAYS`]; [`MAX_LINKS`] links.

#![allow(clippy::many_single_char_names, clippy::similar_names, clippy::cast_precision_loss, clippy::needless_for_each, clippy::type_complexity, clippy::struct_field_names)]

use super::{hw, tokens};
use crate::backend::{Monitor, app_summaries, history, names};
use crate::networking::types::program_icon::ProgramIcon;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use trinetra_procinfo as pi;

const WATCHED: Duration = Duration::from_secs(2);
const BACKGROUND: Duration = Duration::from_secs(10);
const RING_MS: i64 = 15 * 60_000;
pub const APPS_PER_MINUTE: usize = 40;
pub const MINUTE_DAYS: i64 = 14;
pub const HOUR_DAYS: i64 = 400;
pub const MAX_LINKS: usize = 500;
/// A closed link is still listed this long
const LINK_KEEP_MS: i64 = 3_600_000;
const MODELS_EVERY: Duration = Duration::from_secs(10);
/// The resource shown first changes only when another is this much more loaded
const HYSTERESIS: f64 = 12.0;
const PRESSURE_MS: i64 = 30_000;

pub type Point = Vec<Option<f64>>;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub total_mb: f64,
    pub available_mb: f64,
    pub in_use_mb: f64,
    pub commit_mb: Option<f64>,
    pub commit_limit_mb: Option<f64>,
    pub process_private_mb: Option<f64>,
    pub process_private_ws_mb: Option<f64>,
    pub compressed_mb: Option<f64>,
    pub cache_mb: Option<f64>,
    pub standby_mb: Option<f64>,
    pub modified_mb: Option<f64>,
    pub kernel_paged_mb: Option<f64>,
    pub kernel_nonpaged_mb: Option<f64>,
    pub gpu_shared_mb: Option<f64>,
    pub residual_mb: Option<f64>,
    pub processes_unreadable: usize,
    pub notes: Vec<&'static str>,
}

impl Memory {
    fn of(s: &pi::Sample) -> Self {
        let m = &s.system.mem;
        let in_use = (m.total_mb - m.available_mb).max(0.0);
        // what physical memory in use can be itemised without administrator rights
        let parts = [m.process_private_ws_mb, m.compressed_mb, m.kernel_nonpaged_mb, m.kernel_paged_mb, m.modified_mb];
        let residual = m.process_private_ws_mb.is_some().then(|| in_use - parts.iter().flatten().sum::<f64>());
        Self {
            total_mb: m.total_mb,
            available_mb: m.available_mb,
            in_use_mb: in_use,
            commit_mb: m.commit_mb,
            commit_limit_mb: m.commit_limit_mb,
            process_private_mb: m.process_private_mb,
            process_private_ws_mb: m.process_private_ws_mb,
            compressed_mb: m.compressed_mb,
            cache_mb: m.cache_mb,
            standby_mb: m.standby_mb,
            modified_mb: m.modified_mb,
            kernel_paged_mb: m.kernel_paged_mb,
            kernel_nonpaged_mb: m.kernel_nonpaged_mb,
            gpu_shared_mb: m.gpu_shared_mb,
            residual_mb: residual,
            processes_unreadable: s.unreadable,
            notes: vec![
                "Compressed memory belongs to programs, but Windows keeps it in one place and doesn't say whose it is.",
                "The rest is memory shared between programs (libraries, mapped files), GPU memory in system RAM, page tables and driver allocations. Windows itemises it only for administrators.",
                "Memory a program asked for (private, committed) can be larger than what it holds in RAM: part of it may be compressed or in the page file.",
                "Part of the kernel's pageable memory may be in the page file, so the rest is shown at its smallest.",
            ],
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Engine {
    pub name: String,
    pub pct: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub name: String,
    pub util_pct: Option<f64>,
    pub dedicated_used_mb: Option<f64>,
    pub dedicated_total_mb: Option<f64>,
    pub shared_used_mb: Option<f64>,
    pub temp_c: Option<f64>,
    pub power_w: Option<f64>,
    pub engines: Vec<Engine>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcRow {
    pub id: String,
    pub pid: u32,
    pub parent_id: Option<String>,
    pub name: String,
    pub exe: Option<String>,
    pub user: Option<String>,
    pub started_ms: Option<i64>,
    pub services: Vec<String>,
    pub cpu_pct: Option<f64>,
    pub private_mb: Option<f64>,
    pub ws_mb: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub vram_mb: Option<f64>,
    pub gpu_shared_mb: Option<f64>,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRow {
    pub id: String,
    pub name: String,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub exe: Option<String>,
    pub what: Option<&'static str>,
    pub processes: usize,
    pub cpu_pct: Option<f64>,
    /// Physical memory only this program uses
    pub ram_mb: Option<f64>,
    /// Memory it asked for, wherever it is now
    pub private_mb: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub vram_mb: Option<f64>,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    pub net_in_bps: Option<f64>,
    pub net_out_bps: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub client_id: String,
    pub client_name: String,
    pub client_pid: u32,
    pub server_id: String,
    pub server_name: String,
    pub server_pid: u32,
    pub port: u16,
    pub connections: usize,
    pub first_ms: i64,
    pub last_ms: i64,
    pub open: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub app_id: String,
    pub name: String,
    pub pid: u32,
    pub open: bool,
    pub last_ms: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub engine: &'static str,
    pub model: String,
    pub vram_mb: Option<f64>,
    pub size_mb: Option<f64>,
    pub context_length: Option<i64>,
    pub expires_ms: Option<i64>,
    pub worker_pid: Option<u32>,
    pub worker_basis: &'static str,
    pub clients: Vec<Client>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pressure {
    pub resource: &'static str,
    pub pct: f64,
    pub why: String,
    /// Which GPU, for "gpu" and "vram"
    pub gpu: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collector {
    pub id: &'static str,
    pub name: &'static str,
    pub state: &'static str,
    pub last_ms: Option<i64>,
    pub every_ms: Option<i64>,
    pub lost: u64,
    pub permission: String,
    pub capabilities: Vec<&'static str>,
    pub error: Option<String>,
    pub fix: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Now {
    pub now_ms: i64,
    pub cpu_pct: Option<f64>,
    pub memory: Option<Memory>,
    pub gpus: Vec<Gpu>,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
    pub disk_busy_pct: Option<f64>,
    pub net_in_bps: Option<f64>,
    pub net_out_bps: Option<f64>,
    pub apps: Vec<AppRow>,
    pub models: Vec<Model>,
    pub links: Vec<Link>,
    pub pressure: Option<Pressure>,
    pub points: Vec<Point>,
    pub gpu_points: Vec<Vec<Point>>,
    pub collectors: Vec<Collector>,
}

/// What is remembered about a process while it runs.
struct Known {
    ident: Option<pi::Identity>,
    exe: Option<String>,
}

#[derive(Default)]
struct Sys {
    known: HashMap<String, Known>,
    sample: Option<pi::Sample>,
    /// Application of each process ([`pi::Proc::id`])
    app_of: HashMap<String, String>,
    apps: Vec<AppRow>,
    services: HashMap<u32, Vec<String>>,
    links: Vec<Link>,
    models: Vec<Model>,
    points: VecDeque<Point>,
    gpu_points: Vec<VecDeque<Point>>,
    pressure: Option<Pressure>,
    /// (exe path in lower case, application), to find an application's network traffic
    /// (None: several applications run this program, so its traffic can't be given to one)
    by_exe: HashMap<String, Option<String>>,
    error: Option<String>,
    period: Duration,
    cost_ms: f64,
}

static SYS: std::sync::LazyLock<Mutex<Sys>> = std::sync::LazyLock::new(Mutex::default);
/// Interface rates, from the monitor's own count of all traffic (bytes/s in, out)
static NET: Mutex<Option<(Instant, f64, f64)>> = Mutex::new(None);

fn sys() -> MutexGuard<'static, Sys> {
    SYS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    super::unix_us() / 1000
}

/// The monitor's tick: all traffic of the last interval, in bytes per second.
pub(crate) fn note_network(bytes_in: f64, bytes_out: f64) {
    *NET.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), bytes_in, bytes_out));
    super::replay::note(now_ms() / 1000, bytes_in, bytes_out);
}

fn network() -> (Option<f64>, Option<f64>) {
    match *NET.lock().unwrap_or_else(PoisonError::into_inner) {
        Some((at, i, o)) if at.elapsed() < Duration::from_secs(5) => (Some(i), Some(o)),
        _ => (None, None),
    }
}

/// Sum of the known values; None when none is known.
fn total(v: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    v.flatten().reduce(|a, b| a + b)
}

// ------------------------------------------------------------------------------------------ sampling

pub fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| super::spawn_resource("system", collect));
}

fn collect() {
    let mut sampler = pi::Sampler::new();
    let mut store = tokens::db_path().and_then(|p| Store::open(&p).ok());
    let mut minute = Minute::default();
    let mut rolled = 0;
    let mut resumed = false;
    let (mut services_at, mut models_at): (Option<Instant>, Option<Instant>) = (None, None);
    while !super::resources_stopping() {
        let t = Instant::now();
        let watched = hw::is_watched();
        if services_at.is_none_or(|a| a.elapsed() > Duration::from_secs(60)) {
            services_at = Some(t);
            let v = pi::services().into_iter().map(|(pid, l)| (pid, l.into_iter().map(|s| s.display).collect())).collect();
            sys().services = v;
        }
        let sample = sampler.sample();
        let links = pi::local_links();
        take(sample, &links);
        let cost = t.elapsed();
        if models_at.is_none_or(|a| a.elapsed() > MODELS_EVERY) {
            models_at = Some(Instant::now());
            let m = models();
            sys().models = m;
        }
        if store.is_none() {
            store = tokens::db_path().and_then(|p| Store::open(&p).ok());
        }
        if let Some(store) = store.as_ref().filter(|_| !resumed) {
            resumed = true;
            // a few dozen rows, once
            let _ = resume(store, &mut sys());
        }
        // written without holding the readings: the database can keep a writer waiting
        let done = minute.add(&sys());
        if let Some(done) = done {
            done.write(store.as_mut(), &mut rolled);
        }
        let period = if watched { WATCHED } else { BACKGROUND };
        {
            let mut s = sys();
            s.period = period;
            s.cost_ms = s.cost_ms.mul_add(0.9, cost.as_secs_f64() * 100.0);
        }
        // in steps: an exit isn't held up, and someone starting to look gets fresh numbers at once
        while t.elapsed() < period && !super::resources_stopping() {
            if !watched && hw::is_watched() && t.elapsed() > Duration::from_millis(1500) {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    let rest = minute.take(&sys(), None);
    if let Some(rest) = rest {
        rest.write(store.as_mut(), &mut rolled);
    }
}

fn take(sample: pi::Sample, links: &[pi::LocalLink]) {
    // identities first, without the lock: reading a program file's version can take a while
    let new: Vec<(String, u32, Option<i64>)> = {
        let s = sys();
        sample.procs.iter().filter(|p| !s.known.contains_key(&p.id)).map(|p| (p.id.clone(), p.pid, p.started_ms)).collect()
    };
    let found: Vec<(String, Known)> = new
        .into_iter()
        .map(|(id, pid, start)| {
            let ident = pi::identity(pid, start);
            (id, Known { exe: ident.as_ref().and_then(|i| i.exe.clone()), ident })
        })
        .collect();
    let mut s = sys();
    s.known.extend(found);
    let alive: HashSet<&str> = sample.procs.iter().map(|p| p.id.as_str()).collect();
    s.known.retain(|k, _| alive.contains(k.as_str()));
    let exes: HashMap<String, String> = s.known.iter().filter_map(|(k, v)| Some((k.clone(), v.exe.clone()?))).collect();
    let app_of = pi::Grouper.assign(&sample.procs, &exes);
    let mut groups: BTreeMap<&str, Vec<&pi::Proc>> = BTreeMap::new();
    for p in &sample.procs {
        if let Some(a) = app_of.get(&p.id) {
            groups.entry(a).or_default().push(p);
        }
    }
    let apps: Vec<AppRow> = groups.iter().map(|(id, procs)| app_row(id, procs, &s.known, &s.services)).collect();
    let mut by_exe: HashMap<String, Option<String>> = HashMap::new();
    for (id, e) in &exes {
        let Some(app) = app_of.get(id) else { continue };
        by_exe.entry(e.to_lowercase().replace('/', "\\")).and_modify(|a| *a = a.take().filter(|a| a == app)).or_insert_with(|| Some(app.clone()));
    }
    s.by_exe = by_exe;
    let now = sample.ts_ms;
    note_links(&mut s.links, links, &sample.procs, &app_of, &apps, now);
    let (net_in, net_out) = network();
    let y = &sample.system;
    let disk = total([y.disk_read_bps, y.disk_write_bps].into_iter());
    s.points.push_back(vec![Some(now as f64), y.cpu_pct, Some((y.mem.total_mb - y.mem.available_mb).max(0.0)), y.disk_busy_pct, disk, net_in, net_out]);
    if s.gpu_points.len() != sample.gpus.len() {
        s.gpu_points = vec![VecDeque::new(); sample.gpus.len()];
    }
    for (ring, g) in s.gpu_points.iter_mut().zip(&sample.gpus) {
        ring.push_back(vec![Some(now as f64), g.util_pct, g.dedicated_used_mb, g.shared_used_mb]);
    }
    let cut = (now - RING_MS) as f64;
    let old = |p: &Point| p[0].is_some_and(|t| t < cut || t > now as f64); // also after the clock went back
    s.points.retain(|p| !old(p));
    s.gpu_points.iter_mut().for_each(|r| r.retain(|p| !old(p)));
    s.pressure = pressure(&s.points, &s.gpu_points, &sample, s.pressure.as_ref());
    s.error = sample.errors.first().cloned();
    s.app_of = app_of;
    s.apps = apps;
    s.sample = Some(sample);
}

fn app_row(id: &str, procs: &[&pi::Proc], known: &HashMap<String, Known>, services: &HashMap<u32, Vec<String>>) -> AppRow {
    let ident = |p: &pi::Proc| known.get(&p.id).and_then(|k| k.ident.as_ref());
    // the process the application is named after: the one whose path is the id, else the oldest
    let main = procs
        .iter()
        .min_by_key(|p| (ident(p).and_then(|i| i.exe.as_deref()).is_none_or(|e| e.to_lowercase().replace('\\', "/") != id), p.started_ms.unwrap_or(i64::MAX)))
        .copied();
    let i = main.and_then(ident);
    let exe = i.and_then(|i| i.exe.clone());
    let file = main.map_or(id, |p| p.name.as_str());
    // a protected service's file can't be read, but the system lists the name of the service
    let mut listed: Vec<&str> = procs.iter().filter_map(|p| services.get(&p.pid)).flatten().map(String::as_str).collect();
    listed.sort_unstable();
    listed.dedup();
    let service = if let [one] = listed[..] { Some(one) } else { None };
    let sum = |f: fn(&pi::Proc) -> Option<f64>| total(procs.iter().map(|p| f(p)));
    AppRow {
        id: id.to_owned(),
        name: readable(file, exe.as_deref(), i.and_then(|i| i.description.as_deref()).or(service)),
        publisher: i.and_then(|i| i.publisher.clone()),
        version: i.and_then(|i| i.version.clone()),
        what: pi::describe(file),
        exe,
        processes: procs.len(),
        cpu_pct: sum(|p| p.cpu_pct),
        ram_mb: sum(|p| p.private_ws_mb),
        private_mb: sum(|p| p.private_mb),
        // like Task Manager: engines work side by side, so the shares can't be added beyond 100
        gpu_pct: sum(|p| p.gpu_pct).map(|v| v.min(100.0)),
        vram_mb: sum(|p| p.vram_mb),
        read_bps: sum(|p| p.read_bps),
        write_bps: sum(|p| p.write_bps),
        net_in_bps: None,
        net_out_bps: None,
    }
}

/// The network view's name; where that is only the file's name, what Windows' own programs are
/// called or how the program describes itself.
pub(super) fn readable(file: &str, exe: Option<&str>, description: Option<&str>) -> String {
    let name = names::app_name(file, exe.unwrap_or("")).name;
    let raw = names::stem(file);
    if name != raw {
        return name;
    }
    match raw.to_ascii_lowercase().as_str() {
        "node" => return "Node.js".into(),
        "ollama app" | "ollama" => return "Ollama".into(),
        _ => {}
    }
    // a program elsewhere that only borrows a system file's name keeps its plain name
    let windows = exe.is_none_or(|e| {
        let e = e.to_lowercase().replace('/', "\\");
        e.contains(":\\windows\\")
    });
    if let Some(l) = pi::label(file).filter(|_| windows) {
        return l.into();
    }
    let d = description.map_or("", |d| d.trim_matches(|c: char| c == '\0' || c.is_whitespace()));
    let usable = (3..=40).contains(&d.chars().count()) && !d.to_ascii_lowercase().ends_with(".exe");
    if usable { d.into() } else { name }
}

fn note_links(list: &mut Vec<Link>, seen: &[pi::LocalLink], procs: &[pi::Proc], app_of: &HashMap<String, String>, apps: &[AppRow], now: i64) {
    let app = |pid: u32| {
        let a = procs.iter().find(|p| p.pid == pid).and_then(|p| app_of.get(&p.id))?;
        Some((a.clone(), apps.iter().find(|x| x.id == *a).map_or_else(|| a.clone(), |x| x.name.clone())))
    };
    list.iter_mut().for_each(|l| {
        l.open = false;
        l.connections = 0;
    });
    for l in seen {
        if let Some(k) = list.iter_mut().find(|k| (k.client_pid, k.server_pid, k.port) == (l.client_pid, l.server_pid, l.server_port) && k.last_ms > now - LINK_KEEP_MS) {
            k.open = true;
            k.connections += 1;
            k.last_ms = now;
        } else if let (Some(c), Some(s)) = (app(l.client_pid), app(l.server_pid)) {
            list.push(Link { client_id: c.0, client_name: c.1, client_pid: l.client_pid, server_id: s.0, server_name: s.1, server_pid: l.server_pid, port: l.server_port, connections: 1, first_ms: now, last_ms: now, open: true });
        }
    }
    list.retain(|l| l.last_ms > now - LINK_KEEP_MS);
    if list.len() > MAX_LINKS {
        list.sort_by_key(|l| std::cmp::Reverse(l.last_ms));
        list.truncate(MAX_LINKS);
    }
}

/// The resource under the highest load over the last half minute. The one shown stays until another
/// is clearly more loaded, so a spike doesn't change it.
fn pressure(points: &VecDeque<Point>, gpus: &[VecDeque<Point>], s: &pi::Sample, before: Option<&Pressure>) -> Option<Pressure> {
    let from = (s.ts_ms - PRESSURE_MS) as f64;
    let mean = |ring: &VecDeque<Point>, k: usize| {
        let v: Vec<f64> = ring.iter().rev().take_while(|p| p[0].is_some_and(|t| t >= from)).filter_map(|p| p[k]).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
    };
    let most = |k: usize, scale: &dyn Fn(usize, f64) -> Option<f64>| gpus.iter().enumerate().filter_map(|(i, r)| Some((i, scale(i, mean(r, k)?)?))).max_by(|a, b| a.1.total_cmp(&b.1));
    let busy = most(1, &|_, v| Some(v));
    let full = most(2, &|i, v| s.gpus.get(i)?.dedicated_total_mb.filter(|t| *t > 1024.0).map(|t| v * 100.0 / t));
    let all = [
        ("cpu", mean(points, 1), "processor time"),
        ("memory", mean(points, 2).map(|m| m * 100.0 / s.system.mem.total_mb.max(1.0)), "physical memory in use"),
        ("gpu", busy.map(|b| b.1), "GPU busy time"),
        ("vram", full.map(|b| b.1), "dedicated GPU memory in use"),
        ("disk", mean(points, 3), "time the busiest disk was active"),
    ];
    let of = |r: &str| all.iter().find(|a| a.0 == r).and_then(|a| a.1);
    let top = all.iter().filter(|a| a.1.is_some()).max_by(|a, b| a.1.unwrap_or(0.0).total_cmp(&b.1.unwrap_or(0.0)))?;
    let keep = before.and_then(|b| all.iter().find(|a| a.0 == b.resource)).filter(|b| of(b.0).zip(top.1).is_some_and(|(cur, best)| best - cur < HYSTERESIS));
    let (resource, pct, what) = keep.unwrap_or(top);
    let pct = (*pct)?;
    let gpu = match *resource {
        "gpu" => busy,
        "vram" => full,
        _ => None,
    };
    Some(Pressure { gpu: gpu.map(|g| g.0), resource, pct, why: format!("{pct:.0} % {what}, average of the last 30 seconds") })
}

/// A running process: when it started, its program file and its application's name.
pub(super) fn who(pid: u32) -> Option<(Option<i64>, Option<String>, String)> {
    let s = sys();
    if let Some(p) = s.sample.iter().flat_map(|x| &x.procs).find(|p| p.pid == pid) {
        let name = s.app_of.get(&p.id).and_then(|a| s.apps.iter().find(|x| x.id == *a)).map_or_else(|| p.name.clone(), |a| a.name.clone());
        return Some((p.started_ms, s.known.get(&p.id).and_then(|k| k.exe.clone()), name));
    }
    drop(s);
    // started since the last reading
    let exe = pi::identity(pid, None)?.exe?;
    let file = exe.rsplit(['/', '\\']).next().unwrap_or(&exe).to_owned();
    Some((None, Some(exe.clone()), names::app_name(&file, &exe).name))
}

/// The one application writing at least 1 MB/s and four fifths of everything written now, if any.
/// Programs' output includes pipes and the network, so the disks must show those writes too.
pub(super) fn only_writer() -> Option<String> {
    let s = sys();
    let x = s.sample.as_ref().filter(|x| (now_ms() - x.ts_ms).abs() < 3000)?;
    let disk = x.system.disk_write_bps?;
    let mut v: Vec<(f64, &AppRow)> = s.apps.iter().filter_map(|a| Some((a.write_bps?, a))).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    let all: f64 = v.iter().map(|x| x.0).sum();
    v.first().filter(|x| x.0 > 1e6 && x.0 > all * 0.8 && disk > x.0 * 0.5).map(|x| x.1.name.clone())
}

// ------------------------------------------------------------------------------------------ models

/// Asks this computer's Ollama which models it has loaded (`GET /api/ps`, loopback only), and only
/// while its process runs.
fn models() -> Vec<Model> {
    let port = {
        let s = sys();
        let Some(sample) = &s.sample else { return vec![] };
        if !sample.procs.iter().any(|p| p.name.to_lowercase().trim_end_matches(".exe") == "ollama") {
            return vec![];
        }
        std::env::var("OLLAMA_HOST").ok().and_then(|h| h.rsplit(':').next()?.parse().ok()).unwrap_or(11434)
    };
    let Some(v) = get_json(port, "/api/ps") else { return vec![] };
    parse_models(&v, port, &sys())
}

pub(super) fn get_json(port: u16, path: &str) -> Option<serde_json::Value> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut c = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    c.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    // HTTP/1.0: the answer isn't chunked and ends with the connection
    c.write_all(format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).ok()?;
    let mut b = Vec::new();
    c.take(1 << 20).read_to_end(&mut b).ok()?;
    let at = memchr::memmem::find(&b, b"\r\n\r\n")? + 4;
    b.starts_with(b"HTTP/1.").then(|| serde_json::from_slice(&b[at..]).ok()).flatten()
}

fn parse_models(v: &serde_json::Value, port: u16, s: &Sys) -> Vec<Model> {
    const MB: f64 = 1_048_576.0;
    let own = std::process::id();
    // programs connected to the engine's port; the engine's own helpers and Trinetra aren't clients
    let clients: Vec<Client> = s
        .links
        .iter()
        .filter(|l| l.port == port && l.client_pid != own && l.client_id != l.server_id)
        .map(|l| Client { app_id: l.client_id.clone(), name: l.client_name.clone(), pid: l.client_pid, open: l.open, last_ms: l.last_ms })
        .collect();
    let workers: Vec<&pi::Proc> = s
        .sample
        .iter()
        .flat_map(|x| &x.procs)
        .filter(|p| matches!(p.name.to_lowercase().trim_end_matches(".exe"), "llama-server" | "ollama_llama_server") || (p.name.to_lowercase().starts_with("ollama") && p.vram_mb.is_some_and(|m| m > 300.0)))
        .filter(|p| s.app_of.get(&p.id).is_some_and(|a| a.contains("ollama")))
        .collect();
    let list = v["models"].as_array().cloned().unwrap_or_default();
    let one = list.len() == 1 && workers.len() == 1;
    list.iter()
        .take(16)
        .map(|m| {
            let mb = |k: &str| m[k].as_f64().map(|b| b / MB);
            let vram = mb("size_vram");
            // several workers: the one whose GPU memory fits this model and no other
            let near: Vec<&&pi::Proc> = workers.iter().filter(|w| w.vram_mb.zip(vram).is_some_and(|(a, b)| (a - b).abs() < b * 0.25)).collect();
            let worker = if one { workers.first().map(|w| w.pid) } else if near.len() == 1 { Some(near[0].pid) } else { None };
            Model {
                engine: "Ollama",
                model: m["name"].as_str().unwrap_or("?").chars().take(200).collect(),
                vram_mb: vram,
                size_mb: mb("size"),
                context_length: m["context_length"].as_i64(),
                expires_ms: m["expires_at"].as_str().and_then(tokens::ms),
                worker_pid: worker,
                worker_basis: if worker.is_some() { "inferred" } else { "unavailable" },
                clients: clients.clone(),
            }
        })
        .collect()
}

// ------------------------------------------------------------------------------------------ history

pub(super) struct Store {
    pub db: Connection,
}

/// Seconds of one stored row
const MINUTE: i64 = 60;
const HOUR: i64 = 3600;

impl Store {
    #[cfg(test)]
    pub(super) fn connection(&self) -> &Connection {
        &self.db
    }
    pub fn open(p: &std::path::Path) -> rusqlite::Result<Self> {
        let db = Connection::open(p)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "pragma journal_mode=wal; pragma synchronous=normal;
             create table if not exists app(id integer primary key, key text not null unique, name text not null);
             create table if not exists app_use(span integer not null, t integer not null, app integer not null, n integer not null,
               cpu real, mem real, gpu real, vram real, io real, primary key(span, t, app)) without rowid;
             create table if not exists sys_use(span integer not null, t integer not null, n integer not null, cpu real, cpu_max real, mem real,
               gpu real, vram real, disk real, net_in real, net_out real, primary key(span, t)) without rowid;
             create table if not exists link_use(client integer not null, server integer not null, port integer not null, first integer not null,
               last integer not null, primary key(client, server, port)) without rowid;
             create table if not exists gpu_use(t integer not null, gpu text not null, util real, dedicated real, shared real, primary key(t, gpu)) without rowid;",
        )?;
        Ok(Self { db })
    }

    fn app(&self, key: &str, name: &str) -> rusqlite::Result<i64> {
        self.db.prepare_cached("insert into app(key, name) values(?1, ?2) on conflict(key) do update set name = excluded.name returning id")?.query_row([key, name], |r| r.get(0))
    }

    /// Averages the finished hours not averaged yet (also those before a pause) and drops what is past its time. `now`: unix seconds.
    fn roll(&self, now: i64) -> rusqlite::Result<()> {
        let hour = now - now.rem_euclid(HOUR);
        // a program is absent from the minutes it did little in: its load is divided by all the
        // minutes recorded in that hour, its memory by those it was seen in
        self.db.execute(
            "insert or replace into app_use select 3600, h, app, count(*), sum(cpu)/m, avg(mem), sum(gpu)/m, avg(vram), sum(io)/m
             from (select t - t % 3600 as h, app, cpu, mem, gpu, vram, io from app_use where span = 60 and t < ?1 and t >= (select coalesce(max(t), 0) from sys_use where span = 3600 and t <= ?1))
             join (select t - t % 3600 as mh, cast(count(*) as real) as m from sys_use where span = 60 group by 1) on mh = h group by h, app",
            [hour],
        )?;
        self.db.execute(
            "insert or replace into sys_use select 3600, t - t % 3600, count(*), avg(cpu), max(cpu_max), avg(mem), avg(gpu), avg(vram), avg(disk), avg(net_in), avg(net_out)
             from sys_use where span = 60 and t < ?1 and t >= (select coalesce(max(t), 0) from sys_use where span = 3600 and t <= ?1) group by t - t % 3600",
            [hour],
        )?;
        // only after an hour recorded at this time: a clock that jumped ahead can't empty the history
        let steady: i64 = self.db.query_row("select count(*) from sys_use where span = 60 and t > ?1 - 7200 and t <= ?1", [now], |r| r.get(0))?;
        if steady < 60 {
            return Ok(());
        }
        for (span, days) in [(MINUTE, MINUTE_DAYS), (HOUR, HOUR_DAYS)] {
            for table in ["app_use", "sys_use"] {
                self.db.execute(
                    &format!("delete from {table} where span = ?1 and t < ?2 - ?3 * 86400"),
                    params![span, now, days],
                )?;
            }
        }
        self.db.execute("delete from gpu_use where t < ?1 - ?2 * 86400", [now, MINUTE_DAYS])?;
        self.db.execute("delete from link_use where last < ?1", [now - HOUR_DAYS * 86_400])?;
        self.db.execute("delete from app where id not in (select app from app_use union select client from link_use union select server from link_use)", [])?;
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct Avg(f64, u32);
impl Avg {
    fn add(&mut self, v: Option<f64>) {
        if let Some(v) = v {
            *self = Self(self.0 + v, self.1 + 1);
        }
    }
    fn get(self) -> Option<f64> {
        (self.1 > 0).then(|| self.0 / f64::from(self.1))
    }
}

/// GPUs by name, numbered when there are several alike: the system's own ids change with every start.
fn gpu_keys(gpus: &[pi::Gpu]) -> Vec<String> {
    let mut seen: HashMap<&str, u32> = HashMap::new();
    gpus.iter()
        .map(|g| {
            let name = g.name.as_deref().unwrap_or("GPU");
            let n = seen.entry(name).or_default();
            *n += 1;
            format!("{name}#{n}")
        })
        .collect()
}

/// The same keys for GPUs as shown.
pub(super) fn keys_of(gpus: &[Gpu]) -> Vec<String> {
    gpu_keys(&gpus.iter().map(|g| pi::Gpu { name: Some(g.name.clone()), ..pi::Gpu::default() }).collect::<Vec<_>>())
}

/// The reading nearest to `t_ms` (None: older than the readings held, or a pause), the GPUs with
/// theirs, and the size of the memory.
pub(super) fn reading_at(t_ms: i64) -> (Option<Point>, Vec<Gpu>, Option<f64>) {
    let hw = hw::snapshot();
    let s = sys();
    let near = |r: &VecDeque<Point>| {
        let d = |p: &Point| p[0].map_or(f64::INFINITY, |t| (t - t_ms as f64).abs());
        // readings come every 10 s in the background; a stored minute stands in its middle
        r.iter().min_by(|a, b| d(a).total_cmp(&d(b))).filter(|p| d(p) <= 30_000.0).cloned()
    };
    let mut gpus: Vec<Gpu> = s.sample.iter().flat_map(|x| &x.gpus).map(|g| gpu_row(g, &hw)).collect();
    for (k, g) in gpus.iter_mut().enumerate() {
        let p = s.gpu_points.get(k).and_then(near);
        (g.util_pct, g.dedicated_used_mb, g.shared_used_mb) = p.map_or((None, None, None), |p| (p[1], p[2], p[3]));
        (g.temp_c, g.power_w) = (None, None);
        g.engines.clear();
    }
    (near(&s.points), gpus, s.sample.as_ref().map(|x| x.system.mem.total_mb))
}

/// The icon in a program's own file. `id`: an application known here, running or stored.
#[must_use]
pub fn icon(id: &str) -> Option<ProgramIcon> {
    let running = sys().apps.iter().find(|a| a.id == id).map(|a| a.exe.clone());
    let path = if let Some(exe) = running {
        exe?
    } else {
        // ids of programs that ended are the paths of their files
        let db = tokens::query::read_only(&tokens::db_path()?).ok()?;
        db.query_row("select key from app where key = ?1", [id], |r| r.get::<_, String>(0)).ok()?
    };
    if !std::path::Path::new(&path).is_file() {
        return None;
    }
    let path = path.replace('/', std::path::MAIN_SEPARATOR_STR);
    ProgramIcon::from_picon(&picon::get_icon(path)?)
}

/// The minute an earlier version stored for `t` (unix seconds).
pub(super) fn older_minute(t: i64) -> Option<HistoryBin> {
    let start = t.div_euclid(MINUTE) * MINUTE;
    let mut b = [HistoryBin { t: start * 1000, ..HistoryBin::default() }];
    older_minutes(&mut b, start, MINUTE, start + MINUTE);
    let [b] = b;
    b.cpu.is_some().then_some(b)
}

/// The last minutes of an earlier run, so the live graphs don't start empty. Averages of a minute,
/// placed in its middle; what wasn't stored stays unknown.
fn resume(store: &Store, s: &mut Sys) -> rusqlite::Result<()> {
    let Some(x) = &s.sample else { return Ok(()) };
    let (from, to) = ((x.ts_ms - RING_MS) / 1000, x.ts_ms / 1000 - MINUTE);
    let at = |t: i64| Some(((t + MINUTE / 2) * 1000) as f64);
    let mut st = store.db.prepare("select t, cpu, mem, disk, net_in, net_out from sys_use where span = 60 and t >= ?1 and t <= ?2 order by t")?;
    let old: Vec<Point> = st.query_map([from, to], |r| Ok(vec![at(r.get(0)?), r.get(1)?, r.get(2)?, None, r.get(3)?, r.get(4)?, r.get(5)?]))?.collect::<Result<_, _>>()?;
    let mut gpus = vec![];
    let mut st = store.db.prepare("select t, util, dedicated, shared from gpu_use where gpu = ?1 and t >= ?2 and t <= ?3 order by t")?;
    for key in gpu_keys(&x.gpus) {
        let v: Vec<Point> = st.query_map(params![key, from, to], |r| Ok(vec![at(r.get(0)?), r.get(1)?, r.get(2)?, r.get(3)?]))?.collect::<Result<_, _>>()?;
        gpus.push(v);
    }
    let put = |ring: &mut VecDeque<Point>, old: Vec<Point>| {
        let first = ring.front().and_then(|p| p[0]).unwrap_or(f64::INFINITY);
        old.into_iter().rev().filter(|p| p[0].is_some_and(|t| t < first)).for_each(|p| ring.push_front(p));
    };
    put(&mut s.points, old);
    s.gpu_points.iter_mut().zip(gpus).for_each(|(r, v)| put(r, v));
    Ok(())
}

/// The minute being added up.
#[derive(Default)]
struct Minute {
    minute: i64,
    n: u32,
    /// cpu, memory, gpu, vram, disk, net in, net out
    sys: [Avg; 7],
    cpu_max: Option<f64>,
    /// busy, dedicated, shared memory by [`gpu_keys`]
    gpus: HashMap<String, [Avg; 3]>,
    /// cpu, private memory, gpu, vram, input/output
    apps: HashMap<String, (String, [Avg; 5])>,
}

/// A finished minute with what else belongs to it.
struct Done {
    minute: Minute,
    links: Vec<Link>,
    /// The minute that began (None: Trinetra is closing)
    next: Option<i64>,
}

impl Minute {
    /// Adds the newest reading; returns the minute before when a new one begins.
    fn add(&mut self, s: &Sys) -> Option<Done> {
        let x = s.sample.as_ref()?;
        let m = x.ts_ms.div_euclid(60_000);
        let mut done = None;
        if m != self.minute {
            done = self.take(s, Some(m));
            self.minute = m;
        }
        self.n += 1;
        let p = s.points.back();
        let at = |k: usize| p.and_then(|p| p[k]);
        let gpu = |k: usize| s.gpu_points.iter().filter_map(|r| r.back()?[k]).max_by(f64::total_cmp);
        for (a, v) in self.sys.iter_mut().zip([at(1), at(2), gpu(1), gpu(2), at(4), at(5), at(6)]) {
            a.add(v);
        }
        self.cpu_max = self.cpu_max.into_iter().chain(at(1)).reduce(f64::max);
        for (key, ring) in gpu_keys(&x.gpus).into_iter().zip(&s.gpu_points) {
            let Some(p) = ring.back() else { continue };
            self.gpus.entry(key).or_default().iter_mut().zip(&p[1..]).for_each(|(a, v)| a.add(*v));
        }
        for a in &s.apps {
            let e = self.apps.entry(a.id.clone()).or_insert_with(|| (a.name.clone(), <[Avg; 5]>::default()));
            for (v, x) in e.1.iter_mut().zip([a.cpu_pct, a.private_mb, a.gpu_pct, a.vram_mb, total([a.read_bps, a.write_bps].into_iter())]) {
                v.add(x);
            }
        }
        done
    }

    fn take(&mut self, s: &Sys, next: Option<i64>) -> Option<Done> {
        let minute = std::mem::take(self);
        let from = minute.minute * 60_000 - 60_000;
        let links = s.links.iter().filter(|l| l.last_ms >= from && l.client_pid != std::process::id()).cloned().collect();
        (minute.n > 0).then_some(Done { minute, links, next })
    }
}

impl Done {
    /// `rolled`: the hour whose averages were made last.
    fn write(self, store: Option<&mut Store>, rolled: &mut i64) {
        let (done, links) = (self.minute, self.links);
        let Some(store) = store else { return };
        let t = done.minute * 60;
        let mut apps: Vec<(&String, &String, [Option<f64>; 5])> = done.apps.iter().map(|(k, (n, v))| (k, n, v.map(Avg::get))).collect();
        // the heaviest by any measure: 1 % of the processor counts like 100 MB, 1 % of the GPU or 100 MB of its memory
        let weight = |v: &[Option<f64>; 5]| v[0].unwrap_or(0.0) * 100.0 + v[1].unwrap_or(0.0) + v[2].unwrap_or(0.0) * 100.0 + v[3].unwrap_or(0.0) + v[4].unwrap_or(0.0) / 10_000.0;
        apps.sort_by(|a, b| weight(&b.2).total_cmp(&weight(&a.2)));
        apps.truncate(APPS_PER_MINUTE);
        let roll = self.next.filter(|m| m.div_euclid(60) != *rolled);
        let run = || -> rusqlite::Result<()> {
            let tx = store.db.unchecked_transaction()?;
            let v = done.sys.map(Avg::get);
            store.db.execute("insert or replace into sys_use values(60,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)", params![t, done.n, v[0], done.cpu_max, v[1], v[2], v[3], v[4], v[5], v[6]])?;
            for (k, v) in &done.gpus {
                let v = v.map(Avg::get);
                store.db.prepare_cached("insert or replace into gpu_use values(?1,?2,?3,?4,?5)")?.execute(params![t, k, v[0], v[1], v[2]])?;
            }
            for (k, name, v) in &apps {
                let id = store.app(k, name)?;
                store.db.prepare_cached("insert or replace into app_use values(60,?1,?2,?3,?4,?5,?6,?7,?8)")?.execute(params![t, id, done.n, v[0], v[1], v[2], v[3], v[4]])?;
            }
            for l in &links {
                let (c, s) = (store.app(&l.client_id, &l.client_name)?, store.app(&l.server_id, &l.server_name)?);
                store.db.prepare_cached("insert into link_use values(?1,?2,?3,?4,?5) on conflict do update set first = min(first, excluded.first), last = max(last, excluded.last)")?.execute(params![c, s, l.port, l.first_ms / 1000, l.last_ms / 1000])?;
            }
            if let Some(m) = roll {
                store.roll(m * 60)?;
            }
            tx.commit()
        };
        match run() {
            Ok(()) => *rolled = roll.map_or(*rolled, |m| m.div_euclid(60)),
            Err(e) => sys().error = Some(format!("per-minute history isn't being saved: {e}")),
        }
    }
}

/// The user deleted Trinetra's history.
pub(crate) fn delete_all() -> Result<(), String> {
    super::replay::clear();
    let Some(p) = tokens::db_path() else { return Ok(()) };
    Store::open(&p).and_then(|s| s.db.execute_batch("delete from app_use; delete from sys_use; delete from link_use; delete from gpu_use; delete from app;")).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------------------ answers

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explore {
    pub app: AppRow,
    pub users: Vec<String>,
    pub started_ms: Option<i64>,
    pub path: Option<String>,
    pub procs: Vec<ProcRow>,
    pub links: Vec<Link>,
    pub models: Vec<Model>,
    pub minutes: Vec<Point>,
    pub files: Vec<super::files::FileEvent>,
    pub tokens: Option<tokens::query::Tok>,
    pub insights: Vec<super::insights::Insight>,
    /// Where its traffic went, most first (None: its traffic can't be told from other programs')
    pub destinations: Option<Vec<Destination>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Destination {
    /// "network" or "service"
    pub kind: &'static str,
    /// Empty: not identified
    pub name: String,
    pub asn: Option<String>,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

const MAX_DESTINATIONS: usize = 200;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQuery {
    pub from_ms: i64,
    pub to_ms: i64,
    pub bins: i64,
    pub app: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryBin {
    pub t: i64,
    pub cpu: Option<f64>,
    pub cpu_max: Option<f64>,
    pub mem_mb: Option<f64>,
    pub gpu: Option<f64>,
    pub vram_mb: Option<f64>,
    pub net_in: Option<f64>,
    pub net_out: Option<f64>,
    pub tokens: Option<i64>,
    pub files: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryApp {
    pub id: String,
    pub name: String,
    pub cpu: Option<f64>,
    pub mem_mb: Option<f64>,
    pub gpu: Option<f64>,
    pub vram_mb: Option<f64>,
    pub net_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub resolution_s: i64,
    pub bin_ms: i64,
    pub bins: Vec<HistoryBin>,
    pub apps: Vec<HistoryApp>,
    pub tokens: Vec<tokens::query::Group>,
    pub insights: Vec<super::insights::Insight>,
    pub oldest_ms: Option<i64>,
    pub notes: Vec<String>,
}

/// Bin width for a period: at least what one stored row covers, and a whole number of rows.
pub(super) fn bin_width(from: i64, to: i64, bins: i64, now: i64) -> (i64, i64) {
    let span = if from < now - (MINUTE_DAYS - 1) * 86_400 || to - from > 3 * 86_400 { HOUR } else { MINUTE };
    let want = (to - from).max(1).div_euclid(bins.clamp(10, 1000)).max(span);
    (span, (want + span - 1).div_euclid(span) * span)
}

impl Monitor {
    /// Network rates and names of the network view's apps by application id here, and the id there.
    fn net_by_app(&self) -> HashMap<String, (f64, f64, String)> {
        let list = app_summaries(&self.lock());
        let s = sys();
        let mut out: HashMap<String, (f64, f64, String)> = HashMap::new();
        for a in list {
            if a.path.is_empty() {
                continue;
            }
            let Some(Some(id)) = s.by_exe.get(&a.path.to_lowercase().replace('/', "\\")) else { continue };
            let e = out.entry(id.clone()).or_insert((0.0, 0.0, a.id));
            e.0 += a.bandwidth.rate_in as f64;
            e.1 += a.bandwidth.rate_out as f64;
        }
        out
    }

    /// Networks and services one program exchanged data with, from the 5-minute history.
    /// `net_id`: its id there while it runs; otherwise the only recorded program of that name.
    fn destinations(&self, app: &AppRow, net_id: Option<&str>, from_ms: i64, to_ms: i64) -> Option<Vec<Destination>> {
        let bounds = [from_ms / 1000 - 299, (to_ms / 1000).max(from_ms / 1000 + 1)];
        let state = self.lock();
        let id = net_id.map(str::to_owned).or_else(|| {
            let meta = state.history.app_meta();
            let mut same = meta.iter().filter(|(k, m)| **k == app.id || m.0 == app.name || readable(&m.0, None, None) == app.name).map(|(k, _)| k.clone());
            let first = same.next();
            first.filter(|_| same.next().is_none())
        })?;
        let mut out: Vec<Destination> = [("network", history::Pair::AppNetwork), ("service", history::Pair::AppService)]
            .into_iter()
            .flat_map(|(kind, pair)| state.history.usage(pair, &bounds).cells.into_iter().map(move |c| (kind, c)))
            .filter(|(_, c)| c.a == id)
            .map(|(kind, c)| {
                let network = kind == "network";
                Destination { kind, name: if network { c.label } else { c.b.clone() }, asn: (network && !c.b.is_empty()).then_some(c.b), bytes_in: c.bytes_in, bytes_out: c.bytes_out }
            })
            .collect();
        drop(state);
        out.sort_by_key(|d| std::cmp::Reverse(d.bytes_in + d.bytes_out));
        out.truncate(MAX_DESTINATIONS);
        Some(out)
    }

    /// The id used here for each of the network view's applications that runs now.
    pub(super) fn app_ids(&self) -> HashMap<String, String> {
        self.net_by_app().into_iter().map(|(k, v)| (v.2, k)).collect()
    }

    /// Everything about the computer now, with the points after `since_ms`.
    #[must_use]
    pub fn system_now(&self, since_ms: i64) -> Now {
        hw::watching();
        let net = self.net_by_app();
        let hw = hw::snapshot();
        let capture_error = self.lock().message.clone();
        let files = super::files::collector();
        let s = sys();
        let mut apps = s.apps.clone();
        for a in &mut apps {
            if let Some((i, o, _)) = net.get(&a.id) {
                (a.net_in_bps, a.net_out_bps) = (Some(*i), Some(*o));
            }
        }
        let after = |r: &VecDeque<Point>| r.iter().filter(|p| p[0].is_some_and(|t| t > since_ms as f64)).cloned().collect::<Vec<_>>();
        let last = s.points.back();
        let y = s.sample.as_ref().map(|x| &x.system);
        Now {
            now_ms: now_ms(),
            cpu_pct: y.and_then(|y| y.cpu_pct),
            memory: s.sample.as_ref().map(Memory::of),
            gpus: s.sample.iter().flat_map(|x| &x.gpus).map(|g| gpu_row(g, &hw)).collect(),
            disk_read_bps: y.and_then(|y| y.disk_read_bps),
            disk_write_bps: y.and_then(|y| y.disk_write_bps),
            disk_busy_pct: y.and_then(|y| y.disk_busy_pct),
            net_in_bps: last.and_then(|p| p[5]),
            net_out_bps: last.and_then(|p| p[6]),
            apps,
            models: s.models.clone(),
            links: s.links.clone(),
            pressure: s.pressure.clone(),
            points: after(&s.points),
            gpu_points: s.gpu_points.iter().map(after).collect(),
            collectors: collectors(&s, &hw, capture_error, files),
        }
    }

    /// One application: its processes, links, models, files, tokens and what stood out.
    ///
    /// # Errors
    /// When nothing is known of it, now or in the stored history.
    pub fn app_explore(&self, id: &str, from_ms: i64, to_ms: i64) -> Result<Explore, String> {
        hw::watching();
        let net = self.net_by_app();
        let db = tokens::db_path().and_then(|p| tokens::query::read_only(&p).ok());
        let mut x = {
            let s = sys();
            // the network view's ids are names: accept both, so every link leads here
            let live = s.apps.iter().find(|a| a.id == id).or_else(|| s.apps.iter().find(|a| net.get(&a.id).is_some_and(|n| n.2 == id) || a.name == id || tokens_name(a) == Some(id)));
            let app = if let Some(a) = live {
                a.clone()
            } else {
                // under its own key: what is stored is found by it, not by the name it was asked for
                let (id, name) = db
                    .as_ref()
                    .and_then(|d| d.query_row("select key, name from app where key = ?1 or lower(name) = lower(?1) order by key = ?1 desc limit 1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).ok())
                    .ok_or("this program isn't running and has no stored history")?;
                AppRow { id, name, ..AppRow::default() }
            };
            let procs: Vec<ProcRow> = s.sample.iter().flat_map(|x| &x.procs).filter(|p| s.app_of.get(&p.id) == Some(&app.id)).map(|p| proc_row(p, &s)).collect();
            let mut users: Vec<String> = procs.iter().filter_map(|p| p.user.clone()).collect();
            users.sort();
            users.dedup();
            let pids: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
            Explore {
                users,
                started_ms: procs.iter().filter_map(|p| p.started_ms).min(),
                path: app.exe.clone(),
                links: s.links.iter().filter(|l| l.client_id == app.id || l.server_id == app.id).cloned().collect(),
                models: s.models.iter().filter(|m| m.worker_pid.is_some_and(|p| pids.contains(&p)) || m.clients.iter().any(|c| c.app_id == app.id)).cloned().collect(),
                procs,
                app,
                minutes: vec![],
                files: vec![],
                tokens: None,
                insights: vec![],
                destinations: None,
            }
        };
        x.destinations = self.destinations(&x.app, net.get(&x.app.id).map(|n| n.2.as_str()), from_ms, to_ms);
        if let Some((i, o, _)) = net.get(&x.app.id) {
            (x.app.net_in_bps, x.app.net_out_bps) = (Some(*i), Some(*o));
        }
        if let Some(d) = &db {
            let (span, width) = bin_width(from_ms / 1000, to_ms / 1000, 720, now_ms() / 1000);
            let mut st = d
                .prepare("select (t / ?5) * ?5 as b, avg(cpu), avg(mem), avg(gpu), avg(vram), avg(io) from app_use join app on app.id = app_use.app where key = ?1 and span = ?2 and t >= ?3 and t < ?4 group by b order by b")
                .map_err(|e| e.to_string())?;
            let rows = st
                .query_map(params![x.app.id, span, from_ms / 1000, to_ms / 1000, width], |r| {
                    Ok(vec![Some(r.get::<_, i64>(0)? as f64 * 1000.0), r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?])
                })
                .map_err(|e| e.to_string())?;
            x.minutes = rows.flatten().collect();
        }
        x.files = super::files::query(from_ms, to_ms, Some(&x.app.name), None).unwrap_or_default();
        x.insights = super::insights::stored(from_ms, to_ms).unwrap_or_default().into_iter().filter(|i| i.app_id.as_deref() == Some(&x.app.id)).collect();
        if let Some(name) = tokens_name(&x.app) {
            let q = tokens::query::Query { from_ms, to_ms, group_by: tokens::query::Dim::App, filter: HashMap::new(), bins: 1 };
            x.tokens = tokens::query::query(&q).ok().and_then(|a| a.groups.into_iter().find(|g| g.key == name)).map(|g| g.tok);
        }
        Ok(x)
    }

    /// The period in bins, at the finest resolution that was really stored.
    ///
    /// # Errors
    /// For an invalid period or when the store can't be read.
    #[allow(clippy::too_many_lines)]
    pub fn history_explore(&self, q: &HistoryQuery) -> Result<History, String> {
        let now = now_ms() / 1000;
        let (from, to) = (q.from_ms.div_euclid(1000), (q.to_ms.div_euclid(1000)).min(now + 60));
        if to <= from || to - from > 4000 * 86_400 {
            return Err("not a valid period".into());
        }
        let (span, width) = bin_width(from, to, q.bins, now);
        // bins start at whole multiples of their width, so panning doesn't change their values
        let start = from.div_euclid(width) * width;
        let n = usize::try_from((to - start + width - 1).div_euclid(width)).unwrap_or(1).min(1100);
        let mut h = History { resolution_s: span, bin_ms: width * 1000, ..History::default() };
        h.bins = (0..n).map(|i| HistoryBin { t: (start + width * i64::try_from(i).unwrap_or(0)) * 1000, ..HistoryBin::default() }).collect();
        let end = start + width * i64::try_from(n).unwrap_or(1);
        let at = |t: i64| usize::try_from((t - start).div_euclid(width)).ok().filter(|i| *i < n);
        let db = tokens::query::read_only(&tokens::db_path().ok_or("AI observability is off")?)?;
        let e = |e: rusqlite::Error| e.to_string();
        let sql = if q.app.is_some() {
            "select (t / ?1) * ?1 as b, avg(cpu), max(cpu), avg(mem), avg(gpu), avg(vram), null, null from app_use join app on app.id = app_use.app where span = ?2 and t >= ?3 and t < ?4 and key = ?5 group by b"
        } else {
            "select (t / ?1) * ?1 as b, avg(cpu), max(cpu_max), avg(mem), avg(gpu), avg(vram), avg(net_in), avg(net_out) from sys_use where span = ?2 and t >= ?3 and t < ?4 and ?5 is null group by b"
        };
        let mut st = db.prepare(sql).map_err(e)?;
        let mut rows = st.query(params![width, span, start, end, q.app]).map_err(e)?;
        while let Some(r) = rows.next().map_err(e)? {
            if let Some(i) = at(r.get(0).map_err(e)?) {
                let v = |k: usize| r.get::<_, Option<f64>>(k).ok().flatten();
                let b = &mut h.bins[i];
                (b.cpu, b.cpu_max, b.mem_mb, b.gpu, b.vram_mb, b.net_in, b.net_out) = (v(1), v(2), v(3), v(4), v(5), v(6), v(7));
            }
        }
        let mut oldest: Option<i64> = db.query_row("select min(t) from sys_use", [], |r| r.get(0)).map_err(e)?;
        if q.app.is_none() {
            oldest = oldest.into_iter().chain(older_minutes(&mut h.bins, start, width, end)).min();
        }
        // network: the per-minute rates above where they exist, else the 5-minute history
        let net_id = q.app.as_ref().and_then(|a| self.net_by_app().get(a).map(|n| n.2.clone()));
        let bounds: Vec<i64> = (0..=n).map(|i| start + width * i64::try_from(i).unwrap_or(0)).collect();
        let usage = self.lock().history.usage(history::Pair::AppNetwork, &bounds);
        oldest = oldest.into_iter().chain(usage.oldest.and_then(|o| i64::try_from(o).ok())).min();
        let mut net_apps: HashMap<&str, u64> = HashMap::new();
        let mut per_bin = vec![(0u64, 0u64); n];
        for c in &usage.cells {
            *net_apps.entry(&c.a).or_default() += c.bytes_in + c.bytes_out;
            if q.app.is_none() || net_id.as_deref() == Some(&c.a) {
                per_bin[c.bin].0 += c.bytes_in;
                per_bin[c.bin].1 += c.bytes_out;
            }
        }
        if width >= 300 && (q.app.is_none() || net_id.is_some()) {
            for ((b, (i, o)), cov) in h.bins.iter_mut().zip(per_bin).zip(&usage.covered) {
                if b.net_in.is_none() && *cov > 0.0 {
                    (b.net_in, b.net_out) = (Some(i as f64 / width as f64), Some(o as f64 / width as f64));
                }
            }
        } else if q.app.is_some() {
            h.notes.push(if net_id.is_some() { "Traffic per program is stored in steps of 5 minutes: zoom out to see it." } else { "This program's traffic can't be matched while it isn't running." }.into());
        }
        let tokens_app = q.app.as_ref().map(|a| tokens_name(&AppRow { id: a.clone(), ..AppRow::default() }).unwrap_or("").to_owned());
        if let Ok(t) = tokens::query::totals(start * 1000, end * 1000, i64::try_from(n).unwrap_or(1), tokens_app.as_deref()) {
            h.bins.iter_mut().zip(t).for_each(|(b, t)| b.tokens = t);
        }
        super::files::count(&db, start, width, end, &mut h.bins);
        // the programs of the period
        let mut st = db
            .prepare("select key, name, sum(cpu) * ?1 / ?4, avg(mem), sum(gpu) * ?1 / ?4, avg(vram) from app_use join app on app.id = app_use.app where span = ?1 and t >= ?2 and t < ?3 group by app order by coalesce(sum(cpu),0) * 100 + coalesce(sum(gpu),0) * 100 + coalesce(sum(mem),0) desc limit 60")
            .map_err(e)?;
        let covered: i64 = db.query_row("select count(*) * ?1 from sys_use where span = ?1 and t >= ?2 and t < ?3", params![span, start, end], |r| r.get(0)).map_err(e)?;
        let apps = st
            .query_map(params![span, start, end, covered.max(span)], |r| Ok(HistoryApp { id: r.get(0)?, name: r.get(1)?, cpu: r.get(2)?, mem_mb: r.get(3)?, gpu: r.get(4)?, vram_mb: r.get(5)?, net_bytes: None }))
            .map_err(e)?;
        h.apps = apps.flatten().collect();
        let ids = self.app_ids();
        for (net, bytes) in net_apps {
            let key = ids.get(net).map_or(net, String::as_str);
            if let Some(a) = h.apps.iter_mut().find(|a| a.id == key) {
                a.net_bytes = Some(a.net_bytes.unwrap_or(0) + bytes);
            } else {
                let name = self.lock().history.app_meta().get(net).map_or_else(|| net.to_owned(), |m| m.0.clone());
                h.apps.push(HistoryApp { id: key.to_owned(), name, net_bytes: Some(bytes), ..HistoryApp::default() });
            }
        }
        let filter = tokens_app.map_or_default(|a| HashMap::from([(tokens::query::Dim::App, a)]));
        h.tokens = tokens::query::query(&tokens::query::Query { from_ms: start * 1000, to_ms: end * 1000, group_by: tokens::query::Dim::Project, filter, bins: 1 }).map_or_default(|a| a.groups);
        h.insights = super::insights::stored(start * 1000, end * 1000).unwrap_or_default().into_iter().filter(|i| q.app.is_none() || i.app_id == q.app).collect();
        h.oldest_ms = oldest.map(|o| o * 1000);
        if span == HOUR {
            h.notes.push(format!("Beyond {MINUTE_DAYS} days, and for periods longer than 3 days, one point is the average of an hour."));
        }
        Ok(h)
    }
}

/// CPU, memory and GPU minutes recorded by earlier versions, where this store has none.
fn older_minutes(bins: &mut [HistoryBin], start: i64, width: i64, end: i64) -> Option<i64> {
    let db = tokens::query::read_only(&super::db_path()?).ok()?;
    let mut fill = |sql: &str, f: &dyn Fn(&mut HistoryBin, &[Option<f64>; 3])| -> Option<()> {
        let mut st = db.prepare(sql).ok()?;
        let mut r = st.query(params![width, start.div_euclid(60), end.div_euclid(60)]).ok()?;
        while let Some(x) = r.next().ok()? {
            let i = usize::try_from((x.get::<_, i64>(0).ok()? - start).div_euclid(width)).ok();
            if let Some(b) = i.and_then(|i| bins.get_mut(i)) {
                f(b, &[x.get(1).ok()?, x.get(2).ok()?, x.get(3).ok()?]);
            }
        }
        Some(())
    };
    fill("select (minute * 60 / ?1) * ?1 as b, avg(cpu_avg), max(cpu_max), avg(mem_used_avg_mb) from sys_minute where minute >= ?2 and minute < ?3 group by b", &|b, v| {
        if b.cpu.is_none() {
            (b.cpu, b.cpu_max) = (v[0], v[1]);
        }
        b.mem_mb = b.mem_mb.or(v[2]);
    });
    fill("select b, max(u), max(m), null from (select (minute * 60 / ?1) * ?1 as b, name, avg(util_avg) as u, avg(mem_max_mb) as m from hw_minute where minute >= ?2 and minute < ?3 group by b, name) group by b", &|b, v| {
        b.gpu = b.gpu.or(v[0]);
        b.vram_mb = b.vram_mb.or(v[1]);
    });
    db.query_row("select min(minute) * 60 from sys_minute", [], |r| r.get(0)).ok().flatten()
}

/// The name token accounting uses for an application, if it is one it knows.
fn tokens_name(a: &AppRow) -> Option<&'static str> {
    let exe = a.exe.as_deref().unwrap_or(&a.id).to_lowercase().replace('\\', "/");
    let file = exe.rsplit('/').next().unwrap_or("").trim_end_matches(".exe").to_owned();
    match file.as_str() {
        // the desktop app has the same file name and keeps no record of its usage
        "claude" if !exe.contains("windowsapps") && !exe.contains("anthropicclaude") => Some("Claude Code"),
        "codex" => Some("Codex"),
        "ollama" | "ollama app" | "llama-server" => Some("Ollama (program not known)"),
        _ => None,
    }
}

fn proc_row(p: &pi::Proc, s: &Sys) -> ProcRow {
    let k = s.known.get(&p.id);
    ProcRow {
        id: p.id.clone(),
        pid: p.pid,
        parent_id: p.parent_id.clone(),
        name: p.name.clone(),
        exe: k.and_then(|k| k.exe.clone()),
        user: k.and_then(|k| k.ident.as_ref()?.user.clone()),
        started_ms: p.started_ms,
        services: s.services.get(&p.pid).cloned().unwrap_or_default(),
        cpu_pct: p.cpu_pct,
        private_mb: p.private_mb,
        ws_mb: p.ws_mb,
        gpu_pct: p.gpu_pct,
        vram_mb: p.vram_mb,
        gpu_shared_mb: p.gpu_shared_mb,
        read_bps: p.read_bps,
        write_bps: p.write_bps,
    }
}

fn gpu_row(g: &pi::Gpu, hw: &hw::Status) -> Gpu {
    // temperature and power come from the vendor's library, matched by the adapter's name when unique
    let same: Vec<usize> = hw.devices.iter().enumerate().filter(|(_, d)| d.luid == Some(g.luid) || Some(&d.name) == g.name.as_ref()).map(|(i, _)| i).collect();
    let more = if let [i] = same.as_slice() { hw.latest.iter().find(|l| l.device == *i) } else { None };
    Gpu {
        name: g.name.clone().unwrap_or_else(|| "GPU".into()),
        util_pct: g.util_pct,
        dedicated_used_mb: g.dedicated_used_mb,
        dedicated_total_mb: g.dedicated_total_mb,
        shared_used_mb: g.shared_used_mb,
        temp_c: more.and_then(|m| m.temp_c),
        power_w: more.and_then(|m| m.power_w),
        engines: g.engines.iter().map(|(n, p)| Engine { name: n.clone(), pct: *p }).collect(),
    }
}

fn collectors(s: &Sys, hw: &hw::Status, capture: Option<String>, files: Collector) -> Vec<Collector> {
    let last = s.sample.as_ref().map(|x| x.ts_ms);
    let every = i64::try_from(s.period.as_millis()).ok();
    let user = || "None needed beyond the signed-in user".to_owned();
    let missing = s.sample.as_ref().map(|x| x.unavailable.join("; ")).filter(|m| !m.is_empty());
    let mut v = vec![Collector {
        id: "processes",
        name: "Processes, memory, disk and GPU",
        state: if last.is_none() { "off" } else if s.error.is_some() || missing.is_some() { "degraded" } else { "ok" },
        last_ms: last,
        every_ms: every,
        permission: user(),
        capabilities: vec!["CPU, memory and input/output per process", "GPU engines and memory per process", "Local client and server of a connection"],
        error: s.error.clone().or(missing),
        ..Collector::default()
    }];
    v.push(Collector {
        id: "gpu-sensors",
        name: "GPU temperature and power",
        state: if hw.latest.iter().any(|g| g.temp_c.is_some()) { "ok" } else { "unavailable" },
        last_ms: hw.latest.iter().map(|g| g.ts_ns / 1_000_000).max(),
        every_ms: i64::try_from(hw.period_ms).ok(),
        permission: user(),
        capabilities: vec!["Temperature", "Power, where the driver reports it"],
        error: (!hw.latest.iter().any(|g| g.temp_c.is_some())).then(|| "No GPU driver here reports a temperature".into()),
        ..Collector::default()
    });
    let (net_in, _) = network();
    let on = net_in.is_some();
    v.push(Collector {
        id: "network",
        name: "Network traffic per program",
        state: if on { "ok" } else { "unavailable" },
        last_ms: on.then(now_ms),
        every_ms: Some(1000),
        permission: "Npcap (Windows) or capture rights".into(),
        capabilities: vec!["Traffic per program, service and network"],
        error: (!on).then(|| capture.unwrap_or_else(|| "Packet capture isn't delivering data".into())),
        fix: (!on).then(|| "Check that monitoring isn't paused and that Npcap is installed.".into()),
        ..Collector::default()
    });
    v.push(files);
    v
}

#[cfg(test)]
mod tests;
