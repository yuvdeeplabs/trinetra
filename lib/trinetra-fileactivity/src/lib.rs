//! Opt-in record of file *names* (never contents) created, modified, renamed or deleted inside
//! folders the user chose, without administrator rights, using the `notify` crate.
//!
//! Events carry no process: without administrator rights the operating system does not say which
//! program changed a file. The caller may correlate by time, and should call that inferred.
//!
//! Limits: what happens while nothing watches is not seen. When the system's own notification
//! buffer overflows, Linux and macOS say so (counted in [`Status::lost`], once per notice, the
//! number of missed changes being unknown); on Windows `notify` does not report it, so changes
//! can be missed there without being counted. Names that suggest secrets are redacted before an
//! event leaves this crate.

mod coalesce;
mod rules;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use serde::Serialize;

use coalesce::{Change, Coalescer, Raw};
use rules::{Excluded, check_folder, fold, plain, publish};
pub use rules::{default_excluded, redact, sensitive};

/// Notifications waiting for the worker.
const QUEUE: usize = 16_384;
/// Sustained events per second and burst allowed into the sink.
const RATE: f64 = 200.0;
const BURST: f64 = 2_000.0;
/// How often the watched folders are checked for still being there.
const CHECK: Duration = Duration::from_secs(1);
const STOP: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct Config {
    pub folders: Vec<PathBuf>,
    /// Folder names, path prefixes or simple globs with `*`; see [`default_excluded`].
    pub excluded: Vec<String>,
    /// How long changes to one path are collected before being reported.
    pub coalesce: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            excluded: default_excluded(),
            coalesce: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    Create,
    Modify,
    Rename,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Unix time of the last change merged into this event.
    pub t_ms: i64,
    pub op: Op,
    pub path: String,
    /// The earlier name, for a rename.
    pub from: Option<String>,
    /// Size when reported; unknown for deleted files and folders.
    pub size: Option<u64>,
    /// Writes merged into this one.
    pub times: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub watching: usize,
    /// (folder, reason)
    pub failed: Vec<(String, String)>,
    /// Events delivered to the sink.
    pub events: u64,
    /// Notifications and changes left out: exclusions and temporary files.
    pub excluded: u64,
    /// Queue full, rate limit, or a reported system buffer overflow.
    pub lost: u64,
    pub last_ms: Option<i64>,
    pub error: Option<String>,
}

#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    lost: AtomicU64,
    stop: AtomicBool,
}

impl Shared {
    fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lose(&self) {
        self.lost.fetch_add(1, Ordering::Relaxed);
    }
}

type Notice = notify::Result<notify::Event>;

pub struct Watcher {
    shared: Arc<Shared>,
    wake: SyncSender<Option<Notice>>,
    done: Receiver<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watcher {
    /// Starts watching. Folders that are refused or unavailable are listed in
    /// [`Status::failed`]; the others are watched.
    ///
    /// # Errors
    /// When no folder was given or the system's notification service cannot be started.
    #[allow(clippy::needless_pass_by_value)] // the watcher takes over the configuration
    pub fn start(cfg: Config, sink: SyncSender<Event>) -> Result<Watcher, String> {
        if cfg.folders.is_empty() {
            return Err("no folder chosen".into());
        }
        let shared = Arc::new(Shared::default());
        let (wake, inbox) = sync_channel::<Option<Notice>>(QUEUE);

        let (queue, counters) = (wake.clone(), shared.clone());
        let handler = move |notice: Notice| {
            // must stay cheap: the system buffer fills while this runs
            if let Err(TrySendError::Full(_)) = queue.try_send(Some(notice)) {
                counters.lose();
            }
        };
        let options = notify::Config::default().with_follow_symlinks(false);
        let mut backend = RecommendedWatcher::new(handler, options)
            .map_err(|e| format!("file notifications are unavailable: {}", reason(&e)))?;

        let mut failed = Vec::new();
        let mut checked = Vec::new();
        for folder in &cfg.folders {
            match check_folder(folder) {
                Ok(real) => checked.push(real),
                Err(why) => failed.push((plain(folder).display().to_string(), why)),
            }
        }
        // parents sort before their children, which they cover
        checked.sort_by_key(|p| fold(&p.to_string_lossy()));
        let since = SystemTime::now();
        let mut roots: Vec<Root> = Vec::new();
        for path in checked {
            let key = fold(&path.to_string_lossy());
            if roots.iter().any(|r| Path::new(&key).starts_with(&r.key)) {
                continue;
            }
            match backend.watch(&path, RecursiveMode::Recursive) {
                Ok(()) => roots.push(Root { path, key }),
                Err(e) => failed.push((path.display().to_string(), reason(&e))),
            }
        }
        *shared.status() = Status {
            watching: roots.len(),
            failed,
            ..Status::default()
        };

        let (finished, done) = sync_channel(1);
        let worker = Worker {
            roots,
            excluded: Excluded::new(&cfg.excluded),
            coalescer: Coalescer::new(u64::try_from(cfg.coalesce.as_millis()).unwrap_or(u64::MAX)),
            temporary: 0,
            tokens: BURST,
            refilled: 0,
            started: Instant::now(),
            since,
            sink,
            shared: shared.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("file-activity".into())
            .spawn(move || {
                worker.run(&inbox, backend);
                let _ = finished.send(());
            })
            .map_err(|e| format!("could not start the watcher thread: {e}"))?;
        Ok(Watcher {
            shared,
            wake,
            done,
            thread: Some(thread),
        })
    }

    #[must_use]
    pub fn status(&self) -> Status {
        let mut status = self.shared.status().clone();
        status.lost = self.shared.lost.load(Ordering::Relaxed);
        status
    }

    /// Reports what is still pending, then ends the threads (waiting at most 2 s).
    pub fn stop(mut self) {
        self.signal();
        if self.done.recv_timeout(STOP) != Err(RecvTimeoutError::Timeout)
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }

    fn signal(&self) {
        self.shared.stop.store(true, Ordering::Release);
        // a full queue wakes the worker anyway
        let _ = self.wake.try_send(None);
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.signal();
    }
}

/// An error without the paths it may carry.
fn reason(e: &notify::Error) -> String {
    match &e.kind {
        notify::ErrorKind::Generic(s) => s.clone(),
        notify::ErrorKind::Io(e) => e.kind().to_string(),
        notify::ErrorKind::PathNotFound => "folder not found".into(),
        notify::ErrorKind::WatchNotFound => "folder is not watched".into(),
        notify::ErrorKind::InvalidConfig(_) => "invalid watcher setting".into(),
        notify::ErrorKind::MaxFilesWatch => {
            "the system's limit of watched folders is reached".into()
        }
    }
}

/// How far back macOS's repeated notifications are looked for.
const BEFORE: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq)]
enum Notified {
    /// As the system says
    Real,
    /// It existed before; its content changed since
    Edited,
    /// It happened before watching began
    Earlier,
}

/// macOS (`FSEvents`) delivers notifications of the moments before a folder was watched, and repeats
/// "created" with later changes of the same file. The file's own times tell the difference. Only
/// times shortly before `since` count: unpacked or copied files can carry old ones.
fn notified(created: bool, born: Option<SystemTime>, modified: Option<SystemTime>, folder: bool, since: SystemTime) -> Notified {
    let before = |t: Option<SystemTime>| t.and_then(|t| since.duration_since(t).ok()).is_some_and(|d| !d.is_zero() && d <= BEFORE);
    match (created, before(born), before(modified)) {
        (true, true, _) if folder => Notified::Earlier,
        (true, true, true) | (false, _, true) => Notified::Earlier,
        (true, true, false) => Notified::Edited,
        _ => Notified::Real,
    }
}

struct Root {
    path: PathBuf,
    key: String,
}

struct Worker {
    roots: Vec<Root>,
    excluded: Excluded,
    coalescer: Coalescer,
    /// Temporary files already added to the status.
    temporary: u64,
    tokens: f64,
    refilled: u64,
    started: Instant,
    /// Taken before the first folder was watched
    since: SystemTime,
    sink: SyncSender<Event>,
    shared: Arc<Shared>,
}

fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

impl Worker {
    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn run(mut self, inbox: &Receiver<Option<Notice>>, mut backend: RecommendedWatcher) {
        let mut checked = Instant::now();
        while !self.shared.stop.load(Ordering::Acquire) {
            let wait = if self.coalescer.idle() {
                CHECK
            } else {
                Duration::from_millis(100)
            };
            match inbox.recv_timeout(wait) {
                Ok(first) => {
                    let more = inbox.try_iter().take(999);
                    for notice in std::iter::once(first).chain(more).flatten() {
                        self.accept(notice);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if checked.elapsed() >= CHECK {
                checked = Instant::now();
                self.check_roots(&mut backend);
            }
            let due = self.coalescer.flush(self.now());
            if !self.deliver(due) {
                return;
            }
        }
        drop(backend);
        for notice in inbox.try_iter().take(QUEUE).flatten() {
            self.accept(notice);
        }
        let rest = self.coalescer.drain();
        self.deliver(rest);
    }

    fn check_roots(&mut self, backend: &mut RecommendedWatcher) {
        let shared = self.shared.clone();
        self.roots.retain(|root| {
            if root.path.is_dir() {
                return true;
            }
            // a renamed folder would otherwise keep reporting under its old name
            let _ = backend.unwatch(&root.path);
            let mut status = shared.status();
            status.watching = status.watching.saturating_sub(1);
            status.failed.push((
                root.path.display().to_string(),
                "the folder was removed or its drive disconnected".into(),
            ));
            false
        });
    }

    /// The watched folder a path lies in (not the folder itself).
    fn root_of(&self, key: &str) -> Option<&Root> {
        self.roots
            .iter()
            .find(|r| key.len() > r.key.len() && Path::new(key).starts_with(&r.key))
    }

    fn accept(&mut self, notice: Notice) {
        let event = match notice {
            Ok(event) => event,
            Err(e) => {
                self.shared.status().error = Some(reason(&e));
                return;
            }
        };
        if event.need_rescan() {
            self.shared.lose();
            self.shared.status().error = Some("the system dropped some notifications".into());
        }
        let cookie = event.tracker();
        for path in &event.paths {
            let path = plain(path);
            let name = path.to_string_lossy().into_owned();
            let raw = match event.kind {
                EventKind::Create(_) => Raw::Create(name),
                EventKind::Remove(_) => Raw::Remove(name),
                EventKind::Modify(ModifyKind::Name(mode)) => match mode {
                    RenameMode::From => Raw::From(name, cookie),
                    RenameMode::To => Raw::To(name, cookie),
                    // inotify also sends the two halves on their own
                    RenameMode::Both => return,
                    // macOS names one side without saying which
                    RenameMode::Any | RenameMode::Other => {
                        if path.symlink_metadata().is_ok() {
                            Raw::To(name, cookie)
                        } else {
                            Raw::From(name, cookie)
                        }
                    }
                },
                EventKind::Modify(ModifyKind::Metadata(_))
                | EventKind::Access(_)
                | EventKind::Other => return,
                EventKind::Modify(_) | EventKind::Any => Raw::Modify(name),
            };
            let raw = match raw {
                Raw::Create(name) | Raw::Modify(name) if cfg!(target_os = "macos") => {
                    let created = matches!(event.kind, EventKind::Create(_));
                    let m = path.symlink_metadata().ok();
                    let time = |f: fn(&std::fs::Metadata) -> std::io::Result<SystemTime>| m.as_ref().and_then(|m| f(m).ok());
                    match notified(created, time(std::fs::Metadata::created), time(std::fs::Metadata::modified), m.as_ref().is_some_and(std::fs::Metadata::is_dir), self.since) {
                        Notified::Earlier => continue,
                        Notified::Real if created => Raw::Create(name),
                        Notified::Real | Notified::Edited => Raw::Modify(name),
                    }
                }
                raw => raw,
            };
            let key = fold(&path.to_string_lossy());
            let Some(root) = self.root_of(&key) else {
                continue;
            };
            if self.excluded.inside(&root.key, &key) {
                self.shared.status().excluded += 1;
                continue;
            }
            let now = self.now();
            self.coalescer.push(raw, now, wall_ms());
        }
    }

    /// Exclusions, redaction and size; `None` when there is nothing to report.
    fn finish(&self, change: Change) -> Result<Option<Event>, ()> {
        let Change {
            mut op,
            mut path,
            mut from,
            t_ms,
            times,
        } = change;
        let left_out = |p: &str| {
            let key = fold(p);
            self.root_of(&key)
                .is_none_or(|r| self.excluded.matches(&r.key, &key))
        };
        if let Some(old) = from.take() {
            match (left_out(&old), left_out(&path)) {
                (false, false) => from = Some(old),
                (false, true) => (op, path) = (Op::Delete, old),
                (true, false) => op = Op::Create,
                (true, true) => return Err(()),
            }
        } else if left_out(&path) {
            return Err(());
        }
        let meta = if op == Op::Delete {
            None
        } else {
            std::fs::symlink_metadata(&path).ok()
        };
        if op == Op::Modify && meta.as_ref().is_some_and(std::fs::Metadata::is_dir) {
            return Ok(None);
        }
        let hide = |p: String| {
            let root = self
                .root_of(&fold(&p))
                .map_or_else(String::new, |r| r.path.to_string_lossy().into_owned());
            publish(&root, p)
        };
        Ok(Some(Event {
            t_ms,
            op,
            size: meta.filter(std::fs::Metadata::is_file).map(|m| m.len()),
            path: hide(path),
            from: from.map(hide),
            times,
        }))
    }

    /// False when nobody listens any more.
    fn deliver(&mut self, changes: Vec<Change>) -> bool {
        let temporary = self.coalescer.temporary - self.temporary;
        self.temporary = self.coalescer.temporary;
        if temporary > 0 {
            self.shared.status().excluded += temporary;
        }
        for change in changes {
            let event = match self.finish(change) {
                Ok(Some(event)) => event,
                Ok(None) => continue,
                Err(()) => {
                    self.shared.status().excluded += 1;
                    continue;
                }
            };
            let now = self.now();
            #[allow(clippy::cast_precision_loss)]
            let elapsed = (now - self.refilled) as f64 / 1000.0;
            self.tokens = (self.tokens + elapsed * RATE).min(BURST);
            self.refilled = now;
            if self.tokens < 1.0 {
                self.shared.lose();
                continue;
            }
            self.tokens -= 1.0;
            let t_ms = event.t_ms;
            match self.sink.try_send(event) {
                Ok(()) => {
                    let mut status = self.shared.status();
                    status.events += 1;
                    status.last_ms = Some(t_ms);
                }
                Err(TrySendError::Full(_)) => self.shared.lose(),
                Err(TrySendError::Disconnected(_)) => {
                    let mut status = self.shared.status();
                    status.error = Some("the receiver of file events is gone".into());
                    status.watching = 0;
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod before_watching {
    use super::*;

    #[test]
    fn earlier_events_are_told_from_new_ones() {
        let since = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let ago = |s: u64| Some(since - Duration::from_secs(s));
        let after = Some(since + Duration::from_millis(1));
        // a folder made just before, even when something was put in it since
        assert_eq!(notified(true, ago(1), after, true, since), Notified::Earlier);
        assert_eq!(notified(true, ago(1), ago(1), false, since), Notified::Earlier);
        assert_eq!(notified(false, ago(1), ago(1), false, since), Notified::Earlier);
        // made before, written since
        assert_eq!(notified(true, ago(1), after, false, since), Notified::Edited);
        assert_eq!(notified(false, ago(1), after, false, since), Notified::Real);
        // new, also when unpacked with an old date or when the file is gone already
        assert_eq!(notified(true, after, after, false, since), Notified::Real);
        assert_eq!(notified(true, ago(90_000), ago(90_000), false, since), Notified::Real);
        assert_eq!(notified(true, None, None, false, since), Notified::Real);
    }
}
