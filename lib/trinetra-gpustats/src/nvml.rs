//! NVIDIA readings through NVML, loaded at run time from the driver's own library (`nvml.dll` in
//! the Windows system directory, `libnvidia-ml.so.1` on Linux). Optional: without an NVIDIA driver
//! `Nvml::open` fails and nothing else changes. No SDK is linked and no process is started.
//!
//! Only the stable C entry points below are used; each returns `NVML_SUCCESS` (0) or an error code,
//! and a failed reading is unknown (None), never 0.

use std::ffi::{c_char, c_uint, c_void};

type Device = *mut c_void;
type Ret = c_uint;
const SUCCESS: Ret = 0;
/// Bounds the per-process query
const MAX_PROCS: usize = 256;

#[repr(C)]
struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

/// `nvmlPciInfo_t` (v3 layout); padded so a newer driver writing a longer struct stays in bounds
#[repr(C)]
struct PciInfo {
    bus_id_legacy: [c_char; 16],
    domain: c_uint,
    bus: c_uint,
    device: c_uint,
    pci_device_id: c_uint,
    pci_subsystem_id: c_uint,
    bus_id: [c_char; 32],
    _reserved: [u8; 64],
}

/// `nvmlProcessInfo_t` (v2/v3 layout)
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessInfo {
    pid: c_uint,
    used_gpu_memory: u64,
    gpu_instance_id: c_uint,
    compute_instance_id: c_uint,
}

struct Fns {
    shutdown: unsafe extern "C" fn() -> Ret,
    name: unsafe extern "C" fn(Device, *mut c_char, c_uint) -> Ret,
    pci: unsafe extern "C" fn(Device, *mut PciInfo) -> Ret,
    util: unsafe extern "C" fn(Device, *mut Utilization) -> Ret,
    memory: unsafe extern "C" fn(Device, *mut Memory) -> Ret,
    power: unsafe extern "C" fn(Device, *mut c_uint) -> Ret,
    procs: Option<unsafe extern "C" fn(Device, *mut c_uint, *mut ProcessInfo) -> Ret>,
    // optional readings: absent from older drivers or unsupported by a board
    /// nvmlDeviceGetTemperature(device, NVML_TEMPERATURE_GPU = 0, °C)
    temperature: Option<unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> Ret>,
    /// nvmlDeviceGetFanSpeed(device, percent of maximum)
    fan: Option<unsafe extern "C" fn(Device, *mut c_uint) -> Ret>,
    /// nvmlDeviceGetClockInfo(device, NVML_CLOCK_GRAPHICS = 0 or NVML_CLOCK_MEM = 2, MHz)
    clock: Option<unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> Ret>,
    /// nvmlDeviceGetEnforcedPowerLimit(device, mW)
    power_limit: Option<unsafe extern "C" fn(Device, *mut c_uint) -> Ret>,
}

/// One NVIDIA GPU as NVML names it.
#[derive(Clone, Debug)]
pub struct NvDevice {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
}

/// One reading of one GPU; None = NVML did not report it.
#[derive(Clone, Debug, Default)]
pub struct NvSample {
    pub util_pct: Option<f64>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub power_w: Option<f64>,
    pub temp_c: Option<f64>,
    pub fan_pct: Option<f64>,
    pub clock_mhz: Option<f64>,
    pub mem_clock_mhz: Option<f64>,
    pub power_limit_w: Option<f64>,
}

pub struct Nvml {
    fns: Fns,
    handles: Vec<Device>,
    // last field: dropped after `Drop::drop` has called nvmlShutdown
    _lib: libloading::Library,
}

fn candidates() -> Vec<std::path::PathBuf> {
    if cfg!(windows) {
        // absolute paths only: never the DLL search order (which includes the app's own directory)
        let root = std::env::var_os("SystemRoot").map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), std::path::PathBuf::from);
        let pf = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).map_or_else(|| std::path::PathBuf::from(r"C:\Program Files"), std::path::PathBuf::from);
        vec![root.join("System32").join("nvml.dll"), pf.join("NVIDIA Corporation").join("NVSMI").join("nvml.dll")]
    } else {
        vec!["libnvidia-ml.so.1".into()]
    }
}

impl Nvml {
    /// Loads the driver's NVML and lists its GPUs.
    ///
    /// # Errors
    /// When no NVIDIA driver library is present or it refuses to initialise.
    pub fn open() -> Result<Self, String> {
        if !(cfg!(windows) || cfg!(target_os = "linux")) {
            return Err("NVML: not on this OS".into());
        }
        let path = candidates().into_iter().find(|p| cfg!(not(windows)) || p.is_file()).ok_or("NVML: no NVIDIA driver library")?;
        // SAFETY: loading the NVIDIA driver's library runs its initialisers; it is the vendor's
        // own system library at a fixed system path (Windows) or the system loader's path (Linux).
        let lib = unsafe { libloading::Library::new(&path) }.map_err(|e| format!("NVML: {e}"))?;
        // SAFETY: each symbol is looked up with the exact C signature documented by NVML; the
        // pointers are copied out and used only while `lib` (kept in the struct) is loaded.
        unsafe {
            // typed lookup: the symbol is read as the declared function pointer type and copied out
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get($name).map_err(|e| format!("NVML: {e}"))?
                };
            }
            let init: unsafe extern "C" fn() -> Ret = sym!(b"nvmlInit_v2\0");
            let count: unsafe extern "C" fn(*mut c_uint) -> Ret = sym!(b"nvmlDeviceGetCount_v2\0");
            let by_index: unsafe extern "C" fn(c_uint, *mut Device) -> Ret = sym!(b"nvmlDeviceGetHandleByIndex_v2\0");
            let fns = Fns {
                shutdown: sym!(b"nvmlShutdown\0"),
                name: sym!(b"nvmlDeviceGetName\0"),
                pci: sym!(b"nvmlDeviceGetPciInfo_v3\0"),
                util: sym!(b"nvmlDeviceGetUtilizationRates\0"),
                memory: sym!(b"nvmlDeviceGetMemoryInfo\0"),
                power: sym!(b"nvmlDeviceGetPowerUsage\0"),
                procs: lib.get(b"nvmlDeviceGetComputeRunningProcesses_v3\0").ok().map(|s| *s),
                temperature: lib.get(b"nvmlDeviceGetTemperature\0").ok().map(|s| *s),
                fan: lib.get(b"nvmlDeviceGetFanSpeed\0").ok().map(|s| *s),
                clock: lib.get(b"nvmlDeviceGetClockInfo\0").ok().map(|s| *s),
                power_limit: lib.get(b"nvmlDeviceGetEnforcedPowerLimit\0").ok().map(|s| *s),
            };
            if init() != SUCCESS {
                return Err("NVML: the driver refused to initialise".into());
            }
            let mut n: c_uint = 0;
            if count(&raw mut n) != SUCCESS {
                (fns.shutdown)();
                return Err("NVML: can't count GPUs".into());
            }
            let mut handles = vec![];
            for i in 0..n.min(64) {
                let mut h: Device = std::ptr::null_mut();
                if by_index(i, &raw mut h) == SUCCESS && !h.is_null() {
                    handles.push(h);
                }
            }
            Ok(Self { fns, handles, _lib: lib })
        }
    }

    #[must_use]
    pub fn devices(&self) -> Vec<NvDevice> {
        self.handles
            .iter()
            .map(|&h| {
                let mut buf = [0 as c_char; 96];
                let mut pci: PciInfo = PciInfo {
                    bus_id_legacy: [0; 16],
                    domain: 0,
                    bus: 0,
                    device: 0,
                    pci_device_id: 0,
                    pci_subsystem_id: 0,
                    bus_id: [0; 32],
                    _reserved: [0; 64],
                };
                // SAFETY: valid handle from nvmlDeviceGetHandleByIndex; the buffers are owned, sized
                // as passed, and NVML writes a NUL-terminated name of at most `len` bytes.
                let (name_ok, pci_ok) = unsafe {
                    ((self.fns.name)(h, buf.as_mut_ptr(), 96) == SUCCESS, (self.fns.pci)(h, &raw mut pci) == SUCCESS)
                };
                let name = if name_ok {
                    // SAFETY: NVML NUL-terminated the name inside the 96-byte buffer
                    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned()
                } else {
                    "NVIDIA GPU".to_owned()
                };
                // pciDeviceId is (device << 16) | vendor
                let (vendor_id, device_id) = if pci_ok { (pci.pci_device_id & 0xffff, pci.pci_device_id >> 16) } else { (0x10de, 0) };
                NvDevice { name, vendor_id, device_id }
            })
            .collect()
    }

    /// One reading per GPU, in `devices()` order.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn sample(&self) -> Vec<NvSample> {
        self.handles
            .iter()
            .map(|&h| {
                let mut u = Utilization { gpu: 0, memory: 0 };
                let mut m = Memory { total: 0, free: 0, used: 0 };
                let mut mw: c_uint = 0;
                // SAFETY: valid handle; each out-pointer is a live local of the documented type
                let (uok, mok, pok) = unsafe {
                    ((self.fns.util)(h, &raw mut u) == SUCCESS, (self.fns.memory)(h, &raw mut m) == SUCCESS, (self.fns.power)(h, &raw mut mw) == SUCCESS)
                };
                // one optional reading: Some(value) only when the function exists and succeeds
                let read = |f: Option<unsafe extern "C" fn(Device, *mut c_uint) -> Ret>| {
                    let f = f?;
                    let mut v: c_uint = 0;
                    // SAFETY: valid handle; `v` is a live local of the documented type
                    (unsafe { f(h, &raw mut v) } == SUCCESS).then_some(v)
                };
                let read_kind = |f: Option<unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> Ret>, kind: c_uint| {
                    let f = f?;
                    let mut v: c_uint = 0;
                    // SAFETY: valid handle; `kind` is a documented enum value; `v` is a live local
                    (unsafe { f(h, kind, &raw mut v) } == SUCCESS).then_some(v)
                };
                NvSample {
                    util_pct: uok.then_some(f64::from(u.gpu)),
                    mem_used: mok.then_some(m.used),
                    mem_total: mok.then_some(m.total),
                    power_w: pok.then(|| f64::from(mw) / 1000.0),
                    temp_c: read_kind(self.fns.temperature, 0).map(f64::from),
                    fan_pct: read(self.fns.fan).map(f64::from),
                    clock_mhz: read_kind(self.fns.clock, 0).map(f64::from),
                    mem_clock_mhz: read_kind(self.fns.clock, 2).map(f64::from),
                    power_limit_w: read(self.fns.power_limit).map(|mw| f64::from(mw) / 1000.0),
                }
            })
            .collect()
    }

    /// Processes with a compute context on any NVIDIA GPU; None when the driver can't say.
    #[must_use]
    pub fn compute_pids(&self) -> Option<Vec<u32>> {
        let f = self.fns.procs?;
        let mut out = vec![];
        for &h in &self.handles {
            let mut buf = vec![ProcessInfo { pid: 0, used_gpu_memory: 0, gpu_instance_id: 0, compute_instance_id: 0 }; MAX_PROCS];
            let mut n = c_uint::try_from(MAX_PROCS).unwrap_or(0);
            // SAFETY: `buf` holds `n` entries of the v3 struct; NVML writes at most `n` and updates it
            let r = unsafe { f(h, &raw mut n, buf.as_mut_ptr()) };
            if r != SUCCESS {
                return None; // includes more than MAX_PROCS processes (nothing written): unknown
            }
            out.extend(buf.iter().take((n as usize).min(MAX_PROCS)).map(|p| p.pid));
        }
        Some(out)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: balanced with the successful nvmlInit_v2 in `open`; the library is still loaded
        unsafe {
            (self.fns.shutdown)();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "reads this machine's NVIDIA GPUs"]
    #[allow(clippy::print_stdout, clippy::unwrap_used)]
    fn nvml_live() {
        let n = super::Nvml::open().unwrap();
        let t = std::time::Instant::now();
        let s = n.sample();
        println!("sample {:?} in {:?}", s, t.elapsed());
        println!("devices {:?} compute pids {:?}", n.devices(), n.compute_pids());
        assert_eq!(s.len(), n.devices().len());
    }
}
