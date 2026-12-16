//! Pulse: what the computer did over one time range, on one axis. Agent steps (reported), network
//! answers (inferred from packet timing), Trinetra tasks, GPU per device and system CPU and memory
//! (observed). Per-app network traffic comes from the engine's activity window (`activity_window`).
//! Platform-independent; unknown stays unknown (a gap, never zero).

use serde::Serialize;
use std::collections::BTreeMap;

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
    pub cpu_temp_c: Option<f64>,
}

/// Network health over the range: per probe, per minute (or per probe for the last minute).
#[derive(Clone, Debug, Serialize)]
pub struct NetPoint {
    pub t_ms: i64,
    /// "gateway", "target:<host>" or "dns:<address>"
    pub probe: String,
    pub rtt_ms: Option<f64>,
    pub rtt_max_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub sent: u32,
    pub lost: u32,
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
    /// Network health probes (latency, loss); empty when none ran in the range
    pub net: Vec<NetPoint>,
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
    Ok(Pulse { from_ms, to_ms, steps, tasks, gpu, gpu_basis, devices: hw.devices.iter().map(|d| d.name.clone()).collect(), sys, sys_basis, net: net_points(from_ms, to_ms), unavailable })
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
        .map(|x| SysPoint { t_ms: x.ts_ns / 1_000_000, cpu_pct: x.cpu_pct, mem_used_mb: x.mem_used_mb, mem_total_mb: x.mem_total_mb, ai_cpu_pct: x.ai_cpu_pct, ai_rss_mb: x.ai_rss_mb, cpu_temp_c: x.cpu_temp_c })
        .collect();
    let basis = match (recent, minutes) {
        (true, false) => format!("observed every {}–{} s (adaptive); AI share = the AI processes' own counters", hw::PERIOD.as_secs(), hw::BACKGROUND_PERIOD.as_secs()),
        (_, true) => "observed: per-minute averages, recent minutes every few seconds; AI share = the AI processes' own counters".into(),
        (false, false) => "unknown: no samples cover this range (Trinetra was not running then, or the history was pruned)".into(),
    };
    (pts, basis)
}

/// Network health over the range: stored minutes, then the probes of the last minute.
fn net_points(from_ms: i64, to_ms: i64) -> Vec<NetPoint> {
    let now = hw::now_ns() / 1_000_000;
    let live_from = now - 60_000;
    let mut out: Vec<NetPoint> = super::db_path()
        .map_or_else(Vec::new, |db| super::nethealth::minutes(&db, from_ms / 60_000, to_ms.min(live_from) / 60_000))
        .into_iter()
        .map(|(m, probe, sent, lost, rtt, rmax, jit)| NetPoint { t_ms: m * 60_000 + 30_000, probe, rtt_ms: rtt, rtt_max_ms: rmax, jitter_ms: jit, sent, lost })
        .filter(|p| p.t_ms < live_from)
        .collect();
    if to_ms >= live_from {
        for p in super::nethealth::status().probes {
            let key = match p.kind {
                "gateway" => "gateway".to_owned(),
                "dns" => format!("dns:{}", p.address.clone().unwrap_or_default()),
                _ => format!("target:{}", p.label),
            };
            out.extend(p.recent.iter().filter(|(t, _)| *t >= from_ms && *t <= to_ms).map(|(t, rtt)| NetPoint {
                t_ms: *t,
                probe: key.clone(),
                rtt_ms: *rtt,
                rtt_max_ms: *rtt,
                jitter_ms: None,
                sent: 1,
                lost: u32::from(rtt.is_none() && p.state != "icmpBlocked"),
            }));
        }
    }
    out
}

/// One bin of the overview strip. None = nothing recorded in the bin (never 0).
#[derive(Clone, Debug, Default, Serialize)]
pub struct OverviewBin {
    pub t_ms: i64,
    pub cpu_avg: Option<f64>,
    pub ai_cpu_avg: Option<f64>,
    pub mem_avg_mb: Option<f64>,
    /// Busiest GPU's average utilization in the bin
    pub gpu_max: Option<f64>,
    /// Each GPU's average utilization, in the order of [`Overview::gpu_names`]
    pub gpus: Vec<Option<f64>>,
    pub temp_max_c: Option<f64>,
    pub rtt_avg_ms: Option<f64>,
    pub loss_pct: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Overview {
    pub from_ms: i64,
    pub bin_ms: i64,
    pub bins: Vec<OverviewBin>,
    /// GPUs with readings in the range, by name
    pub gpu_names: Vec<String>,
}

/// The last `hours` (at most 14 days) in `bins` equal bins, from the per-minute history.
#[must_use]
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_possible_wrap)]
pub fn overview(hours: i64, bins: usize) -> Overview {
    let bins = bins.clamp(24, 2_000);
    // up to the 14 days the per-minute history keeps
    let span = hours.clamp(1, 24 * 14) * 3_600_000;
    let to = hw::now_ns() / 1_000_000;
    let from = to - span;
    let bin_ms = (span / bins as i64).max(60_000);
    let n = (span / bin_ms) as usize + 1;
    let mut out: Vec<OverviewBin> = (0..n).map(|k| OverviewBin { t_ms: from + k as i64 * bin_ms, ..OverviewBin::default() }).collect();
    let idx = |t: i64| usize::try_from((t - from) / bin_ms).ok().filter(|k| *k < n);
    // running (sum, count) per bin and field
    let mut acc = vec![[(0.0f64, 0u32); 6]; n];
    let Some(db) = super::db_path() else { return Overview { from_ms: from, bin_ms, bins: out, gpu_names: vec![] } };
    let (m0, m1) = (from / 60_000, to / 60_000);
    for (m, x) in hw::sys_minutes(&db, m0, m1) {
        if let Some(k) = idx(m * 60_000) {
            for (f, v) in [(0, x.cpu_pct), (1, x.ai_cpu_pct), (2, x.mem_used_mb)] {
                if let Some(v) = v {
                    acc[k][f].0 += v;
                    acc[k][f].1 += 1;
                }
            }
            if let Some(t) = x.cpu_temp_c {
                out[k].temp_max_c = Some(out[k].temp_max_c.map_or(t, |y| y.max(t)));
            }
        }
    }
    if let Ok(c) = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        && let Ok(mut st) = c.prepare("select minute, max(util_avg), max(temp_max_c) from hw_minute where minute >= ?1 and minute <= ?2 group by minute limit 20000")
    {
            let rows = st.query_map([m0, m1], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, Option<f64>>(2)?)));
            for (m, u, t) in rows.into_iter().flatten().flatten() {
                if let Some(k) = idx(m * 60_000) {
                    if let Some(u) = u {
                        acc[k][3].0 += u;
                        acc[k][3].1 += 1;
                    }
                    if let Some(t) = t {
                        out[k].temp_max_c = Some(out[k].temp_max_c.map_or(t, |y| y.max(t)));
                    }
                }
            }
    }
    // each GPU on its own (a computer rarely has more than two; the rows stay bounded anyway)
    let mut per_gpu: BTreeMap<String, Vec<(f64, u32)>> = BTreeMap::new();
    if let Ok(c) = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        && let Ok(mut st) = c.prepare("select minute, name, util_avg from hw_minute where minute >= ?1 and minute <= ?2 and name is not null limit 80000")
    {
        let rows = st.query_map([m0, m1], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<f64>>(2)?)));
        for (m, name, u) in rows.into_iter().flatten().flatten() {
            // a GPU without utilization readings is still named: its ring is unknown, not missing
            let a = per_gpu.entry(name).or_insert_with(|| vec![(0.0, 0); n]);
            if let (Some(k), Some(u)) = (idx(m * 60_000), u) {
                a[k].0 += u;
                a[k].1 += 1;
            }
        }
    }
    for (m, probe, sent, lost, rtt, _, _) in super::nethealth::minutes(&db, m0, m1) {
        if let Some(k) = idx(m * 60_000) {
            acc[k][5].0 += f64::from(lost);
            acc[k][5].1 += sent;
            if probe == "gateway"
                && let Some(r) = rtt
            {
                acc[k][4].0 += r;
                acc[k][4].1 += 1;
            }
        }
    }
    for (b, a) in out.iter_mut().zip(acc) {
        let avg = |(s, c): (f64, u32)| (c > 0).then(|| s / f64::from(c));
        b.cpu_avg = avg(a[0]);
        b.ai_cpu_avg = avg(a[1]);
        b.mem_avg_mb = avg(a[2]);
        b.gpu_max = avg(a[3]);
        b.rtt_avg_ms = avg(a[4]);
        b.loss_pct = (a[5].1 > 0).then(|| a[5].0 * 100.0 / f64::from(a[5].1));
    }
    for (k, b) in out.iter_mut().enumerate() {
        b.gpus = per_gpu.values().map(|a| (a[k].1 > 0).then(|| a[k].0 / f64::from(a[k].1))).collect();
    }
    Overview { from_ms: from, bin_ms, bins: out, gpu_names: per_gpu.into_keys().collect() }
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
        net: net_points(from_ms, to_ms),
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
