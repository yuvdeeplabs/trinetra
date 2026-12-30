//! What was out of the ordinary, found on this computer from its own history. Every finding carries
//! the numbers behind it and what they were compared with. A country or a new destination says where
//! traffic went, not that anything is wrong. Nothing is blocked.

#![allow(clippy::many_single_char_names, clippy::similar_names, clippy::cast_precision_loss, clippy::needless_for_each, clippy::type_complexity, clippy::struct_field_names)]

use super::tokens;
use crate::backend::{Monitor, history};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(300);
const KEEP_DAYS: i64 = 90;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;
const MB: f64 = 1e6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub view: String,
    pub id: String,
    pub from_ms: i64,
    pub to_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Insight {
    pub id: String,
    pub kind: String,
    pub t: i64,
    pub end_ms: Option<i64>,
    pub title: String,
    pub what: String,
    pub why: String,
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub evidence: String,
    pub confidence: String,
    pub link: Option<Link>,
    pub dismissed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sensitivity {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub sensitivity: Sensitivity,
    /// Kept for a country source; matched against the network's name until one exists
    pub watch_countries: Vec<String>,
    pub watch_hosts: Vec<String>,
    /// `kind:subject` patterns the user called normal
    pub suppressed: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub label: &'static str,
    pub findings: usize,
    pub tokens: Option<i64>,
    pub net_bytes: Option<u64>,
    pub new_destinations: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct List {
    pub items: Vec<Insight>,
    pub summary: Vec<Summary>,
    pub learning: Option<String>,
}

fn open() -> Result<Connection, String> {
    let run = || -> rusqlite::Result<Connection> {
        let db = Connection::open(tokens::db_path().ok_or(rusqlite::Error::InvalidQuery)?)?;
        db.busy_timeout(Duration::from_secs(5))?;
        schema(&db)?;
        Ok(db)
    };
    run().map_err(|e| e.to_string())
}

fn schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "create table if not exists insight(id text primary key, kind text not null, t integer not null, end_t integer, title text not null, what text not null,
           why text not null, app text, app_name text, evidence text not null, confidence text not null, link text, dismissed integer not null default 0);
         create index if not exists insight_t on insight(t);",
    )
}

// ------------------------------------------------------------------------------------------ baseline

/// What is normal: `value` stands out when it is above the usual high (95th percentile) times a
/// factor and above `floor`. None with too few observations to say.
#[derive(Debug, PartialEq)]
struct Unusual {
    usual_high: f64,
    median: f64,
    samples: usize,
    confidence: &'static str,
}

fn unusual(value: f64, past: &[f64], floor: f64, s: Sensitivity) -> Option<Unusual> {
    let (need, factor) = match s {
        Sensitivity::Low => (72, 5.0),
        Sensitivity::Normal => (48, 3.0),
        Sensitivity::High => (24, 2.0),
    };
    if past.len() < need || value < floor {
        return None;
    }
    let mut v = past.to_vec();
    v.sort_by(f64::total_cmp);
    let (high, median) = (v[(v.len() * 95 / 100).min(v.len() - 1)], v[v.len() / 2]);
    (value > high * factor).then_some(Unusual { usual_high: high, median, samples: v.len(), confidence: if v.len() >= 24 * 7 { "high" } else { "medium" } })
}

struct Found {
    kind: &'static str,
    /// What the finding is about: with the kind, what "always normal" suppresses
    subject: String,
    t: i64,
    end: i64,
    title: String,
    what: String,
    why: String,
    app: Option<(String, String)>,
    evidence: &'static str,
    confidence: &'static str,
    link: Option<(&'static str, String)>,
}

fn size(b: f64) -> String {
    if b >= 1e9 { format!("{:.1} GB", b / 1e9) } else { format!("{:.0} MB", b / MB) }
}

/// Hourly rows of one application: (key, name, value now, values before)
type Series = HashMap<(String, String), (f64, Vec<f64>)>;

fn hourly(db: &Connection, column: &str, hour: i64) -> rusqlite::Result<Series> {
    let mut out = Series::new();
    let mut st = db.prepare(&format!("select key, name, t, {column} from app_use join app on app.id = app_use.app where span = 3600 and t <= ?1 and t >= ?1 - 30 * 86400 and {column} is not null"))?;
    let mut r = st.query([hour])?;
    while let Some(x) = r.next()? {
        let e = out.entry((x.get(0)?, x.get(1)?)).or_default();
        if x.get::<_, i64>(2)? == hour { e.0 = x.get(3)? } else { e.1.push(x.get(3)?) }
    }
    Ok(out)
}

/// Findings of the full hour starting at `hour` (unix seconds) from the stored history.
fn of_store(db: &Connection, hour: i64, s: Sensitivity) -> rusqlite::Result<Vec<Found>> {
    let mut out = vec![];
    let hours: i64 = db.query_row("select count(*) from sys_use where span = 3600 and t < ?1", [hour], |r| r.get(0))?;
    for ((key, name), (now, mut past)) in hourly(db, "gpu", hour)? {
        // hours in which the program wasn't among the heaviest are hours of little use
        past.resize(past.len().max(usize::try_from(hours).unwrap_or(0).min(720)), 0.0);
        if let Some(u) = unusual(now, &past, 25.0, s) {
            out.push(Found {
                kind: "gpu", subject: key.clone(), t: hour, end: hour + HOUR,
                title: format!("{name} used the GPU far more than usual"),
                what: format!("{now:.0} % of the GPU on average for an hour."),
                why: format!("In the {} hours before, its usual was {:.0} % and it rarely passed {:.0} %.", u.samples, u.median, u.usual_high),
                app: Some((key.clone(), name)), evidence: "measured", confidence: u.confidence, link: Some(("app", key)),
            });
        }
    }
    // a program that starts using a local AI engine
    let mut st = db.prepare("select c.key, c.name, s.key, s.name, port, first from link_use join app c on c.id = client join app s on s.id = server where first >= ?1 and first < ?1 + 3600 and client <> server")?;
    let rows: Vec<(String, String, String, String, i64, i64)> = st.query_map([hour], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<Result<_, _>>()?;
    let since: Option<i64> = db.query_row("select min(first) from link_use", [], |r| r.get(0))?;
    for (ck, cn, sk, sn, port, first) in rows {
        let ai = ["ollama", "llama-server", "lm studio", "lmstudio", "vllm"].iter().any(|e| sk.contains(e));
        if ai && since.is_some_and(|x| first - x > 2 * DAY) {
            out.push(Found {
                kind: "new_ai_client", subject: format!("{ck}>{sk}"), t: first, end: hour + HOUR,
                title: format!("{cn} used {sn} for the first time"),
                what: format!("It connected to port {port} on this computer."),
                why: format!("No such connection in the {} days Trinetra has watched local connections.", (first - since.unwrap_or(first)) / DAY),
                app: Some((ck.clone(), cn)), evidence: "measured", confidence: "medium", link: Some(("app", ck)),
            });
        }
    }
    // tokens
    let mut st = db.prepare(
        "select t / 3600000 * 3600, sum(coalesce(uncached,0) + coalesce(cache_read,0) + coalesce(cache_write,0) + coalesce(output,0)), sum(status = 'error'), count(*)
         from ai_event where t >= (?1 - 30 * 86400) * 1000 and t < (?1 + 3600) * 1000 group by 1",
    )?;
    let rows: Vec<(i64, f64, i64, i64)> = st.query_map([hour], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    let past: Vec<f64> = rows.iter().filter(|r| r.0 < hour).map(|r| r.1).collect();
    if let Some((_, now, failed, calls)) = rows.iter().find(|r| r.0 == hour) {
        if let Some(u) = unusual(*now, &past, 5e6, s) {
            out.push(Found {
                kind: "token_spike", subject: "all".into(), t: hour, end: hour + HOUR,
                title: "Far more AI tokens than usual in an hour".into(),
                what: format!("{:.1} million tokens in {calls} calls.", now / 1e6),
                why: format!("In {} earlier hours with AI use, the usual was {:.1} million and it rarely passed {:.1} million.", u.samples, u.median / 1e6, u.usual_high / 1e6),
                app: None, evidence: "reported", confidence: u.confidence, link: Some(("history", String::new())),
            });
        }
        if *failed >= 5 && failed * 5 >= *calls {
            out.push(Found {
                kind: "ai_failures", subject: "all".into(), t: hour, end: hour + HOUR,
                title: format!("{failed} of {calls} AI calls failed"),
                what: "The programs or the engine recorded an error for them.".into(),
                why: "At least one in five failed within an hour.".into(),
                app: None, evidence: "reported", confidence: "high", link: Some(("history", String::new())),
            });
        }
    }
    // the context of a conversation that keeps growing
    let mut st = db.prepare(
        "select session, avg(case when t < ?1 * 1000 - 3600000 then x end), avg(case when t >= ?1 * 1000 then x end), sum(t >= ?1 * 1000), max(project), max(app) from
           (select session, t, project, app, coalesce(uncached,0) + coalesce(cache_read,0) + coalesce(cache_write,0) as x from ai_event
            where agent is null and session in (select session from ai_event where t >= ?1 * 1000 and t < (?1 + 3600) * 1000 and session is not null) and t < (?1 + 3600) * 1000 and output is not null)
         group by session",
    )?;
    let rows: Vec<(String, Option<f64>, Option<f64>, i64, Option<String>, String)> = st.query_map([hour], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<Result<_, _>>()?;
    for (id, before, now, calls, project, app) in rows {
        if let (Some(b), Some(n)) = (before, now)
            && calls >= 20 && n > 200_000.0 && n > b * 2.0
        {
            let place = project.as_deref().and_then(|p| p.rsplit(['/', '\\']).next()).unwrap_or("an unnamed project").to_owned();
            out.push(Found {
                kind: "context_growth", subject: id.clone(), t: hour, end: hour + HOUR,
                title: format!("A {app} session in {place} now sends {:.0} k tokens per call", n / 1e3),
                what: format!("{calls} calls in this hour, {:.0} k tokens of context each.", n / 1e3),
                why: format!("Earlier in the session a call sent {:.0} k on average. A fresh session with a short handover would send less.", b / 1e3),
                app: None, evidence: "reported", confidence: "high", link: Some(("session", id)),
            });
        }
    }
    // many deletions at once
    if let Ok(n) = db.query_row("select count(*) from file_event where op = 'delete' and t >= ?1 * 1000 and t < (?1 + 3600) * 1000", [hour], |r| r.get::<_, i64>(0))
        && n >= 500
    {
        out.push(Found {
            kind: "file_deletions", subject: "all".into(), t: hour, end: hour + HOUR,
            title: format!("{n} files were deleted within an hour"),
            what: "In the folders whose activity you record.".into(),
            why: "500 or more in an hour is reported whatever the history.".into(),
            app: None, evidence: "measured", confidence: "medium", link: Some(("history", String::new())),
        });
    }
    Ok(out)
}

/// One hour of one program's traffic to one network
struct Net {
    /// Hours since the period began
    bin: usize,
    app: String,
    asn: String,
    org: String,
    out: u64,
    total: u64,
}

/// Findings of the last bin from traffic of the hours before. `covered`: hours really recorded.
fn of_network(cells: &[Net], covered: &[f32], hour: i64, p: &Prefs, name: &dyn Fn(&str) -> (String, String)) -> Vec<Found> {
    let Some(last) = covered.len().checked_sub(1) else { return vec![] };
    let recorded = covered[..last].iter().filter(|c| **c > 0.5).count();
    let mut out = vec![];
    let skip = |app: &str| matches!(app, "unattributed" | "system" | "");
    let mut up: HashMap<&str, Vec<f64>> = HashMap::new();
    let mut known: HashSet<(&str, &str)> = HashSet::new();
    let mut apps: HashSet<&str> = HashSet::new();
    for c in cells {
        up.entry(&c.app).or_insert_with(|| vec![0.0; last + 1])[c.bin] += c.out as f64;
        if c.bin < last {
            known.insert((&c.app, &c.asn));
            apps.insert(&c.app);
        }
    }
    for (app, v) in up.iter().filter(|(a, _)| !skip(a)) {
        let past: Vec<f64> = v[..last].iter().zip(covered).filter(|(_, c)| **c > 0.5).map(|(v, _)| *v).collect();
        if let Some(u) = unusual(v[last], &past, 100.0 * MB, p.sensitivity) {
            let (id, n) = name(app);
            out.push(Found {
                kind: "upload", subject: (*app).to_owned(), t: hour, end: hour + HOUR,
                title: format!("{n} uploaded far more than usual"),
                what: format!("{} sent within an hour.", size(v[last])),
                why: format!("In {} recorded hours it rarely sent more than {}.", u.samples, size(u.usual_high)),
                app: Some((id.clone(), n)), evidence: "measured", confidence: u.confidence, link: Some(("app", id)),
            });
        }
    }
    let watched = |org: &str| p.watch_hosts.iter().chain(&p.watch_countries).find(|w| !w.trim().is_empty() && org.to_lowercase().contains(&w.trim().to_lowercase()));
    let floor = match p.sensitivity {
        Sensitivity::Low => 50.0 * MB,
        Sensitivity::Normal => 10.0 * MB,
        Sensitivity::High => MB,
    };
    for c in cells.iter().filter(|c| c.bin == last && !skip(&c.app) && !c.asn.is_empty()) {
        let (id, n) = name(&c.app);
        let app = Some((id.clone(), n.clone()));
        let org = if c.org.is_empty() { format!("AS{}", c.asn) } else { c.org.clone() };
        if let Some(w) = watched(&c.org) {
            out.push(Found {
                kind: "watchlist", subject: format!("{}>{}", c.app, c.asn), t: hour, end: hour + HOUR,
                title: format!("{n} reached {org}, which is on your watchlist"),
                what: format!("{} in an hour.", size(c.total as f64)), why: format!("It matches \"{w}\"."),
                app, evidence: "measured", confidence: "high", link: Some(("app", id)),
            });
        } else if recorded >= 48 && apps.contains(c.app.as_str()) && !known.contains(&(c.app.as_str(), c.asn.as_str())) && c.total as f64 >= floor {
            out.push(Found {
                kind: "new_destination", subject: format!("{}>{}", c.app, c.asn), t: hour, end: hour + HOUR,
                title: format!("{n} exchanged data with {org} for the first time"),
                what: format!("{} in an hour.", size(c.total as f64)),
                why: format!("This program had no traffic with that network in {recorded} recorded hours."),
                app, evidence: "measured", confidence: if recorded >= 24 * 7 { "medium" } else { "low" }, link: Some(("app", id)),
            });
        }
    }
    out
}

fn save(db: &Connection, found: &[Found], p: &Prefs) -> rusqlite::Result<()> {
    for f in found {
        let pattern = format!("{}:{}", f.kind, f.subject);
        if p.suppressed.contains(&pattern) {
            continue;
        }
        // a session or a pair is reported once a day, not every hour it goes on
        let id = format!("{pattern}@{}", if f.kind == "context_growth" { f.t / DAY } else { f.t / HOUR });
        let link = f.link.as_ref().map(|(view, id)| Link { view: (*view).to_owned(), id: id.clone(), from_ms: (f.t - 2 * HOUR) * 1000, to_ms: (f.end + HOUR) * 1000 });
        db.execute(
            "insert or ignore into insight values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,0)",
            params![id, f.kind, f.t * 1000, f.end * 1000, f.title, f.what, f.why, f.app.as_ref().map(|a| &a.0), f.app.as_ref().map(|a| &a.1), f.evidence, f.confidence, link.and_then(|l| serde_json::to_string(&l).ok())],
        )?;
    }
    Ok(())
}

pub(super) fn stored(from_ms: i64, to_ms: i64) -> Result<Vec<Insight>, String> {
    list(&open()?, from_ms, to_ms).map_err(|e| e.to_string())
}

fn list(db: &Connection, from: i64, to: i64) -> rusqlite::Result<Vec<Insight>> {
    let mut st = db.prepare_cached("select id,kind,t,end_t,title,what,why,app,app_name,evidence,confidence,link,dismissed from insight where t >= ?1 and t < ?2 order by t desc limit 500")?;
    let r = st.query_map([from, to], |r| {
        Ok(Insight {
            id: r.get(0)?, kind: r.get(1)?, t: r.get(2)?, end_ms: r.get(3)?, title: r.get(4)?, what: r.get(5)?, why: r.get(6)?, app_id: r.get(7)?, app_name: r.get(8)?,
            evidence: r.get(9)?, confidence: r.get(10)?, link: r.get::<_, Option<String>>(11)?.and_then(|l| serde_json::from_str(&l).ok()), dismissed: r.get(12)?,
        })
    })?;
    r.collect()
}

pub(crate) fn delete_all() -> Result<(), String> {
    if tokens::db_path().is_none() {
        return Ok(());
    }
    open()?.execute_batch("delete from insight;").map_err(|e| e.to_string())
}

fn prefs_file() -> Option<std::path::PathBuf> {
    tokens::db_path().map(|p| p.with_file_name("insights.json"))
}

/// # Errors
/// When they can't be saved.
pub fn prefs(set: Option<Prefs>) -> Result<Prefs, String> {
    let p = prefs_file().ok_or("the data folder isn't available")?;
    if let Some(s) = set {
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
        return Ok(s);
    }
    Ok(std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default())
}

/// # Errors
/// When the store can't be changed.
pub fn dismiss(id: &str, always: bool) -> Result<(), String> {
    open()?.execute("update insight set dismissed = 1 where id = ?1", [id]).map_err(|e| e.to_string())?;
    if always && let Some((pattern, _)) = id.rsplit_once('@') {
        let mut p = prefs(None)?;
        if !p.suppressed.iter().any(|s| s == pattern) {
            p.suppressed.push(pattern.to_owned());
            prefs(Some(p))?;
        }
    }
    Ok(())
}

impl Monitor {
    /// Looks at each finished hour once; called from its own thread.
    fn find_insights(&self, from_hour: i64) -> Result<i64, String> {
        // some minutes after the hour, so its averages and the last usage records are stored
        let hour = (super::unix_us() / 1_000_000 - 300).div_euclid(HOUR) * HOUR - HOUR;
        // hours missed while Trinetra was closed, a day at most
        let mut h = from_hour.max(hour - 23 * HOUR);
        let (db, p) = (open()?, prefs(None)?);
        while h <= hour && !super::resources_stopping() {
            let mut found = of_store(&db, h, p.sensitivity).map_err(|e| e.to_string())?;
            let bounds: Vec<i64> = (0..=24 * 14 + 1).map(|i| h - (24 * 14 - i) * HOUR).collect();
            let u = self.lock().history.usage(history::Pair::AppNetwork, &bounds);
            let cells: Vec<Net> = u.cells.into_iter().map(|c| Net { bin: c.bin, app: c.a, asn: c.b, org: c.label, out: c.bytes_out, total: c.bytes_in + c.bytes_out }).collect();
            let meta: HashMap<String, String> = self.lock().history.app_meta().iter().map(|(k, m)| (k.clone(), m.0.clone())).collect();
            let ids = self.app_ids();
            found.extend(of_network(&cells, &u.covered, h, &p, &|a| (ids.get(a).cloned().unwrap_or_else(|| a.to_owned()), meta.get(a).cloned().unwrap_or_else(|| a.to_owned()))));
            save(&db, &found, &p).map_err(|e| e.to_string())?;
            h += HOUR;
        }
        db.execute("delete from insight where t < ?1", [(hour - KEEP_DAYS * DAY) * 1000]).map_err(|e| e.to_string())?;
        Ok(h)
    }

    /// Starts the hourly look at the history.
    pub(crate) fn start_insights(self) {
        super::spawn_resource("insights", move || {
            let mut next = 0;
            // the first minutes belong to start-up
            let mut wait = Duration::from_secs(60);
            while !super::resources_stopping() {
                if wait > Duration::ZERO {
                    std::thread::sleep(Duration::from_millis(500));
                    wait = wait.saturating_sub(Duration::from_millis(500));
                    continue;
                }
                wait = EVERY;
                match self.find_insights(next) {
                    Ok(n) => next = n,
                    Err(e) => crate::backend::diag::event(&format!("insights: {e}")),
                }
            }
        });
    }

    /// Findings of the period, with a summary of today and yesterday.
    ///
    /// # Errors
    /// When the store can't be read.
    pub fn insights(&self, from_ms: i64, to_ms: i64) -> Result<List, String> {
        let db = open()?;
        let today = jiff::Zoned::now().start_of_day().map_err(|e| e.to_string())?;
        let yesterday = today.yesterday().and_then(|d| d.start_of_day()).map_err(|e| e.to_string())?;
        let (now, t0, y0) = (super::unix_us() / 1000, today.timestamp().as_millisecond(), yesterday.timestamp().as_millisecond());
        // new destinations can be told only after two recorded days
        let bounds: Vec<i64> = (0..=24 * 14).map(|i| now / 1000 - (24 * 14 - i) * HOUR).collect();
        let knows_network = self.lock().history.usage(history::Pair::AppNetwork, &bounds).covered.iter().filter(|c| **c > 0.5).count() >= 48;
        let mut summary = vec![];
        for (label, a, b) in [("Today", t0, now + 1), ("Yesterday", y0, t0)] {
            let v = list(&db, a, b).map_err(|e| e.to_string())?;
            let u = self.lock().history.usage(history::Pair::AppNetwork, &[a / 1000, (b / 1000).max(a / 1000 + 1)]);
            summary.push(Summary {
                label,
                findings: v.iter().filter(|i| !i.dismissed).count(),
                tokens: tokens::query::totals(a, b, 1, None).ok().and_then(|t| t[0]),
                net_bytes: u.covered.first().is_some_and(|c| *c > 0.0).then(|| u.cells.iter().map(|c| c.bytes_in + c.bytes_out).sum()),
                new_destinations: knows_network.then(|| v.iter().filter(|i| i.kind == "new_destination" && !i.dismissed).count()),
            });
        }
        let hours: i64 = db.query_row("select count(*) from sys_use where span = 3600", [], |r| r.get(0)).unwrap_or(0);
        Ok(List {
            items: list(&db, from_ms, to_ms).map_err(|e| e.to_string())?,
            summary,
            learning: (hours < 48).then(|| format!("Trinetra has {hours} of the 48 hours it needs to know what is usual for your programs' processor and GPU use. Network findings need 48 recorded hours of traffic.")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_baseline_needs_history_and_a_clear_difference() {
        let past = vec![1.0; 100];
        assert!(unusual(10.0, &past, 5.0, Sensitivity::Normal).is_some());
        assert_eq!(unusual(10.0, &past[..20], 5.0, Sensitivity::Normal), None, "too few observations");
        assert_eq!(unusual(2.5, &past, 0.0, Sensitivity::Normal), None, "not clearly more");
        assert_eq!(unusual(4.0, &past, 5.0, Sensitivity::High), None, "below what matters at all");
    }

    fn cell(bin: usize, app: &str, asn: &str, org: &str, out: f64) -> Net {
        Net { bin, app: app.into(), asn: asn.into(), org: org.into(), out: out as u64, total: out as u64 }
    }
    const NAME: &dyn Fn(&str) -> (String, String) = &|a| (a.to_owned(), a.to_owned());

    #[test]
    fn network_findings() {
        let covered = vec![1.0f32; 101];
        let mut c: Vec<Net> = (0..100).map(|i| cell(i, "backup", "1", "Usual", 5e6)).collect();
        c.push(cell(100, "backup", "1", "Usual", 900e6));
        c.push(cell(100, "backup", "2", "Elsewhere", 20e6));
        c.push(cell(100, "newapp", "2", "Elsewhere", 20e6)); // a new program: everything is new, nothing stands out
        c.push(cell(100, "unattributed", "3", "Else", 900e6));
        let kinds = |c: &[Net], cov: &[f32], p: &Prefs| of_network(c, cov, 0, p, NAME).into_iter().map(|f| (f.kind, f.subject)).collect::<Vec<_>>();
        assert_eq!(kinds(&c, &covered, &Prefs::default()), [("upload", "backup".to_owned()), ("new_destination", "backup>2".to_owned())]);
        let mut gaps = vec![0.0f32; 101];
        gaps[100] = 1.0;
        assert!(kinds(&c, &gaps, &Prefs::default()).is_empty(), "unrecorded hours aren't hours of no traffic");
        let p = Prefs { watch_hosts: vec!["else".into()], ..Prefs::default() };
        assert!(kinds(&c, &gaps, &p).contains(&("watchlist", "newapp>2".to_owned())));
    }

    #[test]
    fn suppressed_and_repeated_findings() {
        let db = Connection::open_in_memory().expect("db");
        schema(&db).expect("schema");
        let f = |t| Found { kind: "context_growth", subject: "S".into(), t, end: t + HOUR, title: String::new(), what: String::new(), why: String::new(), app: None, evidence: "reported", confidence: "high", link: Some(("session", "S".into())) };
        save(&db, &[f(0), f(HOUR), f(DAY)], &Prefs::default()).expect("saved");
        assert_eq!(list(&db, 0, i64::MAX).expect("list").len(), 2, "once a day");
        save(&db, &[f(3 * DAY)], &Prefs { suppressed: vec!["context_growth:S".into()], ..Prefs::default() }).expect("saved");
        assert_eq!(list(&db, 0, i64::MAX).expect("list").len(), 2);
    }
}
