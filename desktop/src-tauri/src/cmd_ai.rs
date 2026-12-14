//! Tauri commands: AI observability (experimental). Present in every build so the UI can say
//! whether the build includes it; the engine itself exists only with the `ai` feature, and runs
//! only after the user turns it on.

use tauri::Manager as _;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    /// This build includes AI observability (cargo feature `ai`)
    built: bool,
    enabled: bool,
    running: bool,
    /// Turned off in this session: turning it on again takes effect after a restart
    restart_needed: bool,
    cloud_answers: bool,
}

#[cfg(feature = "ai")]
mod imp {
    use trinetra_core::backend::ai;

    pub fn status(dir: Option<&std::path::Path>) -> super::AiStatus {
        let s = ai::settings(dir);
        super::AiStatus { built: true, enabled: s.enabled, running: ai::running(), restart_needed: ai::restart_needed(), cloud_answers: s.cloud_answers }
    }

    pub fn set(dir: Option<&std::path::Path>, enabled: bool, cloud_answers: bool) -> Result<(), String> {
        let dir = dir.ok_or("no data directory")?;
        ai::set_settings(dir, &ai::Settings { enabled, cloud_answers })
    }

    pub fn overview(window_secs: i64) -> Result<serde_json::Value, String> {
        let o = ai::report::overview(window_secs).ok_or("AI observability is off")?;
        serde_json::to_value(o).map_err(|e| e.to_string())
    }

    pub fn graph(window_secs: i64) -> Result<serde_json::Value, String> {
        let g = ai::graph::graph(window_secs).ok_or("AI observability is off")?;
        serde_json::to_value(g).map_err(|e| e.to_string())
    }

    pub fn pulse(from_ms: i64, to_ms: i64) -> Result<serde_json::Value, String> {
        serde_json::to_value(ai::pulse::pulse(from_ms, to_ms)?).map_err(|e| e.to_string())
    }
    pub fn replay(task_id: &str) -> Result<serde_json::Value, String> {
        serde_json::to_value(ai::graph::replay(task_id)?).map_err(|e| e.to_string())
    }

    pub fn accept(task_id: &str, accepted: bool) -> Result<bool, String> {
        let db = ai::db_path().ok_or("AI observability is off")?;
        ai::telemetry::tasks::accept(&db, task_id, accepted, None)
    }

    pub fn overview_strip(hours: i64, bins: usize) -> Result<serde_json::Value, String> {
        serde_json::to_value(ai::pulse::overview(hours, bins)).map_err(|e| e.to_string())
    }

    pub fn live(since_ms: i64, span_ms: i64) -> Result<serde_json::Value, String> {
        serde_json::to_value(ai::live::snapshot(since_ms, span_ms)).map_err(|e| e.to_string())
    }

    pub fn health_config(config: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
        if let Some(c) = config {
            let c: ai::nethealth::Config = serde_json::from_value(c).map_err(|e| e.to_string())?;
            ai::nethealth::set_config(c)?;
        }
        serde_json::to_value(ai::nethealth::status()).map_err(|e| e.to_string())
    }
}

#[cfg(not(feature = "ai"))]
mod imp {
    const NOT_BUILT: &str = "This build of Trinetra doesn't include AI observability";

    pub fn status(_: Option<&std::path::Path>) -> super::AiStatus {
        super::AiStatus { built: false, enabled: false, running: false, restart_needed: false, cloud_answers: false }
    }

    pub fn set(_: Option<&std::path::Path>, _: bool, _: bool) -> Result<(), String> {
        Err(NOT_BUILT.into())
    }

    pub fn overview(_: i64) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn graph(_: i64) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn pulse(_: i64, _: i64) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }
    pub fn replay(_: &str) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn accept(_: &str, _: bool) -> Result<bool, String> {
        Err(NOT_BUILT.into())
    }

    pub fn live(_: i64, _: i64) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn overview_strip(_: i64, _: usize) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn health_config(_: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }
}

fn dir(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_local_data_dir().ok()
}

#[tauri::command(async)]
pub fn ai_status(app: tauri::AppHandle) -> AiStatus {
    imp::status(dir(&app).as_deref())
}

/// Turns AI observability on or off (saved; on starts it now, off stops it now).
#[tauri::command(async)]
pub fn ai_set_enabled(app: tauri::AppHandle, enabled: bool, cloud_answers: bool) -> Result<AiStatus, String> {
    let d = dir(&app);
    imp::set(d.as_deref(), enabled, cloud_answers)?;
    Ok(imp::status(d.as_deref()))
}

/// Everything the engine knows about the last `window_secs`, each value with its evidence.
#[tauri::command(async)]
pub fn ai_overview(window_secs: i64) -> Result<serde_json::Value, String> {
    imp::overview(window_secs.clamp(60, 30 * 86_400))
}

/// The user's own decision on an agent task's result (never set automatically).
#[tauri::command(async)]
pub fn ai_set_task_acceptance(task_id: String, accepted: bool) -> Result<bool, String> {
    if task_id.len() > 64 || !task_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("not a task id".into());
    }
    imp::accept(&task_id, accepted)
}

/// The AI relationship graph of the last `window_secs` (agents, models, tools, services, hardware).
#[tauri::command(async)]
pub fn ai_graph(window_secs: i64) -> Result<serde_json::Value, String> {
    imp::graph(window_secs)
}

/// The application's lifecycle log: starts, graceful exits and unclean previous exits.
#[tauri::command]
pub fn app_lifecycle() -> Vec<String> {
    #[cfg(feature = "ai")]
    return crate::lifecycle::report(60);
    #[cfg(not(feature = "ai"))]
    vec![]
}

/// Everything AI and resource-related over one time range, on one axis (Pulse).
#[tauri::command(async)]
pub fn ai_pulse(from_ms: i64, to_ms: i64) -> Result<serde_json::Value, String> {
    imp::pulse(from_ms, to_ms)
}

/// One task's replay: ordered steps, GPU readings and the task's own graph.
#[tauri::command(async)]
pub fn ai_replay(task_id: String) -> Result<serde_json::Value, String> {
    imp::replay(&task_id)
}

/// Live resources, network health and AI now (Glance, widget, overlay): samples after `since_ms`.
#[tauri::command(async)]
pub fn live_snapshot(since_ms: i64, span_ms: i64) -> Result<serde_json::Value, String> {
    imp::live(since_ms, span_ms)
}

/// Network health checks: the current status, after applying `config` when given.
#[tauri::command(async)]
pub fn net_health_config(config: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    imp::health_config(config)
}

/// Pulse's overview strip: the last `hours` in `bins` bins (per-minute history).
#[tauri::command(async)]
pub fn pulse_overview(hours: i64, bins: usize) -> Result<serde_json::Value, String> {
    imp::overview_strip(hours, bins)
}
