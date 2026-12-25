//! Platform GPU collectors behind one interface. `hw` composes whichever of them this system has;
//! nothing outside this file knows which OS or vendor a reading came from (only the `collector`
//! label it shows the user).
//!
//! | Source       | Platforms | Vendors                | Utilization | Memory       | Power | Per process |
//! |--------------|-----------|------------------------|-------------|--------------|-------|-------------|
//! | `Wddm`       | Windows   | any (WDDM driver)      | yes         | dedicated    | no    | yes         |
//! | `Drm`        | Linux     | AMD (amdgpu); Intel listed, counters unknown | AMD | AMD VRAM | AMD hwmon | no |
//! | `AppleIoreg` | macOS     | Apple Silicon, Mac GPUs with IOAccelerator statistics | yes | in use | no | no |
//! | `Nvml`       | Windows, Linux | NVIDIA (driver's NVML, loaded at run time) | yes | yes | yes | GPU holders |
//! | `NvidiaSmi`  | any       | NVIDIA, only when NVML can't be loaded (hidden subprocess) | yes | yes | yes | GPU holders |
//!
//! Every field a source does not provide stays `None` (unknown), never 0. Sources are opened in
//! order: OS counters first, then vendor tools, which add what the OS lacks (e.g. NVIDIA power on
//! Windows) to the same device when its PCI id identifies it unambiguously.

#![allow(clippy::map_unwrap_or, clippy::doc_markdown)]

use super::hw::{Device, GpuSample, ProcGpu};
use std::process::Command;
use std::time::{Duration, Instant};

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// nvidia-smi's process list changes slowly: read it this often
const SMI_PIDS_PERIOD: Duration = Duration::from_secs(10);

/// One reading of one source. Device indices are the source's own (into `devices()`).
#[derive(Default)]
pub struct Reading {
    pub gpus: Vec<GpuSample>,
    /// Per-process GPU use (authoritative: a process absent here uses no GPU)
    pub procs: Option<Vec<(u32, ProcGpu)>>,
    /// Processes holding a GPU context (presence only)
    pub holders: Option<Vec<u32>>,
}

pub trait GpuSource {
    fn devices(&self) -> &[Device];
    /// What this source contributes, for the user's list of available sources
    fn describe(&self) -> String;
    /// Whether this source reports power for its device `i`
    fn power(&self, _i: usize) -> bool {
        false
    }
    /// `per_process_known`: an earlier source already reports per-process use (skip costly lists)
    fn read(&mut self, ts_ns: i64, per_process_known: bool) -> Reading;
}

/// Opens every source this system has. Returns them with the reasons others are unavailable.
pub fn open_all() -> (Vec<Box<dyn GpuSource>>, Vec<String>) {
    let mut out: Vec<Box<dyn GpuSource>> = vec![];
    let mut unavailable = vec![];
    // NVIDIA: the driver's library in-process; its command-line tool only as a fallback
    let nvidia = Nvml::open().or_else(|nvml_err| NvidiaSmi::open().map_err(|smi_err| smi_err.map(|s| format!("{s}; {}", nvml_err.unwrap_or_default()))));
    for opened in [Wddm::open(), Drm::open(), AppleIoreg::open(), nvidia] {
        match opened {
            Ok(s) => out.push(s),
            Err(Some(why)) => unavailable.push(why),
            Err(None) => {} // not applicable on this OS
        }
    }
    (out, unavailable)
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

#[must_use]
pub fn vendor_name(id: u32) -> Option<&'static str> {
    match id {
        0x10de => Some("NVIDIA"),
        0x1002 | 0x1022 => Some("AMD"),
        0x8086 => Some("Intel"),
        0x106b => Some("Apple"),
        0x5143 => Some("Qualcomm"),
        0x1414 => Some("Microsoft (virtual)"),
        _ => None,
    }
}

// ---------- NVIDIA: NVML (in-process, no subprocess) ----------

struct Nvml {
    lib: trinetra_gpustats::nvml::Nvml,
    devices: Vec<Device>,
    pids: Option<Vec<u32>>,
    last_pids: Option<Instant>,
}

impl Nvml {
    fn open() -> Result<Box<dyn GpuSource>, Option<String>> {
        let lib = trinetra_gpustats::nvml::Nvml::open().map_err(Some)?;
        let devices: Vec<Device> = lib
            .devices()
            .into_iter()
            .map(|d| Device {
                hwid: (d.device_id != 0).then(|| format!("pci:{:04x}:{:04x}", d.vendor_id, d.device_id)),
                name: d.name,
                collector: "NVML".into(),
                luid: None,
            })
            .collect();
        if devices.is_empty() {
            return Err(Some("NVIDIA: NVML lists no GPU".into()));
        }
        Ok(Box::new(Self { lib, devices, pids: None, last_pids: None }))
    }
}

impl GpuSource for Nvml {
    fn devices(&self) -> &[Device] {
        &self.devices
    }
    fn describe(&self) -> String {
        format!("NVIDIA NVML ({} GPU; utilization, memory, board power; driver library, no subprocess)", self.devices.len())
    }
    fn power(&self, _: usize) -> bool {
        true
    }
    #[allow(clippy::cast_precision_loss)]
    fn read(&mut self, ts_ns: i64, per_process_known: bool) -> Reading {
        let gpus = self
            .lib
            .sample()
            .into_iter()
            .enumerate()
            .map(|(device, s)| GpuSample {
                ts_ns,
                device,
                util_pct: s.util_pct,
                mem_used_mb: s.mem_used.map(|b| b as f64 / 1_048_576.0),
                mem_total_mb: s.mem_total.map(|b| b as f64 / 1_048_576.0),
                power_w: s.power_w,
                temp_c: s.temp_c,
                clock_mhz: s.clock_mhz,
                fan_pct: s.fan_pct,
                power_limit_w: s.power_limit_w,
            })
            .collect();
        if !per_process_known && self.last_pids.is_none_or(|t| t.elapsed() >= SMI_PIDS_PERIOD) {
            self.last_pids = Some(Instant::now());
            self.pids = self.lib.compute_pids();
        }
        Reading { gpus, procs: None, holders: if per_process_known { None } else { self.pids.clone() } }
    }
}

// ---------- NVIDIA: nvidia-smi (fallback when NVML can't be loaded) ----------

const SMI_GPU: &str = "--query-gpu=index,pci.device_id,name,utilization.gpu,memory.used,memory.total,power.draw,temperature.gpu";

struct NvidiaSmi {
    devices: Vec<Device>,
    pids: Option<Vec<u32>>,
    last_pids: Option<Instant>,
}

impl NvidiaSmi {
    fn open() -> Result<Box<dyn GpuSource>, Option<String>> {
        let out = run("nvidia-smi", &[SMI_GPU, "--format=csv,noheader,nounits"]).ok_or_else(|| Some("NVIDIA: nvidia-smi not found or failed".to_owned()))?;
        let devices = parse_smi_devices(&out);
        if devices.is_empty() {
            return Err(Some("NVIDIA: nvidia-smi lists no GPU".into()));
        }
        Ok(Box::new(Self { devices, pids: None, last_pids: None }))
    }
}

fn parse_smi_devices(out: &str) -> Vec<Device> {
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            // pci.device_id is 0xDDDDVVVV
            let hwid = f.get(1).and_then(|d| u32::from_str_radix(d.trim_start_matches("0x"), 16).ok()).map(|v| format!("pci:{:04x}:{:04x}", v & 0xffff, v >> 16));
            Device { hwid, name: f.get(2).map_or_else(String::new, |s| (*s).to_owned()), collector: "nvidia-smi".into(), luid: None }
        })
        .collect()
}

/// One sample per GPU line; "[N/A]" or unparsable fields stay unknown.
pub fn parse_smi(out: &str, ts: i64) -> Vec<GpuSample> {
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            let f: Vec<&str> = l.split(',').collect();
            GpuSample {
                ts_ns: ts,
                device: i,
                util_pct: f.get(3).and_then(|s| num(s)),
                mem_used_mb: f.get(4).and_then(|s| num(s)),
                mem_total_mb: f.get(5).and_then(|s| num(s)),
                power_w: f.get(6).and_then(|s| num(s)),
                temp_c: f.get(7).and_then(|s| num(s)),
                ..GpuSample::default()
            }
        })
        .collect()
}

impl GpuSource for NvidiaSmi {
    fn devices(&self) -> &[Device] {
        &self.devices
    }
    fn describe(&self) -> String {
        format!("nvidia-smi ({} NVIDIA GPU; utilization, memory, board power)", self.devices.len())
    }
    fn power(&self, _: usize) -> bool {
        true
    }
    fn read(&mut self, ts_ns: i64, per_process_known: bool) -> Reading {
        let gpus = run("nvidia-smi", &[SMI_GPU, "--format=csv,noheader,nounits"]).map(|o| parse_smi(&o, ts_ns)).unwrap_or_default();
        if !per_process_known && self.last_pids.is_none_or(|t| t.elapsed() >= SMI_PIDS_PERIOD) {
            self.last_pids = Some(Instant::now());
            self.pids = run("nvidia-smi", &["--query-compute-apps=pid", "--format=csv,noheader,nounits"])
                .map(|o| o.lines().filter_map(|l| l.trim().parse().ok()).collect());
        }
        Reading { gpus, procs: None, holders: if per_process_known { None } else { self.pids.clone() } }
    }
}

// ---------- Windows: WDDM performance counters (any vendor) ----------

/// Less dedicated memory than this: an integrated GPU (a reserved slice, not its own memory)
const INTEGRATED_BELOW: u64 = 1 << 30;

struct Wddm {
    counters: trinetra_gpustats::Counters,
    devices: Vec<Device>,
    luids: Vec<u64>,
    totals: Vec<Option<f64>>,
}

impl Wddm {
    fn open() -> Result<Box<dyn GpuSource>, Option<String>> {
        if !cfg!(windows) {
            return Err(None);
        }
        let mut counters = trinetra_gpustats::Counters::open().map_err(|e| Some(format!("Windows GPU counters: {e}")))?;
        // adapters that are live in the counters (registry entries can be left from an earlier boot),
        // without the software renderer
        let live: Vec<u64> = counters.sample().map(|s| s.adapters.iter().map(|a| a.luid).collect()).unwrap_or_default();
        let adapters: Vec<_> = trinetra_gpustats::adapters().into_iter().filter(|a| live.contains(&a.luid) && !a.software).collect();
        let devices = adapters
            .iter()
            .map(|a| Device { hwid: Some(format!("pci:{:04x}:{:04x}", a.vendor_id, a.device_id)), name: a.name.clone(), collector: "Windows GPU counters".into(), luid: Some(a.luid) })
            .collect();
        #[allow(clippy::cast_precision_loss)]
        // An integrated GPU has at most a small reserved slice of system memory as "dedicated" (the
        // 780M: 0.4 GiB); it works from shared system memory. Its total stays unknown (None) and
        // its use is dedicated plus shared, as Task Manager shows it.
        let totals = adapters.iter().map(|a| (a.dedicated_bytes >= INTEGRATED_BELOW).then_some(a.dedicated_bytes as f64 / 1_048_576.0)).collect();
        Ok(Box::new(Self { counters, devices, luids: adapters.iter().map(|a| a.luid).collect(), totals }))
    }
}

impl GpuSource for Wddm {
    fn devices(&self) -> &[Device] {
        &self.devices
    }
    fn describe(&self) -> String {
        format!("Windows GPU counters ({} GPU, any vendor; utilization and memory, per process too)", self.devices.len())
    }
    #[allow(clippy::cast_precision_loss)]
    fn read(&mut self, ts_ns: i64, _: bool) -> Reading {
        let Ok(w) = self.counters.sample() else { return Reading::default() };
        let idx = |luid: u64| self.luids.iter().position(|l| *l == luid);
        let gpus = w
            .adapters
            .iter()
            .filter_map(|a| {
                idx(a.luid).map(|device| GpuSample {
                    ts_ns,
                    device,
                    util_pct: a.util_pct,
                    mem_used_mb: if self.totals[device].is_some() {
                        a.dedicated_used.map(|b| b as f64 / 1_048_576.0)
                    } else {
                        a.dedicated_used.zip(a.shared_used).map(|(d, sh)| (d + sh) as f64 / 1_048_576.0).or_else(|| a.shared_used.map(|b| b as f64 / 1_048_576.0))
                    },
                    mem_total_mb: self.totals[device],
                    // the driver's own sensor report (the one Task Manager shows), any vendor
                    temp_c: trinetra_gpustats::perf_data(a.luid).and_then(|p| p.temp_c),
                    ..GpuSample::default()
                })
            })
            .collect();
        let procs = w
            .processes
            .iter()
            .filter_map(|p| idx(p.luid).map(|device| (p.pid, ProcGpu { device, util_pct: p.util_pct, dedicated_mb: p.dedicated_used.map(|b| b as f64 / 1_048_576.0) })))
            .collect();
        Reading { gpus, procs: Some(procs), holders: None }
    }
}

// ---------- Linux: DRM sysfs (AMD; Intel listed) ----------

struct Drm {
    cards: Vec<std::path::PathBuf>,
    devices: Vec<Device>,
}

impl Drm {
    fn open() -> Result<Box<dyn GpuSource>, Option<String>> {
        if !cfg!(target_os = "linux") {
            return Err(None);
        }
        let mut cards = vec![];
        let mut devices = vec![];
        for e in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.starts_with("card") || n.contains('-') {
                continue;
            }
            let dev = e.path().join("device");
            let rd = |f: &str| std::fs::read_to_string(dev.join(f)).ok().and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
            let (Some(v), Some(d)) = (rd("vendor"), rd("device")) else { continue };
            if v == 0x10de {
                continue; // NVIDIA: nvidia-smi
            }
            let counters = dev.join("gpu_busy_percent").exists() || hwmon_power(&dev).is_some();
            let name = format!("{} GPU {v:04x}:{d:04x}", vendor_name(v).unwrap_or("Unknown"));
            devices.push(Device {
                hwid: Some(format!("pci:{v:04x}:{d:04x}")),
                name,
                collector: if counters { "Linux DRM sysfs".into() } else { "Linux DRM sysfs (no counters: unknown)".into() },
                luid: None,
            });
            cards.push(dev);
        }
        if cards.is_empty() {
            return Err(Some("Linux DRM: no AMD or Intel GPU found".into()));
        }
        Ok(Box::new(Self { cards, devices }))
    }
}

fn hwmon_file(dev: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dev.join("hwmon")).ok()?.flatten().map(|e| e.path().join(name)).find(|p| p.exists())
}

fn hwmon_power(dev: &std::path::Path) -> Option<std::path::PathBuf> {
    // amdgpu: power1_average (older kernels) or power1_input (newer), microwatts
    std::fs::read_dir(dev.join("hwmon"))
        .ok()?
        .flatten()
        .flat_map(|e| [e.path().join("power1_average"), e.path().join("power1_input")])
        .find(|p| p.exists())
}

impl GpuSource for Drm {
    fn devices(&self) -> &[Device] {
        &self.devices
    }
    fn describe(&self) -> String {
        format!("Linux DRM sysfs ({} GPU; AMD utilization, memory and power; Intel counters need perf privileges: unknown)", self.devices.len())
    }
    fn power(&self, i: usize) -> bool {
        self.cards.get(i).is_some_and(|d| hwmon_power(d).is_some())
    }
    fn read(&mut self, ts_ns: i64, _: bool) -> Reading {
        let rd = |dev: &std::path::Path, f: &str| std::fs::read_to_string(dev.join(f)).ok().and_then(|s| num(&s));
        let gpus = self
            .cards
            .iter()
            .enumerate()
            .map(|(device, dev)| GpuSample {
                ts_ns,
                device,
                util_pct: rd(dev, "gpu_busy_percent"),
                mem_used_mb: rd(dev, "mem_info_vram_used").map(|b| b / 1_048_576.0),
                mem_total_mb: rd(dev, "mem_info_vram_total").map(|b| b / 1_048_576.0),
                power_w: hwmon_power(dev).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| num(&s)).map(|uw| uw / 1e6),
                temp_c: hwmon_file(dev, "temp1_input").and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| num(&s)).map(|mc| mc / 1000.0),
                ..GpuSample::default()
            })
            .collect();
        Reading { gpus, ..Reading::default() }
    }
}

// ---------- macOS: IOAccelerator statistics through ioreg (Apple Silicon and Mac GPUs) ----------

struct AppleIoreg {
    devices: Vec<Device>,
}

const IOREG_ARGS: &[&str] = &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"];

/// One IOAccelerator entry: (model, utilization %, in-use memory bytes).
pub fn parse_ioreg(out: &str) -> Vec<(String, Option<f64>, Option<f64>)> {
    let mut found = vec![];
    // each accelerator starts with a line "+-o NAME  <class ...>"
    for block in out.split("+-o ").skip(1) {
        let field = |key: &str| -> Option<String> {
            let at = block.find(&format!("\"{key}\""))? + key.len() + 2;
            let rest = block[at..].trim_start().strip_prefix('=')?.trim_start();
            let end = rest.find([',', '}', '\n']).unwrap_or(rest.len());
            Some(rest[..end].trim().trim_matches('"').to_owned())
        };
        let name = field("model").unwrap_or_else(|| block.split_whitespace().next().unwrap_or("GPU").to_owned());
        let util = field("Device Utilization %").and_then(|s| num(&s));
        let mem = field("In use system memory").or_else(|| field("vramUsedBytes")).and_then(|s| num(&s));
        found.push((name, util, mem));
    }
    found
}

impl AppleIoreg {
    fn open() -> Result<Box<dyn GpuSource>, Option<String>> {
        if !cfg!(target_os = "macos") {
            return Err(None);
        }
        let out = run("ioreg", IOREG_ARGS).ok_or_else(|| Some("macOS GPU statistics: ioreg failed".to_owned()))?;
        let found = parse_ioreg(&out);
        if found.is_empty() {
            return Err(Some("macOS GPU statistics: no IOAccelerator found".into()));
        }
        // a GPU without statistics (e.g. a virtual machine's) is still listed; its values stay unknown
        let devices = found.into_iter().map(|(name, ..)| Device { hwid: None, name, collector: "macOS IOAccelerator".into(), luid: None }).collect();
        Ok(Box::new(Self { devices }))
    }
}

impl GpuSource for AppleIoreg {
    fn devices(&self) -> &[Device] {
        &self.devices
    }
    fn describe(&self) -> String {
        format!("macOS IOAccelerator statistics ({} GPU; utilization and memory in use; power needs administrator rights: unknown)", self.devices.len())
    }
    fn read(&mut self, ts_ns: i64, _: bool) -> Reading {
        let gpus = run("ioreg", IOREG_ARGS)
            .map(|o| {
                parse_ioreg(&o)
                    .into_iter()
                    .take(self.devices.len())
                    .enumerate()
                    .map(|(device, (_, util, mem))| GpuSample { ts_ns, device, util_pct: util, mem_used_mb: mem.map(|b| b / 1_048_576.0), ..GpuSample::default() })
                    .collect()
            })
            .unwrap_or_default();
        Reading { gpus, ..Reading::default() }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp)]
mod tests {
    use super::*;

    #[test]
    fn smi_unknown_fields_stay_unknown() {
        let out = "0, 0x27E010DE, NVIDIA GeForce RTX 4080 Laptop GPU, 43, 4913, 12282, 65.12\n1, 0x1, X, [N/A], 10, 20, [N/A]\n";
        let g = parse_smi(out, 7);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].util_pct, g[0].power_w, g[0].mem_total_mb), (Some(43.0), Some(65.12), Some(12_282.0)));
        assert_eq!((g[1].device, g[1].util_pct, g[1].power_w), (1, None, None));
        assert_eq!(parse_smi_devices(out)[0].hwid.as_deref(), Some("pci:10de:27e0"));
    }

    #[test]
    fn ioreg_apple_silicon_and_unknowns() {
        // shape of `ioreg -r -d 1 -w 0 -c IOAccelerator` on Apple Silicon (abridged)
        let out = r#"+-o AGXAcceleratorG14X  <class AGXAcceleratorG14X, id 0x1000004c5, registered, matched, active, busy 0 (0 ms), retain 46>
    {
      "model" = "Apple M2 Pro"
      "gpu-core-count" = 19
      "PerformanceStatistics" = {"In use system memory (driver)"=0,"Alloc system memory"=1395802112,"Tiler Utilization %"=4,"Renderer Utilization %"=11,"Device Utilization %"=12,"In use system memory"=412139520}
    }
+-o AppleParavirtGPU  <class AppleParavirtGPU, id 0x100000200>
    {
      "IOClass" = "AppleParavirtGPU"
    }
"#;
        let g = parse_ioreg(out);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "Apple M2 Pro");
        assert_eq!(g[0].1, Some(12.0));
        assert_eq!(g[0].2, Some(412_139_520.0));
        assert_eq!((g[1].0.as_str(), g[1].1, g[1].2), ("AppleParavirtGPU", None, None));
    }
}
