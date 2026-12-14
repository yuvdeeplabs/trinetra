//! Pulse: what the computer did over one time range, on one axis. Agent steps (reported), network
//! answers (inferred from packet timing), Trinetra tasks, GPU per device and system CPU and memory
//! (observed). Per-app network traffic comes from the engine's activity window (`activity_window`).
//! Platform-independent; unknown stays unknown (a gap, never zero).

use serde::Serialize;

use super::graph::{self, GpuPoint, Step};
use super::{hw, report};

#[derive(Clone, Debug, Serialize)]
pub struct SysPoint {
    pub t_ms: i64,
    pub cpu_pct: Option<f64>,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    pub ai_cpu_pct: Option<f64>,
    pub ai_rss_mb: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Pulse {
    pub from_ms: i64,
    pub to_ms: i64,
    /// Agent turns, model calls, tools and permission waits (reported), and network answers
    /// (inferred), overlapping the range, in time order
    pub steps: Vec<Step>,
    /// Trinetra tasks overlapping the range
    pub tasks: Vec<report::Task>,
    pub gpu: Vec<GpuPoint>,
    pub gpu_basis: String,
    pub devices: Vec<String>,
    pub sys: Vec<SysPoint>,
    pub sys_basis: String,
    pub unavailable: Vec<String>,
}

/// Longest range served (the backend bounds the work, the UI pages beyond it)
pub const MAX_RANGE_MS: i64 = 24 * 3_600_000;
/// Spans that started this long before the range can still overlap it
const LOOKBACK_MS: i64 = 15 * 60_000;
const MAX_STEPS: usize = 4_000;

/// Keeps the steps overlapping `[from, to]`, in time order, bounded.
#[must_use]
pub fn clip(mut steps: Vec<Step>, from_ms: i64, to_ms: i64) -> Vec<Step> {
    steps.retain(|s| s.end_ms >= from_ms && s.start_ms <= to_ms);
    steps.sort_by_key(|s| (s.start_ms, s.end_ms));
    steps.truncate(MAX_STEPS);
    steps
}

/// The pulse of `[from_ms, to_ms]` (Unix ms).
///
/// # Errors
/// Only when AI observability is not running; missing sources become notes in `unavailable`.
pub fn pulse(from_ms: i64, to_ms: i64) -> Result<Pulse, String> {
    hw::watching();
    // AI observability may be off: resources still show, agent data is then unavailable
    let Some(snap) = super::snapshot() else { return Ok(resources_only(from_ms, to_ms.max(from_ms + 1_000))) };
    let to_ms = to_ms.max(from_ms + 1_000);
    let from_ms = from_ms.max(to_ms - MAX_RANGE_MS);
    let mut unavailable = vec![];
    let (at, tasks, recs_note) = match graph::read((from_ms - LOOKBACK_MS) * 1_000_000, None) {
        Ok((a, t)) => (a, t, None),
        Err(e) => (super::telemetry::attrib::Attribution::default(), vec![], Some(format!("agent telemetry: {e}"))),
    };
    unavailable.extend(recs_note);
    let recs = super::db_path()
        .and_then(|db| super::telemetry::Store::open(&db).ok())
        .and_then(|st| st.records((from_ms - LOOKBACK_MS) * 1_000_000, None, graph::MAX_RECORDS).ok())
        .unwrap_or_default();
    let mut steps = graph::trace_steps(&recs, &at);
    let mut answers: Vec<_> = snap.answers.into_iter().filter(|a| a.answer.start_us / 1000 <= to_ms && a.answer.start_us / 1000 >= from_ms - 60_000).collect();
    if answers.is_empty()
        && let Some(db) = super::db_path()
    {
        answers = graph::stored_answers(&db, None, from_ms - 60_000, to_ms);
    }
    steps.extend(answers.iter().enumerate().filter_map(|(k, a)| graph::answer_step(k, a)));
    let steps = clip(steps, from_ms, to_ms);
    let tasks = tasks.into_iter().filter(|t| t.start_unix_ms <= to_ms && t.end_unix_ms.is_none_or(|e| e >= from_ms)).collect();
    let hw = hw::snapshot();
    let (gpu, gpu_basis) = graph::gpu_points(from_ms, to_ms, &hw);
    let (sys, sys_basis) = sys_points(from_ms, to_ms);
    unavailable.push("security events: not collected yet".to_owned());
    Ok(Pulse { from_ms, to_ms, steps, tasks, gpu, gpu_basis, devices: hw.devices.iter().map(|d| d.name.clone()).collect(), sys, sys_basis, unavailable })
}

/// CPU and memory over a range: recent samples from memory, stored per-minute rows before them.
fn sys_points(from_ms: i64, to_ms: i64) -> (Vec<SysPoint>, String) {
    let ring = hw::sys_between(from_ms * 1_000_000, to_ms * 1_000_000);
    let first_ring = ring.first().map_or(i64::MAX, |x| x.ts_ns / 1_000_000);
    let mut out: Vec<hw::SysSample> = vec![];
    if first_ring > from_ms + 60_000
        && let Some(db) = super::db_path()
    {
        out.extend(hw::sys_minutes(&db, from_ms / 60_000 - 1, first_ring.min(to_ms) / 60_000).into_iter().map(|(_, x)| x).filter(|x| x.ts_ns / 1_000_000 < first_ring));
    }
    let minutes = !out.is_empty();
    let recent = !ring.is_empty();
    out.extend(ring);
    let pts = out
        .into_iter()
        .map(|x| SysPoint { t_ms: x.ts_ns / 1_000_000, cpu_pct: x.cpu_pct, mem_used_mb: x.mem_used_mb, mem_total_mb: x.mem_total_mb, ai_cpu_pct: x.ai_cpu_pct, ai_rss_mb: x.ai_rss_mb })
        .collect();
    let basis = match (recent, minutes) {
        (true, false) => format!("observed every {}–{} s (adaptive); AI share = the AI processes' own counters", hw::PERIOD.as_secs(), hw::BACKGROUND_PERIOD.as_secs()),
        (_, true) => "observed: per-minute averages, recent minutes every few seconds; AI share = the AI processes' own counters".into(),
        (false, false) => "unknown: no samples cover this range (Trinetra was not running then, or the history was pruned)".into(),
    };
    (pts, basis)
}

/// Resources only (AI observability is off).
fn resources_only(from_ms: i64, to_ms: i64) -> Pulse {
    let hw = hw::snapshot();
    let (gpu, gpu_basis) = graph::gpu_points(from_ms, to_ms, &hw);
    let (sys, sys_basis) = sys_points(from_ms, to_ms);
    Pulse {
        from_ms,
        to_ms,
        steps: vec![],
        tasks: vec![],
        gpu,
        gpu_basis,
        devices: hw.devices.iter().map(|d| d.name.clone()).collect(),
        sys,
        sys_basis,
        unavailable: vec!["agent telemetry and AI answers: AI observability is turned off".into(), "security events: not collected yet".into()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::ai::graph::StepKind;
    use crate::backend::ai::report::Evidence;

    fn step(id: &str, a: i64, b: i64) -> Step {
        Step { id: id.into(), parent: None, kind: StepKind::Tool, label: id.into(), start_ms: a, end_ms: b, ok: None, nodes: vec![], tokens_in: None, tokens_out: None, cost_usd: None, cost_basis: None, evidence: Evidence::Reported, task: None }
    }

    #[test]
    fn clip_keeps_overlapping_steps_in_order() {
        let s = clip(vec![step("late", 50, 60), step("before", 0, 9), step("spans", 5, 100), step("inside", 20, 30), step("after", 101, 110)], 10, 100);
        assert_eq!(s.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["spans", "inside", "late"]);
    }
}
