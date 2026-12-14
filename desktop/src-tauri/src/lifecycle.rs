//! Application lifecycle diagnostics (experimental builds): records each start and each graceful
//! exit with its reason, keeps a heartbeat while running, and on the next start says when the
//! previous run ended without a graceful exit, with its last sign of life and whether the
//! computer restarted since. Panics are recorded too. Platform-independent (files in the app's
//! data folder); bounded: `lifecycle.log` rotates once at 256 KiB. Nothing leaves the computer.

use serde::{Deserialize, Serialize};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MAX_LOG_BYTES: u64 = 256 * 1024;
const HEARTBEAT: Duration = Duration::from_secs(30);
const STATE: &str = "lifecycle.json";
const LOG: &str = "lifecycle.log";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub pid: u32,
    pub version: String,
    pub started_unix: i64,
    pub alive_unix: i64,
    pub clean: bool,
    pub ended_unix: Option<i64>,
    pub reason: Option<String>,
}

static DIR: OnceLock<PathBuf> = OnceLock::new();
static SESSION: OnceLock<std::sync::Mutex<Session>> = OnceLock::new();
static EXITED: AtomicBool = AtomicBool::new(false);

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// How the previous run ended, from its saved state. Pure.
#[must_use]
pub fn previous_message(prev: &Session, boot_unix: Option<i64>) -> String {
    if prev.clean {
        return format!("previous exit: clean ({}) at {}", prev.reason.as_deref().unwrap_or("no reason given"), prev.ended_unix.unwrap_or(prev.alive_unix));
    }
    let since = match boot_unix {
        Some(b) if prev.alive_unix < b => format!("; the computer restarted after that (boot at {b})"),
        Some(_) => "; no restart since: the process was ended from outside, crashed, or the session ended".to_owned(),
        None => "; boot time unknown".to_owned(),
    };
    format!(
        "UNCLEAN previous exit: pid {}, version {}, started {}, last alive {} (within {} s of that){since}",
        prev.pid,
        prev.version,
        prev.started_unix,
        prev.alive_unix,
        HEARTBEAT.as_secs()
    )
}

/// Whether the log should be rotated before appending. Pure.
#[must_use]
pub const fn needs_rotation(len: u64) -> bool {
    len >= MAX_LOG_BYTES
}

fn append(line: &str) {
    let Some(dir) = DIR.get() else { return };
    let path = dir.join(LOG);
    if std::fs::metadata(&path).is_ok_and(|m| needs_rotation(m.len())) {
        let _ = std::fs::rename(&path, dir.join(format!("{LOG}.1")));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} {line}", now());
    }
}

fn save(s: &Session) {
    let Some(dir) = DIR.get() else { return };
    let Ok(json) = serde_json::to_vec(s) else { return };
    let tmp = dir.join(format!("{STATE}.tmp"));
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join(STATE));
    }
}

/// Call once at start-up, before anything else can fail.
pub fn start(dir: &Path, version: &str) {
    if DIR.set(dir.to_path_buf()).is_err() {
        return;
    }
    let boot = trinetra_core::backend::ai::hw::boot_unix();
    if let Some(prev) = std::fs::read(dir.join(STATE)).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok()) {
        append(&previous_message(&prev, boot));
    }
    let t = now();
    let s = Session { pid: std::process::id(), version: version.to_owned(), started_unix: t, alive_unix: t, clean: false, ended_unix: None, reason: None };
    save(&s);
    append(&format!("start: pid {}, version {version}{}", s.pid, boot.map(|b| format!(", computer up since {b}")).unwrap_or_default()));
    let _ = SESSION.set(std::sync::Mutex::new(s));
    let _ = std::thread::Builder::new().name("lifecycle-heartbeat".into()).spawn(|| {
        loop {
            std::thread::sleep(HEARTBEAT);
            if EXITED.load(Ordering::Relaxed) {
                return;
            }
            if let Some(m) = SESSION.get() {
                let mut s = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if s.clean {
                    return;
                }
                s.alive_unix = now();
                save(&s);
            }
        }
    });
}

/// Records a graceful exit (first call wins).
pub fn exit(reason: &str) {
    if EXITED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(m) = SESSION.get() {
        let mut s = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let t = now();
        s.clean = true;
        s.alive_unix = t;
        s.ended_unix = Some(t);
        s.reason = Some(reason.to_owned());
        save(&s);
    }
    append(&format!("exit: clean ({reason})"));
}

/// Records panics (message and place, at most 500 characters) before the default handling.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text: String = info.to_string().chars().take(500).collect();
        append(&format!("panic: {}", text.replace('\n', " ")));
        previous(info);
    }));
}

/// The last `max_lines` lines of the log, oldest first.
#[must_use]
pub fn report(max_lines: usize) -> Vec<String> {
    let Some(dir) = DIR.get() else { return vec![] };
    let text = std::fs::read_to_string(dir.join(LOG)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(max_lines)..].iter().map(|s| (*s).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prev(clean: bool, alive: i64) -> Session {
        Session { pid: 7, version: "0.4.0".into(), started_unix: 100, alive_unix: alive, clean, ended_unix: clean.then_some(alive), reason: clean.then(|| "quit from the tray".into()) }
    }

    #[test]
    fn unclean_exit_says_whether_the_computer_restarted() {
        let m = previous_message(&prev(false, 500), Some(1_000));
        assert!(m.starts_with("UNCLEAN previous exit: pid 7"), "{m}");
        assert!(m.contains("last alive 500") && m.contains("restarted after that (boot at 1000)"), "{m}");
        let m = previous_message(&prev(false, 2_000), Some(1_000));
        assert!(m.contains("no restart since"), "{m}");
        assert!(previous_message(&prev(false, 2_000), None).contains("boot time unknown"));
    }

    #[test]
    fn clean_exit_keeps_its_reason() {
        assert_eq!(previous_message(&prev(true, 900), Some(1)), "previous exit: clean (quit from the tray) at 900");
    }

    #[test]
    fn log_rotates_at_the_cap() {
        assert!(!needs_rotation(MAX_LOG_BYTES - 1));
        assert!(needs_rotation(MAX_LOG_BYTES));
    }

    #[test]
    fn session_round_trips() {
        let s = prev(false, 5);
        let back: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap_or_default()).unwrap_or_else(|_| prev(true, 0));
        assert_eq!(back, s);
    }
}
