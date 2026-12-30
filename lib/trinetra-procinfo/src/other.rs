//! Linux and macOS via `sysinfo` and `/proc`. **Untested**: never compiled or run there.
use crate::links::TcpRow;
use crate::{Identity, Proc, Sample, Service, unix_ms};
use std::collections::HashMap;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind, Users};

const MIB: f64 = 1_048_576.0;

pub struct Sampler {
    /// `None` when the process table cannot be opened.
    sys: Option<System>,
    at: Option<std::time::Instant>,
}

#[allow(clippy::cast_precision_loss)]
fn mb(bytes: u64) -> f64 {
    bytes as f64 / MIB
}

fn start_ms(seconds: u64) -> Option<i64> {
    i64::try_from(seconds).ok().filter(|&s| s > 0).map(|s| s.saturating_mul(1000))
}

impl Sampler {
    pub fn new() -> Self {
        Sampler { sys: System::new().ok(), at: None }
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn sample(&mut self) -> Sample {
        let now = std::time::Instant::now();
        let elapsed = self.at.map(|t| now.duration_since(t).as_secs_f64()).filter(|&e| e > 0.0);
        self.at = Some(now);
        let Some(sys) = &mut self.sys else {
            return Sample { ts_ms: unix_ms(), errors: vec!["the process table cannot be opened".into()], ..Sample::default() };
        };
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage());
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get) as f64;
        let mut s = Sample {
            ts_ms: unix_ms(),
            unavailable: vec![
                "GPU, disk activity, commit/kernel/page-list memory, private memory, handles and services: not collected on this platform".into(),
            ],
            ..Sample::default()
        };
        s.system.mem.total_mb = mb(sys.total_memory());
        s.system.mem.available_mb = mb(sys.available_memory());
        s.system.cpu_pct = elapsed.map(|_| f64::from(sys.global_cpu_usage()));
        s.system.uptime_s = System::uptime().ok();
        let id = |pid: Pid, start: u64| format!("{}-{}", pid.as_u32(), start.saturating_mul(1000));
        for (&pid, p) in sys.processes() {
            // threads are listed as processes on Linux
            if p.thread_kind().is_some() {
                continue;
            }
            let io = p.disk_usage();
            s.procs.push(Proc {
                id: id(pid, p.start_time()),
                pid: pid.as_u32(),
                parent_id: p
                    .parent()
                    .and_then(|pp| Some((pp, sys.process(pp)?.start_time())))
                    .filter(|&(_, t)| t <= p.start_time())
                    .map(|(pp, t)| id(pp, t)),
                name: p.name().to_string_lossy().into_owned(),
                started_ms: start_ms(p.start_time()),
                cpu_pct: elapsed.map(|_| (f64::from(p.cpu_usage()) / cpus).min(100.0)),
                ws_mb: Some(mb(p.memory())),
                read_bps: elapsed.map(|e| io.read_bytes as f64 / e),
                write_bps: elapsed.map(|e| io.written_bytes as f64 / e),
                ..Proc::default()
            });
        }
        s
    }
}

pub fn identity(pid: u32, expected_start_ms: Option<i64>) -> Option<Identity> {
    let pid = Pid::from_u32(pid);
    let mut sys = System::new().ok()?;
    let what = ProcessRefreshKind::nothing().with_exe(UpdateKind::Always).with_user(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, what);
    let p = sys.process(pid)?;
    if expected_start_ms.is_some() && start_ms(p.start_time()) != expected_start_ms {
        return None;
    }
    let users = Users::new_with_refreshed_list().ok();
    Some(Identity {
        exe: p.exe().map(|e| e.to_string_lossy().into_owned()),
        user: p.user_id().and_then(|u| users.as_ref()?.get_user_by_id(u)).map(|u| u.name().to_owned()),
        ..Identity::default()
    })
}

pub fn services() -> HashMap<u32, Vec<Service>> {
    HashMap::new()
}

/// Linux: `/proc/net/tcp{,6}`, owners from the fds of processes this user may inspect.
#[cfg(target_os = "linux")]
pub fn tcp_rows() -> Vec<TcpRow> {
    let mut rows = Vec::new();
    for file in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(text) = std::fs::read_to_string(file) {
            rows.extend(crate::links::parse_proc_net(&text));
        }
    }
    let mut owners: HashMap<u64, u32> = HashMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        for fd in std::fs::read_dir(entry.path().join("fd")).into_iter().flatten().flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else { continue };
            let inode = target.to_str().and_then(|t| t.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok());
            if let Some(inode) = inode {
                owners.entry(inode).or_insert(pid);
            }
        }
    }
    rows.into_iter().filter_map(|(row, inode)| Some(TcpRow { pid: *owners.get(&inode)?, ..row })).collect()
}

/// Not implemented outside Windows and Linux.
#[cfg(not(target_os = "linux"))]
pub fn tcp_rows() -> Vec<TcpRow> {
    Vec::new()
}

pub fn port_owner(_: u16, _: bool) -> Result<Option<u32>, &'static str> {
    Err("not supported on this platform")
}

pub fn protected_name(_: u32) -> Option<String> {
    None
}
