//! File activity: names of files created, changed, renamed or deleted in folders the user chose, and
//! the files AI programs say their tools touched. Off until the user turns it on; never contents.
//!
//! Without administrator rights the system doesn't say which program changed a file. A change is
//! given to a program only by evidence: an AI program's own record of editing that very file within
//! a few seconds (reported), or, weaker, the only program writing at that moment (inferred).

use super::{system, tokens};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use trinetra_fileactivity as fa;

pub const MAX_ROWS: i64 = 500_000;
const QUEUE: usize = 8192;
const MAX_ANSWER: usize = 2000;
/// A tool's own record and the change on disk are this close together at most
const NEAR_MS: i64 = 10_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub enabled: bool,
    pub folders: Vec<String>,
    pub excluded: Vec<String>,
    pub retention_days: i64,
}
impl Default for Config {
    fn default() -> Self {
        Self { enabled: false, folders: vec![], excluded: fa::default_excluded(), retention_days: 30 }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub folders: Vec<String>,
    pub excluded: Vec<String>,
    pub retention_days: i64,
    pub watching: usize,
    pub events: u64,
    pub lost: u64,
    pub error: Option<String>,
    pub attribution: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEvent {
    pub t: i64,
    pub op: String,
    pub path: String,
    pub from: Option<String>,
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub session: Option<String>,
    pub basis: &'static str,
    pub how: String,
}

#[derive(Default)]
struct Running {
    config: Option<Config>,
    watcher: Option<fa::Watcher>,
    error: Option<String>,
}
static RUNNING: Mutex<Running> = Mutex::new(Running { config: None, watcher: None, error: None });

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}
fn file() -> Option<PathBuf> {
    tokens::db_path().map(|p| p.with_file_name("files.json"))
}

fn schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "create table if not exists file_event(id integer primary key, t integer not null, op text not null, path text not null, old text,
           writer text);
         create index if not exists file_event_t on file_event(t);",
    )
}

/// Starts watching if the user turned it on.
pub fn start() {
    let c: Config = file().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    apply(c);
}

fn apply(c: Config) {
    // one change at a time; the state itself stays free while folders are opened, which can be slow
    static CHANGING: Mutex<()> = Mutex::new(());
    let _one = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
    // stopping the old watcher closes its queue, which ends its writer thread
    let old = running().watcher.take();
    if let Some(w) = old {
        w.stop();
    }
    let (mut watcher, mut error) = (None, None);
    if c.enabled {
        let (tx, rx) = sync_channel(QUEUE);
        match fa::Watcher::start(fa::Config { folders: c.folders.iter().map(PathBuf::from).collect(), excluded: c.excluded.clone(), ..fa::Config::default() }, tx) {
            Ok(w) => {
                watcher = Some(w);
                let days = c.retention_days;
                super::spawn_resource("files", move || write(&rx, days));
            }
            Err(e) => error = Some(e),
        }
    }
    *running() = Running { config: Some(c), watcher, error };
}

fn write(rx: &Receiver<fa::Event>, days: i64) {
    let Some(db) = tokens::db_path().and_then(|p| Connection::open(p).ok()) else { return };
    let _ = db.busy_timeout(Duration::from_secs(5));
    if let Err(e) = schema(&db) {
        running().error = Some(e.to_string());
        return;
    }
    let mut pruned: Option<Instant> = None;
    while !super::resources_stopping() {
        let first = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(e) => e,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let batch: Vec<fa::Event> = std::iter::once(first).chain(rx.try_iter().take(1000)).collect();
        // a crowd of changes has no single likely author
        let writer = if batch.len() <= 50 { system::only_writer() } else { None };
        let run = || -> rusqlite::Result<()> {
            let tx = db.unchecked_transaction()?;
            for e in &batch {
                let op = match e.op {
                    fa::Op::Create => "create",
                    fa::Op::Modify => "modify",
                    fa::Op::Rename => "rename",
                    fa::Op::Delete => "delete",
                };
                db.prepare_cached("insert into file_event(t, op, path, old, writer) values(?1,?2,?3,?4,?5)")?.execute(params![e.t_ms, op, e.path, e.from, writer])?;
            }
            tx.commit()
        };
        if let Err(e) = run() {
            running().error = Some(format!("file activity isn't being saved: {e}"));
        }
        if pruned.is_none_or(|p| p.elapsed() > Duration::from_secs(600)) {
            pruned = Some(Instant::now());
            let _ = db.execute("delete from file_event where t < ?1", [super::unix_us() / 1000 - days.clamp(1, 400) * 86_400_000]);
            let _ = db.execute("delete from file_event where id <= (select max(id) from file_event) - ?1", [MAX_ROWS]);
        }
    }
}

#[must_use]
pub fn status() -> Status {
    let r = running();
    let c = r.config.clone().unwrap_or_default();
    let w = r.watcher.as_ref().map(fa::Watcher::status);
    let failed = w.as_ref().and_then(|w| w.failed.first().map(|(f, why)| format!("{f}: {why}")));
    Status {
        enabled: c.enabled,
        folders: c.folders,
        excluded: c.excluded,
        retention_days: c.retention_days,
        watching: w.as_ref().map_or(0, |w| w.watching),
        events: w.as_ref().map_or(0, |w| w.events),
        lost: w.as_ref().map_or(0, |w| w.lost),
        error: r.error.clone().or(failed).or_else(|| w.and_then(|w| w.error)),
        attribution: "The system names the program that changed a file only to administrators. Trinetra names one when an AI program recorded the same edit itself, or marks it as inferred when a single program was writing at that moment.",
    }
}

/// # Errors
/// When the choice can't be saved.
pub fn configure(mut c: Config) -> Result<Status, String> {
    let p = file().ok_or("the data folder isn't available")?;
    c.folders.retain(|f| !f.trim().is_empty());
    if c.folders.len() > 50 || c.excluded.len() > 500 {
        return Err("too many folders or exclusions".into());
    }
    c.retention_days = c.retention_days.clamp(1, 400);
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&c).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())?;
    apply(c);
    Ok(status())
}

pub(crate) fn delete_all() -> Result<(), String> {
    let Some(p) = tokens::db_path() else { return Ok(()) };
    let run = || -> rusqlite::Result<()> {
        let db = Connection::open(p)?;
        db.busy_timeout(Duration::from_secs(5))?;
        schema(&db)?;
        db.execute_batch("delete from file_event;")
    };
    run().map_err(|e| e.to_string())
}

/// Newest first, at most [`MAX_ANSWER`].
///
/// # Errors
/// When the store can't be read.
pub fn query(from_ms: i64, to_ms: i64, app: Option<&str>, path: Option<&str>) -> Result<Vec<FileEvent>, String> {
    let db = tokens::query::read_only(&tokens::db_path().ok_or("AI observability is off")?)?;
    query_in(&db, from_ms, to_ms, app, path).map_err(|e| e.to_string())
}

/// One spelling per path, for comparing.
fn norm(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}

fn query_in(db: &Connection, from: i64, to: i64, app: Option<&str>, path: Option<&str>) -> rusqlite::Result<Vec<FileEvent>> {
    let part = path.map(norm);
    let wanted = |p: &str| part.as_ref().is_none_or(|x| norm(p).contains(x));
    // what AI programs recorded about their own tools
    let mut st = db.prepare_cached(
        "select x.t, x.op, x.path, x.name, x.session, (select app from ai_event e where e.session = x.session limit 1) from ai_tool x
         where x.path is not null and x.t >= ?1 and x.t < ?2 order by x.t desc limit 20000",
    )?;
    let mut own: Vec<(FileEvent, bool)> = st
        .query_map([from - NEAR_MS, to + NEAR_MS], |r| {
            let name: Option<String> = r.get(5)?;
            Ok((
                FileEvent { t: r.get(0)?, op: r.get(1)?, path: r.get(2)?, from: None, app_id: None, how: format!("recorded by the program itself ({})", r.get::<_, String>(3)?), session: r.get(4)?, app_name: name, basis: "reported" },
                false,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut out: Vec<FileEvent> = vec![];
    let seen = db.prepare_cached("select t, op, path, old, writer from file_event where t >= ?1 and t < ?2 order by t desc limit 20000");
    if let Ok(mut st) = seen {
        let mut rows = st.query([from, to])?;
        while let Some(r) = rows.next()? {
            let mut e = FileEvent { t: r.get(0)?, op: r.get(1)?, path: r.get(2)?, from: r.get(3)?, app_id: None, app_name: None, session: None, basis: "unavailable", how: "the system doesn't say which program did this".into() };
            let key = norm(&e.path);
            if let Some((o, used)) = own.iter_mut().find(|(o, _)| o.op == "modify" && (o.t - e.t).abs() <= NEAR_MS && norm(&o.path) == key) {
                *used = true;
                (e.app_name, e.session, e.basis) = (o.app_name.clone(), o.session.clone(), "reported");
                e.how = format!("seen on disk, and {}", o.how);
            } else if let Some(w) = r.get::<_, Option<String>>(4)? {
                (e.app_name, e.basis) = (Some(w), "inferred");
                e.how = "correlated: the only program writing much to disk in those seconds".into();
            }
            out.push(e);
        }
    }
    out.extend(own.into_iter().filter(|(o, used)| !used && o.t >= from && o.t < to).map(|(o, _)| o));
    out.retain(|e| wanted(&e.path) && app.is_none_or(|a| e.app_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(a) || n.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case(a)))));
    out.sort_by_key(|e| std::cmp::Reverse(e.t));
    out.truncate(MAX_ANSWER);
    Ok(out)
}

/// File operations per bin, where they were recorded.
pub(super) fn count(db: &Connection, start: i64, width: i64, end: i64, bins: &mut [system::HistoryBin]) {
    let Ok(mut st) = db.prepare("select (t / 1000 - ?1) / ?2, count(*) from file_event where t >= ?1 * 1000 and t < ?3 * 1000 group by 1") else { return };
    let Ok(rows) = st.query_map([start, width, end], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))) else { return };
    for (i, n) in rows.flatten() {
        if let Some(b) = usize::try_from(i).ok().and_then(|i| bins.get_mut(i)) {
            b.files = Some(n);
        }
    }
}

pub(super) fn collector() -> system::Collector {
    let s = status();
    system::Collector {
        id: "files",
        name: "File activity",
        state: if !s.enabled { "off" } else if s.watching == 0 { "unavailable" } else if s.error.is_some() || s.lost > 0 { "degraded" } else { "ok" },
        lost: s.lost,
        permission: "Your choice of folders".into(),
        capabilities: vec!["Names of files created, changed, renamed or deleted"],
        error: s.error,
        ..system::Collector::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribution_needs_evidence() {
        let db = Connection::open_in_memory().expect("db");
        db.execute_batch("create table ai_event(session text, app text); create table ai_tool(id, t integer, event, session, agent, name, path, op); insert into ai_event values('S','Claude Code');
            insert into ai_tool values('1', 50000, '', 'S', null, 'Edit', 'C:\\w\\a.rs', 'modify'), ('2', 90000, '', 'S', null, 'Read', 'C:\\w\\b.rs', 'read');").expect("sql");
        // no file store yet: the programs' own records alone
        assert_eq!(query_in(&db, 0, 100_000, None, None).expect("rows").len(), 2);
        schema(&db).expect("schema");
        db.execute_batch("insert into file_event(t,op,path,writer) values(52000,'modify','c:/w/A.rs',null),(52000,'modify','C:\\w\\c.rs','Editor'),(80000,'delete','C:\\w\\a.rs',null);").expect("sql");
        let v = query_in(&db, 0, 100_000, None, None).expect("rows");
        let basis = |p: &str, op: &str| v.iter().find(|e| norm(&e.path) == norm(p) && e.op == op).map(|e| e.basis);
        assert_eq!(v.len(), 4, "the edit seen twice is one: {v:?}");
        assert_eq!(basis("C:\\w\\a.rs", "modify"), Some("reported"));
        assert_eq!(basis("C:\\w\\c.rs", "modify"), Some("inferred"));
        assert_eq!(basis("C:\\w\\a.rs", "delete"), Some("unavailable"), "too far from the edit to be the same act");
        assert_eq!(query_in(&db, 0, 100_000, Some("Claude Code"), Some("a.rs")).expect("rows").len(), 1);
    }
}
