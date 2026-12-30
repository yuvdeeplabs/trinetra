use crate::links::{TcpRow, TcpState};
use crate::{Gpu, Identity, Memory, Proc, Sample, Service, unix_ms};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use trinetra_gpustats::{Adapter, parse_instance};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS, SystemProcessInformation};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID,
    TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Security::{GetTokenInformation, LookupAccountSidW, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Services::{
    CloseServiceHandle, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW, SC_ENUM_PROCESS_INFO,
    SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_WIN32,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessTimes, GetSystemTimes, OpenProcess, OpenProcessToken,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

const MIB: f64 = 1_048_576.0;
const MAX_BUFFER: usize = 64 << 20;
const COMPRESSION: &str = "Memory Compression";
/// Not in the `windows` crate: lets a process on several cores read above 100 %.
const PDH_FMT_NOCAP100: u32 = 0x8000;

#[allow(clippy::cast_precision_loss)]
fn mb(bytes: u64) -> f64 {
    bytes as f64 / MIB
}

fn filetime(f: FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

/// 100 ns ticks since 1601 -> Unix milliseconds
fn filetime_ms(ft: u64) -> Option<i64> {
    ft.checked_sub(116_444_736_000_000_000).and_then(|t| i64::try_from(t / 10_000).ok())
}

// ---------------------------------------------------------------- process snapshot

/// `SYSTEM_PROCESS_INFORMATION` as returned by `NtQuerySystemInformation`. The call is not a
/// guaranteed-stable API (winternl.h documents it with reserved fields); this layout has been
/// unchanged since Vista and is what Task Manager-like tools use. It is the only way to read all
/// processes' times, memory and I/O in one call without opening each one.
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessInfo {
    next_entry_offset: u32,
    threads: u32,
    private_ws: i64,
    hard_faults: u32,
    threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    name_bytes: u16,
    name_capacity: u16,
    name_ptr: usize,
    base_priority: i32,
    pid: usize,
    parent_pid: usize,
    handles: u32,
    session: u32,
    unique_key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
    quota: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private_bytes: usize,
    operations: [i64; 3],
    read_bytes: i64,
    write_bytes: i64,
    other_bytes: i64,
}

struct Raw {
    info: ProcessInfo,
    name: String,
}

/// All processes, and the number of entries that could not be read.
fn processes(buf: &mut Vec<u64>) -> Result<(Vec<Raw>, usize), String> {
    for _ in 0..5 {
        let bytes = buf.len() * 8;
        let mut needed = 0u32;
        // SAFETY: `buf` is writable for exactly `bytes` bytes, 8-byte aligned; `needed` is a valid
        // out pointer.
        let status = unsafe {
            NtQuerySystemInformation(SystemProcessInformation, buf.as_mut_ptr().cast(), u32::try_from(bytes).unwrap_or(u32::MAX), &raw mut needed)
        };
        // STATUS_INFO_LENGTH_MISMATCH
        #[allow(clippy::cast_sign_loss)]
        if status.0 as u32 == 0xC000_0004 {
            let size = (needed as usize).max(bytes) + 64 * 1024;
            if size > MAX_BUFFER {
                return Err("process list larger than 64 MB".into());
            }
            buf.resize(size.div_ceil(8), 0);
            continue;
        }
        if status.is_err() {
            return Err(format!("NtQuerySystemInformation failed (0x{:08x})", status.0));
        }
        return Ok(parse(buf));
    }
    Err("process list kept growing".into())
}

fn parse(buf: &[u64]) -> (Vec<Raw>, usize) {
    let (base, len) = (buf.as_ptr().cast::<u8>(), buf.len() * 8);
    let (start, size) = (base as usize, std::mem::size_of::<ProcessInfo>());
    let (mut out, mut bad, mut at) = (Vec::with_capacity(512), 0, 0usize);
    loop {
        if at.checked_add(size).is_none_or(|end| end > len) {
            bad += 1;
            break;
        }
        // SAFETY: `at + size <= len` was checked; every bit pattern is valid for these integers,
        // and the read does not require alignment.
        let info = unsafe { base.add(at).cast::<ProcessInfo>().read_unaligned() };
        let chars = usize::from(info.name_bytes) / 2;
        // the name must lie inside the buffer and be aligned
        let inside = info.name_ptr >= start && info.name_ptr.is_multiple_of(2) && info.name_ptr.checked_add(chars * 2).is_some_and(|e| e <= start + len);
        let name = if chars > 0 && inside {
            // SAFETY: just checked: `chars` aligned u16 values inside `buf`, which is borrowed here.
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(base.add(info.name_ptr - start).cast::<u16>(), chars) })
        } else {
            if chars > 0 {
                bad += 1;
            }
            String::new()
        };
        out.push(Raw { info, name });
        let next = info.next_entry_offset as usize;
        if next == 0 {
            break;
        }
        if next < size {
            bad += 1;
            break;
        }
        at = at.saturating_add(next);
    }
    (out, bad)
}

// ---------------------------------------------------------------- PDH

struct Query(PDH_HQUERY);

// SAFETY: a PDH query handle is not tied to the thread that opened it, and `Query` is only used
// through `&mut` or ownership, so it is never used from two threads at once.
unsafe impl Send for Query {}

impl Query {
    fn open() -> Option<Query> {
        let mut q = PDH_HQUERY::default();
        // SAFETY: a null data source means the live system; `q` is a valid out pointer.
        (unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &raw mut q) } == 0).then_some(Query(q))
    }

    fn add(&self, path: &str, unavailable: &mut Vec<String>) -> Option<PDH_HCOUNTER> {
        let p = HSTRING::from(path);
        let mut h = PDH_HCOUNTER::default();
        // SAFETY: the query is open; `p` is NUL-terminated and alive; `h` is a valid out pointer.
        let r = unsafe { PdhAddEnglishCounterW(self.0, PCWSTR(p.as_ptr()), 0, &raw mut h) };
        if r == 0 {
            Some(h)
        } else {
            unavailable.push(format!("counter {path} not present (0x{r:08x})"));
            None
        }
    }

    fn collect(&mut self) -> bool {
        // SAFETY: the query is open for the lifetime of `self`.
        unsafe { PdhCollectQueryData(self.0) == 0 }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: open, and closed exactly once; its counters close with it.
        unsafe { PdhCloseQuery(self.0) };
    }
}

/// Valid (instance, value) pairs of a counter; empty when there is no data (yet).
fn values(h: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
    let Some(h) = h else { return vec![] };
    let fmt = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100);
    for _ in 0..3 {
        let (mut size, mut n) = (0u32, 0u32);
        // SAFETY: documented size query: no buffer, valid out pointers.
        let r = unsafe { PdhGetFormattedCounterArrayW(h, fmt, &raw mut size, &raw mut n, None) };
        if r != PDH_MORE_DATA || size == 0 || size as usize > MAX_BUFFER {
            return vec![];
        }
        // u64 elements: the items hold pointers and f64, so the buffer must be 8-byte aligned
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: `buf` has at least `size` bytes, aligned for the item type, and outlives the
        // call; PDH writes at most `size` bytes.
        let r = unsafe { PdhGetFormattedCounterArrayW(h, fmt, &raw mut size, &raw mut n, Some(items)) };
        if r == PDH_MORE_DATA {
            continue; // instances appeared between the calls
        }
        if r != 0 {
            return vec![];
        }
        let n = (n as usize).min(buf.len() * 8 / std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            // SAFETY: PDH wrote `n` items at the start of `buf` (`n` is also bounded by its size).
            let it = unsafe { &*items.add(i) };
            if !matches!(it.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
                continue;
            }
            // SAFETY: the status says the value is valid, PDH_FMT_DOUBLE selects the f64 field,
            // and `szName` is a NUL-terminated string inside `buf`.
            let (v, name) = unsafe { (it.FmtValue.Anonymous.doubleValue, it.szName.to_string()) };
            if let Ok(name) = name
                && v.is_finite()
                && v >= 0.0
            {
                out.push((name, v));
            }
        }
        return out;
    }
    vec![]
}

fn single(h: Option<PDH_HCOUNTER>) -> Option<f64> {
    values(h).first().map(|v| v.1)
}

/// Memory page lists and physical disks.
struct SystemCounters {
    query: Query,
    standby: [Option<PDH_HCOUNTER>; 3],
    modified: Option<PDH_HCOUNTER>,
    free: Option<PDH_HCOUNTER>,
    read: Option<PDH_HCOUNTER>,
    write: Option<PDH_HCOUNTER>,
    idle: Option<PDH_HCOUNTER>,
}

impl SystemCounters {
    fn open(unavailable: &mut Vec<String>) -> Option<Self> {
        let query = Query::open()?;
        let mut add = |p: &str| query.add(p, unavailable);
        Some(SystemCounters {
            standby: [
                add(r"\Memory\Standby Cache Core Bytes"),
                add(r"\Memory\Standby Cache Normal Priority Bytes"),
                add(r"\Memory\Standby Cache Reserve Bytes"),
            ],
            modified: add(r"\Memory\Modified Page List Bytes"),
            free: add(r"\Memory\Free & Zero Page List Bytes"),
            read: add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
            write: add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
            idle: add(r"\PhysicalDisk(*)\% Idle Time"),
            query,
        })
    }
}

// ---------------------------------------------------------------- GPU

struct GpuCounters {
    query: Query,
    engines: Option<PDH_HCOUNTER>,
    proc_dedicated: Option<PDH_HCOUNTER>,
    proc_shared: Option<PDH_HCOUNTER>,
    proc_committed: Option<PDH_HCOUNTER>,
    dedicated: Option<PDH_HCOUNTER>,
    shared: Option<PDH_HCOUNTER>,
}

#[derive(Default, Clone, Copy)]
struct ProcGpu {
    util: Option<f64>,
    dedicated_mb: Option<f64>,
    shared_mb: Option<f64>,
}

#[derive(Default)]
struct GpuReading {
    ts_ms: i64,
    gpus: Vec<Gpu>,
    by_pid: HashMap<u32, ProcGpu>,
}

/// `..._eng_3_engtype_3D` -> 3
fn engine_node(instance: &str) -> Option<u32> {
    instance.split_once("_eng_")?.1.split('_').next()?.parse().ok()
}

/// Raw counter arrays -> adapters and processes. Utilisation follows Task Manager: an engine's
/// load is the sum over processes, an adapter's (and a process's) is its busiest engine.
/// Memory readings above what the adapter or computer has are dropped, and so is a process's above
/// what its whole adapter has in use, or far above what the process committed there: Windows counts
/// surfaces shared with the desktop compositor again and again.
fn gpu_reading(adapters: &[Adapter], total_mb: f64, engines: &[(String, f64)], mem: [&[(String, f64)]; 5]) -> (Vec<Gpu>, HashMap<u32, ProcGpu>) {
    let [proc_dedicated, proc_shared, dedicated, shared, proc_committed] = mem;
    let committed: HashMap<&str, f64> = proc_committed.iter().map(|(n, v)| (n.as_str(), v / MIB)).collect();
    let software: HashSet<u64> = adapters.iter().filter(|a| a.software).map(|a| a.luid).collect();
    let info = |luid: u64| adapters.iter().find(|a| a.luid == luid);
    let capacity = |luid: u64| info(luid).map(|a| mb(a.dedicated_bytes)).filter(|&m| m > 0.0);
    let mut gpus: HashMap<u64, Gpu> = HashMap::new();
    let gpu = |gpus: &mut HashMap<u64, Gpu>, luid: u64| {
        gpus.entry(luid).or_insert_with(|| Gpu {
            luid,
            name: info(luid).map(|a| a.name.clone()),
            dedicated_total_mb: capacity(luid),
            ..Gpu::default()
        });
    };
    let mut nodes: HashMap<(u64, u32), (String, f64)> = HashMap::new();
    let mut proc_nodes: HashMap<(u32, u64, u32), f64> = HashMap::new();
    for (name, v) in engines {
        let (Some(i), Some(node)) = (parse_instance(name), engine_node(name)) else { continue };
        if software.contains(&i.luid) {
            continue;
        }
        nodes.entry((i.luid, node)).or_insert_with(|| (i.engine_type.unwrap_or_default(), 0.0)).1 += v;
        if let Some(pid) = i.pid {
            *proc_nodes.entry((pid, i.luid, node)).or_default() += v;
        }
    }
    for ((luid, _), (kind, v)) in nodes {
        gpu(&mut gpus, luid);
        let Some(g) = gpus.get_mut(&luid) else { continue };
        let v = v.min(100.0);
        g.util_pct = Some(g.util_pct.map_or(v, |u| u.max(v)));
        match g.engines.iter_mut().find(|e| e.0 == kind) {
            Some(e) => e.1 = e.1.max(v),
            None => g.engines.push((kind, v)),
        }
    }
    for (list, is_shared) in [(dedicated, false), (shared, true)] {
        for (name, v) in list {
            let Some(i) = parse_instance(name) else { continue };
            if software.contains(&i.luid) {
                continue;
            }
            gpu(&mut gpus, i.luid);
            let Some(g) = gpus.get_mut(&i.luid) else { continue };
            let v = v / MIB;
            let limit = if is_shared { total_mb } else { capacity(i.luid).unwrap_or(f64::INFINITY) };
            let value = (v <= limit).then_some(v);
            if is_shared {
                g.shared_used_mb = value;
            } else {
                g.dedicated_used_mb = value;
            }
        }
    }
    let mut procs: HashMap<u32, ProcGpu> = HashMap::new();
    for ((pid, _, _), v) in proc_nodes {
        let p = procs.entry(pid).or_default();
        let v = v.min(100.0);
        p.util = Some(p.util.map_or(v, |u| u.max(v)));
    }
    let mut dropped: HashSet<(u32, bool)> = HashSet::new();
    for (list, is_shared) in [(proc_dedicated, false), (proc_shared, true)] {
        for (name, v) in list {
            let Some(i) = parse_instance(name) else { continue };
            let Some(pid) = i.pid else { continue };
            if software.contains(&i.luid) {
                continue;
            }
            let v = v / MIB;
            // both counters are read at nearly the same moment: a little more is only that
            let in_use = gpus.get(&i.luid).and_then(|g| if is_shared { g.shared_used_mb } else { g.dedicated_used_mb }).map(|m| m * 1.1 + 64.0);
            let limit = if is_shared { total_mb } else { capacity(i.luid).unwrap_or(total_mb) };
            // shared surfaces put some programs a little above what they committed
            let own = committed.get(name.as_str()).filter(|_| !is_shared).map_or(f64::INFINITY, |c| c * 1.5 + 64.0);
            if v > in_use.map_or(limit, |m| m.min(limit)).min(own) {
                dropped.insert((pid, is_shared));
                continue;
            }
            let p = procs.entry(pid).or_default();
            let slot = if is_shared { &mut p.shared_mb } else { &mut p.dedicated_mb };
            *slot = Some(slot.unwrap_or(0.0) + v);
        }
    }
    // without one adapter's share the rest is no total
    for (pid, is_shared) in dropped {
        if let Some(p) = procs.get_mut(&pid) {
            *(if is_shared { &mut p.shared_mb } else { &mut p.dedicated_mb }) = None;
        }
    }
    let mut gpus: Vec<Gpu> = gpus.into_values().collect();
    gpus.sort_by_key(|g| g.luid);
    for g in &mut gpus {
        g.engines.sort_by(|a, b| a.0.cmp(&b.0));
    }
    (gpus, procs)
}

impl GpuCounters {
    fn open(unavailable: &mut Vec<String>) -> Option<Self> {
        let query = Query::open()?;
        let mut add = |p: &str| query.add(p, unavailable);
        let c = GpuCounters {
            engines: add(r"\GPU Engine(*)\Utilization Percentage"),
            proc_dedicated: add(r"\GPU Process Memory(*)\Dedicated Usage"),
            proc_shared: add(r"\GPU Process Memory(*)\Shared Usage"),
            proc_committed: add(r"\GPU Process Memory(*)\Total Committed"),
            dedicated: add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
            shared: add(r"\GPU Adapter Memory(*)\Shared Usage"),
            query,
        };
        (c.engines.is_some() || c.dedicated.is_some()).then_some(c)
    }
}

// ---------------------------------------------------------------- sampler

struct Previous {
    cpu_100ns: u64,
    read: u64,
    write: u64,
}

/// GPU counters are read at most on every `GPU_MAX_EVERY`th call, sooner when they are cheap.
const GPU_BUDGET: Duration = Duration::from_millis(4);
const GPU_MAX_EVERY: u32 = 5;

pub struct Sampler {
    buf: Vec<u64>,
    previous: HashMap<String, Previous>,
    at: Option<Instant>,
    system_times: Option<(u64, u64)>,
    cpus: u32,
    system: Option<SystemCounters>,
    gpu: Option<GpuCounters>,
    gpu_reading: GpuReading,
    /// Which process (id) each GPU figure belonged to when it was read.
    gpu_by_id: HashMap<String, ProcGpu>,
    gpu_wait: u32,
    gpu_reads: u32,
    adapters: Vec<Adapter>,
    adapters_at: Option<Instant>,
    unavailable: Vec<String>,
}

impl Sampler {
    pub fn new() -> Self {
        let mut unavailable = Vec::new();
        let system = SystemCounters::open(&mut unavailable);
        if system.is_none() {
            unavailable.push("memory page lists and disk rates: performance counters cannot be opened".into());
        }
        let gpu = GpuCounters::open(&mut unavailable);
        if gpu.is_none() {
            unavailable.push("GPU: no GPU performance counters (WDDM 2.0 or later driver needed)".into());
        }
        // SAFETY: takes no pointers.
        let cpus = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        Sampler {
            buf: vec![0; 128 * 1024],
            previous: HashMap::new(),
            at: None,
            system_times: None,
            cpus,
            system,
            gpu,
            gpu_reading: GpuReading::default(),
            gpu_by_id: HashMap::new(),
            gpu_wait: 0,
            gpu_reads: 0,
            adapters: Vec::new(),
            adapters_at: None,
            unavailable,
        }
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn sample(&mut self) -> Sample {
        let mut s = Sample { ts_ms: unix_ms(), unavailable: self.unavailable.clone(), ..Sample::default() };
        let now = Instant::now();
        let elapsed = self.at.map(|t| now.duration_since(t).as_secs_f64()).filter(|&e| e > 0.0);
        let (raw, bad) = processes(&mut self.buf).unwrap_or_else(|e| {
            s.errors.push(e);
            (Vec::new(), 0)
        });
        s.unreadable = bad;
        self.memory(&mut s);
        self.cpu_and_disk(&mut s);

        let started: HashMap<usize, (i64, usize)> = raw.iter().enumerate().map(|(i, r)| (r.info.pid, (r.info.create_time, i))).collect();
        let id = |i: &ProcessInfo| format!("{}-{}", i.pid, i.create_time);
        let mut next = HashMap::with_capacity(raw.len());
        let (mut private, mut private_ws) = (0u64, 0u64);
        for r in &raw {
            let i = &r.info;
            // pid 0 is idle time, not a process
            let Ok(pid) = u32::try_from(i.pid) else { continue };
            if pid == 0 {
                continue;
            }
            #[allow(clippy::cast_sign_loss)]
            let cur = Previous {
                cpu_100ns: (i.kernel_time.max(0) as u64).saturating_add(i.user_time.max(0) as u64),
                read: i.read_bytes.max(0) as u64,
                write: i.write_bytes.max(0) as u64,
            };
            let key = id(i);
            let mut p = Proc {
                id: key.clone(),
                pid,
                parent_id: started
                    .get(&i.parent_pid)
                    .filter(|(t, _)| i.parent_pid != 0 && i.parent_pid != i.pid && *t <= i.create_time)
                    .map(|&(_, at)| id(&raw[at].info)),
                name: r.name.clone(),
                started_ms: u64::try_from(i.create_time).ok().and_then(filetime_ms),
                private_mb: Some(mb(i.private_bytes as u64)),
                ws_mb: Some(mb(i.ws as u64)),
                private_ws_mb: u64::try_from(i.private_ws).ok().map(mb),
                handles: Some(i.handles),
                threads: Some(i.threads),
                ..Proc::default()
            };
            if r.name == COMPRESSION {
                s.system.mem.compressed_mb = Some(mb(i.ws as u64));
            } else {
                private += i.private_bytes as u64;
                private_ws += u64::try_from(i.private_ws).unwrap_or(0);
            }
            if let (Some(e), Some(old)) = (elapsed, self.previous.get(&key)) {
                p.cpu_pct = cur
                    .cpu_100ns
                    .checked_sub(old.cpu_100ns)
                    .filter(|_| self.cpus > 0)
                    .map(|d| (d as f64 / 1e7 / e / f64::from(self.cpus) * 100.0).min(100.0));
                p.read_bps = cur.read.checked_sub(old.read).map(|d| d as f64 / e);
                p.write_bps = cur.write.checked_sub(old.write).map(|d| d as f64 / e);
            }
            next.insert(key, cur);
            s.procs.push(p);
        }
        if !raw.is_empty() {
            s.system.mem.process_private_mb = Some(mb(private));
            s.system.mem.process_private_ws_mb = Some(mb(private_ws));
        }
        self.previous = next;
        self.at = Some(now);
        self.gpu(&mut s);
        s
    }

    fn memory(&mut self, s: &mut Sample) {
        let mem: &mut Memory = &mut s.system.mem;
        let mut info = PERFORMANCE_INFORMATION::default();
        let size = u32::try_from(std::mem::size_of::<PERFORMANCE_INFORMATION>()).unwrap_or(0);
        // SAFETY: `info` is a live struct of exactly `size` bytes.
        if unsafe { GetPerformanceInfo(&raw mut info, size) }.is_ok() {
            let pages = |n: usize| mb(n as u64 * info.PageSize as u64);
            mem.total_mb = pages(info.PhysicalTotal);
            mem.available_mb = pages(info.PhysicalAvailable);
            mem.commit_mb = Some(pages(info.CommitTotal));
            mem.commit_limit_mb = Some(pages(info.CommitLimit));
            mem.cache_mb = Some(pages(info.SystemCache));
            mem.kernel_paged_mb = Some(pages(info.KernelPaged));
            mem.kernel_nonpaged_mb = Some(pages(info.KernelNonpaged));
        } else {
            s.errors.push("GetPerformanceInfo failed".into());
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn cpu_and_disk(&mut self, s: &mut Sample) {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: three valid out pointers.
        if unsafe { GetSystemTimes(Some(&raw mut idle), Some(&raw mut kernel), Some(&raw mut user)) }.is_ok() {
            // kernel time includes idle time
            let (idle, total) = (filetime(idle), filetime(kernel) + filetime(user));
            if let Some((i0, t0)) = self.system_times
                && total > t0
            {
                s.system.cpu_pct = Some((100.0 - idle.saturating_sub(i0) as f64 / (total - t0) as f64 * 100.0).clamp(0.0, 100.0));
            }
            self.system_times = Some((idle, total));
        }
        // SAFETY: takes no pointers.
        s.system.uptime_s = Some(unsafe { GetTickCount64() } / 1000);
        let Some(c) = &mut self.system else { return };
        if !c.query.collect() {
            s.errors.push("memory and disk counters could not be collected".into());
            return;
        }
        let m = &mut s.system.mem;
        let standby: Vec<f64> = c.standby.iter().filter_map(|&h| single(h)).collect();
        m.standby_mb = (standby.len() == 3).then(|| standby.iter().sum::<f64>() / MIB);
        m.modified_mb = single(c.modified).map(|v| v / MIB);
        m.free_mb = single(c.free).map(|v| v / MIB);
        s.system.disk_read_bps = single(c.read);
        s.system.disk_write_bps = single(c.write);
        s.system.disk_busy_pct = values(c.idle)
            .iter()
            .filter(|(n, _)| n != "_Total")
            .map(|(_, idle)| (100.0 - idle).clamp(0.0, 100.0))
            .reduce(f64::max);
    }

    fn gpu(&mut self, s: &mut Sample) {
        let Some(c) = &mut self.gpu else { return };
        if self.gpu_wait == 0 {
            let start = Instant::now();
            if c.query.collect() {
                let engines = values(c.engines);
                let mem = [values(c.proc_dedicated), values(c.proc_shared), values(c.dedicated), values(c.shared), values(c.proc_committed)];
                // adapters change rarely (driver update, eGPU): re-read when an unknown one appears
                let unknown = mem[2].iter().filter_map(|(n, _)| parse_instance(n)).any(|i| !self.adapters.iter().any(|a| a.luid == i.luid));
                if self.adapters_at.is_none_or(|t| unknown && t.elapsed() > Duration::from_secs(60)) {
                    self.adapters = trinetra_gpustats::adapters();
                    self.adapters_at = Some(Instant::now());
                }
                let total = s.system.mem.total_mb;
                let total = if total > 0.0 { total } else { f64::INFINITY };
                let (gpus, by_pid) = gpu_reading(&self.adapters, total, &engines, [&mem[0], &mem[1], &mem[2], &mem[3], &mem[4]]);
                self.gpu_reading = GpuReading { ts_ms: s.ts_ms, gpus, by_pid };
                self.gpu_by_id = s.procs.iter().filter_map(|p| Some((p.id.clone(), *self.gpu_reading.by_pid.get(&p.pid)?))).collect();
                let cost = start.elapsed().as_nanos().div_ceil(GPU_BUDGET.as_nanos());
                // the second read follows at once: utilisation needs two
                self.gpu_reads = self.gpu_reads.saturating_add(1);
                self.gpu_wait = if self.gpu_reads < 2 { 0 } else { u32::try_from(cost).unwrap_or(GPU_MAX_EVERY).clamp(1, GPU_MAX_EVERY) - 1 };
            } else {
                s.errors.push("GPU counters could not be collected".into());
                self.gpu_reading = GpuReading::default();
                self.gpu_by_id.clear();
            }
        } else {
            self.gpu_wait -= 1;
        }
        if self.gpu_reading.ts_ms == 0 {
            return;
        }
        s.gpu_ts_ms = Some(self.gpu_reading.ts_ms);
        s.gpus.clone_from(&self.gpu_reading.gpus);
        s.system.mem.gpu_shared_mb = s.gpus.iter().filter_map(|g| g.shared_used_mb).reduce(|a, b| a + b);
        for p in &mut s.procs {
            if let Some(g) = self.gpu_by_id.get(&p.id) {
                p.gpu_pct = g.util;
                p.vram_mb = g.dedicated_mb;
                p.gpu_shared_mb = g.shared_mb;
            }
        }
    }
}

// ---------------------------------------------------------------- identity

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: an open handle owned by this value, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone, Default)]
struct Version {
    publisher: Option<String>,
    product: Option<String>,
    description: Option<String>,
    version: Option<String>,
}

static VERSIONS: LazyLock<Mutex<HashMap<String, Version>>> = LazyLock::new(Mutex::default);
const MAX_VERSIONS: usize = 512;

pub fn identity(pid: u32, expected_start_ms: Option<i64>) -> Option<Identity> {
    // SAFETY: plain values in, handle out.
    let process = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    if let Some(expected) = expected_start_ms {
        let mut t = [FILETIME::default(); 4];
        let [c, e, k, u] = &mut t;
        // SAFETY: an open process handle and four valid out pointers.
        unsafe { GetProcessTimes(process.0, c, e, k, u) }.ok()?;
        if filetime_ms(filetime(t[0]))?.abs_diff(expected) > 1 {
            return None;
        }
    }
    let mut path = vec![0u16; 32 * 1024];
    let mut len = u32::try_from(path.len()).ok()?;
    // SAFETY: `path` holds `len` characters; `len` is updated to the count written.
    let exe = unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &raw mut len) }
        .ok()
        .map(|()| String::from_utf16_lossy(&path[..(len as usize).min(path.len())]));
    let v = exe.as_deref().map(version_of).unwrap_or_default();
    Some(Identity { user: user_of(&process), exe, publisher: v.publisher, product: v.product, description: v.description, version: v.version })
}

fn user_of(process: &Handle) -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: an open process handle and a valid out pointer.
    unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &raw mut token) }.ok()?;
    let token = Handle(token);
    // TOKEN_USER plus the largest SID fits easily; u64 for alignment
    let mut buf = [0u64; 64];
    let mut len = 0u32;
    // SAFETY: `buf` is writable for the stated number of bytes.
    unsafe { GetTokenInformation(token.0, TokenUser, Some(buf.as_mut_ptr().cast()), u32::try_from(std::mem::size_of_val(&buf)).ok()?, &raw mut len) }.ok()?;
    // SAFETY: on success the buffer begins with a TOKEN_USER whose SID points into `buf`.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
    let (mut n, mut d) = (257u32, 257u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: `sid` is valid while `buf` lives; both buffers hold the stated character counts.
    unsafe { LookupAccountSidW(PCWSTR::null(), sid, Some(PWSTR(name.as_mut_ptr())), &raw mut n, Some(PWSTR(domain.as_mut_ptr())), &raw mut d, &raw mut kind) }.ok()?;
    Some(String::from_utf16_lossy(&name[..(n as usize).min(name.len())])).filter(|s| !s.is_empty())
}

fn version_of(exe: &str) -> Version {
    if let Some(v) = VERSIONS.lock().ok().and_then(|c| c.get(exe).cloned()) {
        return v;
    }
    let v = read_version(exe).unwrap_or_default();
    if let Ok(mut cache) = VERSIONS.lock() {
        if cache.len() >= MAX_VERSIONS {
            cache.clear();
        }
        cache.insert(exe.to_owned(), v.clone());
    }
    v
}

fn read_version(exe: &str) -> Option<Version> {
    let path = HSTRING::from(exe);
    // SAFETY: `path` is NUL-terminated and alive for the call.
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 || size > 1 << 20 {
        return None;
    }
    let mut block = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `block` holds at least `size` bytes.
    unsafe { GetFileVersionInfoW(&path, None, size, block.as_mut_ptr().cast()) }.ok()?;
    let start = block.as_ptr() as usize;
    let end = start + block.len() * 8;
    // a value inside the block: (address, length as reported by VerQueryValueW)
    let query = |key: &str| -> Option<(usize, usize)> {
        let key = HSTRING::from(key);
        let mut p = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: `block` holds the version resource; `p` and `len` are valid out pointers.
        let ok = unsafe { VerQueryValueW(block.as_ptr().cast(), &key, &raw mut p, &raw mut len) }.as_bool();
        (ok && len > 0 && (p as usize) >= start && (p as usize) < end).then_some((p as usize, len as usize))
    };
    // UTF-16 units from a checked address, never beyond the block
    let units = |at: usize, n: usize| -> Option<&[u16]> {
        // SAFETY: the range is inside `block` (clamped to its end) and u16-aligned (checked).
        at.is_multiple_of(2).then(|| unsafe { std::slice::from_raw_parts(at as *const u16, n.min((end - at) / 2)) })
    };
    let declared = query(r"\VarFileInfo\Translation").filter(|&(_, len)| len >= 4).and_then(|(p, _)| units(p, 2)).filter(|t| t.len() == 2);
    let mut languages: Vec<String> = declared.map(|t| format!("{:04x}{:04x}", t[0], t[1])).into_iter().collect();
    languages.extend(["040904b0", "040904e4", "000004b0"].map(str::to_owned));
    let field = |name: &str| {
        languages.iter().find_map(|lang| {
            let (p, len) = query(&format!(r"\StringFileInfo\{lang}\{name}"))?;
            let text = units(p, len)?;
            let text = String::from_utf16_lossy(text.split(|&c| c == 0).next().unwrap_or_default()).trim().to_owned();
            (!text.is_empty()).then_some(text)
        })
    };
    Some(Version {
        publisher: field("CompanyName"),
        product: field("ProductName"),
        description: field("FileDescription"),
        version: field("ProductVersion").or_else(|| field("FileVersion")),
    })
}

// ---------------------------------------------------------------- services

pub fn services() -> HashMap<u32, Vec<Service>> {
    let mut out: HashMap<u32, Vec<Service>> = HashMap::new();
    // SAFETY: null machine and database names mean the local, active database.
    let Ok(scm) = (unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) }) else { return out };
    // 256 KB is the documented maximum for this call; u64 for alignment
    let mut buf = vec![0u64; 32 * 1024];
    let mut resume = 0u32;
    for _ in 0..16 {
        let (mut needed, mut count) = (0u32, 0u32);
        // SAFETY: the slice covers exactly `buf`; the other pointers are valid out parameters.
        let result = unsafe {
            let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len() * 8);
            EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_ACTIVE, Some(bytes), &raw mut needed, &raw mut count, Some(&raw mut resume), PCWSTR::null())
        };
        let n = (count as usize).min(buf.len() * 8 / std::mem::size_of::<ENUM_SERVICE_STATUS_PROCESSW>());
        for i in 0..n {
            // SAFETY: the call wrote `count` entries at the start of `buf`.
            let e = unsafe { &*buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>().add(i) };
            let pid = e.ServiceStatusProcess.dwProcessId;
            if pid == 0 || e.lpServiceName.is_null() || e.lpDisplayName.is_null() {
                continue;
            }
            // SAFETY: non-null NUL-terminated strings inside `buf`, which is unchanged until here.
            let (name, display) = unsafe { (e.lpServiceName.to_string(), e.lpDisplayName.to_string()) };
            if let (Ok(name), Ok(display)) = (name, display) {
                out.entry(pid).or_default().push(Service { name, display });
            }
        }
        // ERROR_MORE_DATA: continue from `resume`
        if !matches!(&result, Err(e) if e.code().0 & 0xffff == 234) || count == 0 {
            break;
        }
    }
    // SAFETY: the handle opened above, closed once.
    let _ = unsafe { CloseServiceHandle(scm) };
    out
}

// ---------------------------------------------------------------- TCP

/// The owner-PID TCP or UDP table of one address family as raw bytes (row count first); `None` when
/// it can't be read, also because it kept growing.
fn socket_table(family: u32, udp: bool) -> Option<Vec<u32>> {
    let read = |buf: Option<*mut core::ffi::c_void>, size: &mut u32| {
        // SAFETY: no buffer (the documented size query), or one of at least `size` bytes.
        unsafe {
            if udp {
                GetExtendedUdpTable(buf, size, false, family, UDP_TABLE_OWNER_PID, 0)
            } else {
                GetExtendedTcpTable(buf, size, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
            }
        }
    };
    let mut size = 0u32;
    read(None, &mut size);
    for _ in 0..4 {
        if size == 0 || size as usize > MAX_BUFFER {
            break;
        }
        // room for connections made since the size query
        size += 4096;
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        match read(Some(buf.as_mut_ptr().cast()), &mut size) {
            0 => return Some(buf),
            122 => {} // ERROR_INSUFFICIENT_BUFFER: `size` now says how much
            _ => break,
        }
    }
    None
}

pub fn port_owner(port: u16, udp: bool) -> Result<Option<u32>, &'static str> {
    const FAILED: &str = "the socket table couldn't be read";
    // in network byte order in the low 16 bits
    let wanted = u32::from(port.to_be());
    let (v4, v6) = (socket_table(2, udp).ok_or(FAILED)?, || socket_table(23, udp).ok_or(FAILED));
    Ok(if udp {
        match rows::<MIB_UDPROW_OWNER_PID>(&v4).find(|r| r.dwLocalPort == wanted) {
            Some(r) => Some(r.dwOwningPid),
            None => rows::<MIB_UDP6ROW_OWNER_PID>(&v6()?).find(|r| r.dwLocalPort == wanted).map(|r| r.dwOwningPid),
        }
    } else {
        match rows::<MIB_TCPROW_OWNER_PID>(&v4).find(|r| r.dwLocalPort == wanted) {
            Some(r) => Some(r.dwOwningPid),
            None => rows::<MIB_TCP6ROW_OWNER_PID>(&v6()?).find(|r| r.dwLocalPort == wanted).map(|r| r.dwOwningPid),
        }
    })
}

/// `SYSTEM_PROCESS_ID_INFORMATION`: the kernel fills in the image path of the given pid. Like the
/// process list above not a documented structure; anything unexpected is `None`.
#[repr(C)]
struct ProcessIdInfo {
    pid: usize,
    name_bytes: u16,
    name_capacity: u16,
    name_ptr: *mut u16,
}

pub fn can_open(pid: u32) -> bool {
    // SAFETY: plain values in, handle out (closed at once).
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map(Handle).is_ok()
}

pub fn protected_name(pid: u32) -> Option<String> {
    if can_open(pid) {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut info = ProcessIdInfo { pid: pid as usize, name_bytes: 0, name_capacity: 2048, name_ptr: path.as_mut_ptr() };
    // SAFETY: `info` has the size stated and points to `name_capacity` writable bytes; both live
    // through the call. 88 is SystemProcessIdInformation.
    let status = unsafe {
        NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(88), (&raw mut info).cast(), u32::try_from(std::mem::size_of::<ProcessIdInfo>()).ok()?, std::ptr::null_mut())
    };
    if status.is_err() {
        return None;
    }
    let path = String::from_utf16(path.get(..usize::from(info.name_bytes) / 2)?).ok()?;
    path.rsplit('\\').next().filter(|n| !n.is_empty() && path.starts_with('\\')).map(str::to_owned)
}

/// The rows after the leading count, bounded by the buffer.
fn rows<T: Copy>(table: &[u32]) -> impl Iterator<Item = T> + '_ {
    let fits = (table.len().saturating_sub(1) * 4) / std::mem::size_of::<T>();
    let n = table.first().map_or(0, |&n| (n as usize).min(fits));
    // SAFETY: row `i < n` lies inside `table` after the 4-byte count; `T` is a plain struct of
    // 32-bit integers and byte arrays, read without alignment requirements.
    (0..n).map(move |i| unsafe { table.as_ptr().add(1).cast::<T>().add(i).read_unaligned() })
}

pub fn tcp_rows() -> Vec<TcpRow> {
    const AF_INET: u32 = 2;
    const AF_INET6: u32 = 23;
    // MIB_TCP_STATE: 2 = listen, 5 = established
    let state = |s: u32| match s {
        2 => TcpState::Listen,
        5 => TcpState::Established,
        _ => TcpState::Other,
    };
    // ports are in network byte order in the low 16 bits
    #[allow(clippy::cast_possible_truncation)]
    let port = |p: u32| u16::from_be(p as u16);
    let v4 = |a: u32| IpAddr::from(a.to_ne_bytes());
    let mut out: Vec<TcpRow> = rows::<MIB_TCPROW_OWNER_PID>(&socket_table(AF_INET, false).unwrap_or_default())
        .map(|r| TcpRow {
            local: SocketAddr::new(v4(r.dwLocalAddr), port(r.dwLocalPort)),
            remote: SocketAddr::new(v4(r.dwRemoteAddr), port(r.dwRemotePort)),
            state: state(r.dwState),
            pid: r.dwOwningPid,
        })
        .collect();
    out.extend(rows::<MIB_TCP6ROW_OWNER_PID>(&socket_table(AF_INET6, false).unwrap_or_default()).map(|r| TcpRow {
        local: SocketAddr::new(IpAddr::from(r.ucLocalAddr), port(r.dwLocalPort)),
        remote: SocketAddr::new(IpAddr::from(r.ucRemoteAddr), port(r.dwRemotePort)),
        state: state(r.dwState),
        pid: r.dwOwningPid,
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_counters_are_aggregated_and_impossible_values_dropped() {
        let adapter = Adapter { luid: 1, name: "GPU".into(), vendor_id: 0, device_id: 0, dedicated_bytes: 12288 << 20, software: false };
        let e = |pid: u32, node: u32, t: &str, v: f64| (format!("pid_{pid}_luid_0x00000000_0x00000001_phys_0_eng_{node}_engtype_{t}"), v);
        let m = |pid: u32, mib: f64| (format!("pid_{pid}_luid_0x00000000_0x00000001_phys_0"), mib * MIB);
        let a = |mib: f64| vec![("luid_0x00000000_0x00000001_phys_0".to_owned(), mib * MIB)];
        let engines = vec![e(1, 0, "3D", 20.0), e(2, 0, "3D", 30.0), e(2, 1, "Copy", 70.0), e(1, 2, "Copy", 5.0)];
        // 3 is within the adapter's 12 GB, but the whole adapter has only 4 GB in use
        let pd = vec![m(1, 766_617.0), m(2, 100.0), m(3, 5130.0), m(4, 3900.0), (m(4, 0.02).0.replace("0x00000001_phys", "0x00000002_phys"), 0.02 * MIB)];
        let (gpus, procs) = gpu_reading(&[adapter], 16000.0, &engines, [&pd, &[], &a(4000.0), &a(99_999.0), &[m(2, 60.0), m(4, 700.0)]]);
        assert_eq!(gpus[0].util_pct, Some(70.0));
        assert_eq!(gpus[0].engines, vec![("3D".to_owned(), 50.0), ("Copy".to_owned(), 70.0)]);
        assert_eq!((gpus[0].dedicated_used_mb, gpus[0].shared_used_mb), (Some(4000.0), None));
        assert_eq!((procs[&1].dedicated_mb, procs[&1].util), (None, Some(20.0)));
        // 4 fits the adapter, but it committed only 700 MB
        assert!(procs.get(&4).is_none_or(|p| p.dedicated_mb.is_none()));
        assert!(procs.get(&3).is_none_or(|p| p.dedicated_mb.is_none()));
        assert_eq!((procs[&2].dedicated_mb, procs[&2].util), (Some(100.0), Some(70.0)));
    }

    #[test]
    fn malformed_process_list_does_not_panic() {
        assert_eq!(parse(&[]).1, 1);
        // an entry pointing outside the buffer
        let mut buf = vec![0u64; std::mem::size_of::<ProcessInfo>() / 8];
        buf[0] = 0xFFFF_FFF0;
        assert_eq!(parse(&buf).0.len(), 1);
        assert!(parse(&buf).1 > 0);
    }
}
