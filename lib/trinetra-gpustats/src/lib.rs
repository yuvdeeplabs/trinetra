//! GPU utilisation and memory for any vendor on Windows, without a vendor SDK or privileges.
//!
//! - Adapters: the DirectX adapter registry (`HKLM\SOFTWARE\Microsoft\DirectX\{…}`), which maps an
//!   adapter LUID to its description, PCI vendor and device id and dedicated memory.
//! - Counters: the WDDM performance counters Task Manager uses (`GPU Engine`, `GPU Adapter Memory`,
//!   `GPU Process Memory`), read through PDH with English counter names (locale independent).
//!
//! Utilisation follows Task Manager: for each engine type, the sum over its engines; the adapter
//! (or process) value is the busiest engine type. Power is not exposed by these counters: it stays
//! unknown here (vendor tools such as nvidia-smi may add it).
//!
//! Elsewhere every function reports "unsupported"; Linux uses DRM sysfs in the main crate.

#![allow(unsafe_code)]

pub mod nvml;

use std::collections::HashMap;

/// A graphics adapter known to DirectX.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// Locally unique id of this boot (high 32 bits, low 32 bits)
    pub luid: u64,
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    /// Dedicated video memory, bytes (0 for integrated GPUs that only share system memory)
    pub dedicated_bytes: u64,
    /// Microsoft Basic Render Driver (CPU rendering)
    pub software: bool,
}

/// One adapter at one moment. `None` = the counter was not available.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdapterSample {
    pub luid: u64,
    pub util_pct: Option<f64>,
    /// Engine type of the busiest engine ("3D", "Compute_0", "VideoDecode", ...)
    pub busiest_engine: Option<String>,
    pub dedicated_used: Option<u64>,
    pub shared_used: Option<u64>,
}

/// One process on one adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessSample {
    pub pid: u32,
    pub luid: u64,
    pub util_pct: f64,
    pub dedicated_used: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub adapters: Vec<AdapterSample>,
    pub processes: Vec<ProcessSample>,
}

/// Parsed counter instance: `pid_1234_luid_0x00000000_0x00012B05_phys_0_eng_3_engtype_3D`,
/// `pid_1234_luid_0x…_0x…_phys_0` or `luid_0x…_0x…_phys_0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    pub pid: Option<u32>,
    pub luid: u64,
    pub engine_type: Option<String>,
}

#[must_use]
pub fn parse_instance(s: &str) -> Option<Instance> {
    let (pid, rest) = match s.strip_prefix("pid_") {
        Some(r) => {
            let (p, r) = r.split_once('_')?;
            (Some(p.parse().ok()?), r)
        }
        None => (None, s),
    };
    let rest = rest.strip_prefix("luid_")?;
    let mut it = rest.splitn(3, '_');
    let hex = |h: &str| u32::from_str_radix(h.strip_prefix("0x").or_else(|| h.strip_prefix("0X"))?, 16).ok();
    let hi = hex(it.next()?)?;
    let lo = hex(it.next()?)?;
    let engine_type = it.next().and_then(|r| r.split_once("engtype_")).map(|(_, t)| t.to_owned());
    Some(Instance { pid, luid: (u64::from(hi) << 32) | u64::from(lo), engine_type })
}

/// Builds a sample from raw counter arrays (instance name, value).
#[must_use]
pub fn aggregate(engines: &[(String, f64)], process_mem: &[(String, f64)], adapter_dedicated: &[(String, f64)], adapter_shared: &[(String, f64)]) -> Sample {
    // (luid, engine type) -> sum; (pid, luid, engine type) -> sum
    let mut by_type: HashMap<(u64, String), f64> = HashMap::new();
    let mut proc_type: HashMap<(u32, u64, String), f64> = HashMap::new();
    for (name, v) in engines {
        let Some(i) = parse_instance(name) else { continue };
        let Some(t) = i.engine_type else { continue };
        *by_type.entry((i.luid, t.clone())).or_default() += v;
        if let Some(pid) = i.pid {
            *proc_type.entry((pid, i.luid, t)).or_default() += v;
        }
    }
    let mut adapters: HashMap<u64, AdapterSample> = HashMap::new();
    for ((luid, t), v) in by_type {
        let a = adapters.entry(luid).or_insert_with(|| AdapterSample { luid, ..AdapterSample::default() });
        if a.util_pct.is_none_or(|u| v > u) {
            a.util_pct = Some(v.min(100.0));
            a.busiest_engine = (v > 0.0).then_some(t);
        }
    }
    for (list, shared) in [(adapter_dedicated, false), (adapter_shared, true)] {
        for (name, v) in list {
            let Some(i) = parse_instance(name) else { continue };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let b = Some(v.max(0.0) as u64);
            let a = adapters.entry(i.luid).or_insert_with(|| AdapterSample { luid: i.luid, ..AdapterSample::default() });
            if shared {
                a.shared_used = b;
            } else {
                a.dedicated_used = b;
            }
        }
    }
    let mut procs: HashMap<(u32, u64), ProcessSample> = HashMap::new();
    for ((pid, luid, _), v) in proc_type {
        let p = procs.entry((pid, luid)).or_insert(ProcessSample { pid, luid, util_pct: 0.0, dedicated_used: None });
        p.util_pct = p.util_pct.max(v.min(100.0));
    }
    for (name, v) in process_mem {
        let Some(Instance { pid: Some(pid), luid, .. }) = parse_instance(name) else { continue };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let b = v.max(0.0) as u64;
        procs.entry((pid, luid)).or_insert(ProcessSample { pid, luid, util_pct: 0.0, dedicated_used: None }).dedicated_used = Some(b);
    }
    let mut adapters: Vec<_> = adapters.into_values().collect();
    adapters.sort_by_key(|a| a.luid);
    let mut processes: Vec<_> = procs.into_values().collect();
    processes.sort_by_key(|p| (p.luid, p.pid));
    Sample { adapters, processes }
}

#[cfg(windows)]
mod imp {
    use super::{Adapter, Sample, aggregate};
    use windows::Win32::System::Performance::{
        PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
        PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    };
    use windows::core::{HSTRING, PCWSTR};

    /// Largest counter array accepted (bytes): bounds memory if a machine reports a huge number of
    /// GPU engine instances.
    const MAX_ARRAY: u32 = 16 << 20;
    const PDH_FMT_NOCAP100: u32 = 0x8000;
    const PDH_CSTATUS_VALID_DATA: u32 = 0;
    const PDH_CSTATUS_NEW_DATA: u32 = 1;

    pub fn perf_data(luid: u64) -> Option<super::PerfData> {
        use windows::Wdk::Graphics::Direct3D::{
            D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid,
            D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA,
        };
        use windows::Win32::Foundation::LUID;
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let mut open = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: LUID { LowPart: luid as u32, HighPart: (luid >> 32) as i32 }, hAdapter: 0 };
        // SAFETY: `open` is a live, initialised struct of the documented type; on success the kernel
        // writes an adapter handle into it, which is closed below on every path.
        if unsafe { D3DKMTOpenAdapterFromLuid(&raw mut open) }.is_err() {
            return None;
        }
        let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
        let mut q = D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: (&raw mut perf).cast(),
            #[allow(clippy::cast_possible_truncation)]
            PrivateDriverDataSize: std::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
        };
        // SAFETY: the handle is open; the output buffer is `perf`, a live struct of exactly the size
        // passed, which the kernel fills for this query type.
        let ok = unsafe { D3DKMTQueryAdapterInfo(&raw mut q) }.is_ok();
        let close = D3DKMT_CLOSEADAPTER { hAdapter: open.hAdapter };
        // SAFETY: closes the handle opened above, exactly once
        let _ = unsafe { D3DKMTCloseAdapter(&raw const close) };
        // the driver leaves fields it does not report at zero: zero is "not reported", not a reading
        ok.then(|| super::PerfData {
            temp_c: (perf.Temperature > 0).then(|| f64::from(perf.Temperature) / 10.0),
            fan_rpm: (perf.FanRPM > 0).then(|| f64::from(perf.FanRPM)),
            power_pct: (perf.Power > 0).then(|| f64::from(perf.Power) / 10.0),
        })
    }

    pub fn adapters() -> Vec<Adapter> {
        let Ok(root) = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\DirectX") else { return vec![] };
        let Ok(keys) = root.keys() else { return vec![] };
        let mut out = vec![];
        for k in keys.take(64) {
            let Ok(key) = root.open(&k) else { continue };
            let (Ok(luid), Ok(name)) = (key.get_u64("AdapterLuid"), key.get_string("Description")) else { continue };
            let vendor_id = key.get_u32("VendorId").unwrap_or(0);
            out.push(Adapter {
                luid,
                name,
                vendor_id,
                device_id: key.get_u32("DeviceId").unwrap_or(0),
                dedicated_bytes: key.get_u64("DedicatedVideoMemory").unwrap_or(0),
                software: vendor_id == 0x1414,
            });
        }
        out
    }

    pub struct Counters {
        query: PDH_HQUERY,
        engines: PDH_HCOUNTER,
        process_mem: Option<PDH_HCOUNTER>,
        dedicated: Option<PDH_HCOUNTER>,
        shared: Option<PDH_HCOUNTER>,
    }

    impl Counters {
        pub fn open() -> Result<Self, String> {
            let mut query = PDH_HQUERY::default();
            // SAFETY: a null data source means the live system; `query` is a valid out pointer.
            let r = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &raw mut query) };
            if r != 0 {
                return Err(format!("PdhOpenQuery failed (0x{r:08x})"));
            }
            let add = |path: &str| -> Option<PDH_HCOUNTER> {
                let p = HSTRING::from(path);
                let mut h = PDH_HCOUNTER::default();
                // SAFETY: `query` is open; `p` is a NUL-terminated wide string alive for the call;
                // `h` is a valid out pointer.
                let r = unsafe { PdhAddEnglishCounterW(query, PCWSTR(p.as_ptr()), 0, &raw mut h) };
                (r == 0).then_some(h)
            };
            let Some(engines) = add(r"\GPU Engine(*)\Utilization Percentage") else {
                // SAFETY: `query` was opened above and is not used again.
                unsafe { PdhCloseQuery(query) };
                return Err("GPU Engine performance counters not present (WDDM 2.0 or later driver needed)".into());
            };
            let c = Counters {
                query,
                engines,
                process_mem: add(r"\GPU Process Memory(*)\Dedicated Usage"),
                dedicated: add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                shared: add(r"\GPU Adapter Memory(*)\Shared Usage"),
            };
            // utilisation is a rate: the first collection only sets the baseline
            // SAFETY: `query` is open.
            unsafe { PdhCollectQueryData(c.query) };
            Ok(c)
        }

        pub fn sample(&mut self) -> Result<Sample, String> {
            // SAFETY: `self.query` is open for the lifetime of `self`.
            let r = unsafe { PdhCollectQueryData(self.query) };
            if r != 0 {
                return Err(format!("PdhCollectQueryData failed (0x{r:08x})"));
            }
            let get = |h: Option<PDH_HCOUNTER>| h.map(array).unwrap_or_default();
            Ok(aggregate(&array(self.engines), &get(self.process_mem), &get(self.dedicated), &get(self.shared)))
        }
    }

    impl Drop for Counters {
        fn drop(&mut self) {
            // SAFETY: `self.query` is open and closed exactly once; its counters close with it.
            unsafe { PdhCloseQuery(self.query) };
        }
    }

    fn array(h: PDH_HCOUNTER) -> Vec<(String, f64)> {
        let fmt = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100);
        for _ in 0..3 {
            let (mut size, mut n) = (0u32, 0u32);
            // SAFETY: size query: no buffer, valid out pointers, as documented for this function.
            let r = unsafe { PdhGetFormattedCounterArrayW(h, fmt, &raw mut size, &raw mut n, None) };
            if r != PDH_MORE_DATA || size == 0 || size > MAX_ARRAY {
                return vec![];
            }
            // u64 elements: the items hold pointers and f64, so the buffer must be 8-byte aligned
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            // SAFETY: `buf` holds at least `size` bytes, aligned for the item type, and outlives the
            // call; PDH writes at most `size` bytes (it returns PDH_MORE_DATA otherwise).
            let r = unsafe { PdhGetFormattedCounterArrayW(h, fmt, &raw mut size, &raw mut n, Some(items)) };
            if r == PDH_MORE_DATA {
                continue; // instances appeared between the two calls
            }
            if r != 0 {
                return vec![];
            }
            let mut out = Vec::with_capacity(n as usize);
            for i in 0..n as usize {
                // SAFETY: PDH wrote `n` items at the start of `buf`; names point into `buf`.
                let it = unsafe { &*items.add(i) };
                if !matches!(it.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
                    continue;
                }
                // SAFETY: CStatus says the value is valid and PDH_FMT_DOUBLE selects the f64 field;
                // `szName` is a NUL-terminated string inside `buf`.
                let (v, name) = unsafe { (it.FmtValue.Anonymous.doubleValue, it.szName.to_string()) };
                if let Ok(name) = name {
                    out.push((name, v));
                }
            }
            return out;
        }
        vec![]
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Adapter, Sample};

    pub fn perf_data(_: u64) -> Option<super::PerfData> {
        None
    }

    pub fn adapters() -> Vec<Adapter> {
        vec![]
    }

    pub struct Counters;

    impl Counters {
        pub fn open() -> Result<Self, String> {
            Err("WDDM GPU counters exist only on Windows".into())
        }

        pub fn sample(&mut self) -> Result<Sample, String> {
            Err("unsupported".into())
        }
    }
}

/// Adapters known to DirectX (Windows; empty elsewhere). Entries can be left over from an earlier
/// boot: only those whose LUID appears in the counters are live.
#[must_use]
/// Sensor readings the display driver reports for one adapter (Windows: the same source Task
/// Manager uses). `None` = the driver does not report it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfData {
    pub temp_c: Option<f64>,
    pub fan_rpm: Option<f64>,
    /// Power as a share of the board's limit (%)
    pub power_pct: Option<f64>,
}

/// Driver-reported temperature, fan and power share of the adapter `luid`; None when the OS or the
/// driver does not provide them (always None outside Windows).
#[must_use]
pub fn perf_data(luid: u64) -> Option<PerfData> {
    imp::perf_data(luid)
}

pub fn adapters() -> Vec<Adapter> {
    imp::adapters()
}

/// An open set of GPU counters. Not `Send`: create and use it on one thread.
pub struct Counters(imp::Counters);

impl Counters {
    /// # Errors
    /// When the counters are not present (not Windows, or a pre-WDDM 2.0 driver).
    pub fn open() -> Result<Self, String> {
        imp::Counters::open().map(Counters)
    }

    /// Utilisation since the previous call, and memory now.
    ///
    /// # Errors
    /// When the counters can't be collected.
    pub fn sample(&mut self) -> Result<Sample, String> {
        self.0.sample()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances() {
        let i = parse_instance("pid_1234_luid_0x00000000_0x00012B05_phys_0_eng_3_engtype_Compute_0").unwrap();
        assert_eq!((i.pid, i.luid, i.engine_type.as_deref()), (Some(1234), 0x12b05, Some("Compute_0")));
        let a = parse_instance("luid_0x00000001_0x000143D6_phys_0").unwrap();
        assert_eq!((a.pid, a.luid, a.engine_type), (None, 0x1_0001_43d6, None));
        assert_eq!(parse_instance("_Total"), None);
        assert_eq!(parse_instance("pid_x_luid_0x0_0x1"), None);
    }

    #[test]
    fn aggregation_follows_task_manager() {
        let e = |pid: u32, eng: u32, t: &str, v: f64| (format!("pid_{pid}_luid_0x00000000_0x00012B05_phys_0_eng_{eng}_engtype_{t}"), v);
        // two processes on 3D (sum 50), one on two compute engines (30 + 30 = 60): adapter = 60 (Compute)
        let engines = vec![e(1, 0, "3D", 20.0), e(2, 0, "3D", 30.0), e(3, 1, "Compute_0", 30.0), e(3, 2, "Compute_0", 30.0), e(1, 4, "Copy", 5.0)];
        let mem = vec![("pid_3_luid_0x00000000_0x00012B05_phys_0".to_owned(), 4096.0)];
        let ded = vec![("luid_0x00000000_0x00012B05_phys_0".to_owned(), 8192.0)];
        let s = aggregate(&engines, &mem, &ded, &[]);
        assert_eq!(s.adapters.len(), 1);
        let a = &s.adapters[0];
        assert_eq!((a.util_pct, a.busiest_engine.as_deref(), a.dedicated_used, a.shared_used), (Some(60.0), Some("Compute_0"), Some(8192), None));
        let p3 = s.processes.iter().find(|p| p.pid == 3).unwrap();
        assert_eq!((p3.util_pct, p3.dedicated_used), (60.0, Some(4096)));
        let p1 = s.processes.iter().find(|p| p.pid == 1).unwrap();
        assert_eq!((p1.util_pct, p1.dedicated_used), (20.0, None));
    }

    /// Reads the live counters (Windows): prints adapters and the busiest processes.
    #[test]
    #[ignore = "reads this machine's GPU counters"]
    fn live() {
        for a in adapters() {
            println!("adapter {:#x} {} {:04x}:{:04x} {} MB software {}", a.luid, a.name, a.vendor_id, a.device_id, a.dedicated_bytes >> 20, a.software);
        }
        let mut c = Counters::open().unwrap();
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let t = std::time::Instant::now();
            let s = c.sample().unwrap();
            println!("sample in {:.1} ms: {} adapters, {} processes", t.elapsed().as_secs_f64() * 1e3, s.adapters.len(), s.processes.len());
            for a in &s.adapters {
                println!("  {:#x} util {:?} ({:?}) dedicated {:?} MB shared {:?} MB", a.luid, a.util_pct, a.busiest_engine, a.dedicated_used.map(|b| b >> 20), a.shared_used.map(|b| b >> 20));
            }
            let mut p = s.processes.clone();
            p.sort_by(|a, b| b.util_pct.total_cmp(&a.util_pct));
            for p in p.iter().take(4) {
                println!("  pid {} on {:#x}: {:.1}% {:?} MB", p.pid, p.luid, p.util_pct, p.dedicated_used.map(|b| b >> 20));
            }
        }
    }
}

#[cfg(test)]
mod perf_live {
    /// Driver sensor readings of this machine's adapters (run on demand).
    #[test]
    #[ignore = "reads this machine's adapters"]
    fn perf_data_live() {
        for a in super::adapters() {
            println!("{} ({:#x}): {:?}", a.name, a.luid, super::perf_data(a.luid));
        }
        if let Ok(n) = super::nvml::Nvml::open() {
            println!("NVML: {:?}", n.sample());
        }
    }
}
