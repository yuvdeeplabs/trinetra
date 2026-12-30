//! Questions about the stored calls: totals, groups, sessions, and what made a session expensive.

use super::price;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// Groups returned; the rest is summed into `other`
const MAX_GROUPS: usize = 200;
const MAX_BINS: i64 = 1000;
/// Calls of one session returned
const MAX_CALLS: usize = 2000;
const DAY: i64 = 86_400_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tok {
    pub calls: i64,
    pub uncached: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub output: i64,
    pub reasoning: Option<i64>,
    pub total: i64,
    pub api_equiv_usd: Option<f64>,
    pub unpriced_calls: i64,
    pub reported_usd: Option<f64>,
    pub failed: i64,
    pub unknown_calls: i64,
    pub latency_ms_avg: Option<f64>,
    #[serde(skip)]
    latency: (f64, i64),
}

fn plus(a: &mut Option<f64>, b: Option<f64>) {
    if let Some(b) = b {
        *a = Some(a.unwrap_or(0.0) + b);
    }
}

impl Tok {
    fn add(&mut self, e: &Row) {
        self.calls += 1;
        self.failed += i64::from(e.status != "ok");
        if e.uncached.is_none() && e.output.is_none() {
            self.unknown_calls += 1;
        } else {
            let v = |x: Option<i64>| x.unwrap_or(0);
            self.uncached += v(e.uncached);
            self.cache_read += v(e.cache_read);
            self.cache_write += v(e.cache_write);
            self.output += v(e.output);
            self.total += v(e.uncached) + v(e.cache_read) + v(e.cache_write) + v(e.output);
            if let Some(r) = e.reasoning {
                self.reasoning = Some(self.reasoning.unwrap_or(0) + r);
            }
            // a local model has no API price; that isn't a gap in the price table
            if e.place != "local" {
                self.unpriced_calls += i64::from(e.usd.is_none());
                plus(&mut self.api_equiv_usd, e.usd);
            }
        }
        plus(&mut self.reported_usd, e.reported_usd);
        if let Some(l) = e.latency_ms {
            self.latency = (self.latency.0 + l, self.latency.1 + 1);
            self.latency_ms_avg = Some(self.latency.0 / self.latency.1 as f64);
        }
    }
}

/// A stored call with its list price.
struct Row {
    id: String,
    t: i64,
    source: String,
    app: String,
    client: Option<String>,
    provider: String,
    place: String,
    model: Option<String>,
    session: Option<String>,
    agent: Option<String>,
    agent_type: Option<String>,
    project: Option<String>,
    branch: Option<String>,
    uncached: Option<i64>,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    output: Option<i64>,
    reasoning: Option<i64>,
    latency_ms: Option<f64>,
    status: String,
    reported_usd: Option<f64>,
    billing: String,
    usd: Option<f64>,
}

impl Row {
    fn context(&self) -> Option<i64> {
        self.uncached.map(|u| u + self.cache_read.unwrap_or(0) + self.cache_write.unwrap_or(0))
    }
}

pub(crate) fn read_only(path: &Path) -> Result<Connection, String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| e.to_string())?;
    db.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    Ok(db)
}

fn open() -> Result<Connection, String> {
    read_only(&super::db_path().ok_or("AI observability is off")?)
}

fn rows(db: &Connection, clause: &str, args: impl rusqlite::Params, mut f: impl FnMut(Row)) -> Result<(), String> {
    let sql = format!(
        "select id,t,source,app,client,provider,place,model,session,agent,agent_type,project,branch,uncached,cache_read,cache_write,output,reasoning,
         latency_ms,status,reported_usd,billing,cache_write_1h from ai_event where {clause}"
    );
    let run = || -> rusqlite::Result<()> {
        let mut st = db.prepare(&sql)?;
        let mut rs = st.query(args)?;
        while let Some(r) = rs.next()? {
            let mut x = Row {
                id: r.get(0)?,
                t: r.get(1)?,
                source: r.get(2)?,
                app: r.get(3)?,
                client: r.get(4)?,
                provider: r.get(5)?,
                place: r.get(6)?,
                model: r.get(7)?,
                session: r.get(8)?,
                agent: r.get(9)?,
                agent_type: r.get(10)?,
                project: r.get(11)?,
                branch: r.get(12)?,
                uncached: r.get(13)?,
                cache_read: r.get(14)?,
                cache_write: r.get(15)?,
                output: r.get(16)?,
                reasoning: r.get(17)?,
                latency_ms: r.get(18)?,
                status: r.get(19)?,
                reported_usd: r.get(20)?,
                billing: r.get(21)?,
                usd: None,
            };
            let v = |n: Option<i64>| n.unwrap_or(0);
            if let (Some(m), Some(u)) = (&x.model, x.uncached) {
                x.usd = price::estimate(m, price::Counts { uncached: u, read: v(x.cache_read), write: v(x.cache_write), write_1h: v(r.get(22)?), output: v(x.output) });
            }
            f(x);
        }
        Ok(())
    };
    run().map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------------------ groups

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Dim {
    App,
    Project,
    Branch,
    Provider,
    Model,
    Session,
    Agent,
    AgentType,
    Place,
    Billing,
    Source,
    User,
    Device,
}

fn last_part(p: &str) -> &str {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p)
}

/// The same folder written differently is one project (drive letter case, separators).
fn project_key(p: &str) -> String {
    let p = p.replace('\\', "/");
    let p = p.trim_end_matches('/');
    if p.as_bytes().get(1) == Some(&b':') { p[..1].to_ascii_uppercase() + &p[1..] } else { p.to_owned() }
}

fn key(e: &Row, d: Dim) -> String {
    let o = |v: &Option<String>| v.clone().unwrap_or_default();
    match d {
        Dim::App => e.app.clone(),
        Dim::Project => e.project.as_deref().map(project_key).unwrap_or_default(),
        Dim::Branch => o(&e.branch),
        Dim::Provider => e.provider.clone(),
        Dim::Model => o(&e.model),
        Dim::Session => o(&e.session),
        Dim::Agent => e.agent.clone().unwrap_or_else(|| "main".into()),
        Dim::AgentType => e.agent_type.clone().unwrap_or_else(|| if e.agent.is_some() { "sub-agent".into() } else { "main".into() }),
        Dim::Place => e.place.clone(),
        Dim::Billing => e.billing.clone(),
        Dim::Source => e.source.clone(),
        Dim::User => std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default(),
        Dim::Device => "this".into(),
    }
}

fn label(e: &Row, d: Dim, k: &str) -> String {
    if k.is_empty() {
        return match d {
            Dim::Project => "No project stated",
            Dim::Session => "No session stated",
            _ => "Not stated",
        }
        .into();
    }
    match d {
        Dim::Project => last_part(k).into(),
        Dim::Session => title(e.project.as_deref(), e.t),
        Dim::Agent if k == "main" => "Main conversation".into(),
        Dim::Agent => format!("{} {}", e.agent_type.as_deref().unwrap_or("sub-agent"), &k[..k.char_indices().nth(8).map_or(k.len(), |(i, _)| i)]),
        Dim::AgentType if k == "main" => "Main conversation".into(),
        Dim::Place => match k {
            "local" => "This computer",
            "cloud" => "Cloud",
            _ => "Not known",
        }
        .into(),
        Dim::Billing => match k {
            "subscription" => "Covered by a plan",
            "charged" => "Charged per use",
            "local" => "Local, no charge",
            _ => "Not stated by the program",
        }
        .into(),
        Dim::Source => k
            .split(',')
            .map(|s| match s {
                "claude_code" | "codex" => "The program's own records",
                "ollama_log" => "Ollama's log",
                "gateway" => "Gateway",
                "otlp" => "OpenTelemetry",
                x => x,
            })
            .collect::<Vec<_>>()
            .join(" and "),
        Dim::Device => "This computer".into(),
        _ => k.into(),
    }
}

/// A session's name: its project and when it started. (The programs' own titles are made from the
/// conversation's text, so they aren't read.)
fn title(project: Option<&str>, start: i64) -> String {
    let when = jiff::Timestamp::from_millisecond(start).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%b %-d, %H:%M").to_string()).unwrap_or_default();
    format!("{} · {when}", project.map_or("No project", last_part))
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub key: String,
    pub label: String,
    pub tok: Tok,
    pub sessions: usize,
    pub first_ms: i64,
    pub last_ms: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub from_ms: i64,
    pub to_ms: i64,
    pub group_by: Dim,
    #[serde(default)]
    pub filter: HashMap<Dim, String>,
    #[serde(default)]
    pub bins: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Bin {
    pub t: i64,
    pub tok: Tok,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub app: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub first_ms: i64,
    pub last_ms: i64,
    pub tok: Tok,
    pub agents: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub total: Tok,
    pub previous: Tok,
    pub groups: Vec<Group>,
    pub other: Option<Group>,
    pub series: Vec<Bin>,
    pub sessions: Vec<SessionRow>,
}

#[derive(Default)]
struct Acc {
    g: Group,
    sessions: HashSet<String>,
    agents: HashSet<String>,
    models: HashMap<String, i64>,
    project: Option<String>,
    app: String,
}

impl Acc {
    fn add(&mut self, e: &Row) {
        if self.g.first_ms == 0 || e.t < self.g.first_ms {
            self.g.first_ms = e.t;
        }
        self.g.last_ms = self.g.last_ms.max(e.t);
        self.g.tok.add(e);
        if let Some(s) = &e.session {
            self.sessions.insert(s.clone());
        }
        if let Some(a) = &e.agent {
            self.agents.insert(a.clone());
        }
        if let Some(m) = &e.model {
            *self.models.entry(m.clone()).or_default() += 1;
        }
        if self.project.is_none() {
            self.project.clone_from(&e.project);
        }
        if self.app.is_empty() {
            self.app.clone_from(&e.app);
        }
    }

    fn session(self, id: String) -> SessionRow {
        SessionRow {
            title: title(self.project.as_deref(), self.g.first_ms),
            id,
            app: self.app,
            project: self.project,
            model: self.models.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|m| m.0),
            first_ms: self.g.first_ms,
            last_ms: self.g.last_ms,
            tok: self.g.tok,
            agents: self.agents.len(),
        }
    }
}

fn check(q: &Query) -> Result<(), String> {
    if q.to_ms <= q.from_ms || q.to_ms - q.from_ms > 4000 * DAY {
        return Err("not a valid period".into());
    }
    Ok(())
}

/// # Errors
/// For an invalid period, or when the store can't be read.
pub fn query(q: &Query) -> Result<Answer, String> {
    query_in(&open()?, q)
}

pub(super) fn query_in(db: &Connection, q: &Query) -> Result<Answer, String> {
    check(q)?;
    let span = q.to_ms - q.from_ms;
    let bins = q.bins.clamp(1, MAX_BINS);
    let mut a = Answer { series: (0..bins).map(|i| Bin { t: q.from_ms + span * i / bins, tok: Tok::default() }).collect(), ..Answer::default() };
    let mut groups: HashMap<String, Acc> = HashMap::new();
    let mut sessions: HashMap<String, Acc> = HashMap::new();
    rows(db, "t >= ?1 and t < ?2 order by t", params![q.from_ms - span, q.to_ms], |e| {
        if q.filter.iter().any(|(d, v)| key(&e, *d) != *v) {
            return;
        }
        if e.t < q.from_ms {
            a.previous.add(&e);
            return;
        }
        a.total.add(&e);
        // the inverse of the bins' start times above
        let mut i = usize::try_from((e.t - q.from_ms) * bins / span).unwrap_or(0).min(a.series.len() - 1);
        while i + 1 < a.series.len() && a.series[i + 1].t <= e.t {
            i += 1;
        }
        a.series[i].tok.add(&e);
        let k = key(&e, q.group_by);
        let g = groups.entry(k.clone()).or_default();
        if g.g.label.is_empty() {
            g.g.label = label(&e, q.group_by, &k);
            g.g.key = k;
        }
        g.add(&e);
        if let Some(s) = &e.session {
            sessions.entry(s.clone()).or_default().add(&e);
        }
    })?;
    let mut g: Vec<Group> = groups
        .into_values()
        .map(|mut x| {
            x.g.sessions = x.sessions.len();
            x.g
        })
        .collect();
    g.sort_by(|a, b| b.tok.total.cmp(&a.tok.total).then(b.tok.calls.cmp(&a.tok.calls)).then(a.key.cmp(&b.key)));
    if g.len() > MAX_GROUPS {
        let rest: HashSet<String> = g.split_off(MAX_GROUPS).into_iter().map(|x| x.key).collect();
        let mut o = Acc::default();
        rows(db, "t >= ?1 and t < ?2", params![q.from_ms, q.to_ms], |e| {
            if q.filter.iter().all(|(d, v)| key(&e, *d) == *v) && rest.contains(&key(&e, q.group_by)) {
                o.add(&e);
            }
        })?;
        o.g.sessions = o.sessions.len();
        o.g.label = format!("{} more", rest.len());
        a.other = Some(o.g);
    }
    a.groups = g;
    let mut s: Vec<SessionRow> = sessions.into_iter().map(|(id, x)| x.session(id)).collect();
    s.sort_by_key(|x| std::cmp::Reverse(x.tok.total));
    s.truncate(10);
    a.sessions = s;
    Ok(a)
}

/// Tokens per bin (None: no call in it), for the history view.
///
/// # Errors
/// When the store can't be read.
pub fn totals(from: i64, to: i64, bins: i64, app: Option<&str>) -> Result<Vec<Option<i64>>, String> {
    let bins = bins.clamp(1, MAX_BINS);
    let mut out = vec![None; usize::try_from(bins).unwrap_or(1)];
    let span = (to - from).max(1);
    rows(&open()?, "t >= ?1 and t < ?2 and (?3 is null or app = ?3)", params![from, to, app], |e| {
        let i = usize::try_from((e.t - from) * bins / span).unwrap_or(0).min(out.len() - 1);
        let mut t = Tok::default();
        t.add(&e);
        if t.unknown_calls == 0 {
            *out[i].get_or_insert(0) += t.total;
        }
    })?;
    Ok(out)
}

// ------------------------------------------------------------------------------------------ session

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub id: String,
    pub t: i64,
    pub model: Option<String>,
    pub agent: Option<String>,
    pub uncached: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub output: Option<i64>,
    pub reasoning: Option<i64>,
    pub context: Option<i64>,
    pub api_equiv_usd: Option<f64>,
    pub latency_ms: Option<f64>,
    pub status: String,
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub parent: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub tok: Tok,
    pub first_ms: i64,
    pub last_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub kind: &'static str,
    pub title: String,
    pub detail: String,
    pub evidence: &'static str,
    pub confidence: &'static str,
    pub advice: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolCount {
    pub name: String,
    pub calls: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileTouch {
    pub path: String,
    pub op: String,
    pub t: i64,
    pub tool: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub day: String,
    pub tok: Tok,
    pub context_avg: Option<i64>,
    pub context_max: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub row: SessionRow,
    pub calls: Vec<Call>,
    pub calls_total: usize,
    pub agents: Vec<Agent>,
    pub tools: Vec<ToolCount>,
    pub files: Vec<FileTouch>,
    pub days: Vec<Day>,
    pub findings: Vec<Finding>,
}

/// # Errors
/// When there is no such session, or the store can't be read.
pub fn session(id: &str) -> Result<Session, String> {
    session_in(&open()?, id)
}

pub(super) fn session_in(db: &Connection, id: &str) -> Result<Session, String> {
    let mut all: Vec<Row> = vec![];
    rows(db, "session = ?1 order by t limit 200000", [id], |e| all.push(e))?;
    if all.is_empty() {
        return Err("no calls are stored for this session".into());
    }
    let mut acc = Acc::default();
    let mut agents: BTreeMap<String, Acc> = BTreeMap::new();
    let mut kinds: HashMap<String, String> = HashMap::new();
    let mut days: BTreeMap<String, (Tok, Vec<i64>)> = BTreeMap::new();
    for e in &all {
        acc.add(e);
        let a = e.agent.clone().unwrap_or_else(|| "main".into());
        if let Some(k) = &e.agent_type {
            kinds.insert(a.clone(), k.clone());
        }
        agents.entry(a).or_default().add(e);
        let day = jiff::Timestamp::from_millisecond(e.t).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).date().to_string()).unwrap_or_default();
        let d = days.entry(day).or_default();
        d.0.add(e);
        // sub-agents start with a context of their own: only the main conversation's growth counts
        if e.agent.is_none() {
            d.1.extend(e.context());
        }
    }
    let list = |sql: &str| -> Result<Vec<(String, String, i64, String)>, String> {
        let mut st = db.prepare(sql).map_err(|e| e.to_string())?;
        let r = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(|e| e.to_string())?;
        r.collect::<Result<_, _>>().map_err(|e| e.to_string())
    };
    let tools = list("select name, '', count(*), '' from ai_tool where session = ?1 group by name order by 3 desc limit 100")?;
    let files = list("select path, op, t, name from ai_tool where session = ?1 and path is not null order by t desc limit 2000")?;
    let findings = findings(&all, &files);
    let step = all.len().div_ceil(MAX_CALLS).max(1);
    let total = all.len();
    let mut agents: Vec<Agent> = agents
        .into_iter()
        .map(|(id, a)| Agent {
            parent: (id != "main").then(|| "main".to_owned()),
            kind: kinds.remove(&id),
            id,
            first_ms: a.g.first_ms,
            last_ms: a.g.last_ms,
            tok: a.g.tok,
        })
        .collect();
    agents.sort_by_key(|a| (a.parent.is_some(), std::cmp::Reverse(a.tok.total)));
    Ok(Session {
        row: acc.session(id.to_owned()),
        calls: all
            .into_iter()
            .step_by(step)
            .map(|e| Call {
                context: e.context(),
                id: e.id,
                t: e.t,
                model: e.model,
                agent: e.agent,
                uncached: e.uncached,
                cache_read: e.cache_read,
                cache_write: e.cache_write,
                output: e.output,
                reasoning: e.reasoning,
                api_equiv_usd: e.usd,
                latency_ms: e.latency_ms,
                status: e.status,
                sources: e.source.split(',').map(str::to_owned).collect(),
            })
            .collect(),
        calls_total: total,
        agents,
        tools: tools.into_iter().map(|t| ToolCount { name: t.0, calls: t.2 }).collect(),
        files: files.into_iter().map(|f| FileTouch { path: f.0, op: f.1, t: f.2, tool: f.3 }).collect(),
        days: days
            .into_iter()
            .map(|(day, (tok, c))| Day { day, tok, context_avg: (!c.is_empty()).then(|| c.iter().sum::<i64>() / i64::try_from(c.len()).unwrap_or(1)), context_max: c.iter().max().copied() })
            .collect(),
        findings,
    })
}

fn short(n: i64) -> String {
    match n {
        1_000_000.. => format!("{:.2} M", n as f64 / 1e6),
        10_000.. => format!("{:.0} k", n as f64 / 1e3),
        _ => n.to_string(),
    }
}

/// What stands out in a session, each with the numbers behind it. Repeated context is described, not
/// called waste: a cache read is how the model remembers the conversation, at a fraction of the price.
fn findings(all: &[Row], files: &[(String, String, i64, String)]) -> Vec<Finding> {
    let mut out = vec![];
    let mut tok = Tok::default();
    all.iter().for_each(|e| tok.add(e));
    let main: Vec<(&Row, i64)> = all.iter().filter(|e| e.agent.is_none()).filter_map(|e| Some((e, e.context()?))).collect();
    let mean = |v: &[(&Row, i64)]| v.iter().map(|x| x.1).sum::<i64>() / i64::try_from(v.len()).unwrap_or(1).max(1);
    let q = main.len() / 4;
    if q >= 10 {
        let (first, last) = (mean(&main[..q]), mean(&main[main.len() - q..]));
        if first > 0 && last > 2 * first && last > 50_000 {
            let usd = |v: &[(&Row, i64)]| v.iter().map(|x| x.0.usd).sum::<Option<f64>>().map(|u| u / v.len() as f64);
            let price = usd(&main[..q]).zip(usd(&main[main.len() - q..])).map_or(String::new(), |(a, b)| format!(" At API prices a call went from ${a:.3} to ${b:.3}."));
            out.push(Finding {
                kind: "context_growth",
                title: format!("Each call grew {:.1} times larger", last as f64 / first as f64),
                detail: format!("The first quarter of the conversation's calls sent {} tokens on average, the last quarter {}.{price}", short(first), short(last)),
                evidence: "reported",
                confidence: "high",
                advice: (last > 150_000).then(|| "A fresh session that starts from a short handover note would send far less with every call.".into()),
            });
        }
    }
    if tok.total > 1_000_000 && tok.cache_read * 2 > tok.total {
        let share = tok.cache_read as f64 * 100.0 / tok.total as f64;
        out.push(Finding {
            kind: "repeated_context",
            title: format!("{share:.0} % of the tokens were context sent again"),
            detail: format!("{} of {} tokens were read from the provider's cache: earlier conversation, instructions and files repeated with each call. They cost a fraction of new input and aren't waste by themselves, but they grow with the length of the session.", short(tok.cache_read), short(tok.total)),
            evidence: "reported",
            confidence: "high",
            advice: None,
        });
    }
    // the cache expired: a large context written again rather than read
    let again: Vec<i64> = main.windows(2).filter(|w| w[0].1 > 50_000 && w[1].1 > 50_000).filter_map(|w| w[1].0.cache_write.filter(|c| *c * 2 > w[1].1)).collect();
    if again.len() >= 2 {
        out.push(Finding {
            kind: "cache_rewritten",
            title: format!("The context was written to the cache again {} times", again.len()),
            detail: format!("{} tokens were stored anew instead of read, usually after a pause longer than the cache lives or a change near the start of the conversation. Writing costs more than reading.", short(again.iter().sum())),
            evidence: "inferred",
            confidence: "medium",
            advice: Some("Finish related work without long pauses, or start afresh after one.".into()),
        });
    }
    let span = all.last().map_or(0, |l| l.t) - all.first().map_or(0, |f| f.t);
    if span > DAY {
        out.push(Finding {
            kind: "long_session",
            title: format!("The session spans {:.1} days", span as f64 / DAY as f64),
            detail: format!("{} calls between its first and last.", all.len()),
            evidence: "reported",
            confidence: "high",
            advice: None,
        });
    }
    if tok.failed >= 3 && tok.failed * 20 >= tok.calls {
        out.push(Finding {
            kind: "failures",
            title: format!("{} of {} calls failed", tok.failed, tok.calls),
            detail: "The program recorded an error for them. Tokens of failed calls aren't stated.".into(),
            evidence: "reported",
            confidence: "high",
            advice: None,
        });
    }
    if tok.total > 5_000_000 && tok.output * 500 < tok.total {
        out.push(Finding {
            kind: "low_output",
            title: "Much was read for little output".into(),
            detail: format!("{} tokens generated out of {} in total ({:.2} %).", short(tok.output), short(tok.total), tok.output as f64 * 100.0 / tok.total as f64),
            evidence: "reported",
            confidence: "medium",
            advice: None,
        });
    }
    let mut reads: HashMap<&str, i64> = HashMap::new();
    for f in files.iter().filter(|f| f.1 == "read") {
        *reads.entry(&f.0).or_default() += 1;
    }
    let mut often: Vec<(&str, i64)> = reads.into_iter().filter(|r| r.1 >= 5).collect();
    often.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if let Some((p, n)) = often.first() {
        out.push(Finding {
            kind: "repeated_reads",
            title: format!("{} file{} read five times or more", often.len(), if often.len() == 1 { " was" } else { "s were" }),
            detail: format!("Most often {}: {n} times. Each reading adds the file to the context again.", last_part(p)),
            evidence: "reported",
            confidence: "medium",
            advice: None,
        });
    }
    out
}

// ------------------------------------------------------------------------------------------ export

/// Every call of the period that matches the filter, as CSV or JSON. No text is stored, so none is
/// exported.
///
/// # Errors
/// For an invalid period or when the store can't be read.
pub fn export(q: &Query, json: bool) -> Result<String, String> {
    check(q)?;
    let mut list = vec![];
    rows(&open()?, "t >= ?1 and t < ?2 order by t", params![q.from_ms, q.to_ms], |e| {
        if q.filter.iter().all(|(d, v)| key(&e, *d) == *v) {
            list.push(e);
        }
    })?;
    let when = |t: i64| jiff::Timestamp::from_millisecond(t).map(|t| t.to_string()).unwrap_or_default();
    if json {
        let v: Vec<serde_json::Value> = list
            .iter()
            .map(|e| {
                serde_json::json!({"time": when(e.t), "id": e.id, "sources": e.source.split(',').collect::<Vec<_>>(), "app": e.app, "client": e.client,
                    "provider": e.provider, "place": e.place, "model": e.model, "session": e.session, "agent": e.agent, "agentType": e.agent_type,
                    "project": e.project, "branch": e.branch, "uncachedInput": e.uncached, "cacheRead": e.cache_read, "cacheWrite": e.cache_write,
                    "output": e.output, "reasoningInOutput": e.reasoning, "latencyMs": e.latency_ms, "status": e.status, "billing": e.billing,
                    "reportedUsd": e.reported_usd, "estimatedApiEquivalentUsd": e.usd})
            })
            .collect();
        return serde_json::to_string_pretty(&v).map_err(|e| e.to_string());
    }
    let mut s = String::from("time,id,sources,app,client,provider,place,model,session,agent,agent_type,project,branch,uncached_input,cache_read,cache_write,output,reasoning_in_output,latency_ms,status,billing,reported_usd,estimated_api_equivalent_usd\r\n");
    for e in &list {
        let n = |v: Option<i64>| v.map(|v| v.to_string()).unwrap_or_default();
        let f = |v: Option<f64>| v.map(|v| v.to_string()).unwrap_or_default();
        let o = |v: &Option<String>| v.clone().unwrap_or_default();
        let cells = [
            when(e.t), e.id.clone(), e.source.replace(',', "+"), e.app.clone(), o(&e.client), e.provider.clone(), e.place.clone(), o(&e.model), o(&e.session), o(&e.agent),
            o(&e.agent_type), o(&e.project), o(&e.branch), n(e.uncached), n(e.cache_read), n(e.cache_write), n(e.output), n(e.reasoning), f(e.latency_ms), e.status.clone(),
            e.billing.clone(), f(e.reported_usd), f(e.usd),
        ];
        s.push_str(&cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
        s.push_str("\r\n");
    }
    Ok(s)
}

/// A CSV cell; text a spreadsheet would run as a formula is made plain.
fn cell(c: &str) -> String {
    let c = if c.starts_with(['=', '+', '@', '\t', '\r']) || (c.starts_with('-') && c.parse::<f64>().is_err()) { format!("'{c}") } else { c.to_owned() };
    if c.contains([',', '"', '\n', '\r']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c }
}

/// The columns of a stored row, for tests.
#[cfg(test)]
pub(super) fn stored(db: &Connection) -> Vec<(String, Option<i64>, Option<i64>, Option<i64>, Option<i64>, String)> {
    let mut v = vec![];
    rows(db, "1 order by t, id", [], |e| v.push((e.id, e.uncached, e.cache_read, e.cache_write, e.output, e.source))).expect("readable");
    v
}

