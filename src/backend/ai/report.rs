//! One account of AI activity for the desktop: activity by app and service, where inference ran,
//! answers, agent traces and tasks, tokens, costs, outcomes, hardware and the engine's own health.
//!
//! Every value carries its evidence:
//! * `observed`: measured on this machine (packets, OS counters, a host name seen in the traffic);
//! * `reported`: stated by the AI software itself through its own telemetry (OTLP);
//! * `inferred`: derived from timing or context (answer boundaries, a port number);
//! * `estimated`: computed from a model (a price table, whole-board power over time);
//! * `unknown`: not available; never shown as zero.

use super::catalog::{Kind, Location};
use super::telemetry::{self, attrib};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    Observed,
    Reported,
    Inferred,
    Estimated,
    Unknown,
}

/// A value with its evidence; `value` is None exactly when `evidence` is `Unknown`.
#[derive(Clone, Debug, Serialize)]
pub struct Val<T> {
    pub value: Option<T>,
    pub evidence: Evidence,
    /// How it was obtained, or why it is unknown
    pub basis: String,
}

impl<T> Val<T> {
    pub(crate) fn new(value: Option<T>, evidence: Evidence, basis: impl Into<String>) -> Self {
        let evidence = if value.is_none() { Evidence::Unknown } else { evidence };
        Self { value, evidence, basis: basis.into() }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Activity {
    pub app: String,
    pub service: String,
    pub provider: String,
    /// web app, API or inference engine
    pub kind: Kind,
    /// where inference ran: this machine, another machine on the network, or a cloud service
    pub location: Location,
    /// How the service was recognised (`observed`: host name or listening process; `inferred`: port)
    pub identified: Val<String>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub first_unix: u64,
    pub last_unix: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Answer {
    pub start_unix_ms: i64,
    pub app: String,
    pub service: String,
    pub location: Location,
    /// `streamed`, `non_streamed` or `streamed_request_not_seen`
    pub shape: super::detect::AnswerKind,
    pub ttfb_ms: Val<f64>,
    pub duration_ms: Val<f64>,
    /// Native telemetry that reported the same model call
    pub corroborated_by: Option<String>,
    pub tokens_in: Val<u64>,
    pub tokens_out: Val<u64>,
    pub model: Val<String>,
    pub cost_usd: Val<f64>,
    pub gpu_energy_j: Val<f64>,
    /// Unvalidated detector (cloud answers, opt-in)
    pub experimental: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Task {
    pub id: String,
    pub name: Option<String>,
    pub agent: Option<String>,
    /// The program Trinetra started for the task (file name without extension, lower case)
    pub program: Option<String>,
    pub start_unix_ms: i64,
    pub end_unix_ms: Option<i64>,
    pub exit_code: Option<i64>,
    /// Independent check: `VERIFIED ...`, `FAILED: ...`, `UNVERIFIED ...`; unknown without a check
    pub verdict: Val<String>,
    /// The user's decision; None = pending (never set automatically)
    pub accepted: Option<bool>,
    pub model_calls: usize,
    pub tokens_in: Val<u64>,
    pub tokens_out: Val<u64>,
    pub cost: Vec<attrib::CostKind>,
}

/// Native agent telemetry over the window.
#[derive(Clone, Debug, Serialize)]
pub struct Agents {
    pub records: usize,
    /// More records than the overview reads (totals cover the most recent ones)
    pub truncated: bool,
    pub model_calls: usize,
    pub tokens_in: Val<u64>,
    pub tokens_out: Val<u64>,
    /// Kept apart, never summed across kinds (a charge, an API-equivalent value and a local run
    /// are different things)
    pub cost_by_kind: Vec<attrib::CostKind>,
    pub by_agent: Vec<attrib::Group>,
    pub by_model: Vec<attrib::Group>,
    pub by_provider: Vec<attrib::Group>,
    pub tools: usize,
    pub mcp: Vec<attrib::McpServer>,
    pub retries: usize,
    pub failed_calls: usize,
    pub duplicates_merged: usize,
    pub ignored_local_cost: Option<f64>,
    pub tasks: Vec<Task>,
    pub notes: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Health {
    pub engine: super::Stats,
    pub receiver: telemetry::otlp::Status,
    /// OTLP endpoint for agents (set `OTEL_EXPORTER_OTLP_ENDPOINT` to it)
    pub endpoint: Option<String>,
    pub cloud_answers: bool,
    pub limits: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct Overview {
    pub generated_unix: i64,
    pub window_secs: i64,
    pub activity: Vec<Activity>,
    pub answers: Vec<Answer>,
    pub agents: Option<Agents>,
    pub agents_error: Option<String>,
    pub hardware: super::hw::Status,
    pub health: Health,
    pub notes: Vec<&'static str>,
}

/// Records read for the agent summary (bounds the work of one overview).
const MAX_RECORDS: i64 = 20_000;
const MAX_TASKS: usize = 50;

/// The overview of the last `window_secs`. None when the engine is not running.
#[must_use]
pub fn overview(window_secs: i64) -> Option<Overview> {
    let snap = super::snapshot()?;
    let now = jiff::Timestamp::now().as_second();
    let since = now - window_secs.max(60);
    let activity = snap
        .usage
        .iter()
        .filter(|u| i64::try_from(u.last_unix).unwrap_or(0) >= since)
        .map(|u| {
            let svc = &u.key.service;
            Activity {
                app: u.key.app.clone(),
                service: svc.service.clone(),
                provider: svc.provider.clone(),
                kind: svc.kind,
                location: svc.location,
                identified: Val::new(Some(svc.basis.to_owned()), if u.observed { Evidence::Observed } else { Evidence::Inferred }, svc.basis),
                bytes_in: u.bytes_in,
                bytes_out: u.bytes_out,
                first_unix: u.first_unix,
                last_unix: u.last_unix,
            }
        })
        .collect();
    let answers = snap.answers.iter().rev().filter(|a| a.answer.start_us / 1_000_000 >= since).map(answer).collect();
    let (agents, agents_error) = match super::db_path().map(|p| agents(&p, since)) {
        Some(Ok(a)) => (Some(a), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, Some("no data directory (telemetry kept in memory only)".into())),
    };
    let receiver = telemetry::otlp::snapshot();
    Some(Overview {
        generated_unix: now,
        window_secs: now - since,
        activity,
        answers,
        agents,
        agents_error,
        hardware: super::hw::snapshot(),
        health: Health {
            endpoint: receiver.listening.as_ref().map(|a| format!("http://{a}")),
            receiver,
            engine: snap.stats,
            cloud_answers: snap.cloud_answers,
            limits: snap.limits,
        },
        notes: snap.notes,
    })
}

fn answer(a: &super::AnswerRecord) -> Answer {
    let reported = |what: &str| a.corroborated_by.as_ref().map_or_else(|| format!("unknown: no native telemetry reported this call ({what} isn't visible in encrypted traffic)"), |s| format!("reported by {s}"));
    let cost_evidence = match a.cost_basis.as_deref() {
        Some(b) if b.to_ascii_lowercase().contains("estimat") => Evidence::Estimated,
        _ => Evidence::Reported,
    };
    Answer {
        start_unix_ms: a.answer.start_us / 1000,
        app: a.app.clone(),
        service: a.service.service.clone(),
        location: a.service.location,
        shape: a.answer.kind,
        ttfb_ms: Val::new(Some(a.answer.ttfb_ms), Evidence::Inferred, "first response data after the request, from packet timing"),
        duration_ms: Val::new(Some(a.answer.duration_ms), Evidence::Inferred, "request to last response data, from packet timing"),
        corroborated_by: a.corroborated_by.clone(),
        tokens_in: Val::new(a.tokens_in, Evidence::Reported, reported("token use")),
        tokens_out: Val::new(a.tokens_out, Evidence::Reported, reported("token use")),
        model: Val::new(a.model.clone(), Evidence::Reported, reported("the model")),
        cost_usd: Val::new(a.cost_usd, cost_evidence, a.cost_basis.clone().unwrap_or_else(|| reported("cost"))),
        gpu_energy_j: Val::new(a.gpu_energy_j, Evidence::Estimated, a.energy_basis),
        experimental: a.experimental,
    }
}

fn agents(db: &Path, since_unix: i64) -> Result<Agents, String> {
    let store = telemetry::Store::open(db).map_err(|e| e.to_string())?;
    let since_ns = since_unix * 1_000_000_000;
    let recs = store.records(since_ns, None, MAX_RECORDS + 1).map_err(|e| e.to_string())?;
    let truncated = recs.len() > usize::try_from(MAX_RECORDS).unwrap_or(usize::MAX);
    let recs = &recs[..recs.len().min(usize::try_from(MAX_RECORDS).unwrap_or(usize::MAX))];
    let at = attrib::attribute(recs);
    let tokens = |f: fn(&attrib::ModelCall) -> u64| {
        let v = (!at.calls.is_empty()).then(|| at.calls.iter().map(f).sum::<u64>());
        Val::new(v, Evidence::Reported, "sum over model calls reported by agents")
    };
    let tasks = tasks(&store, &at, since_ns, None)?;
    Ok(Agents {
        records: recs.len(),
        truncated,
        model_calls: at.calls.len(),
        tokens_in: tokens(|c| c.inp),
        tokens_out: tokens(|c| c.out),
        cost_by_kind: at.cost_by_kind,
        by_agent: at.by_agent,
        by_model: at.by_model,
        by_provider: at.by_provider,
        tools: at.tools.len(),
        mcp: at.mcp,
        retries: at.retries,
        failed_calls: at.failed,
        duplicates_merged: at.duplicates_merged,
        ignored_local_cost: at.ignored_local_cost,
        tasks,
        notes: at.notes,
    })
}

/// Tasks started since `since_ns` (most recent first, at most 50), or only `only`, with the
/// model calls of `at` that belong to each.
///
/// # Errors
/// When the task table can't be read.
pub(crate) fn tasks(store: &telemetry::Store, at: &attrib::Attribution, since_ns: i64, only: Option<&str>) -> Result<Vec<Task>, String> {
    let mut tasks = vec![];
    let mut st = store
        .db
        .prepare(
            "select id, name, agent, start_ns, end_ns, exit_code, verify_detail, accepted, argv0 from task
             where start_ns >= ?1 and (?3 is null or id = ?3) order by start_ns desc limit ?2",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(rusqlite::params![since_ns, i64::try_from(MAX_TASKS).unwrap_or(50), only], |r| {
            Ok((
                (r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?),
                (r.get::<_, i64>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<i64>>(5)?),
                (r.get::<_, Option<String>>(6)?, r.get::<_, Option<i64>>(7)?, r.get::<_, Option<String>>(8)?),
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows.flatten() {
        let ((id, name, agent), (start, end, exit_code), (detail, accepted, argv0)) = row;
        let calls: Vec<&attrib::ModelCall> = at.calls.iter().filter(|c| c.task.as_deref() == Some(id.as_str())).collect();
        let verdict = detail.as_deref().and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok()).and_then(|v| v.get("verdict")?.as_str().map(str::to_owned));
        let sum = |f: fn(&attrib::ModelCall) -> u64| (!calls.is_empty()).then(|| calls.iter().map(|c| f(c)).sum::<u64>());
        let program = argv0.as_deref().map(|a| {
            let file = a.rsplit(['/', '\\']).next().unwrap_or(a).to_ascii_lowercase();
            file.strip_suffix(".exe").map_or_else(|| file.clone(), str::to_owned)
        });
        tasks.push(Task {
            name,
            agent,
            program,
            start_unix_ms: start / 1_000_000,
            end_unix_ms: end.map(|e| e / 1_000_000),
            exit_code,
            verdict: Val::new(verdict, Evidence::Observed, "independent check run before and after the task, in a clean copy"),
            accepted: accepted.map(|a| a != 0),
            model_calls: calls.len(),
            tokens_in: Val::new(sum(|c| c.inp), Evidence::Reported, "reported by the agent"),
            tokens_out: Val::new(sum(|c| c.out), Evidence::Reported, "reported by the agent"),
            cost: attrib::cost_kinds(&calls.iter().map(|c| (*c).clone()).collect::<Vec<_>>()),
            id,
        });
    }
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    /// Captures the agent summary from a copy of a data directory's database, for UI review.
    /// `TRINETRA_AGENTS_DB=<ai.sqlite> TRINETRA_CAPTURE=<file> cargo test ... capture_agents -- --ignored`
    #[test]
    #[ignore = "reads a database copy given in the environment"]
    fn capture_agents() {
        let (Ok(db), Ok(out)) = (std::env::var("TRINETRA_AGENTS_DB"), std::env::var("TRINETRA_CAPTURE")) else { return };
        let since = jiff::Timestamp::now().as_second() - 7 * 86_400;
        let a = super::agents(std::path::Path::new(&db), since).expect("readable");
        std::fs::write(out, serde_json::to_string(&a).expect("serialisable")).expect("writable");
    }

    use super::*;

    #[test]
    fn unknown_values_are_never_zero() {
        let v: Val<u64> = Val::new(None, Evidence::Reported, "x");
        assert_eq!((v.value, v.evidence), (None, Evidence::Unknown));
        let j = serde_json::to_value(&v).unwrap_or_default();
        assert!(j["value"].is_null());
        let v = Val::new(Some(0u64), Evidence::Observed, "measured zero");
        assert_eq!((v.value, v.evidence), (Some(0), Evidence::Observed));
    }
}
