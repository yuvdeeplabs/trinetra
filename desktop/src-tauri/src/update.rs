//! In-app updates (cargo feature `updater`, off by default).
//!
//! Nothing is requested until the user presses a button (one press checks, one downloads, one
//! installs and restarts) or has agreed to a daily check, which only ever checks. Requests are made here (HTTPS, few redirects, size caps, timeouts,
//! cancellable); `tauri-plugin-updater` selects the release, verifies it and runs the installer.
//! A package is installed only if it is signed with the project's key *for the announced
//! version*, so neither the feed nor the download host can substitute another build or an old one.
//! The channel, feed address and public key come from the build's configuration
//! (`tauri.release*.conf.json`); without a key the app says why updates are unavailable.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Manager as _, Runtime, Url};
use tauri_plugin_updater::{Update, UpdaterExt as _};

const MAX_FEED_BYTES: usize = 256 * 1024;
/// The largest package so far is the 97 MB AppImage
const MAX_PACKAGE_BYTES: usize = 250 * 1024 * 1024;
const FEED_TIMEOUT: Duration = Duration::from_secs(20);
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// A download that delivers nothing for this long has failed
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
const MAX_NOTES_CHARS: usize = 4000;

/// The first automatic check of a run waits this long, and an offline computer is retried this often
const AUTO_FIRST: Duration = Duration::from_secs(5 * 60);
const AUTO_RETRY: Duration = Duration::from_secs(60 * 60);
const AUTO_EVERY_SECS: i64 = 24 * 60 * 60;

/// The user's choice, in the app's data folder (`update.json`). Missing or unreadable: no
/// consent, so no automatic check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    /// `None`: never asked
    auto_check: Option<bool>,
    last_check_unix: i64,
}

impl Settings {
    fn load(file: &Path) -> Self {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(self, file: &Path) -> Result<(), String> {
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, file).map_err(|e| e.to_string())
    }

    /// Whether an automatic check may be made now. A last check in the future (clock set back) doesn't block.
    fn auto_due(self, now: i64) -> bool {
        self.auto_check == Some(true) && !(0..AUTO_EVERY_SECS).contains(&(now - self.last_check_unix))
    }
}

fn settings_file<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map(|d| d.join("update.json")).map_err(|e| e.to_string())
}

fn settings<R: Runtime>(app: &AppHandle<R>) -> Settings {
    settings_file(app).map(|f| Settings::load(&f)).unwrap_or_default()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs().cast_signed())
}

/// Argument of the relaunched app: show the window even if this run was started at login.
pub const AFTER_UPDATE: &str = "--after-update";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available { version: String, notes: Option<String> },
    Downloading { version: String, received: u64, total: Option<u64> },
    /// Downloaded and verified
    Ready { version: String },
    Installing { version: String },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    current: String,
    /// Host asked for updates
    source: Option<String>,
    /// `stable` or `preview`: the releases this build follows
    channel: Option<String>,
    /// The user agreed to a daily check (`None`: never asked)
    auto_check: Option<bool>,
    /// Why this copy can't update itself
    unavailable: Option<String>,
    /// What went wrong last; the phase is the one to retry from
    error: Option<String>,
    #[serde(flatten)]
    phase: Phase,
}

#[derive(Default)]
struct Inner {
    phase: Phase,
    error: Option<String>,
    update: Option<Update>,
    package: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct State {
    inner: Mutex<Inner>,
    cancel: AtomicBool,
    /// Monitoring was shut down for an installer about to start
    stopped: AtomicBool,
    /// Held while the settings file is read, changed and written
    settings: Mutex<()>,
}

impl State {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn available(update: &Update) -> Phase {
    Phase::Available { version: update.version.clone(), notes: update.body.as_ref().map(|n| n.chars().take(MAX_NOTES_CHARS).collect()) }
}

/// The feed this build was configured with; `None` without a key or an address.
fn feed<R: Runtime>(app: &AppHandle<R>) -> Option<Url> {
    let config = app.config().plugins.0.get("updater")?;
    config.get("pubkey")?.as_str().filter(|k| !k.trim().is_empty())?;
    config.get("endpoints")?.get(0)?.as_str()?.parse().ok()
}

fn channel<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    app.config().plugins.0.get("updater")?.get("channel")?.as_str().map(str::to_owned)
}

/// Registers the updater, if the build is configured for it. (The plugin refuses to start
/// without its configuration, which would keep the whole app from starting.)
pub fn setup<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.manage(State::default());
    if feed(app).is_some() {
        app.plugin(tauri_plugin_updater::Builder::new().build())?;
    }
    Ok(())
}

/// Starts the daily check. It asks for the user's consent setting each time, so turning it off
/// takes effect at once; it never downloads or installs.
pub fn start_auto(app: AppHandle) {
    if unavailable(&app).is_some() {
        return;
    }
    let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
        std::thread::sleep(AUTO_FIRST);
        loop {
            if settings(&app).auto_due(unix_now())
                && let Err(e) = tauri::async_runtime::block_on(check(&app, true))
            {
                crate::trinetra_core_diag(&format!("automatic update check: {e}"));
            }
            std::thread::sleep(AUTO_RETRY);
        }
    });
}

/// Why this copy of the app can't replace itself. No elevation is ever requested, so a folder
/// that needs it (a system package, someone else's app folder) is a reason.
fn not_replaceable(exe: &Path, appimage: Option<&Path>) -> Option<String> {
    let writable = |dir: Option<&Path>| {
        dir.is_some_and(|d| {
            let probe = d.join(format!(".trinetra-update-{}", std::process::id()));
            let ok = std::fs::create_dir(&probe).is_ok();
            let _ = std::fs::remove_dir(&probe);
            ok
        })
    };
    if cfg!(windows) {
        // the installer puts its uninstaller next to the app; a portable copy has none, and
        // running the installer would leave it untouched and install a second copy
        (!exe.with_file_name("uninstall.exe").is_file())
            .then(|| "This is a portable copy, not an installed one. Download the new version from the releases page.".into())
    } else if cfg!(target_os = "macos") {
        // <folder>/Trinetra.app/Contents/MacOS/trinetra
        let bundle = exe.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app"));
        match bundle {
            None => Some("Trinetra isn't running from an app bundle.".into()),
            Some(b) if !writable(b.parent()) => Some("Your account can't change the folder Trinetra is in. Download the new version from the releases page.".into()),
            Some(_) => None,
        }
    } else {
        match appimage {
            None => Some("This copy was installed by the system's package manager. Install the new package from the releases page.".into()),
            Some(p) if !writable(p.parent()) => Some("Your account can't change the folder the AppImage is in. Download the new version from the releases page.".into()),
            Some(_) => None,
        }
    }
}

fn unavailable<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    if feed(app).is_none() {
        return Some("This build has no update key, so it can't check that an update is genuine.".into());
    }
    match std::env::current_exe() {
        Ok(exe) => not_replaceable(&exe, std::env::var_os("APPIMAGE").as_deref().map(Path::new)),
        Err(e) => Some(format!("The app's own location is unknown: {e}")),
    }
}

/// HTTPS only; debug and test builds also accept this computer.
fn secure(url: &Url) -> bool {
    url.scheme() == "https" || (cfg!(any(debug_assertions, feature = "update-test")) && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
}

/// GET with a size cap; `on_chunk` gets (bytes so far, announced size) and ends the transfer
/// by returning false.
async fn get(url: Url, max: usize, timeout: Duration, mut on_chunk: impl FnMut(u64, Option<u64>) -> bool) -> Result<Vec<u8>, String> {
    let host = url.host_str().unwrap_or_default().to_owned();
    if !secure(&url) {
        return Err(format!("{host}: only secure (HTTPS) addresses are used for updates"));
    }
    let describe = |e: reqwest::Error| {
        let what = if e.is_timeout() {
            "timed out".into()
        } else if e.is_redirect() {
            "redirect refused".into()
        } else if e.is_connect() {
            "could not connect".into()
        } else {
            e.without_url().to_string()
        };
        format!("{host}: {what}")
    };
    let client = reqwest::Client::builder()
        .user_agent("Trinetra")
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(STALL_TIMEOUT)
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() > MAX_REDIRECTS || !secure(a.url()) { a.error("refused") } else { a.follow() }
        }))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(url).send().await.map_err(describe)?;
    if !resp.status().is_success() {
        return Err(match resp.status().as_u16() {
            404 => format!("{host}: no update information is published there (404)"),
            code => format!("{host} answered HTTP {code}"),
        });
    }
    let total = resp.content_length();
    let too_large = || format!("{host}: larger than {} MB, refused", max.div_ceil(1024 * 1024));
    if total.is_some_and(|n| n > max as u64) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(describe)? {
        if body.len() + chunk.len() > max {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
        if !on_chunk(body.len() as u64, total) {
            return Err("cancelled".into());
        }
    }
    Ok(body)
}

/// Asks the feed; the newer release, if there is one.
async fn find<R: Runtime>(app: &AppHandle<R>, before_exit: fn(&AppHandle<R>)) -> Result<Option<Update>, String> {
    let feed = feed(app).ok_or("this build has no update feed")?;
    let body = get(feed.clone(), MAX_FEED_BYTES, FEED_TIMEOUT, |_, _| true).await?;
    let json: serde_json::Value = serde_json::from_slice(&body).map_err(|e| format!("the update information is not readable: {e}"))?;
    // a feed published to the wrong place must not move users to the other channel
    let channel = channel(app);
    if channel.is_none() || json.get("channel").and_then(|c| c.as_str()) != channel.as_deref() {
        return Err("the update information is for another release channel, refused".into());
    }
    let handle = app.clone();
    let update = app
        .updater_builder()
        .installer_arg(AFTER_UPDATE)
        // just before the installer starts; the process then ends without the usual exit events
        .on_before_exit(move || {
            if !handle.state::<State>().stopped.swap(true, Ordering::Relaxed) {
                before_exit(&handle);
                handle.cleanup_before_exit();
            }
        })
        .build()
        // unlike `check`, always requires the signature to name the version
        .and_then(|u| u.restore_update(json))
        .map_err(|e| e.to_string())?;
    match update {
        // the packages live where the feed lives
        Some(u) if u.download_url.origin() != feed.origin() => Err("the update points to another site, refused".into()),
        u => Ok(u),
    }
}

/// Downloads and verifies `update`.
async fn fetch(update: &Update, on_chunk: impl FnMut(u64, Option<u64>) -> bool) -> Result<Vec<u8>, String> {
    let package = get(update.download_url.clone(), MAX_PACKAGE_BYTES, PACKAGE_TIMEOUT, on_chunk).await?;
    update.verify(&package).map_err(|e| format!("the download is not a genuine Trinetra {}, discarded: {e}", update.version))?;
    Ok(package)
}

fn status<R: Runtime>(app: &AppHandle<R>) -> Status {
    let unavailable = unavailable(app);
    let state = app.state::<State>();
    let inner = state.lock();
    Status {
        current: app.package_info().version.to_string(),
        channel: channel(app),
        auto_check: settings(app).auto_check,
        source: feed(app).and_then(|u| u.host_str().map(str::to_owned)),
        unavailable,
        error: inner.error.clone(),
        phase: inner.phase.clone(),
    }
}

#[tauri::command(async)]
pub fn update_status(app: AppHandle) -> Status {
    status(&app)
}

/// Contacts the feed; the UI calls this only when the user asks.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Status, String> {
    check(&app, false).await?;
    Ok(status(&app))
}

/// Saves the user's choice about the daily check.
#[tauri::command(async)]
pub fn update_set_auto(app: AppHandle, enabled: bool) -> Result<Status, String> {
    change_settings(&app, |s| s.auto_check = Some(enabled))?;
    Ok(status(&app))
}

fn change_settings<R: Runtime>(app: &AppHandle<R>, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
    let state = app.state::<State>();
    let _held = state.settings.lock().unwrap_or_else(PoisonError::into_inner);
    let file = settings_file(app)?;
    let mut s = Settings::load(&file);
    change(&mut s);
    s.save(&file)
}

/// One check. A failed automatic check (a computer that is offline) is returned, not shown.
async fn check(app: &AppHandle, auto: bool) -> Result<(), String> {
    if let Some(why) = unavailable(app) {
        return Err(why);
    }
    {
        let state = app.state::<State>();
        let mut s = state.lock();
        match s.phase {
            Phase::Idle | Phase::UpToDate => {}
            // from Ready too: the way on when the downloaded package can't be installed
            Phase::Available { .. } | Phase::Ready { .. } if !auto => {}
            // already found, or being installed: nothing for an automatic check to add
            _ if auto => return Ok(()),
            _ => return Err("an update is already in progress".into()),
        }
        *s = Inner { phase: Phase::Checking, ..Inner::default() };
    }
    let found = find(app, crate::exit_for_update).await;
    if found.is_ok() {
        // not saved: at worst the next automatic check comes early
        let _ = change_settings(app, |s| s.last_check_unix = unix_now());
    }
    let state = app.state::<State>();
    let mut s = state.lock();
    match found {
        Ok(Some(u)) => {
            s.phase = available(&u);
            s.update = Some(u);
        }
        Ok(None) => s.phase = Phase::UpToDate,
        Err(e) => {
            s.phase = Phase::Idle;
            if auto {
                return Err(e);
            }
            s.error = Some(e);
        }
    }
    Ok(())
}

/// Downloads the release found by the last check; progress is in `update_status`.
#[tauri::command]
pub async fn update_download(app: AppHandle) -> Result<Status, String> {
    let state = app.state::<State>();
    let update = {
        let mut s = state.lock();
        let (Phase::Available { version, .. }, Some(update)) = (&s.phase, &s.update) else {
            return Err("there is no update to download".into());
        };
        let (version, update) = (version.clone(), update.clone());
        state.cancel.store(false, Ordering::Relaxed);
        s.error = None;
        s.phase = Phase::Downloading { version, received: 0, total: None };
        update
    };
    let done = fetch(&update, |got, size| {
        if let Phase::Downloading { received, total, .. } = &mut state.lock().phase {
            (*received, *total) = (got, size);
        }
        !state.cancel.load(Ordering::Relaxed)
    })
    .await;
    {
        let mut s = state.lock();
        match done {
            Ok(package) => {
                s.phase = Phase::Ready { version: update.version.clone() };
                s.package = Some(package);
            }
            Err(e) => {
                s.phase = available(&update);
                s.error = (!state.cancel.load(Ordering::Relaxed)).then_some(e);
            }
        }
    }
    Ok(status(&app))
}

/// Stops a running download (at its next chunk, at most the stall timeout later).
#[tauri::command(async)]
pub fn update_cancel(app: AppHandle) {
    app.state::<State>().cancel.store(true, Ordering::Relaxed);
}

/// Runs the installer only if `before` succeeded: an update never costs data that could still be saved.
fn install(before: impl FnOnce() -> Result<(), String>, installer: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    before().map_err(|e| format!("{e}. Nothing was installed; try again"))?;
    installer()
}

/// Puts the verified package in place of this copy (on Windows: starts its installer and ends).
fn replace_app(update: &Update, package: &[u8]) -> Result<(), String> {
    // the plugin moves the AppImage away before it writes the new one, so an interruption
    // in between would leave no app at all
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return replace_appimage(Path::new(&appimage), package);
    }
    update.install(package).map_err(|e| e.to_string())
}

/// Written completely next to the old file, then renamed over it: whenever this is interrupted,
/// the path holds either the old version or the new one.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn replace_appimage(appimage: &Path, package: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    if !package.starts_with(b"\x7fELF") {
        return Err("the update is not an AppImage".into());
    }
    let mut name = appimage.file_name().ok_or("the AppImage has no name")?.to_owned();
    name.push(".update");
    let new = appimage.with_file_name(name);
    let written = (|| {
        let permissions = std::fs::metadata(appimage)?.permissions();
        let mut file = std::fs::File::create(&new)?;
        file.write_all(package)?;
        file.set_permissions(permissions)?;
        file.sync_all()?;
        std::fs::rename(&new, appimage)
    })();
    written.map_err(|e| {
        let _ = std::fs::remove_file(&new);
        e.to_string()
    })
}

/// Installs the downloaded release and restarts. Doesn't return when it succeeds.
#[tauri::command(async)]
pub fn update_install(app: AppHandle) -> Result<Status, String> {
    let (update, package) = {
        let state = app.state::<State>();
        let mut s = state.lock();
        if !matches!(s.phase, Phase::Ready { .. }) {
            return Err("there is no downloaded update to install".into());
        }
        let (Some(update), Some(package)) = (s.update.clone(), s.package.take()) else {
            return Err("there is no downloaded update to install".into());
        };
        s.error = None;
        s.phase = Phase::Installing { version: update.version.clone() };
        (update, package)
    };
    let result = install(crate::before_update, || replace_app(&update, &package));
    // Windows: only reached when the installer could not be started. If that was after
    // monitoring was shut down for it, only a restart brings the app back.
    let stopped = app.state::<State>().stopped.load(Ordering::Relaxed);
    match result {
        Ok(()) => app.restart(),
        Err(e) if stopped => {
            crate::trinetra_core_diag(&format!("update to {} could not be installed, restarting: {e}", update.version));
            app.restart()
        }
        Err(e) => {
            {
                let state = app.state::<State>();
                let mut s = state.lock();
                s.phase = Phase::Ready { version: update.version.clone() };
                s.package = Some(package);
                s.error = Some(format!("the update could not be installed: {e}"));
            }
            Ok(status(&app))
        }
    }
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
