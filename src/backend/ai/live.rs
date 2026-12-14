//! Live view (Glance, widget, overlay): the latest resource readings and the samples newer than
//! what the caller already has, from the same collectors and ring as Pulse (`hw`), plus network
//! health (`nethealth`) and what AI is doing now. Nothing here collects anything itself.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::{hw, nethealth, pulse};

/// At most this much history per call (the ring keeps about 15 minutes)
const MAX_SPAN_MS: i64 = 15 * 60_000;
/// The AI summary is recomputed at most this often (it reads the telemetry store)
const AI_EVERY: Duration = Duration::from_secs(5);

/// [time ms, utilization %, power W, temperature °C, memory MB]
pub type GpuPoint = (i64, Option<f64>, Option<f64>, Option<f64>, Option<f64>);
/// [time ms, CPU %, memory MB, CPU temperature °C]
pub type SysPoint = (i64, Option<f64>, Option<f64>, Option<f64>);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveGpu {
    pub name: String,
    pub collector: String,
    /// Dedicated video memory (MB) when the GPU has its own; None for GPUs that share system memory
    pub vram_total_mb: Option<f64>,
    pub latest: Option<hw::GpuSample>,
    /// Newer than `since`: [time ms, utilization %, power W, temperature °C, memory MB]
    pub points: Vec<GpuPoint>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTask {
    pub id: String,
    pub name: Option<String>,
    pub agent: Option<String>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub model_calls: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStep {
    pub label: String,
    pub kind: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub tokens_out: Option<u64>,
    pub evidence: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAi {
    /// AI observability is running (tasks and steps are known only then)
    pub observing: bool,
    pub tasks: Vec<LiveTask>,
    /// Model calls and tools of the last minute, newest first (at most 8)
    pub steps: Vec<LiveStep>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub now_ms: i64,
    pub period_ms: u64,
    pub mode: String,
    pub cpu_pct: Option<f64>,
    pub cpu_temp_c: Option<f64>,
    pub cpu_temp_note: Option<String>,
    pub mem_used_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    pub ai_cpu_pct: Option<f64>,
    pub ai_rss_mb: f64,
    /// Newer than `since`: [time ms, CPU %, memory MB, CPU temperature °C]
    pub sys_points: Vec<SysPoint>,
    pub gpus: Vec<LiveGpu>,
    pub gpu_unavailable: Vec<String>,
    /// AI processes the sampler follows (observed)
    pub ai_processes: Vec<hw::ProcSample>,
    /// Programs holding the most CPU, memory or GPU at the last full process scan (observed)
    pub top_processes: Vec<hw::TopProc>,
    /// When that scan ran (ms) and the period its CPU figures average over (ms; 0 = first scan)
    pub top_at_ms: Option<i64>,
    pub top_window_ms: u64,
    pub ai: LiveAi,
    pub health: nethealth::Health,
}

fn now_ms() -> i64 {
    hw::now_ns() / 1_000_000
}

/// Everything live, with the samples after `since_ms` (0: the last `span_ms`).
#[must_use]
pub fn snapshot(since_ms: i64, span_ms: i64) -> Live {
    hw::watching();
    let now = now_ms();
    let from = since_ms.max(now - span_ms.clamp(10_000, MAX_SPAN_MS)) + 1;
    let st = hw::snapshot();
    let sys = hw::sys_between(from * 1_000_000, i64::MAX);
    let last_sys = hw::sys_between((now - 120_000) * 1_000_000, i64::MAX).into_iter().last();
    let ring = hw::samples_between(from * 1_000_000, i64::MAX);
    let gpus = st
        .devices
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let latest = st.latest.iter().find(|g| g.device == i).cloned();
            LiveGpu {
                name: d.name.clone(),
                collector: d.collector.clone(),
                vram_total_mb: latest.as_ref().and_then(|g| g.mem_total_mb),
                latest,
                points: ring.iter().filter(|g| g.device == i).map(|g| (g.ts_ns / 1_000_000, g.util_pct, g.power_w, g.temp_c, g.mem_used_mb)).collect(),
            }
        })
        .collect();
    Live {
        now_ms: now,
        period_ms: st.period_ms,
        mode: st.mode.clone(),
        cpu_pct: last_sys.as_ref().and_then(|s| s.cpu_pct),
        cpu_temp_c: last_sys.as_ref().and_then(|s| s.cpu_temp_c),
        cpu_temp_note: st.cpu_temp_note.clone(),
        mem_used_mb: last_sys.as_ref().and_then(|s| s.mem_used_mb),
        mem_total_mb: last_sys.as_ref().and_then(|s| s.mem_total_mb),
        ai_cpu_pct: last_sys.as_ref().and_then(|s| s.ai_cpu_pct),
        ai_rss_mb: last_sys.as_ref().map_or(0.0, |s| s.ai_rss_mb),
        sys_points: sys.iter().map(|s| (s.ts_ns / 1_000_000, s.cpu_pct, s.mem_used_mb, s.cpu_temp_c)).collect(),
        gpus,
        gpu_unavailable: st.unavailable.clone(),
        ai_processes: st.ai_processes.clone(),
        top_processes: st.top.clone(),
        top_at_ms: (st.top_ts_ns > 0).then_some(st.top_ts_ns / 1_000_000),
        top_window_ms: st.top_window_ms,
        ai: ai_now(now),
        health: nethealth::status(),
    }
}

/// Running and just-finished tasks and the last minute's steps, cached for [`AI_EVERY`].
fn ai_now(now: i64) -> LiveAi {
    static CACHE: OnceLock<Mutex<Option<(Instant, LiveAi)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(Mutex::default);
    if let Some((t, v)) = cell.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
        && t.elapsed() < AI_EVERY
    {
        return v.clone();
    }
    let v = if super::running() {
        match pulse::pulse(now - 10 * 60_000, now) {
            Ok(p) => {
                let tasks = p
                    .tasks
                    .iter()
                    .filter(|t| t.end_unix_ms.is_none_or(|e| now - e < 60_000))
                    .take(4)
                    .map(|t| LiveTask { id: t.id.clone(), name: t.name.clone(), agent: t.agent.clone(), start_ms: t.start_unix_ms, end_ms: t.end_unix_ms, model_calls: t.model_calls })
                    .collect();
                let mut steps: Vec<LiveStep> = p
                    .steps
                    .iter()
                    .filter(|s| now - s.end_ms < 60_000)
                    .map(|s| LiveStep {
                        label: s.label.clone(),
                        kind: format!("{:?}", s.kind),
                        start_ms: s.start_ms,
                        end_ms: s.end_ms,
                        tokens_out: s.tokens_out,
                        evidence: format!("{:?}", s.evidence).to_lowercase(),
                    })
                    .collect();
                steps.sort_by_key(|s| std::cmp::Reverse(s.end_ms));
                steps.truncate(8);
                LiveAi { observing: true, tasks, steps }
            }
            Err(_) => LiveAi { observing: true, ..LiveAi::default() },
        }
    } else {
        LiveAi::default()
    };
    *cell.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), v.clone()));
    v
}

#[cfg(test)]
mod tests {
    /// Captures a real snapshot from this machine for UI review (the review harness replays it).
    /// `TRINETRA_CAPTURE=<file> cargo test -p sniffnet --lib --features ai capture_live -- --ignored`
    #[test]
    #[ignore = "samples this machine for about 40 s"]
    fn capture_live() {
        let Ok(out) = std::env::var("TRINETRA_CAPTURE") else { return };
        super::super::init_resources(None);
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(40) {
            super::super::hw::watching();
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let snap = super::snapshot(0, 15 * 60_000);
        std::fs::write(out, serde_json::to_string(&snap).expect("serialisable")).expect("writable");
    }
}
