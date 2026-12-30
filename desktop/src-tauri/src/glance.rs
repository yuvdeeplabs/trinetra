//! Trinetra Glance: tray / menu-bar icon with a live miniature graph, the flyout, the optional
//! always-on-top HUD and pinned widget windows, the global hotkey, and close-to-tray behaviour.
//! OWNER: Platform engineering workstream (native mechanics). The flyout and HUD *pages* are
//! React routes owned by UX: `index.html#/flyout`, `index.html#/flyout?pinned=1`, `index.html#/hud`.
//!
//! Only standard window mechanisms are used (frameless, always-on-top, skip-taskbar windows).
//! Nothing is injected into other processes; exclusive-fullscreen games cover the HUD.

mod graph;
mod place;
mod settings;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter as _, Manager as _, PhysicalPosition, RunEvent, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt as _, Shortcut, ShortcutState};
use trinetra_core::backend::{Monitor, MonitorState};

use settings::Settings;

const TRAY_ID: &str = "glance";
const ICON_SIZE: u32 = 32;
const MARGIN: i32 = 8;
/// Logical sizes of the Glance windows.
/// Flyout and widget start at this height and are then fitted to their content
/// ([`glance_fit`]); the HUD is a fixed compact strip.
const FLYOUT_SIZE: (f64, f64) = (300.0, 360.0);
#[cfg(not(feature = "ai"))]
const WIDGET_SIZE: (f64, f64) = (300.0, 220.0);
const HUD_SIZE: (f64, f64) = (208.0, 44.0);
/// Gaming overlay and compact live widget (AI builds): sized to their content ([`live_fit`])
const OVERLAY_SIZE: (f64, f64) = (180.0, 80.0);
#[cfg(feature = "ai")]
const LIVE_WIDGET_SIZE: (f64, f64) = (232.0, 200.0);
/// The closed main window stays loaded but hidden this long (its page stops polling and drawing), so
/// that opening it again doesn't start the web view anew; then it is given up for its memory.
/// AI builds on Windows only, where starting takes long and this was tested; elsewhere closing ends it at once.
const KEEP_CLOSED: Duration = Duration::from_mins(5);
/// Bounds for content-fitted live windows (logical pixels)
/// Content size bounds (logical px): a single-line overlay with every reading can be wide
const LIVE_FIT: ((f64, f64), (f64, f64)) = ((24.0, 16.0), (1600.0, 900.0));
const CORNERS: &[&str] = &["top-left", "top-center", "top-right", "bottom-left", "bottom-center", "bottom-right"];
/// Bounds for content-fitted heights (logical pixels).
const FIT_HEIGHT: (f64, f64) = (120.0, 640.0);
/// Sections the main window understands (see `Section` in `nav.ts`).
const SECTIONS: &[&str] = &[
    "metro", "river", "atlas", "lab", "apps", "services", "networks", "history", "about", "now", "pulse",
];
/// Closes the flyout on Escape; injected by Tauri, so the CSP is unaffected.
const ESCAPE_SCRIPT: &str = "window.addEventListener('keydown',function(e){if(e.key==='Escape'){window.__TAURI_INTERNALS__.invoke('glance_dismiss');}});";

/// What a global shortcut does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Flyout,
    Overlay,
    Main,
}
impl Action {
    fn slot(self, g: &Glance) -> &Mutex<Hotkey> {
        match self {
            Self::Flyout => &g.hotkey,
            Self::Overlay => &g.overlay_hotkey,
            Self::Main => &g.main_hotkey,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Flyout => "Glance",
            Self::Overlay => "overlay",
            Self::Main => "Open Trinetra",
        }
    }
}

#[derive(Default)]
struct Hotkey {
    active: Option<Shortcut>,
    error: Option<String>,
}

// Cloned out of its lock before use: menu calls wait for the main thread, so no Glance lock
// may be held across them (that deadlocked the main thread).
#[derive(Clone)]
struct MenuHandles {
    pause: MenuItem<Wry>,
    hud: CheckMenuItem<Wry>,
    widget: CheckMenuItem<Wry>,
    overlay: Option<CheckMenuItem<Wry>>,
}

/// Managed state of the Glance module.
struct Glance {
    path: Option<PathBuf>,
    settings: Mutex<Settings>,
    /// Why the settings file was not usable, shown in the UI
    settings_error: Mutex<Option<String>>,
    dirty: AtomicBool,
    hotkey: Mutex<Hotkey>,
    /// Shows or hides the gaming overlay (AI builds)
    overlay_hotkey: Mutex<Hotkey>,
    /// Opens the main window on Now (AI builds)
    main_hotkey: Mutex<Hotkey>,
    tray: Mutex<Option<TrayIcon<Wry>>>,
    menu: Mutex<Option<MenuHandles>>,
    /// Where a tray icon is actually visible (closing the main window keeps the app running)
    tray_available: AtomicBool,
    tray_note: Mutex<Option<String>>,
    quitting: AtomicBool,
    /// Serializes opening the main window: concurrent redirected launches must not each build one
    opening_main: Mutex<()>,
    /// Since when the main window is closed but still loaded
    main_closed: Mutex<Option<Instant>>,
    /// Closing the flyout on blur and the tray click that caused the blur must not reopen it
    flyout_closed: Mutex<Option<Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Glance {
    fn update(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut lock(&self.settings));
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn flush(&self) {
        if self.dirty.swap(false, Ordering::Relaxed)
            && let Some(path) = &self.path
        {
            let snapshot = lock(&self.settings).clone();
            *lock(&self.settings_error) = settings::save(path, &snapshot)
                .err()
                .map(|e| format!("Glance settings can't be saved: {e}"));
        }
    }
}

// --------------------------------------------------------------------------------------------
// Setup and run loop

/// Called once from `main`'s setup, after the `Monitor` is managed.
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let path = app.path().app_local_data_dir().ok().map(|d| d.join(settings::FILE_NAME));
    let (loaded, settings_error) = path.as_deref().map(settings::load).unwrap_or_default();
    let (tray_ok, tray_note) = tray_supported();
    app.manage(Glance {
        path,
        settings: Mutex::new(loaded.clone()),
        settings_error: Mutex::new(settings_error),
        dirty: AtomicBool::new(false),
        hotkey: Mutex::new(Hotkey::default()),
        overlay_hotkey: Mutex::new(Hotkey::default()),
        main_hotkey: Mutex::new(Hotkey::default()),
        tray: Mutex::new(None),
        menu: Mutex::new(None),
        tray_available: AtomicBool::new(false),
        tray_note: Mutex::new(tray_note),
        quitting: AtomicBool::new(false),
        opening_main: Mutex::new(()),
        main_closed: Mutex::new(None),
        flyout_closed: Mutex::new(None),
    });

    if tray_ok {
        match build_tray(&handle) {
            Ok(()) => app.state::<Glance>().tray_available.store(true, Ordering::Relaxed),
            Err(e) => *lock(&app.state::<Glance>().tray_note) = Some(format!("The tray icon could not be created: {e}")),
        }
    }

    handle.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(|app, shortcut, event| {
                if event.state != ShortcutState::Pressed {
                    return;
                }
                let is = |a: Action| lock(a.slot(&app.state::<Glance>())).active.is_some_and(|s| s.id() == shortcut.id());
                if is(Action::Main) {
                    off_main(app, |app| {
                        let _ = open_main(app, Some("now"));
                    });
                } else if is(Action::Overlay) {
                    off_main(app, |app| {
                        let _ = set_floating(app, "overlay", !is_open(app, "overlay"));
                    });
                } else {
                    off_main(app, |app| toggle_flyout(app, None));
                }
            })
            .build(),
    )?;
    let initial = loaded.hotkey.clone();
    if let Err(e) = apply_hotkey(&handle, &initial) {
        #[cfg(debug_assertions)]
        eprintln!("glance: hotkey: {e}");
        lock(&app.state::<Glance>().hotkey).error = Some(e);
    }
    if cfg!(feature = "ai") {
        for (action, initial) in [(Action::Overlay, loaded.overlay_hotkey.clone()), (Action::Main, loaded.main_hotkey.clone())] {
            if let Err(e) = apply_shortcut(&handle, &initial, action) {
                lock(action.slot(&app.state::<Glance>())).error = Some(e);
            }
        }
    }

    if let Some(main) = app.get_webview_window("main") {
        watch_main(&main);
    }
    if loaded.widget.open {
        let _ = set_widget(&handle, true);
    }
    if loaded.hud.open {
        let _ = set_hud(&handle, true);
    }
    if cfg!(feature = "ai") && loaded.overlay.open {
        let _ = set_floating(&handle, "overlay", true);
    }

    let ticker = handle.clone();
    std::thread::Builder::new()
        .name("glance-tray".into())
        .spawn(move || tray_loop(&ticker))?;
    Ok(())
}

/// Whether a tray / menu-bar icon exists (closing the window then keeps Trinetra running).
#[must_use]
pub fn has_tray(app: &AppHandle) -> bool {
    app.try_state::<Glance>().is_some_and(|g| g.tray_available.load(Ordering::Relaxed))
}

/// Hook for `App::run`: keeps the app alive in the tray when its last window closes, and
/// saves settings on the way out.
pub fn on_run_event(app: &AppHandle, event: &RunEvent) {
    let Some(g) = app.try_state::<Glance>() else { return };
    match event {
        RunEvent::ExitRequested { code: None, api, .. }
            if g.tray_available.load(Ordering::Relaxed) && !g.quitting.load(Ordering::Relaxed) =>
        {
            api.prevent_exit();
        }
        RunEvent::ExitRequested { .. } | RunEvent::Exit => {
            g.quitting.store(true, Ordering::Relaxed);
            g.flush();
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { has_visible_windows: false, .. } => {
            // never on the main thread: open_main holds a lock while it waits for the main thread
            reopen_main(app);
        }
        _ => {}
    }
}

/// Whether a tray icon will actually be visible. Linux desktops show `AppIndicator` icons only
/// when a `StatusNotifierWatcher` runs (stock GNOME needs the `AppIndicator` extension).
fn tray_supported() -> (bool, Option<String>) {
    #[cfg(target_os = "linux")]
    {
        match linux_status_notifier() {
            Some(true) => (true, None),
            Some(false) => (false, Some("This desktop shows no tray icons (no StatusNotifier host; on GNOME install the AppIndicator extension). Closing the window quits Trinetra.".into())),
            None => (false, Some("Couldn't check for tray support (gdbus/dbus-send missing or not answering). Closing the window quits Trinetra.".into())),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        (true, None)
    }
}

#[cfg(target_os = "linux")]
fn linux_status_notifier() -> Option<bool> {
    let name = "org.kde.StatusNotifierWatcher";
    let gdbus = [
        "call", "--session", "--timeout", "2", "--dest", "org.freedesktop.DBus", "--object-path",
        "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.NameHasOwner", name,
    ];
    if let Some(out) = run_bounded("gdbus", &gdbus) {
        return Some(out.contains("true"));
    }
    let arg = format!("string:{name}");
    let dbus_send = [
        "--session", "--print-reply", "--reply-timeout=2000", "--dest=org.freedesktop.DBus",
        "/org/freedesktop/DBus", "org.freedesktop.DBus.NameHasOwner", arg.as_str(),
    ];
    run_bounded("dbus-send", &dbus_send).map(|out| out.contains("boolean true"))
}

/// Runs a short query with a 3 s deadline; stdout capped at 4 KiB. `None` on any failure.
#[cfg(target_os = "linux")]
fn run_bounded(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let mut out = String::new();
    child.stdout.take()?.take(4096).read_to_string(&mut out).ok()?;
    Some(out)
}

// --------------------------------------------------------------------------------------------
// Tray

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Trinetra", true, None::<&str>)?;
    let glance = MenuItem::with_id(app, "glance", "Show Glance", true, None::<&str>)?;
    let metro = MenuItem::with_id(app, "metro", "Metro", true, None::<&str>)?;
    let river = MenuItem::with_id(app, "river", "River", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Pause monitoring", true, None::<&str>)?;
    let hud = CheckMenuItem::with_id(app, "hud", "Show HUD", true, false, None::<&str>)?;
    let widget = CheckMenuItem::with_id(app, "widget", "Pinned widget", true, false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Trinetra", true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);
    // the gaming overlay reads live resources, which only builds with the `ai` feature collect
    let overlay = if cfg!(feature = "ai") { Some(CheckMenuItem::with_id(app, "overlay", "Gaming overlay", true, false, None::<&str>)?) } else { None };
    let (s1, s2, s3) = (sep()?, sep()?, sep()?);
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = vec![&open, &glance, &s1, &metro, &river, &s2, &pause, &hud, &widget];
    if let Some(o) = &overlay {
        items.push(o);
    }
    items.push(&s3);
    items.push(&quit);
    let menu = Menu::with_items(app, &items)?;

    let first = Image::new_owned(graph::render_unknown(ICON_SIZE, palette()), ICON_SIZE, ICON_SIZE);
    // macOS: a template image, tinted by the system for light and dark menu bars
    let builder = if cfg!(target_os = "macos") {
        TrayIconBuilder::with_id(TRAY_ID).icon_templated(first)
    } else {
        TrayIconBuilder::with_id(TRAY_ID).icon(first)
    };
    let builder = builder
        .tooltip("Trinetra")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| off_main(app, move |app| on_menu(app, &event)))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                off_main(tray.app_handle(), move |app| toggle_flyout(app, Some(rect)));
            }
        });
    // libappindicator is loaded at run time; a missing library must not take the app down
    let tray = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| builder.build(app)))
        .map_err(|_| tauri::Error::AssetNotFound("tray library (libayatana-appindicator3)".into()))??;
    let g = app.state::<Glance>();
    let s = lock(&g.settings).clone();
    let _ = hud.set_checked(s.hud.open);
    let _ = widget.set_checked(s.widget.open);
    if let Some(o) = &overlay {
        let _ = o.set_checked(s.overlay.open);
    }
    *lock(&g.tray) = Some(tray);
    *lock(&g.menu) = Some(MenuHandles { pause, hud, widget, overlay });
    Ok(())
}

/// Tray, menu and shortcut handlers run on the event-loop thread, where building a webview
/// window waits for that same loop (a deadlock on Windows): do the work on a worker thread.
fn off_main(app: &AppHandle, f: impl FnOnce(&AppHandle) + Send + 'static) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || f(&app));
}

fn palette() -> &'static graph::Palette {
    if cfg!(target_os = "macos") { &graph::TEMPLATE } else { &graph::COLOUR }
}

fn on_menu(app: &AppHandle, event: &MenuEvent) {
    let result = match event.id().as_ref() {
        "open" => open_main(app, None),
        "glance" => {
            toggle_flyout(app, None);
            Ok(())
        }
        id @ ("metro" | "river") => open_main(app, Some(id)),
        "pause" => {
            let monitor = app.state::<Monitor>();
            let paused = monitor.now().paused;
            monitor.set_paused(!paused);
            Ok(())
        }
        "hud" => set_hud(app, !is_open(app, "hud")),
        "widget" => set_widget(app, !is_open(app, "widget")),
        "overlay" => set_floating(app, "overlay", !is_open(app, "overlay")),
        "quit" => {
            quit(app, "Quit in the tray menu");
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(e) = result {
        #[cfg(debug_assertions)]
        eprintln!("glance: menu: {e}");
        *lock(&app.state::<Glance>().tray_note) = Some(e);
    }
}

#[derive(PartialEq)]
enum Shown {
    Graph(Vec<u8>),
    Paused,
    Unknown,
}

/// About once per second: redraw the tray graph and tooltip when they changed.
fn tray_loop(app: &AppHandle) {
    let mut shown: Option<Shown> = None;
    let mut tooltip = String::new();
    let mut paused_label: Option<bool> = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let g = app.state::<Glance>();
        if g.quitting.load(Ordering::Relaxed) {
            return;
        }
        g.flush();
        end_closed_main(app, &g);
        let Some(tray) = lock(&g.tray).clone() else { continue };
        let snap = app.state::<Monitor>().now();

        let (next, text) = if snap.paused {
            (Shown::Paused, "Trinetra — monitoring paused".to_string())
        } else if snap.state == MonitorState::Running && !snap.timeline.is_empty() {
            (
                Shown::Graph(graph::render(&snap.timeline, ICON_SIZE, palette())),
                format!(
                    "Trinetra\n↓ {}   ↑ {}",
                    graph::format_rate(snap.bandwidth.rate_in),
                    graph::format_rate(snap.bandwidth.rate_out)
                ),
            )
        } else if snap.state == MonitorState::Failed {
            (Shown::Unknown, "Trinetra — capture unavailable (open Trinetra for details)".to_string())
        } else {
            (Shown::Unknown, "Trinetra — starting capture".to_string())
        };
        // compared on final pixels: an idle, unchanged graph is not re-sent
        if shown.as_ref() != Some(&next) {
            let pixels = match &next {
                Shown::Graph(p) => p.clone(),
                Shown::Paused => graph::render_paused(ICON_SIZE, palette()),
                Shown::Unknown => graph::render_unknown(ICON_SIZE, palette()),
            };
            let image = Image::new_owned(pixels, ICON_SIZE, ICON_SIZE);
            let _ = if cfg!(target_os = "macos") {
                tray.set_icon_templated(Some(image))
            } else {
                tray.set_icon(Some(image))
            };
            shown = Some(next);
        }
        if text != tooltip {
            let _ = tray.set_tooltip(Some(&text));
            tooltip = text;
        }
        if paused_label != Some(snap.paused) {
            let menu = lock(&g.menu).clone();
            if let Some(m) = menu {
                let _ = m.pause.set_text(if snap.paused { "Resume monitoring" } else { "Pause monitoring" });
            }
            paused_label = Some(snap.paused);
        }
    }
}

// --------------------------------------------------------------------------------------------
// Windows

fn is_open(app: &AppHandle, label: &str) -> bool {
    app.get_webview_window(label).is_some()
}

fn monitor_areas(app: &AppHandle) -> Vec<place::Area> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(work_area)
        .collect()
}

fn work_area(m: &tauri::Monitor) -> place::Area {
    let r = m.work_area();
    let (w, h) = (i32::try_from(r.size.width).unwrap_or(0), i32::try_from(r.size.height).unwrap_or(0));
    // some Linux sessions report an empty work area: use the whole monitor
    if w < 200 || h < 200 {
        let p = m.position();
        let s = m.size();
        return place::Area {
            x: p.x,
            y: p.y,
            width: i32::try_from(s.width).unwrap_or(0),
            height: i32::try_from(s.height).unwrap_or(0),
        };
    }
    place::Area { x: r.position.x, y: r.position.y, width: w, height: h }
}

/// Frameless always-on-top window sharing the main window's `WebView2` arguments (all webviews
/// of one process must use the same ones).
fn glance_window<'a>(
    app: &'a AppHandle,
    label: &str,
    route: &str,
    (width, height): (f64, f64),
) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
    let mut b = WebviewWindowBuilder::new(app, label, WebviewUrl::App(format!("index.html#{route}").into()))
        .title("Trinetra Glance")
        .inner_size(width, height)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .background_color(tauri::window::Color(0x14, 0x1c, 0x2b, 0xff));
    if let Some(args) = main_config(app).and_then(|c| c.additional_browser_args) {
        b = b.additional_browser_args(&args);
    }
    b
}

fn main_config(app: &AppHandle) -> Option<tauri::utils::config::WindowConfig> {
    app.config().app.windows.iter().find(|c| c.label == "main").cloned()
}

fn toggle_flyout(app: &AppHandle, anchor: Option<tauri::Rect>) {
    if let Some(w) = app.get_webview_window("flyout") {
        let _ = w.destroy();
        return;
    }
    let g = app.state::<Glance>();
    if lock(&g.flyout_closed).is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
        return; // this click is the one that just closed it by taking focus away
    }
    if let Err(e) = open_flyout(app, anchor) {
        #[cfg(debug_assertions)]
        eprintln!("glance: flyout: {e}");
        *lock(&g.tray_note) = Some(format!("The Glance flyout could not open: {e}"));
    }
}

fn open_flyout(app: &AppHandle, anchor: Option<tauri::Rect>) -> tauri::Result<()> {
    let w = glance_window(app, "flyout", "/flyout", FLYOUT_SIZE)
        .focused(true)
        .initialization_script(ESCAPE_SCRIPT)
        .build()?;
    let size = w.outer_size()?;
    let (width, height) = (i32::try_from(size.width).unwrap_or(360), i32::try_from(size.height).unwrap_or(520));
    let anchor = anchor.map(|r| {
        let p = r.position.to_physical::<i32>(1.0);
        let s = r.size.to_physical::<i32>(1.0);
        place::Area { x: p.x, y: p.y, width: s.width, height: s.height }
    });
    let probe = match anchor {
        Some(a) => Some((f64::from(a.x + a.width / 2), f64::from(a.y + a.height / 2))),
        None => app.cursor_position().ok().map(|p| (p.x, p.y)),
    };
    let monitor = probe
        .and_then(|(x, y)| app.monitor_from_point(x, y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let work = work_area(&m);
        let (x, y) = match anchor {
            Some(a) => place::near_anchor(a, width, height, work, MARGIN),
            None => place::corner(width, height, work, MARGIN, cfg!(windows)),
        };
        w.set_position(PhysicalPosition::new(x, y))?;
    }
    let had_focus = std::sync::Arc::new(AtomicBool::new(false));
    let handle = app.clone();
    let win = w.clone();
    w.on_window_event(move |e| match e {
        WindowEvent::Focused(true) => had_focus.store(true, Ordering::Relaxed),
        // Windows reports a brief blur while focus moves into the webview: close only if the
        // window is still unfocused a moment later
        WindowEvent::Focused(false) if had_focus.load(Ordering::Relaxed) => {
            let (win, handle) = (win.clone(), handle.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(250));
                if !win.is_focused().unwrap_or(false) {
                    *lock(&handle.state::<Glance>().flyout_closed) = Some(Instant::now());
                    let _ = win.destroy();
                }
            });
        }
        _ => {}
    });
    w.show()?;
    w.set_focus()?;
    Ok(())
}

/// Widget and HUD: draggable (the page marks a `data-tauri-drag-region`), remembered position.
fn set_floating(app: &AppHandle, label: &'static str, on: bool) -> Result<(), String> {
    let g = app.state::<Glance>();
    let prefs = |s: &mut Settings| match label {
        "hud" => s.hud.clone(),
        "overlay" => s.overlay.clone(),
        _ => s.widget.clone(),
    };
    let set_open = move |s: &mut Settings, open: bool| match label {
        "hud" => s.hud.open = open,
        "overlay" => s.overlay.open = open,
        _ => s.widget.open = open,
    };
    let existing = app.get_webview_window(label);
    if !on {
        g.update(|s| set_open(s, false));
        if existing.is_some() {
            trinetra_core::backend::diag::event(&format!("glance: {label} closed by Trinetra (menu, shortcut or its button)"));
        }
        if let Some(w) = existing {
            w.destroy().map_err(|e| e.to_string())?;
        }
        sync_checks(app);
        return Ok(());
    }
    if let Some(w) = existing {
        let _ = w.show();
        return Ok(());
    }
    // AI builds: the compact live widget; others keep the pinned flyout
    #[cfg(feature = "ai")]
    let widget = ("/widget", LIVE_WIDGET_SIZE);
    #[cfg(not(feature = "ai"))]
    let widget = ("/flyout?pinned=1", WIDGET_SIZE);
    let (route, size) = match label {
        "hud" => ("/hud", HUD_SIZE),
        "overlay" => ("/overlay", OVERLAY_SIZE),
        _ => widget,
    };
    let live = label == "overlay" || route == "/widget";
    let mut b = glance_window(app, label, route, size).focused(false).visible_on_all_workspaces(true);
    if live {
        // see-through: the page paints its own (user-chosen) opacity; no shadow around a transparent window
        b = b.transparent(true).shadow(false).background_color(tauri::window::Color(0, 0, 0, 0));
    }
    if label == "overlay" {
        // never takes focus from the game
        b = b.focusable(false);
    }
    let w = b.build().map_err(|e| e.to_string())?;
    if label == "overlay" {
        // click-through: the mouse goes to whatever is underneath (a separate window; nothing is
        // injected into other programs)
        w.set_ignore_cursor_events(true).map_err(|e| e.to_string())?;
    }
    let remembered = prefs(&mut lock(&g.settings)).position;
    let width = w.outer_size().map(|s| i32::try_from(s.width).unwrap_or(300)).unwrap_or(300);
    let height = w.outer_size().map(|s| i32::try_from(s.height).unwrap_or(80)).unwrap_or(80);
    let remembered = if label == "overlay" { None } else { remembered };
    let position = remembered.filter(|&p| place::still_visible(p, width, &monitor_areas(app))).or_else(|| {
        let work = app.primary_monitor().ok().flatten().map(|m| work_area(&m))?;
        Some(if label == "overlay" {
            overlay_monitor(app).map_or((work.x + MARGIN, work.y + MARGIN), |m| overlay_position(app, width, height, &m))
        } else if label == "hud" {
            (work.x + (work.width - width) / 2, work.y + MARGIN)
        } else {
            place::corner(width, height, work, MARGIN, false)
        })
    });
    if let Some((x, y)) = position {
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    let handle = app.clone();
    w.on_window_event(move |e| {
        let g = handle.state::<Glance>();
        match e {
            WindowEvent::Moved(p) => g.update(|s| match label {
                "hud" => s.hud.position = Some((p.x, p.y)),
                "widget" => s.widget.position = Some((p.x, p.y)),
                _ => {}
            }),
            // why a floating window went away, for the diagnostics log: a close request from the
            // system (Alt+F4, the taskbar, sign-out) or the window simply being destroyed
            WindowEvent::CloseRequested { .. } => {
                trinetra_core::backend::diag::event(&format!("glance: {label}: the system asked it to close (Alt+F4, taskbar or session end)"));
            }
            WindowEvent::Destroyed if !g.quitting.load(Ordering::Relaxed) => {
                trinetra_core::backend::diag::event(&format!("glance: {label} window destroyed"));
                g.update(|s| set_open(s, false));
                sync_checks(&handle);
            }
            _ => {}
        }
    });
    w.show().map_err(|e| e.to_string())?;
    g.update(|s| set_open(s, true));
    sync_checks(app);
    Ok(())
}

fn set_widget(app: &AppHandle, pinned: bool) -> Result<(), String> {
    set_floating(app, "widget", pinned)
}

fn set_hud(app: &AppHandle, visible: bool) -> Result<(), String> {
    set_floating(app, "hud", visible)
}

fn sync_checks(app: &AppHandle) {
    let g = app.state::<Glance>();
    let s = lock(&g.settings).clone();
    let menu = lock(&g.menu).clone();
    if let Some(m) = menu {
        let _ = m.hud.set_checked(s.hud.open);
        let _ = m.widget.set_checked(s.widget.open);
        if let Some(o) = &m.overlay {
            let _ = o.set_checked(s.overlay.open);
        }
    }
}

/// The display the overlay belongs on: the chosen one if it is connected, else the primary.
fn overlay_monitor(app: &AppHandle) -> Option<tauri::Monitor> {
    let want = lock(&app.state::<Glance>().settings).overlay_monitor.clone();
    want.and_then(|name| app.available_monitors().ok()?.into_iter().find(|m| m.name().is_some_and(|n| *n == name)))
        .or_else(|| app.primary_monitor().ok().flatten())
}

/// Where the overlay goes: its anchor on the whole display (a borderless game covers the taskbar
/// too), moved by the offset (logical pixels, towards the middle of the display).
fn overlay_position(app: &AppHandle, width: i32, height: i32, m: &tauri::Monitor) -> (i32, i32) {
    let g = app.state::<Glance>();
    let (corner, (dx, dy)) = {
        let s = lock(&g.settings);
        (s.overlay_corner.clone(), s.overlay_offset)
    };
    let scale = m.scale_factor();
    #[allow(clippy::cast_possible_truncation)]
    let px = |v: i32| (f64::from(v) * scale).round() as i32;
    let (x0, y0) = (m.position().x, m.position().y);
    let (w, h) = (i32::try_from(m.size().width).unwrap_or(1920), i32::try_from(m.size().height).unwrap_or(1080));
    let edge = px(MARGIN);
    let x = if corner.ends_with("right") {
        x0 + w - width - edge - px(dx)
    } else if corner.ends_with("center") {
        x0 + (w - width) / 2 + px(dx)
    } else {
        x0 + edge + px(dx)
    };
    let y = if corner.starts_with("bottom") { y0 + h - height - edge - px(dy) } else { y0 + edge + px(dy) };
    (x.clamp(x0, (x0 + w - width).max(x0)), y.clamp(y0, (y0 + h - height).max(y0)))
}

fn place_overlay(app: &AppHandle) {
    if let (Some(w), Some(m)) = (app.get_webview_window("overlay"), overlay_monitor(app)) {
        let size = w.outer_size().unwrap_or_default();
        let (x, y) = overlay_position(app, i32::try_from(size.width).unwrap_or(0), i32::try_from(size.height).unwrap_or(0), &m);
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
}

/// The overlay steps aside while Trinetra's main window is in front (if the user wants that).
fn overlay_follow_main(app: &AppHandle, main_in_front: bool) {
    let Some(o) = app.get_webview_window("overlay") else { return };
    if !lock(&app.state::<Glance>().settings).overlay_hide_over_trinetra && main_in_front {
        return;
    }
    let _ = if main_in_front { o.hide() } else { o.show() };
}

/// Asks WebView2 to give back what a hidden page doesn't need and to suspend it; undone before the
/// page is shown. A runtime that can't do it leaves the page as it is.
#[cfg(all(windows, feature = "ai"))]
fn rest(w: &WebviewWindow, on: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_3, ICoreWebView2_19,
    };
    use windows_core::Interface as _;
    let _ = w.with_webview(move |v| {
        // SAFETY: COM calls on the thread that owns the web view (`with_webview` runs there), on
        // interfaces the runtime handed out and `cast` checked
        unsafe {
            let Ok(core) = v.controller().CoreWebView2() else { return };
            if let Ok(c) = core.cast::<ICoreWebView2_19>() {
                let _ = c.SetMemoryUsageTargetLevel(if on {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                });
            }
            if let Ok(c) = core.cast::<ICoreWebView2_3>() {
                let _ = if on {
                    c.TrySuspend(&webview2_com::TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))))
                } else {
                    c.Resume()
                };
            }
        }
    });
}

/// Ends the web view of a main window closed [`KEEP_CLOSED`] ago (called every second).
fn end_closed_main(app: &AppHandle, g: &Glance) {
    if lock(&g.main_closed).is_none_or(|t| t.elapsed() < KEEP_CLOSED) {
        return;
    }
    // someone opening it right now wins
    let Ok(_opening) = g.opening_main.try_lock() else { return };
    if lock(&g.main_closed).take().is_some()
        && let Some(w) = app.get_webview_window("main")
    {
        let _ = w.destroy();
        // it goes on the event-loop thread: until then nobody may find and show it
        for _ in 0..50 {
            if !is_open(app, "main") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Closing the main window hides it and, after [`KEEP_CLOSED`], ends its webview; monitoring
/// continues in the backend while a tray icon exists. Without a tray, closing quits as before.
fn watch_main(w: &WebviewWindow) {
    let app = w.app_handle().clone();
    let win = w.clone();
    // WebView2 keeps reporting "visible" while minimised, so tell the page, and it stops drawing
    let minimized = std::sync::Arc::new(AtomicBool::new(false));
    w.on_window_event(move |e| {
        match e {
            WindowEvent::Focused(true) => overlay_follow_main(&app, true),
            // a brief blur is reported while focus moves into the webview: act only if it lasts
            WindowEvent::Focused(false) => {
                let (app, win) = (app.clone(), win.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(250));
                    if !win.is_focused().unwrap_or(false) {
                        overlay_follow_main(&app, false);
                    }
                });
            }
            _ => {}
        }
        if let WindowEvent::Resized(_) = e {
            let now = win.is_minimized().unwrap_or(false);
            if minimized.swap(now, Ordering::Relaxed) != now {
                let _ = win.emit_to(win.label(), "window-minimized", now);
            }
        }
        if let WindowEvent::CloseRequested { api, .. } = e {
            let g = app.state::<Glance>();
            if !g.tray_available.load(Ordering::Relaxed) {
                quit(&app, "main window closed, and there is no tray icon to stay in");
                return;
            }
            if cfg!(all(windows, feature = "ai")) && !g.quitting.load(Ordering::Relaxed) {
                api.prevent_close();
                // being opened right now: that wins (never wait for the lock here, on the event-loop
                // thread, which its holder waits for)
                let Ok(_opening) = g.opening_main.try_lock() else { return };
                let _ = win.hide();
                let _ = win.emit_to(win.label(), "window-minimized", true);
                let _ = win.as_ref().hide();
                #[cfg(all(windows, feature = "ai"))]
                rest(&win, true);
                *lock(&g.main_closed) = Some(Instant::now());
            }
            if !lock(&g.settings).close_notice_shown {
                g.update(|s| s.close_notice_shown = true);
                tauri::async_runtime::spawn(async {
                    rfd::AsyncMessageDialog::new()
                        .set_level(rfd::MessageLevel::Info)
                        .set_title("Trinetra keeps monitoring")
                        .set_description(
                            "Trinetra is still monitoring your network from the tray (menu bar on macOS). \
                             Click its icon for Glance, or choose Quit Trinetra in its menu to stop.",
                        )
                        .set_buttons(rfd::MessageButtons::Ok)
                        .show()
                        .await;
                });
            }
        }
    });
}

/// Shows the main window, recreating it from the configuration when it was closed, then asks it
/// to show `section`.
/// Another launch of Trinetra was redirected here (single instance): bring the existing main
/// window forward, recreating it if it was closed to the tray. Built off the main thread, like
/// every Glance window.
pub fn reopen_main(app: &AppHandle) {
    // Still starting (Glance state may not exist yet): remember the request and let
    // mark_started serve it. SeqCst on both flags: each side stores one flag and then reads the
    // other, and only sequential consistency guarantees that at least one side sees the other's
    // store, so the request is never lost. Serving it twice is harmless (open_main is idempotent).
    if !STARTED.load(Ordering::SeqCst) {
        REOPEN_PENDING.store(true, Ordering::SeqCst);
        if !STARTED.load(Ordering::SeqCst) {
            return;
        }
    }
    off_main(app, |app| {
        if let Err(e) = open_main(app, None) {
            crate::trinetra_core_diag(&format!("reopening the main window failed: {e}"));
        }
    });
}

/// Startup is complete (call after the main window was created or, for a login start, removed).
/// Serves a launch that was redirected here while starting.
pub fn mark_started(app: &AppHandle) {
    STARTED.store(true, Ordering::SeqCst);
    if REOPEN_PENDING.swap(false, Ordering::SeqCst) {
        reopen_main(app);
    }
}

/// Startup finished: the Glance state exists and the main window was created or, for a login
/// start, removed.
static STARTED: AtomicBool = AtomicBool::new(false);
/// A launch was redirected to this process before startup finished.
static REOPEN_PENDING: AtomicBool = AtomicBool::new(false);

fn open_main(app: &AppHandle, section: Option<&str>) -> Result<(), String> {
    // one at a time: the check for an existing window and building one must not interleave
    // Callers must not be on the main thread (building or showing a window waits for it).
    let g = app.state::<Glance>();
    let _opening = lock(&g.opening_main);
    let section = section.map(str::to_string);
    if let Some(w) = app.get_webview_window("main") {
        if lock(&g.main_closed).take().is_some() {
            #[cfg(all(windows, feature = "ai"))]
            rest(&w, false);
            let _ = w.as_ref().show();
            let _ = app.emit_to("main", "window-minimized", false);
        }
        let _ = w.unminimize();
        w.show().map_err(|e| e.to_string())?;
        let _ = w.set_focus();
        if let Some(s) = section {
            app.emit_to("main", "navigate", s).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let config = main_config(app).ok_or("the main window configuration is missing")?;
    let pending = Mutex::new(section);
    let w = WebviewWindowBuilder::from_config(app, &config)
        .map_err(|e| e.to_string())?
        .on_page_load(move |w, payload| {
            if payload.event() != tauri::webview::PageLoadEvent::Finished {
                return;
            }
            let Some(s) = lock(&pending).take() else { return };
            // the page's listener is attached by a React effect shortly after load: send twice
            let app = w.app_handle().clone();
            std::thread::spawn(move || {
                for delay in [300, 1200] {
                    std::thread::sleep(Duration::from_millis(delay));
                    let _ = app.emit_to("main", "navigate", &s);
                }
            });
        })
        .build()
        .map_err(|e| e.to_string())?;
    crate::fit_to_work_area(&w);
    watch_main(&w);
    let _ = w.set_focus();
    Ok(())
}

/// `by` says where Quit was chosen, for the lifecycle log.
fn quit(app: &AppHandle, by: &str) {
    #[cfg(feature = "ai")]
    crate::quit_by(by);
    #[cfg(not(feature = "ai"))]
    let _ = by;
    let g = app.state::<Glance>();
    g.quitting.store(true, Ordering::Relaxed);
    g.flush();
    app.exit(0);
}

/// Registers `accelerator` (empty: none) in place of the current shortcut. On failure the
/// previous shortcut stays registered.
fn apply_hotkey(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    apply_shortcut(app, accelerator, Action::Flyout)
}

/// Registers the shortcut of `action`, replacing the previous one.
fn apply_shortcut(app: &AppHandle, accelerator: &str, action: Action) -> Result<(), String> {
    let next = settings::validate_hotkey(accelerator)?;
    let g = app.state::<Glance>();
    let slot = action.slot(&g);
    if let Some(n) = next
        && let Some(other) = [Action::Flyout, Action::Overlay, Action::Main].into_iter().find(|a| *a != action && lock(a.slot(&g)).active.is_some_and(|o| o.id() == n.id()))
    {
        return Err(format!("\"{}\" is already the {} shortcut.", accelerator.trim(), other.name()));
    }
    // register outside the lock: the plugin may wait for the main thread
    let old = lock(slot).active.take();
    let gs = app.global_shortcut();
    if let Some(old) = old {
        let _ = gs.unregister(old);
    }
    if let Some(shortcut) = next {
        if let Err(e) = gs.register(shortcut) {
            let msg = format!(
                "\"{}\" could not be registered; another application may already use it ({e}).",
                accelerator.trim()
            );
            lock(slot).error = Some(msg.clone());
            return Err(msg);
        }
        lock(slot).active = Some(shortcut);
    }
    lock(slot).error = None;
    Ok(())
}

// --------------------------------------------------------------------------------------------
// Commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlanceSettings {
    /// Shortcut that toggles the flyout ("" = none)
    pub hotkey: String,
    pub default_hotkey: &'static str,
    /// Whether `hotkey` is currently registered
    pub hotkey_active: bool,
    pub hotkey_error: Option<String>,
    pub tray_available: bool,
    /// Tray limitations or errors on this desktop
    pub tray_note: Option<String>,
    pub settings_error: Option<String>,
    pub widget: bool,
    pub hud: bool,
    pub overlay: bool,
    pub overlay_corner: String,
    pub overlay_monitor: Option<String>,
    pub overlay_offset: (i32, i32),
    pub overlay_hotkey: String,
    pub overlay_hotkey_active: bool,
    pub overlay_hotkey_error: Option<String>,
    pub default_overlay_hotkey: &'static str,
    pub overlay_hide_over_trinetra: bool,
    pub main_hotkey: String,
    pub main_hotkey_active: bool,
    pub main_hotkey_error: Option<String>,
    /// This build has the live widget and the gaming overlay
    pub live_windows: bool,
}

#[tauri::command(async)] // off the main thread: may lock the monitor or touch files
pub fn glance_settings(app: AppHandle) -> GlanceSettings {
    let g = app.state::<Glance>();
    let s = lock(&g.settings).clone();
    let hk = lock(&g.hotkey);
    // one guard each: temporaries in this struct expression live until its end, so locking the same
    // mutex twice inside it deadlocked this thread (and left the hotkey locks held)
    let ohk = lock(&g.overlay_hotkey);
    let mhk = lock(&g.main_hotkey);
    GlanceSettings {
        hotkey: s.hotkey,
        default_hotkey: settings::DEFAULT_HOTKEY,
        hotkey_active: hk.active.is_some(),
        hotkey_error: hk.error.clone(),
        tray_available: g.tray_available.load(Ordering::Relaxed),
        tray_note: lock(&g.tray_note).clone(),
        settings_error: lock(&g.settings_error).clone(),
        widget: is_open(&app, "widget"),
        hud: is_open(&app, "hud"),
        overlay: is_open(&app, "overlay"),
        overlay_corner: s.overlay_corner,
        overlay_monitor: s.overlay_monitor,
        overlay_offset: s.overlay_offset,
        overlay_hotkey: s.overlay_hotkey,
        overlay_hotkey_active: ohk.active.is_some(),
        overlay_hotkey_error: ohk.error.clone(),
        default_overlay_hotkey: settings::DEFAULT_OVERLAY_HOTKEY,
        overlay_hide_over_trinetra: s.overlay_hide_over_trinetra,
        main_hotkey: s.main_hotkey,
        main_hotkey_active: mhk.active.is_some(),
        main_hotkey_error: mhk.error.clone(),
        live_windows: cfg!(feature = "ai"),
    }
}

/// Sets the global shortcut that toggles the flyout ("" disables it).
#[tauri::command]
pub fn glance_set_hotkey(app: AppHandle, accelerator: String) -> Result<(), String> {
    apply_hotkey(&app, &accelerator)?;
    let g = app.state::<Glance>();
    g.update(|s| s.hotkey = accelerator.trim().to_string());
    g.flush();
    Ok(())
}

/// Sets the global shortcut that opens Trinetra on Now ("" disables it).
#[tauri::command]
pub async fn glance_set_main_hotkey(app: AppHandle, accelerator: String) -> Result<(), String> {
    apply_shortcut(&app, &accelerator, Action::Main)?;
    let g = app.state::<Glance>();
    g.update(|s| s.main_hotkey = accelerator.trim().to_string());
    g.flush();
    Ok(())
}

/// Shows the main window (recreated if it was closed) at `section` ("" for where it was).
// async: creating windows from a synchronous command deadlocks on Windows
#[tauri::command]
pub async fn glance_open_main(app: AppHandle, section: String) -> Result<(), String> {
    let section = match section.as_str() {
        "" => None,
        s if SECTIONS.contains(&s) => Some(s),
        s => return Err(format!("unknown section \"{s}\"")),
    };
    if let Some(f) = app.get_webview_window("flyout") {
        let _ = f.destroy();
    }
    open_main(&app, section)
}

#[tauri::command]
pub async fn glance_set_widget(app: AppHandle, pinned: bool) -> Result<(), String> {
    set_widget(&app, pinned)
}

#[tauri::command]
pub async fn glance_set_hud(app: AppHandle, visible: bool) -> Result<(), String> {
    set_hud(&app, visible)
}

#[tauri::command]
pub fn glance_quit(app: AppHandle) {
    quit(&app, "Quit button in the tray panel");
}

/// The flyout and widget pages report their content height; the window is resized to it
/// (logical pixels, bounded), keeping the edge nearest the taskbar or menu bar in place and the
/// window inside the work area of its monitor. Async: never runs on the main thread.
#[tauri::command]
pub async fn glance_fit(window: WebviewWindow, height: f64) -> Result<(), String> {
    if !matches!(window.label(), "flyout" | "widget") || !height.is_finite() {
        return Ok(());
    }
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    let size = window.outer_size().map_err(|e| e.to_string())?;
    let inner = window.inner_size().map_err(|e| e.to_string())?;
    let frame = i32::try_from(size.height.saturating_sub(inner.height)).unwrap_or(0);
    #[allow(clippy::cast_possible_truncation)]
    let wanted = (height.clamp(FIT_HEIGHT.0, FIT_HEIGHT.1) * scale).round() as i32;
    let current_inner = i32::try_from(inner.height).unwrap_or(0);
    if (wanted - current_inner).abs() <= 1 {
        return Ok(());
    }
    let current = place::Area {
        x: pos.x,
        y: pos.y,
        width: i32::try_from(size.width).unwrap_or(0),
        height: i32::try_from(size.height).unwrap_or(0),
    };
    let work = window.current_monitor().ok().flatten().map(|m| work_area(&m));
    window
        .set_size(tauri::PhysicalSize::new(inner.width, u32::try_from(wanted).unwrap_or(inner.height)))
        .map_err(|e| e.to_string())?;
    if let Some(work) = work {
        #[allow(clippy::cast_possible_truncation)]
        let margin = (f64::from(MARGIN) * scale).round() as i32;
        let (x, y) = place::refit(current, wanted + frame, work, margin);
        window.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Escape in the flyout (injected script) closes it.
#[tauri::command]
pub fn glance_dismiss(window: WebviewWindow) {
    if window.label() == "flyout" {
        let _ = window.destroy();
    }
}

/// Shows or hides the gaming overlay (AI builds).
#[tauri::command]
pub async fn live_set_overlay(app: AppHandle, visible: bool) -> Result<(), String> {
    if !cfg!(feature = "ai") {
        return Err("This build of Trinetra doesn't include live resource monitoring".into());
    }
    set_floating(&app, "overlay", visible)
}

/// Places the gaming overlay: anchor, display (by name; `None` = primary) and offset in logical
/// pixels. It is click-through, so it can't be dragged.
#[tauri::command]
pub async fn live_overlay_place(app: AppHandle, corner: String, monitor: Option<String>, offset_x: i32, offset_y: i32) -> Result<(), String> {
    if !CORNERS.contains(&corner.as_str()) {
        return Err(format!("unknown position \"{corner}\""));
    }
    if monitor.as_ref().is_some_and(|m| m.len() > 256) {
        return Err("display name too long".into());
    }
    let g = app.state::<Glance>();
    g.update(|s| {
        s.overlay_corner.clone_from(&corner);
        s.overlay_monitor.clone_from(&monitor);
        s.overlay_offset = (offset_x.clamp(-4000, 4000), offset_y.clamp(-4000, 4000));
    });
    g.flush();
    place_overlay(&app);
    Ok(())
}

/// The overlay's shortcut (`""` disables it) and whether it hides while Trinetra is in front.
#[tauri::command]
pub async fn live_overlay_options(app: AppHandle, hotkey: Option<String>, hide_over_trinetra: Option<bool>) -> Result<(), String> {
    if !cfg!(feature = "ai") {
        return Err("This build of Trinetra doesn't include the gaming overlay".into());
    }
    let g = app.state::<Glance>();
    if let Some(h) = hotkey {
        apply_shortcut(&app, &h, Action::Overlay)?;
        g.update(|s| s.overlay_hotkey = h.trim().to_string());
    }
    if let Some(v) = hide_over_trinetra {
        g.update(|s| s.overlay_hide_over_trinetra = v);
    }
    g.flush();
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub name: String,
    pub primary: bool,
    /// Logical size
    pub width: u32,
    pub height: u32,
}

/// Connected displays, for choosing where the overlay goes.
#[tauri::command(async)]
pub fn live_monitors(app: AppHandle) -> Vec<MonitorInfo> {
    let primary = app.primary_monitor().ok().flatten().and_then(|m| m.name().cloned());
    app.available_monitors()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|m| {
            let name = m.name()?.clone();
            let l = m.size().to_logical::<u32>(m.scale_factor());
            Some(MonitorInfo { primary: primary.as_ref() == Some(&name), name, width: l.width, height: l.height })
        })
        .collect()
}

/// The live widget and the overlay report their content size; the window follows it (logical
/// pixels, bounded). The overlay keeps its corner; the widget keeps its top-left.
#[tauri::command]
pub async fn live_fit(window: WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    let label = window.label().to_owned();
    if !matches!(label.as_str(), "widget" | "overlay") || !width.is_finite() || !height.is_finite() {
        return Ok(());
    }
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let ((w0, h0), (w1, h1)) = LIVE_FIT;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (w, h) = ((width.clamp(w0, w1) * scale).round() as u32, (height.clamp(h0, h1) * scale).round() as u32);
    let inner = window.inner_size().map_err(|e| e.to_string())?;
    if inner.width.abs_diff(w) <= 1 && inner.height.abs_diff(h) <= 1 {
        return Ok(());
    }
    window.set_size(tauri::PhysicalSize::new(w, h)).map_err(|e| e.to_string())?;
    if label == "overlay" {
        place_overlay(window.app_handle());
    }
    Ok(())
}
