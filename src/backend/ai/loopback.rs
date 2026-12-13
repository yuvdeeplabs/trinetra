//! Loopback source for inference engines on this machine. Trinetra's capture follows the default
//! route and never sees loopback; this opens the loopback interface with the same pcap stack, a BPF
//! filter restricted to the catalogue's engine ports, header-only snap length, and feeds only the AI
//! engine (loopback bytes never enter Trinetra's traffic, history or bandwidth figures).
//! If the OS does not allow it (no Npcap loopback adapter, no capture permission), the status says
//! so and engines on this machine stay unknown. Retries are spaced by [`RETRY`].

use super::{ConnKey, ENGINE, HEADER_COPY, Label, catalog, lock};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(60);
/// The OS socket table is read at most this often (only when a new loopback connection appears).
/// A socket-table read costs about 13 ms on Windows (measured); at most one per this period
const PROCS_REFRESH: Duration = Duration::from_secs(5);

fn status(msg: String) {
    if let Some(e) = ENGINE.get() {
        lock(e).stats.loopback = Some(msg);
    }
}

pub(super) fn start() {
    super::spawn("ai-loopback", || {
        while !super::stopping() {
            if let Err(err) = capture() {
                status(format!("unavailable: {err} (engines on this machine are unknown; retry in {} s)", RETRY.as_secs()));
            }
            let t = std::time::Instant::now();
            while t.elapsed() < RETRY && !super::stopping() {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        status("stopped".into());
    });
}

fn capture() -> Result<(), String> {
    let dev = pcap::Device::list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|d| d.flags.is_loopback() || d.name.ends_with("NPF_Loopback"))
        .ok_or("no loopback capture interface (on Windows, Npcap must be installed with loopback support)")?;
    let name = dev.name.clone();
    let filter = catalog::engine_ports().iter().map(|p| format!("tcp port {p}")).collect::<Vec<_>>().join(" or ");
    let direct = pcap::Capture::from_device(dev).and_then(|c| {
        c.snaplen(i32::try_from(HEADER_COPY).unwrap_or(160)).timeout(250).immediate_mode(true).buffer_size(1 << 20).open()
    });
    match direct {
        Ok(mut cap) => {
            cap.filter(&filter, true).map_err(|e| e.to_string())?;
            status(format!("capturing on {name} ({filter})"));
            read(cap)
        }
        // Linux without capture rights in this process: the same privilege boundary as the main
        // capture, the trinetra-capture helper (it takes no filter, so the filter runs here)
        #[cfg(target_os = "linux")]
        Err(direct_err) => {
            let mut cap = crate::networking::capture_helper::open(&name).map_err(|e| format!("{direct_err}; {e}"))?;
            cap.filter(&filter, true).map_err(|e| e.to_string())?;
            status(format!("capturing on {name} through the capture helper ({filter})"));
            read(cap)
        }
        #[cfg(not(target_os = "linux"))]
        Err(e) => Err(e.to_string()),
    }
}

fn read<T: pcap::Activated + ?Sized>(mut cap: pcap::Capture<T>) -> Result<(), String> {
    let link = cap.get_datalink().0;
    while !super::stopping() {
        match cap.next_packet() {
            Ok(p) => super::push(p.header, p.data, link, false, true),
            Err(pcap::Error::TimeoutExpired) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// Process names of sockets on this machine from the OS socket table (inferred attribution).
#[derive(Default)]
pub(super) struct Procs {
    by_port: HashMap<u16, String>,
    listening: HashMap<u16, String>,
    at: Option<Instant>,
    pub(super) cost_ms: f64,
    pub(super) reads: u64,
}

impl Procs {
    fn refresh(&mut self) {
        if self.at.is_some_and(|t| t.elapsed() < PROCS_REFRESH) {
            return;
        }
        let t0 = Instant::now();
        self.at = Some(t0);
        self.reads += 1;
        let all = listeners::get_all();
        self.cost_ms += t0.elapsed().as_secs_f64() * 1e3;
        let Ok(all) = all else { return };
        self.by_port.clear();
        self.listening.clear();
        for l in all {
            if matches!(l.protocol, listeners::Protocol::UDP) {
                continue;
            }
            let name = l.process.name.to_ascii_lowercase().trim_end_matches(".exe").to_owned();
            if l.state.to_string() == "LISTEN" {
                self.listening.insert(l.socket.port(), name.clone());
            }
            self.by_port.entry(l.socket.port()).or_insert(name);
        }
    }

    /// Label of a loopback connection (client port `key.1`, engine port `key.3`).
    pub(super) fn label(&mut self, key: &ConnKey) -> Label {
        self.refresh();
        let server = self.listening.get(&key.3).map(String::as_str);
        Label {
            app: self.by_port.get(&key.1).cloned().unwrap_or_else(|| "unattributed".into()),
            service: catalog::engine(server, key.3, false),
        }
    }
}
