//! AI token accounting from several sources into one store (`observatory.sqlite`), one row per model
//! call. Sources: the usage records AI programs keep themselves ([`claude`], [`codex`]), the local
//! engine's log ([`ollama`]), the integrated gateway and OpenTelemetry. The key of a row is the
//! provider's response id, so copies of one call from several sources merge instead of adding up.
//!
//! Nothing is read before the user agrees ([`Settings::sources`]). Only counts, model, times, ids,
//! the project folder, tool names and the files those tools name are kept; never text. The original
//! records are opened read-only and never changed.
//!
//! Provider differences are settled when a call is stored: `uncached + cache_read + cache_write` is
//! the whole input for every provider, and `reasoning` is a part of `output`, never added to it. A
//! count nobody stated is NULL.

#![allow(clippy::many_single_char_names, clippy::similar_names, clippy::cast_precision_loss, clippy::needless_for_each, clippy::type_complexity, clippy::struct_field_names)]

mod claude;
mod codex;
mod ollama;
pub mod price;
pub mod query;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

pub const DEFAULT_RETENTION_DAYS: i64 = 400;
/// Rows kept at most (about 300 bytes each)
pub const MAX_EVENTS: i64 = 2_000_000;
/// A longer line is skipped without being held in memory (pasted images make lines of many MB)
const MAX_LINE: u64 = 64 << 20;
const MAX_FILES: usize = 20_000;
const SCAN_EVERY: Duration = Duration::from_secs(10);
/// While nobody is looking: a scan opens every record file. Records are appended to files and read on
/// from where reading had got to, so a later scan finds the same calls.
const SCAN_BACKGROUND: Duration = Duration::from_secs(60);
/// Bytes read between two commits
const CHUNK: u64 = 16 << 20;

/// One model call.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub t: i64,
    pub source: &'static str,
    pub app: String,
    pub client: Option<String>,
    pub provider: String,
    /// `local`, `cloud` or `unknown`
    pub place: &'static str,
    pub model: Option<String>,
    pub session: Option<String>,
    pub agent: Option<String>,
    pub agent_type: Option<String>,
    pub project: Option<String>,
    pub branch: Option<String>,
    pub uncached: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    /// Part of `cache_write` kept for an hour (it has another price)
    pub cache_write_1h: Option<i64>,
    pub output: Option<i64>,
    pub reasoning: Option<i64>,
    pub latency_ms: Option<f64>,
    pub ttft_ms: Option<f64>,
    pub status: &'static str,
    pub retries: Option<i64>,
    pub reported_usd: Option<f64>,
    /// `subscription`, `charged`, `local` or `not_stated`
    pub billing: &'static str,
    pub pid: Option<i64>,
    pub proc_start_ms: Option<i64>,
}

/// A tool the program used in a call; the path only for tools that name a file.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolUse {
    pub id: String,
    pub t: i64,
    pub event: String,
    pub session: Option<String>,
    pub agent: Option<String>,
    pub name: String,
    pub path: Option<String>,
    pub op: Option<&'static str>,
}

/// What a file's reader must remember between two readings.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FileState {
    session: Option<String>,
    thread: Option<String>,
    project: Option<String>,
    branch: Option<String>,
    client: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    plan: Option<String>,
    agent_type: Option<String>,
    has_records: bool,
    last_total: Option<i64>,
    tasks: ollama::Tasks,
    /// More than one model is loaded: the log doesn't say which one a call used
    several: bool,
    /// When a chat's own header was written
    started: Option<i64>,
}

#[derive(Default)]
struct Out {
    events: Vec<Event>,
    tools: Vec<ToolUse>,
    malformed: u64,
}

pub(crate) fn ms(rfc3339: &str) -> Option<i64> {
    rfc3339.parse::<jiff::Timestamp>().ok().map(jiff::Timestamp::as_millisecond)
}

// ------------------------------------------------------------------------------------------ settings

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Budget {
    pub daily_tokens: Option<i64>,
    pub daily_usd: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Sources the user agreed to; empty = nothing is read
    pub sources: Vec<String>,
    /// The user has answered the question
    pub asked: bool,
    pub retention_days: i64,
    /// Set when the history is deleted: older records aren't imported again
    pub not_before_ms: i64,
    pub budget: Budget,
}

impl Default for Settings {
    fn default() -> Self {
        Self { sources: vec![], asked: false, retention_days: DEFAULT_RETENTION_DAYS, not_before_ms: 0, budget: Budget::default() }
    }
}

/// Where the sources' records are. Every candidate of every system; the ones that exist are used.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub claude: Vec<PathBuf>,
    pub codex: Vec<PathBuf>,
    pub ollama: Vec<PathBuf>,
}

impl Roots {
    #[must_use]
    pub fn of_user() -> Self {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = std::env::home_dir().unwrap_or_default();
        let claude = var("CLAUDE_CONFIG_DIR").map_or_else(|| vec![home.join(".claude"), home.join(".config/claude")], |d| vec![d]);
        let codex = var("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        let mut ollama = vec![home.join(".ollama/logs")];
        ollama.extend(var("LOCALAPPDATA").map(|d| d.join("Ollama")));
        Self { claude: claude.into_iter().map(|d| d.join("projects")).collect(), codex: vec![codex.join("sessions"), codex.join("archived_sessions")], ollama }
    }

    fn of(&self, source: &str) -> &[PathBuf] {
        match source {
            "claude_code" => &self.claude,
            "codex" => &self.codex,
            "ollama_log" => &self.ollama,
            _ => &[],
        }
    }

    fn files(&self, source: &str) -> Vec<(PathBuf, u64)> {
        let mut out = vec![];
        for r in self.of(source) {
            walk(r, 0, &mut out, &|n| if source == "ollama_log" { n.starts_with("server") && has_ext(n, "log") } else { has_ext(n, "jsonl") });
        }
        out
    }
}

fn has_ext(name: &str, ext: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// Files below `dir`, without following links.
fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, u64)>, want: &dyn Fn(&str) -> bool) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ty) = e.file_type() else { continue };
        if ty.is_dir() && depth < 8 {
            walk(&e.path(), depth + 1, out, want);
        } else if ty.is_file() && out.len() < MAX_FILES && want(&e.file_name().to_string_lossy()) {
            // the length of the open file: Windows' directory entry lags while a program appends
            let p = e.path();
            if let Ok(m) = std::fs::metadata(&p) {
                out.push((p, m.len()));
            }
        }
    }
}

/// Names of the models of this computer's Ollama, by the hash of their weights and by name.
fn ollama_models() -> &'static (HashMap<String, String>, Vec<String>) {
    static M: OnceLock<(HashMap<String, String>, Vec<String>)> = OnceLock::new();
    M.get_or_init(|| {
        let root = std::env::var_os("OLLAMA_MODELS").map_or_else(|| std::env::home_dir().unwrap_or_default().join(".ollama/models"), PathBuf::from).join("manifests");
        let mut files = vec![];
        walk(&root, 0, &mut files, &|_| true);
        let mut by: HashMap<String, Vec<String>> = HashMap::new();
        let mut names = vec![];
        for (p, len) in files.into_iter().filter(|(_, len)| *len < 1 << 20) {
            let _ = len;
            let (Some(tag), Some(model)) = (p.file_name(), p.parent().and_then(Path::file_name)) else { continue };
            let name = format!("{}:{}", model.to_string_lossy(), tag.to_string_lossy());
            let Some(v) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
            let weights = v["layers"].as_array().into_iter().flatten().find(|l| l["mediaType"].as_str().is_some_and(|m| m.rsplit('.').next() == Some("model")));
            if let Some(h) = weights.and_then(|l| l["digest"].as_str()).and_then(|d| d.strip_prefix("sha256:")) {
                by.entry(h.to_owned()).or_default().push(name.clone());
            }
            names.push(name);
        }
        let joined = by.into_iter().map(|(h, mut n)| {
            n.sort();
            (h, n.join(" = "))
        });
        (joined.collect(), names)
    })
}

/// The model name(s) a weights file belongs to; several names can share the same weights.
fn blob_names(hash: &str) -> String {
    ollama_models().0.get(hash).cloned().unwrap_or_else(|| format!("weights {}", &hash[..hash.len().min(12)]))
}

/// The name of a model installed in this computer's Ollama.
fn local_model(name: &str) -> bool {
    !name.is_empty() && ollama_models().1.iter().any(|m| m == name || m.strip_suffix(":latest") == Some(name))
}

// ------------------------------------------------------------------------------------------ store

pub struct Store {
    pub db: Connection,
}

const COLS: &str = "id,t,source,app,client,provider,place,model,session,agent,agent_type,project,branch,uncached,cache_read,cache_write,cache_write_1h,output,reasoning,latency_ms,ttft_ms,status,retries,reported_usd,billing,pid,proc_start_ms";

impl Store {
    /// # Errors
    /// When the database can't be opened or prepared.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "pragma journal_mode=wal; pragma synchronous=normal;
             create table if not exists ai_merged(id text primary key, t integer not null) without rowid;
             create table if not exists ai_event(id text primary key, t integer not null, source text not null, app text not null,
               client text, provider text not null, place text not null, model text, session text, agent text, agent_type text, project text,
               branch text, uncached integer, cache_read integer, cache_write integer, cache_write_1h integer, output integer,
               reasoning integer, latency_ms real, ttft_ms real, status text not null, retries integer, reported_usd real,
               billing text not null, pid integer, proc_start_ms integer);
             create index if not exists ai_event_t on ai_event(t);
             create index if not exists ai_event_session on ai_event(session, t);
             create table if not exists ai_tool(id text primary key, t integer not null, event text, session text, agent text, name text not null,
               path text, op text);
             create index if not exists ai_tool_session on ai_tool(session, t);
             create index if not exists ai_tool_path on ai_tool(t) where path is not null;
             create table if not exists ai_file(path text primary key, source text not null, size integer not null, pos integer not null,
               head text not null, state text not null, malformed integer not null default 0);",
        )?;
        Ok(Self { db })
    }

    /// Stores calls; one already known is completed, never counted twice. A repeated row of a
    /// streamed answer carries counts that only grow, so the larger one is the final one.
    fn add(tx: &rusqlite::Transaction, events: &[Event], tools: &[ToolUse], not_before: i64) -> rusqlite::Result<()> {
        let mut st = tx.prepare_cached(&format!(
            "insert into ai_event({COLS}) values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27)
             on conflict(id) do update set
               t = min(t, excluded.t),
               source = case when instr(','||source||',', ','||excluded.source||',') then source else source||','||excluded.source end,
               client = coalesce(client, excluded.client), model = coalesce(model, excluded.model),
               session = coalesce(session, excluded.session), agent = coalesce(agent, excluded.agent),
               agent_type = coalesce(agent_type, excluded.agent_type), project = coalesce(project, excluded.project),
               branch = coalesce(branch, excluded.branch),
               uncached = coalesce(max(uncached, excluded.uncached), uncached, excluded.uncached),
               cache_read = coalesce(max(cache_read, excluded.cache_read), cache_read, excluded.cache_read),
               cache_write = coalesce(max(cache_write, excluded.cache_write), cache_write, excluded.cache_write),
               cache_write_1h = coalesce(max(cache_write_1h, excluded.cache_write_1h), cache_write_1h, excluded.cache_write_1h),
               output = coalesce(max(output, excluded.output), output, excluded.output),
               reasoning = coalesce(max(reasoning, excluded.reasoning), reasoning, excluded.reasoning),
               latency_ms = coalesce(latency_ms, excluded.latency_ms), ttft_ms = coalesce(ttft_ms, excluded.ttft_ms),
               retries = coalesce(retries, excluded.retries), reported_usd = coalesce(reported_usd, excluded.reported_usd),
               billing = case when billing = 'not_stated' then excluded.billing else billing end,
               pid = coalesce(pid, excluded.pid), proc_start_ms = coalesce(proc_start_ms, excluded.proc_start_ms)"
        ))?;
        for e in events.iter().filter(|e| e.t >= not_before) {
            st.execute(params![
                e.id, e.t, e.source, e.app, e.client, e.provider, e.place, e.model, e.session, e.agent, e.agent_type, e.project, e.branch, e.uncached,
                e.cache_read, e.cache_write, e.cache_write_1h, e.output, e.reasoning, e.latency_ms, e.ttft_ms, e.status, e.retries, e.reported_usd,
                e.billing, e.pid, e.proc_start_ms
            ])?;
        }
        let mut st = tx.prepare_cached("insert or ignore into ai_tool values(?1,?2,?3,?4,?5,?6,?7,?8)")?;
        for x in tools.iter().filter(|x| x.t >= not_before) {
            let path = x.path.as_deref().map(|p| if trinetra_fileactivity::sensitive(p) { trinetra_fileactivity::redact(p) } else { p.to_owned() });
            st.execute(params![x.id, x.t, x.event, x.session, x.agent, x.name, path, x.op])?;
        }
        Ok(())
    }

    /// Stores calls from a live source (gateway, telemetry).
    ///
    /// # Errors
    /// When the database can't be written.
    pub fn add_live(&mut self, events: &[Event], not_before: i64) -> rusqlite::Result<()> {
        let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        Self::add(&tx, events, &[], not_before)?;
        tx.commit()?;
        if let Some(t) = events.iter().map(|e| e.t).min() {
            self.reconcile(t)?;
        }
        Ok(())
    }

    /// Reads what a file gained since the last time. Returns the calls read.
    ///
    /// # Errors
    /// When the file can't be read or the database can't be written; what was committed stays.
    ///
    /// `wanted` is asked with the database locked: once the user deleted the history or withdrew
    /// the source, nothing more is added.
    fn ingest(&mut self, source: &str, path: &Path, size: u64, not_before: i64, wanted: &dyn Fn() -> bool) -> Result<u64, String> {
        let key = path.to_string_lossy().into_owned();
        let known: Option<(i64, i64, String, String)> = self
            .db
            .query_row("select size, pos, head, state from ai_file where path = ?1", [&key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .ok();
        if known.as_ref().is_some_and(|k| k.0 == int(size)) {
            return Ok(0);
        }
        let err = |e: std::io::Error| e.to_string();
        let mut f = std::fs::File::open(path).map_err(err)?;
        let mut first = [0u8; 256];
        let n = f.read(&mut first).map_err(err)?;
        // the start of the file up to its first line end tells a rotated or rewritten file
        let line_end = first[..n].iter().position(|b| *b == b'\n').unwrap_or(n);
        let head = first[..line_end].iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)).to_string();
        let (mut pos, mut st) = match known {
            Some((_, pos, h, s)) if h == head && pos <= int(size) => (u64::try_from(pos).unwrap_or(0), serde_json::from_str(&s).unwrap_or_default()),
            _ => (0, FileState::default()),
        };
        if source == "claude_code" && st.agent_type.is_none() {
            st.agent_type = claude::agent_type(path);
        }
        f.seek(SeekFrom::Start(pos)).map_err(err)?;
        let mut r = BufReader::with_capacity(1 << 18, f);
        let mut buf = Vec::new();
        let mut read = 0;
        loop {
            let mut out = Out::default();
            let from = pos;
            let mut end = false;
            while pos - from < CHUNK {
                buf.clear();
                let n = r.by_ref().take(MAX_LINE).read_until(b'\n', &mut buf).map_err(err)?;
                if n == 0 {
                    end = true;
                    break;
                }
                if buf.last() != Some(&b'\n') {
                    if (n as u64) < MAX_LINE {
                        end = true; // a line still being written: read it when it is complete
                        break;
                    }
                    pos += n as u64 + skip_line(&mut r).map_err(err)?;
                    out.malformed += 1;
                    continue;
                }
                pos += n as u64;
                let l = buf.trim_ascii_end();
                match source {
                    "claude_code" => claude::line(l, &mut st, &mut out),
                    "codex" => codex::line(l, &mut st, &mut out),
                    _ => ollama::line(l, &mut st, &mut out),
                }
            }
            read += out.events.len() as u64;
            // an unfinished last line leaves size behind pos: recorded size is what was seen
            let state = serde_json::to_string(&st).map_err(|e| e.to_string())?;
            let earliest = out.events.iter().map(|e| e.t).min();
            let kept = (|| {
                let tx = self.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                if !wanted() {
                    return Ok(false);
                }
                Self::add(&tx, &out.events, &out.tools, not_before)?;
                if let (Some(_), Some(s)) = (&st.plan, &st.session) {
                    tx.execute("update ai_event set billing = 'subscription' where session = ?1 and billing = 'not_stated' and provider = 'OpenAI'", [s])?;
                }
                if source != "ollama_log" && let Some(s) = out.events.iter().find_map(|e| e.session.as_ref()) {
                    // the program's own records are complete: its telemetry copies go
                    tx.execute("delete from ai_event where session = ?1 and source = 'otlp'", [s])?;
                }
                tx.execute(
                    "insert into ai_file values(?1,?2,?3,?4,?5,?6,?7) on conflict(path) do update set
                       size=excluded.size, pos=excluded.pos, head=excluded.head, state=excluded.state, malformed=malformed+excluded.malformed",
                    params![key, source, if end { int(size) } else { int(pos) }, int(pos), head, state, int(out.malformed)],
                )?;
                tx.commit()?;
                if let Some(t) = earliest {
                    self.reconcile(t)?;
                }
                Ok(true)
            })()
            .map_err(|e: rusqlite::Error| e.to_string())?;
            if end || !kept || super::resources_stopping() {
                return Ok(read);
            }
        }
    }

    /// The engine's log also sees calls that a program or the gateway recorded itself. A local call
    /// with the same counts at the same time is that call: the log's copy goes, its duration stays.
    /// A cancelled call has no counts on either side: there the same end and duration tell.
    fn reconcile(&self, since: i64) -> rusqlite::Result<()> {
        // a log read again (renamed, rotated) brings back calls that were already joined
        self.db.execute("delete from ai_event where source = 'ollama_log' and id in (select id from ai_merged)", [])?;
        let mut st = self.db.prepare_cached(
            "select o.id, e.id, o.latency_ms from ai_event o join ai_event e on e.t between o.t - coalesce(o.latency_ms, 0) - 15000 and o.t + 15000
             where o.source = 'ollama_log' and instr(e.source, 'ollama_log') = 0 and e.place <> 'cloud' and o.t >= ?1 - 900000
               and ((o.output is null and e.output is null and e.source = 'gateway'
                     and abs(e.latency_ms - o.latency_ms) < 250 and abs(e.t + e.latency_ms - o.t) < 2000)
                 or (o.output > 0 and e.output = o.output
               and (coalesce(e.uncached,0) + coalesce(e.cache_read,0) + coalesce(e.cache_write,0) in (o.uncached + coalesce(o.cache_read,0), o.uncached)
                    or e.uncached = o.uncached + coalesce(o.cache_read,0))))
             order by abs(e.t + coalesce(e.latency_ms, 0) - o.t)",
        )?;
        let pairs: Vec<(String, String, Option<f64>)> = st.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        // one of the log's calls for each call, the nearest in time first
        let mut used = std::collections::HashSet::new();
        for (log, own, latency) in pairs {
            if !used.contains(&own) && self.db.execute("delete from ai_event where id = ?1", [&log])? == 1 {
                self.db.execute(
                    "update ai_event set latency_ms = coalesce(latency_ms, ?2), place = 'local', billing = 'local',
                       source = case when instr(source, 'ollama_log') then source else source||',ollama_log' end where id = ?1",
                    params![own, latency],
                )?;
                self.db.execute("insert or ignore into ai_merged select ?1, t from ai_event where id = ?2", [&log, &own])?;
                used.insert(own);
            }
        }
        Ok(())
    }

    fn prune(&self, now_ms: i64, days: i64) -> rusqlite::Result<()> {
        let cutoff = now_ms - days.max(1) * 86_400_000;
        self.db.execute("delete from ai_event where t < ?1", [cutoff])?;
        self.db.execute("delete from ai_tool where t < ?1", [cutoff])?;
        self.db.execute("delete from ai_merged where t < ?1", [cutoff])?;
        self.db.execute("delete from ai_event where rowid in (select rowid from ai_event order by t desc limit -1 offset ?1)", [MAX_EVENTS])?;
        self.db.execute("delete from ai_tool where rowid in (select rowid from ai_tool order by t desc limit -1 offset ?1)", [MAX_EVENTS])?;
        Ok(())
    }
}

fn int(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn skip_line(r: &mut impl BufRead) -> std::io::Result<u64> {
    let mut n = 0;
    loop {
        let b = r.fill_buf()?;
        if b.is_empty() {
            return Ok(n);
        }
        let (used, end) = b.iter().position(|c| *c == b'\n').map_or((b.len(), false), |i| (i + 1, true));
        r.consume(used);
        n += used as u64;
        if end {
            return Ok(n);
        }
    }
}

// ------------------------------------------------------------------------------------------ service

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub detected: bool,
    pub enabled: bool,
    pub path: Option<String>,
    pub files: usize,
    pub bytes: u64,
    pub events: i64,
    pub last_event_ms: Option<i64>,
    pub last_scan_ms: Option<i64>,
    pub error: Option<String>,
    pub note: &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub consent: bool,
    pub scanning: bool,
    pub scanned: usize,
    pub to_scan: usize,
    pub sources: Vec<SourceStatus>,
    pub db_bytes: u64,
    pub retention_days: i64,
}

/// (id, name, what it gives and can't give)
const SOURCES: &[(&str, &str, &str)] = &[
    ("claude_code", "Claude Code", "Exact counts per call, session, sub-agent and tool, for plan and API sign-in alike. It doesn't record which of the two paid."),
    ("codex", "Codex (command line and IDE)", "Exact counts per call and session, with the plan when signed in with ChatGPT."),
    ("ollama_log", "Ollama", "Exact counts and duration of every request to the local engine, from its log. The log doesn't name the program that asked."),
];

#[derive(Default)]
struct Progress {
    scanning: bool,
    scanned: usize,
    to_scan: usize,
    last_scan_ms: Option<i64>,
    errors: HashMap<&'static str, String>,
}

struct Service {
    dir: PathBuf,
    settings: Mutex<Settings>,
    progress: Mutex<Progress>,
    wake: std::sync::Condvar,
}

static SERVICE: OnceLock<Service> = OnceLock::new();

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn service() -> Result<&'static Service, String> {
    SERVICE.get().ok_or_else(|| "AI observability is off, or this window can't write to the data folder".into())
}

/// The store shared by token accounting, file activity, insights and resource history.
pub fn db_path() -> Option<PathBuf> {
    SERVICE.get().map(|s| s.dir.join("observatory.sqlite"))
}

/// Starts the reader. It does nothing until the user agrees to a source.
pub fn start(dir: PathBuf) {
    let settings = std::fs::read(dir.join("tokens.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if SERVICE.set(Service { dir, settings: Mutex::new(settings), progress: Mutex::default(), wake: std::sync::Condvar::new() }).is_ok() {
        super::spawn_resource("tokens", worker);
    }
}

fn save(s: &Service, new: Settings) -> Result<(), String> {
    let tmp = s.dir.join("tokens.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&new).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, s.dir.join("tokens.json")).map_err(|e| e.to_string())?;
    *guard(&s.settings) = new;
    s.wake.notify_all();
    Ok(())
}

/// The user's choice of sources (an empty list stops reading; what was imported stays).
///
/// # Errors
/// For an unknown source, or when the choice can't be saved.
pub fn consent(sources: &[String]) -> Result<Status, String> {
    let s = service()?;
    if let Some(bad) = sources.iter().find(|x| !SOURCES.iter().any(|(id, ..)| id == x)) {
        return Err(format!("unknown source {bad}"));
    }
    let new = Settings { sources: sources.to_vec(), asked: true, ..guard(&s.settings).clone() };
    save(s, new)?;
    status()
}

/// # Errors
/// When the budget can't be saved.
pub fn budget(set: Option<Budget>) -> Result<Budget, String> {
    let s = service()?;
    if let Some(b) = set {
        let new = Settings { budget: Budget { daily_tokens: b.daily_tokens.filter(|v| *v > 0), daily_usd: b.daily_usd.filter(|v| *v > 0.0) }, ..guard(&s.settings).clone() };
        save(s, new)?;
    }
    Ok(guard(&s.settings).budget.clone())
}

/// The user deleted Trinetra's history: every call goes, and older records aren't imported again.
///
/// # Errors
/// When the database can't be changed.
pub fn delete_all() -> Result<(), String> {
    let Ok(s) = service() else { return Ok(()) };
    let new = Settings { not_before_ms: super::unix_us() / 1000, ..guard(&s.settings).clone() };
    save(s, new)?;
    let st = Store::open(&s.dir.join("observatory.sqlite")).map_err(|e| e.to_string())?;
    // where reading had got to goes too: it names record files. Files not written since are skipped.
    st.db.execute_batch("begin immediate; delete from ai_event; delete from ai_tool; delete from ai_file; delete from ai_merged; commit;").map_err(|e| e.to_string())?;
    // the rows are gone; giving the space back may fail when someone is reading
    let _ = st.db.execute_batch("vacuum; pragma wal_checkpoint(truncate);");
    Ok(())
}

/// Record files and their size per source. Walking the folders takes a while: at most once a minute.
fn record_files(roots: &Roots) -> Vec<(usize, u64)> {
    static SEEN: Mutex<Option<(std::time::Instant, Vec<(usize, u64)>)>> = Mutex::new(None);
    let mut held = guard(&SEEN);
    if let Some((_, v)) = held.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(60)) {
        return v.clone();
    }
    let v: Vec<(usize, u64)> = SOURCES.iter().map(|(id, ..)| roots.files(id)).map(|f| (f.len(), f.iter().map(|x| x.1).sum())).collect();
    *held = Some((std::time::Instant::now(), v.clone()));
    v
}

/// # Errors
/// When AI observability is off.
pub fn status() -> Result<Status, String> {
    let s = service()?;
    let set = guard(&s.settings).clone();
    let path = s.dir.join("observatory.sqlite");
    let roots = Roots::of_user();
    let counts: Vec<(String, i64, Option<i64>)> = query::read_only(&path)
        .ok()
        .and_then(|d| d.prepare("select source, count(*), max(t) from ai_event group by source").and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()).ok())
        .unwrap_or_default();
    let seen = record_files(&roots);
    let mut sources = vec![];
    for ((id, name, note), (files, bytes)) in SOURCES.iter().zip(seen) {
        let own = counts.iter().filter(|c| c.0.split(',').any(|s| s == *id));
        let p = guard(&s.progress);
        sources.push(SourceStatus {
            id,
            name,
            detected: files > 0,
            enabled: set.sources.iter().any(|x| x == id),
            path: roots.of(id).iter().find(|r| r.is_dir()).map(|r| r.to_string_lossy().into_owned()),
            files,
            bytes,
            events: own.clone().map(|c| c.1).sum(),
            last_event_ms: own.filter_map(|c| c.2).max(),
            last_scan_ms: p.last_scan_ms,
            error: p.errors.get(id).cloned(),
            note,
        });
    }
    let p = guard(&s.progress);
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    Ok(Status {
        consent: set.asked,
        scanning: p.scanning,
        scanned: p.scanned,
        to_scan: p.to_scan,
        sources,
        db_bytes: size(&path) + size(&path.with_extension("sqlite-wal")),
        retention_days: set.retention_days,
    })
}

/// Stores calls seen by the gateway.
///
/// # Errors
/// When they can't be written; the caller may try again: a call is never stored twice.
pub fn record(events: &[Event]) -> Result<(), String> {
    let s = service()?;
    let nb = guard(&s.settings).not_before_ms;
    Store::open(&s.dir.join("observatory.sqlite")).and_then(|mut st| st.add_live(events, nb)).map_err(|e| e.to_string())
}

fn worker() {
    let Some(s) = SERVICE.get() else { return };
    let path = s.dir.join("observatory.sqlite");
    let mut store = match Store::open(&path) {
        Ok(st) => st,
        Err(e) => {
            for (id, ..) in SOURCES {
                guard(&s.progress).errors.insert(id, e.to_string());
            }
            return;
        }
    };
    let roots = Roots::of_user();
    let (mut pruned, mut otlp_from) = (0, 0);
    while !super::resources_stopping() {
        let set = guard(&s.settings).clone();
        scan(&mut store, &roots, &set, s);
        let now = super::unix_us() / 1000;
        otlp_from = from_telemetry(&mut store, otlp_from, set.not_before_ms, now);
        if now - pruned > 3_600_000 {
            pruned = now;
            let _ = store.prune(now, set.retention_days);
        }
        let g = guard(&s.settings);
        // short waits, so an exit isn't held up
        let mut waited = Duration::ZERO;
        let mut g = Some(g);
        // someone who starts looking gets fresh numbers at once, unless they are
        while waited < if super::hw::is_watched() { SCAN_EVERY } else { SCAN_BACKGROUND } && !super::resources_stopping() {
            let Some(held) = g.take() else { break };
            let (held, r) = s.wake.wait_timeout(held, Duration::from_millis(500)).unwrap_or_else(PoisonError::into_inner);
            if !r.timed_out() {
                break;
            }
            g = Some(held);
            waited += Duration::from_millis(500);
        }
    }
}

fn written_ms(p: &Path) -> Option<i64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    i64::try_from(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn scan(store: &mut Store, roots: &Roots, set: &Settings, s: &Service) {
    let sizes: HashMap<String, i64> = store
        .db
        .prepare_cached("select path, size from ai_file")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    let mut todo = vec![];
    for (id, ..) in SOURCES.iter().filter(|(id, ..)| set.sources.iter().any(|x| x == id)) {
        guard(&s.progress).errors.remove(id);
        todo.extend(roots.files(id).into_iter().filter(|(p, n)| match sizes.get(p.to_string_lossy().as_ref()) {
            Some(known) => *known != int(*n),
            // not written since the history was deleted: nothing in it is wanted
            None => set.not_before_ms == 0 || written_ms(p).is_none_or(|t| t >= set.not_before_ms),
        }).map(|(p, n)| (*id, p, n)));
    }
    {
        let mut p = guard(&s.progress);
        (p.scanning, p.scanned, p.to_scan) = (todo.len() > 3, 0, todo.len());
    }
    for (id, path, size) in todo {
        if super::resources_stopping() || *guard(&s.settings) != *set {
            break;
        }
        if let Err(e) = store.ingest(id, &path, size, set.not_before_ms, &|| *guard(&s.settings) == *set) {
            // the file name is left out: a project's name can be private
            guard(&s.progress).errors.insert(id, format!("a record file couldn't be read: {e}"));
        }
        guard(&s.progress).scanned += 1;
    }
    let mut p = guard(&s.progress);
    p.scanning = false;
    p.last_scan_ms = Some(super::unix_us() / 1000);
}

/// Calls that programs reported over OpenTelemetry, for sessions without records of their own.
fn from_telemetry(store: &mut Store, from_ns: i64, not_before: i64, now: i64) -> i64 {
    let Some(ai) = super::db_path() else { return from_ns };
    let since = (from_ns - 600_000_000_000).max(0);
    let Ok(recs) = super::telemetry::Store::open(&ai).and_then(|t| t.records(since, None, super::telemetry::MAX_RECORDS)) else {
        return from_ns;
    };
    if recs.last().is_none_or(|r| r.ts_ns <= from_ns) {
        return from_ns;
    }
    let newest = recs.iter().map(|r| r.ts_ns).max().unwrap_or(from_ns).min(now * 1_000_000);
    let own: std::collections::HashSet<String> = store
        .db
        .prepare("select distinct session from ai_event where session is not null and source <> 'otlp'")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default();
    let events: Vec<Event> =
        super::telemetry::attrib::model_calls(&recs).0.iter().filter(|c| c.session.as_ref().is_none_or(|s| !own.contains(s))).map(of_telemetry).collect();
    // a call can first arrive as an event and later as a span, which describes it better: what was
    // stored of this stretch is replaced as a whole
    let whole = i64::try_from(recs.len()).is_ok_and(|n| n < super::telemetry::MAX_RECORDS);
    let replace = |store: &mut Store| -> rusqlite::Result<()> {
        let tx = store.db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if whole {
            tx.execute("delete from ai_event where substr(source, 1, 4) = 'otlp' and t >= ?1", [since / 1_000_000])?;
        }
        Store::add(&tx, &events, &[], not_before)?;
        tx.commit()?;
        events.iter().map(|e| e.t).min().map_or(Ok(()), |t| store.reconcile(t))
    };
    if replace(store).is_err() {
        return from_ns;
    }
    newest
}

fn of_telemetry(c: &super::telemetry::attrib::ModelCall) -> Event {
    use super::telemetry::attrib::Billing;
    let int = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let local = c.billing == Billing::Local;
    Event {
        id: format!("otlp:{}:{}:{}:{}", c.service, c.ts, c.new_inp, c.out),
        t: c.ts / 1_000_000,
        source: "otlp",
        app: c.service.clone(),
        provider: c.provider.clone(),
        place: if local { "local" } else if c.billing == Billing::Unknown { "unknown" } else { "cloud" },
        model: c.model.clone(),
        session: c.session.clone(),
        uncached: c.known_in().map(int),
        cache_read: c.stated.2.then(|| int(c.cached)),
        output: c.known_out().map(int),
        latency_ms: (c.te > c.ts).then(|| (c.te - c.ts) as f64 / 1e6),
        status: if c.ok { "ok" } else { "error" },
        retries: Some(int(c.attempt.saturating_sub(1))),
        reported_usd: (c.how == "reported").then_some(c.cost).flatten(),
        billing: match c.billing {
            Billing::Charged => "charged",
            Billing::Subscription => "subscription",
            Billing::Local => "local",
            Billing::Web | Billing::Unknown => "not_stated",
        },
        ..Event::default()
    }
}

#[cfg(test)]
mod tests;
