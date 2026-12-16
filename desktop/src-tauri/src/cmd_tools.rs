//! Tauri commands: Tools (Live Sessions and Usage Explorer). Present in every build; the queries
//! exist only with the `ai` feature (whose shell has the Tools page). They read what is already
//! stored or tracked; nothing here collects or sends anything.

#[cfg(feature = "ai")]
mod imp {
    use trinetra_core::backend::{Monitor, ai, history::Pair};

    pub fn sessions(m: &Monitor) -> Result<serde_json::Value, String> {
        serde_json::to_value(m.sessions()).map_err(|e| e.to_string())
    }

    pub fn net(m: &Monitor, pair: serde_json::Value, bounds: &[i64]) -> Result<serde_json::Value, String> {
        ai::usage::check_bounds(bounds)?;
        let pair: Pair = serde_json::from_value(pair).map_err(|e| e.to_string())?;
        serde_json::to_value(m.net_usage(pair, bounds)).map_err(|e| e.to_string())
    }

    pub fn ai(bounds: &[i64]) -> Result<serde_json::Value, String> {
        let db = ai::db_path().ok_or("AI history isn't available")?;
        serde_json::to_value(ai::usage::ai_usage(&db, bounds)?).map_err(|e| e.to_string())
    }
}

#[cfg(not(feature = "ai"))]
mod imp {
    use trinetra_core::backend::Monitor;

    const NOT_BUILT: &str = "This build of Trinetra doesn't include the Tools page";

    pub fn sessions(_: &Monitor) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn net(_: &Monitor, _: serde_json::Value, _: &[i64]) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }

    pub fn ai(_: &[i64]) -> Result<serde_json::Value, String> {
        Err(NOT_BUILT.into())
    }
}

use trinetra_core::backend::Monitor;

/// Largest table exported as CSV.
const MAX_CSV: usize = 32 << 20;

/// Every connection tracked now, with both endpoints, rates, totals and owner.
#[tauri::command(async)]
pub fn live_sessions(monitor: tauri::State<'_, Monitor>) -> Result<serde_json::Value, String> {
    imp::sessions(&monitor)
}

/// Stored network use per period (`bounds`: ascending unix seconds) by a pair of dimensions.
#[tauri::command(async)]
pub fn usage_network(monitor: tauri::State<'_, Monitor>, pair: serde_json::Value, bounds: Vec<i64>) -> Result<serde_json::Value, String> {
    imp::net(&monitor, pair, &bounds)
}

/// Stored AI use per period: reported model and tool calls, and network evidence, kept apart.
#[tauri::command(async)]
pub fn usage_ai(bounds: Vec<i64>) -> Result<serde_json::Value, String> {
    imp::ai(&bounds)
}

/// Saves a table as CSV where the user chooses; returns the path, or nothing if cancelled.
#[tauri::command(async)]
pub fn tools_save_csv(window: tauri::WebviewWindow, name: String, csv: String) -> Result<Option<String>, String> {
    if csv.len() > MAX_CSV {
        return Err("the table is too large to export".into());
    }
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(60).collect();
    let Some(path) = rfd::FileDialog::new().set_parent(&window).set_title("Export as CSV").set_file_name(format!("{safe}.csv")).add_filter("CSV", &["csv"]).save_file() else {
        return Ok(None);
    };
    // the byte order mark tells Excel the file is UTF-8
    std::fs::write(&path, format!("\u{feff}{csv}")).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    Ok(Some(path.display().to_string()))
}
