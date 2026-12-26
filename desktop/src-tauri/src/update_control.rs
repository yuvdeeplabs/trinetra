//! Remote control for the automated update test (`desktop/test/update-e2e.mjs`). Compiled only with
//! the feature `update-test`, which no release configuration enables and release.yml looks for.
//!
//! The test writes `command` (JSON: id, do, code) into `trinetra-update-test-control` in the app's
//! data folder; the answer goes to `reply-<id>`, and `status` always holds the current state.

use std::path::Path;
use std::time::Duration;
use tauri::{AppHandle, Manager as _};

#[derive(serde::Deserialize)]
struct Command {
    id: u64,
    #[serde(rename = "do")]
    action: String,
    #[serde(default)]
    code: String,
}

pub fn start(app: AppHandle) {
    let Ok(dir) = app.path().app_local_data_dir().map(|d| d.join("trinetra-update-test-control")) else { return };
    let _ = std::thread::Builder::new().name("update-control".into()).spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        loop {
            if let Some(command) = take(&dir.join("command")) {
                let (app, dir) = (app.clone(), dir.clone());
                std::thread::spawn(move || {
                    let answer = match run(&app, &command) {
                        Ok(v) => serde_json::json!({ "ok": v }),
                        Err(e) => serde_json::json!({ "error": e }),
                    };
                    write(&dir.join(format!("reply-{}", command.id)), &answer);
                });
            }
            let status = serde_json::json!({ "pid": std::process::id(), "update": crate::update::update_status(app.clone()) });
            write(&dir.join("status"), &status);
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

fn take(file: &Path) -> Option<Command> {
    let text = std::fs::read(file).ok()?;
    std::fs::remove_file(file).ok()?;
    serde_json::from_slice(&text).ok()
}

/// Whole or not at all, for a reader that polls.
fn write(file: &Path, value: &serde_json::Value) {
    let tmp = file.with_extension("tmp");
    if std::fs::write(&tmp, value.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
}

fn run(app: &AppHandle, command: &Command) -> Result<serde_json::Value, String> {
    use tauri::async_runtime::block_on;
    let status = match command.action.as_str() {
        "check" => block_on(crate::update::update_check(app.clone()))?,
        "download" => block_on(crate::update::update_download(app.clone()))?,
        "install" => crate::update::update_install(app.clone())?,
        "cancel" => {
            crate::update::update_cancel(app.clone());
            crate::update::update_status(app.clone())
        }
        // in the app's own page, so an answer also shows that the interface works
        "page" => {
            let (tx, rx) = std::sync::mpsc::channel();
            let w = app.get_webview_window("main").ok_or("no window")?;
            w.eval_with_callback(command.code.as_str(), move |v| {
                let _ = tx.send(v);
            })
            .map_err(|e| e.to_string())?;
            let answer = rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the page did not answer")?;
            return serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"));
        }
        "quit" => {
            app.exit(0);
            return Ok(serde_json::Value::Null);
        }
        other => return Err(format!("unknown command {other}")),
    };
    serde_json::to_value(status).map_err(|e| e.to_string())
}
