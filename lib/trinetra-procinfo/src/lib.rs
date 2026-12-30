//! Process identity, memory accounting, GPU engines and local socket owners, without
//! administrator rights. No other process's memory is read (so no command lines and no
//! environment), no debug privilege, no child processes.
//!
//! Status: Windows is **tested**; Linux and macOS are **untested** (written, never compiled or
//! run there). Unknown is `None`, never zero. All "MB" values are MiB (1,048,576 bytes).
#![allow(unsafe_code)] // FFI crate; every unsafe block states its invariant

mod describe;
mod group;
mod links;
#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
use windows_impl as imp;
#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
use other as imp;

pub use describe::{describe, label};
pub use group::Grouper;
pub use links::{LocalLink, TcpRow, TcpState, match_links};

use serde::Serialize;
use std::collections::HashMap;

/// One reading of the computer. Rates are `None` until there are two readings.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub ts_ms: i64,
    pub system: System,
    pub procs: Vec<Proc>,
    pub gpus: Vec<Gpu>,
    /// When the GPU figures (`gpus`, per-process GPU fields) were read: an expensive GPU counter
    /// query is not repeated on every call, so this can be older than `ts_ms`.
    pub gpu_ts_ms: Option<i64>,
    /// Process entries that could not be read.
    pub unreadable: usize,
    /// Readings that failed this time.
    pub errors: Vec<String>,
    /// Things this platform or machine does not provide, with the reason.
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct System {
    pub cpu_pct: Option<f64>,
    pub mem: Memory,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
    /// Active time of the busiest physical disk, 0..100.
    pub disk_busy_pct: Option<f64>,
    pub uptime_s: Option<u64>,
}

/// Physical memory. The parts overlap: `cache_mb` is mostly inside standby, `compressed_mb` is
/// not part of the `process_private_*` sums, and `commit_*` is not physical memory at all.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub total_mb: f64,
    pub available_mb: f64,
    pub commit_mb: Option<f64>,
    pub commit_limit_mb: Option<f64>,
    pub cache_mb: Option<f64>,
    pub kernel_paged_mb: Option<f64>,
    pub kernel_nonpaged_mb: Option<f64>,
    pub standby_mb: Option<f64>,
    pub modified_mb: Option<f64>,
    pub free_mb: Option<f64>,
    /// Working set of the "Memory Compression" process (the compressed store).
    pub compressed_mb: Option<f64>,
    /// Sum of private (committed) bytes of all processes except "Memory Compression".
    pub process_private_mb: Option<f64>,
    /// Sum of private working sets (resident) of all processes except "Memory Compression".
    pub process_private_ws_mb: Option<f64>,
    /// System memory in use by GPUs.
    pub gpu_shared_mb: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proc {
    /// "{pid}-{creation time}", so a reused PID never merges with its predecessor.
    pub id: String,
    pub pid: u32,
    /// Set only when the parent is still running and started before this process.
    pub parent_id: Option<String>,
    pub name: String,
    pub started_ms: Option<i64>,
    /// Share of all logical CPUs, 0..100.
    pub cpu_pct: Option<f64>,
    pub private_mb: Option<f64>,
    pub ws_mb: Option<f64>,
    pub private_ws_mb: Option<f64>,
    /// All I/O of the process (files, network, pipes, devices), not only disk.
    pub read_bps: Option<f64>,
    /// All I/O of the process (files, network, pipes, devices), not only disk.
    pub write_bps: Option<f64>,
    /// Busiest GPU engine, as Task Manager shows it. `None` also when the process has no GPU context.
    pub gpu_pct: Option<f64>,
    /// As Windows counts it: shared surfaces are counted in every process using them, so the
    /// processes can add up to more than the adapter's use.
    pub vram_mb: Option<f64>,
    pub gpu_shared_mb: Option<f64>,
    pub handles: Option<u32>,
    pub threads: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub luid: u64,
    pub name: Option<String>,
    pub util_pct: Option<f64>,
    pub dedicated_used_mb: Option<f64>,
    pub dedicated_total_mb: Option<f64>,
    pub shared_used_mb: Option<f64>,
    /// (engine type, utilisation of its busiest engine)
    pub engines: Vec<(String, f64)>,
}

/// Who a process is. `publisher` and the other version fields are what the file **declares**
/// about itself; no signature is verified.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub exe: Option<String>,
    /// Account name without domain.
    pub user: Option<String>,
    pub publisher: Option<String>,
    pub product: Option<String>,
    pub description: Option<String>,
    pub version: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub name: String,
    pub display: String,
}

/// Takes readings; keeps the previous one for rates. Call it repeatedly (about every 2 s).
pub struct Sampler(imp::Sampler);

impl Sampler {
    #[must_use]
    pub fn new() -> Self {
        Sampler(imp::Sampler::new())
    }

    pub fn sample(&mut self) -> Sample {
        self.0.sample()
    }
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

/// Identity of a running process; `None` if it cannot be opened or (with `expected_start_ms`,
/// as in [`Proc::started_ms`]) is not the same process any more.
#[must_use]
pub fn identity(pid: u32, expected_start_ms: Option<i64>) -> Option<Identity> {
    imp::identity(pid, expected_start_ms)
}

/// Running services by host process.
#[must_use]
pub fn services() -> HashMap<u32, Vec<Service>> {
    imp::services()
}

/// Established TCP connections whose both ends are on this computer.
#[must_use]
pub fn local_links() -> Vec<LocalLink> {
    match_links(&imp::tcp_rows())
}

/// Process that owns a local port now: the first row of the system's IPv4 table for it, else of the
/// IPv6 one. `Ok(None)`: no row.
///
/// # Errors
/// When the table can't be read, or on Linux and macOS, where this isn't supported.
pub fn port_owner(port: u16, udp: bool) -> Result<Option<u32>, &'static str> {
    imp::port_owner(port, udp)
}

/// Program file name of a running process that may not be opened (Windows services of other users);
/// `None` for one that may, or when the system doesn't say. Read anew each time, without going
/// through all processes.
#[must_use]
pub fn protected_name(pid: u32) -> Option<String> {
    imp::protected_name(pid)
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;
