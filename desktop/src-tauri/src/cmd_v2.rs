//! Tauri commands of Observability V2: tokens, system, applications, history, insights, file
//! activity and the local gateway. Present in every build; they answer only with the `ai` feature.
//! All run off the main thread.

use serde_json::Value;
use trinetra_core::backend::Monitor;

type Answer = Result<Value, String>;

#[cfg(feature = "ai")]
mod imp {
    use super::{Answer, Monitor, Value};
    use serde::de::DeserializeOwned;
    use trinetra_core::backend::ai::{files, gateway, graph, insights, replay, system, tokens};
    use trinetra_core::backend::activity::TrafficFilter;

    fn out(v: impl serde::Serialize) -> Answer {
        serde_json::to_value(v).map_err(|e| e.to_string())
    }
    fn arg<T: DeserializeOwned>(v: Value) -> Result<T, String> {
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    /// The period of a question about the past, at most 40 days.
    fn secs(a: &Value) -> Result<(u64, u64), String> {
        let (from, to) = (a["from"].as_u64().ok_or("missing from")?, a["to"].as_u64().ok_or("missing to")?);
        if to <= from || to - from > 40 * 86_400 || to > 1 << 40 {
            return Err("not a valid period".into());
        }
        Ok((from, to))
    }
    fn filter(a: &Value) -> Result<TrafficFilter, String> {
        Ok(arg::<Option<TrafficFilter>>(a["filter"].clone())?.unwrap_or_default())
    }

    pub fn call(m: &Monitor, name: &str, a: Value) -> Answer {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Span {
            from_ms: i64,
            to_ms: i64,
        }
        let text = |k: &str| a[k].as_str().map(str::to_owned);
        let need = |k: &str| text(k).ok_or_else(|| format!("missing {k}"));
        let span = || arg::<Span>(a.clone());
        match name {
            "tokens_status" => out(tokens::status()?),
            "tokens_consent" => out(tokens::consent(&arg::<Vec<String>>(a["sources"].clone())?)?),
            "tokens_query" => out(tokens::query::query(&arg(a["query"].clone())?)?),
            "tokens_session" => out(tokens::query::session(&need("id")?)?),
            "tokens_budget" => out(tokens::budget(arg(a["set"].clone())?)?),
            "system_now" => out(m.system_now(a["sinceMs"].as_i64().unwrap_or(0))),
            "app_icon" => out(system::icon(&need("id")?).map(|i| {
                use base64::Engine as _;
                format!("data:{};base64,{}", i.mime, base64::engine::general_purpose::STANDARD.encode(&i.bytes))
            })),
            "app_explore" => out(m.app_explore(&need("id")?, span()?.from_ms, span()?.to_ms)?),
            "history_explore" => out(m.history_explore(&arg::<system::HistoryQuery>(a["query"].clone())?)?),
            "traffic_series" => out(m.traffic_series(&arg::<replay::SeriesQuery>(a["query"].clone())?)?),
            "moment" => out(m.moment(a["tMs"].as_i64().ok_or("missing tMs")?, a["stepMs"].as_i64().unwrap_or(1000))),
            // Bindu and River in the past (from, to: unix seconds)
            "bindu_past" => {
                let (from, to) = secs(&a)?;
                let mut expand: Vec<String> = arg(a["expand"].clone())?;
                expand.retain(|e| matches!(e.as_str(), "more:app" | "more:svc" | "more:net"));
                expand.truncate(3);
                out(m.past_graph(from, to, &expand))
            }
            "bindu_ai_past" => {
                let (from, to) = secs(&a)?;
                let at = |t: u64| i64::try_from(t).map_err(|e| e.to_string());
                out(graph::graph_between(at(from)?, at(to)?).ok_or("AI observability is off")?)
            }
            "river_window" => {
                let (from, to) = secs(&a)?;
                out(m.river_window(from, to, &filter(&a)?))
            }
            "river_interval" => {
                let (from, to) = secs(&a)?;
                out(m.river_interval(from, to, &filter(&a)?))
            }
            "app_link" => out(m.app_link(&need("id")?)),
            "insights_list" => out(m.insights(span()?.from_ms, span()?.to_ms)?),
            "insights_prefs" => out(insights::prefs(arg(a["set"].clone())?)?),
            "insights_dismiss" => out(insights::dismiss(&need("id")?, a["always"].as_bool().unwrap_or(false))?),
            "files_status" => out(files::status()),
            "files_configure" => out(files::configure(arg(a["config"].clone())?)?),
            "files_query" => out(files::query(span()?.from_ms, span()?.to_ms, text("app").as_deref(), text("path").as_deref())?),
            "gateway_status" => out(gateway::status()),
            "gateway_set" => out(gateway::set(a["enabled"].as_bool().ok_or("missing enabled")?, arg(a["port"].clone())?)?),
            "gateway_test" => out(gateway::test(&need("provider")?)?),
            "gateway_preview" => out(gateway::preview(&need("client")?)?),
            "gateway_apply" => out(gateway::apply(&need("client")?)?),
            "gateway_restore" => out(gateway::restore(&need("client")?)?),
            _ => Err(format!("unknown command {name}")),
        }
    }

    pub fn export(query: Value, json: bool) -> Result<String, String> {
        tokens::query::export(&arg(query)?, json)
    }
}

#[cfg(not(feature = "ai"))]
mod imp {
    use super::{Answer, Monitor, Value};
    const NOT_BUILT: &str = "This build of Trinetra doesn't include system and AI observability";

    pub fn call(_: &Monitor, _: &str, _: Value) -> Answer {
        Err(NOT_BUILT.into())
    }
    pub fn export(_: Value, _: bool) -> Result<String, String> {
        Err(NOT_BUILT.into())
    }
}

/// One entry for all of them: `name` is the command of `desktop/src/v2/api.ts`, `args` its arguments.
#[tauri::command(async)]
pub fn v2(monitor: tauri::State<'_, Monitor>, name: String, args: Value) -> Answer {
    imp::call(&monitor, &name, args)
}

/// Saves the usage of a query where the user chooses; returns the path, or nothing if cancelled.
#[tauri::command(async)]
pub fn tokens_export(window: tauri::WebviewWindow, query: Value, format: String) -> Result<Option<String>, String> {
    let json = format == "json";
    let text = imp::export(query, json)?;
    let ext = if json { "json" } else { "csv" };
    let Some(path) = rfd::FileDialog::new().set_parent(&window).set_title("Export AI usage").set_file_name(format!("trinetra-ai-usage.{ext}")).add_filter(ext, &[ext]).save_file() else {
        return Ok(None);
    };
    // the byte order mark tells Excel the file is UTF-8
    std::fs::write(&path, if json { text } else { format!("\u{feff}{text}") }).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    Ok(Some(path.display().to_string()))
}
