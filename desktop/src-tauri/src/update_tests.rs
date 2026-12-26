//! The whole update path up to starting the installer, against a server on this computer.
//! `tests/update/signatures.json`: a throwaway key's public half and signatures of `PACKAGE`.

use super::*;
use std::io::{Read as _, Write as _};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

const PACKAGE: &[u8] = b"pretend installer 9.0.0";

fn fixture(name: &str) -> String {
    let all: serde_json::Value = serde_json::from_str(include_str!("../tests/update/signatures.json")).unwrap();
    all[name].as_str().unwrap().to_owned()
}

/// Serves `routes` (path, status, body) until the test process ends; returns its address.
fn serve(routes: impl FnOnce(&str) -> Vec<(&'static str, u16, Vec<u8>)>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = routes(&base);
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = request.split(' ').nth(1).unwrap_or_default();
            let (status, body) = routes.iter().find(|r| r.0 == path).map_or((404, &[][..]), |r| (r.1, &r.2[..]));
            let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(body);
        }
    });
    base
}

fn manifest(version: &str, url: &str, signature: &str) -> Vec<u8> {
    let entry = serde_json::json!({ "url": url, "signature": fixture(signature) });
    let platforms: serde_json::Map<_, _> =
        ["windows-x86_64", "linux-x86_64", "darwin-x86_64", "darwin-aarch64"].into_iter().map(|t| (t.to_owned(), entry.clone())).collect();
    serde_json::to_vec(&serde_json::json!({ "version": version, "channel": "preview", "notes": "Fixes", "platforms": platforms })).unwrap()
}

fn app(feed: Option<&str>, key: &str) -> tauri::App<MockRuntime> {
    let mut context = mock_context(noop_assets());
    context.config_mut().version = Some("2.0.0".into());
    context.package_info_mut().version = "2.0.0".parse().unwrap();
    if let Some(feed) = feed {
        let config = serde_json::json!({ "pubkey": key, "endpoints": [feed], "requireSignedVersion": true, "channel": "preview" });
        context.config_mut().plugins.0.insert("updater".into(), config);
    }
    let app = mock_builder().build(context).unwrap();
    setup(app.handle()).unwrap();
    app
}

/// Announces `version` with `signature`, serves `package`, then checks and downloads.
fn run(version: &str, signature: &str, package: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let base = serve(|base| vec![("/latest.json", 200, manifest(version, &format!("{base}/pkg"), signature)), ("/pkg", 200, package.to_vec())]);
    let app = app(Some(&format!("{base}/latest.json")), &fixture("pubkey"));
    tauri::async_runtime::block_on(async {
        match find(app.handle(), |_| {}).await? {
            Some(u) => fetch(&u, |_, _| true).await.map(Some),
            None => Ok(None),
        }
    })
}

fn fetch_url(url: &str, max: usize, go_on: bool) -> Result<Vec<u8>, String> {
    tauri::async_runtime::block_on(get(url.parse().unwrap(), max, FEED_TIMEOUT, |_, _| go_on))
}

#[test]
fn newer_signed_release_is_downloaded_and_verified() {
    assert_eq!(run("9.0.0", "v9", PACKAGE).unwrap().as_deref(), Some(PACKAGE));
}

#[test]
fn same_or_older_release_is_not_an_update() {
    assert_eq!(run("2.0.0", "v9", PACKAGE), Ok(None));
    assert_eq!(run("1.0.0", "v1", PACKAGE), Ok(None));
}

#[test]
fn packages_that_are_not_genuine_are_discarded() {
    for (what, signature, package) in [
        ("changed bytes", "v9", &b"pretend installer 9.0.1"[..]),
        ("another key", "otherKey", PACKAGE),
        ("an old release announced as new", "v1", PACKAGE),
        ("no version in the signature", "unversioned", PACKAGE),
    ] {
        let e = run("9.0.0", signature, package).expect_err(what);
        assert!(e.contains("not a genuine Trinetra 9.0.0"), "{what}: {e}");
    }
}

#[test]
fn package_on_another_site_is_refused() {
    let base = serve(|_| vec![("/latest.json", 200, manifest("9.0.0", "https://example.com/pkg", "v9"))]);
    let app = app(Some(&format!("{base}/latest.json")), &fixture("pubkey"));
    let e = tauri::async_runtime::block_on(find(app.handle(), |_| {})).err().unwrap();
    assert!(e.contains("another site"), "{e}");
}

#[test]
fn feed_of_the_other_channel_is_refused() {
    for other in ["stable", ""] {
        let body = String::from_utf8(manifest("9.0.0", "https://example.com/pkg", "v9")).unwrap().replace("\"preview\"", &format!("\"{other}\""));
        let base = serve(|_| vec![("/latest.json", 200, body.into_bytes())]);
        let app = app(Some(&format!("{base}/latest.json")), &fixture("pubkey"));
        let e = tauri::async_runtime::block_on(find(app.handle(), |_| {})).err().unwrap();
        assert!(e.contains("another release channel"), "{e}");
    }
}

#[test]
fn unsaved_data_prevents_installation() {
    let mut ran = false;
    let e = install(|| Err("the end of the recording can't be written: disk full".into()), || { ran = true; Ok(()) }).unwrap_err();
    assert!(!ran && e.contains("recording") && e.contains("Nothing was installed"), "{e}");
    install(|| Ok(()), || { ran = true; Ok(()) }).unwrap();
    assert!(ran);
}

#[test]
fn automatic_checks_need_consent_and_a_day() {
    const DAY: i64 = AUTO_EVERY_SECS;
    let s = |auto_check, last_check_unix| Settings { auto_check, last_check_unix };
    assert!(!s(None, 0).auto_due(10 * DAY), "never asked");
    assert!(!s(Some(false), 0).auto_due(10 * DAY), "declined");
    assert!(s(Some(true), 0).auto_due(10 * DAY));
    assert!(!s(Some(true), 9 * DAY + 1).auto_due(10 * DAY), "checked within a day");
    assert!(s(Some(true), 11 * DAY).auto_due(10 * DAY), "clock set back");
}

#[test]
fn missing_or_damaged_settings_mean_no_consent() {
    let file = std::env::temp_dir().join(format!("trinetra-update-settings-{}.json", std::process::id()));
    assert_eq!(Settings::load(&file), Settings::default());
    Settings { auto_check: Some(true), last_check_unix: 5 }.save(&file).unwrap();
    assert_eq!(Settings::load(&file), Settings { auto_check: Some(true), last_check_unix: 5 });
    std::fs::write(&file, b"{\"autoCheck\": tr").unwrap();
    assert_eq!(Settings::load(&file).auto_check, None);
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn unreadable_feed_is_an_error_not_up_to_date() {
    let base = serve(|_| vec![("/latest.json", 200, b"<html>".to_vec())]);
    let app = app(Some(&format!("{base}/latest.json")), &fixture("pubkey"));
    assert!(tauri::async_runtime::block_on(find(app.handle(), |_| {})).is_err());
}

#[test]
fn requests_are_bounded_and_cancellable() {
    let base = serve(|_| vec![("/big", 200, vec![0; 5000]), ("/error", 500, vec![])]);
    assert_eq!(fetch_url(&format!("{base}/big"), 5000, true).unwrap().len(), 5000);
    assert!(fetch_url(&format!("{base}/big"), 4999, true).unwrap_err().contains("refused"));
    assert_eq!(fetch_url(&format!("{base}/big"), 5000, false).unwrap_err(), "cancelled");
    assert!(fetch_url(&format!("{base}/missing"), 10, true).unwrap_err().contains("404"));
    assert!(fetch_url(&format!("{base}/error"), 10, true).unwrap_err().contains("500"));
}

#[test]
fn only_secure_addresses() {
    assert!(secure(&"https://github.com/x".parse().unwrap()));
    assert!(!secure(&"http://github.com/x".parse().unwrap()));
    assert!(!secure(&"file:///c:/x".parse().unwrap()));
    assert!(fetch_url("http://example.com/", 10, true).unwrap_err().contains("HTTPS"));
}

#[test]
fn build_without_key_or_feed_starts_and_says_why() {
    for app in [app(None, ""), app(Some("https://example.com/latest.json"), " ")] {
        assert!(unavailable(app.handle()).unwrap().contains("no update key"));
        assert_eq!(status(app.handle()).phase, Phase::Idle);
    }
}

#[cfg(windows)]
#[test]
fn portable_copy_is_not_replaceable() {
    let dir = std::env::temp_dir().join(format!("trinetra-update-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("trinetra.exe");
    assert!(not_replaceable(&exe, None).unwrap().contains("portable"));
    std::fs::write(dir.join("uninstall.exe"), b"").unwrap();
    assert_eq!(not_replaceable(&exe, None), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn status_is_flat_for_the_interface() {
    let s = Status { current: "2.0.0".into(), source: None, channel: None, auto_check: None, unavailable: None, error: None, phase: Phase::Downloading { version: "9.0.0".into(), received: 1, total: None } };
    let v = serde_json::to_value(s).unwrap();
    assert_eq!((&v["phase"], &v["received"], &v["total"]), (&"downloading".into(), &1.into(), &serde_json::Value::Null));
}

#[cfg(unix)]
#[test]
fn an_appimage_is_replaced_whole_or_not_at_all() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::env::temp_dir().join(format!("trinetra-appimage-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("Trinetra.AppImage");
    std::fs::write(&app, b"\x7fELF old").unwrap();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();

    replace_appimage(&app, b"not a program").unwrap_err();
    assert_eq!(std::fs::read(&app).unwrap(), b"\x7fELF old");
    // left behind by an update that was interrupted while writing
    std::fs::write(dir.join("Trinetra.AppImage.update"), b"\x7fELF hal").unwrap();
    replace_appimage(&app, b"\x7fELF new").unwrap();
    assert_eq!(std::fs::read(&app).unwrap(), b"\x7fELF new");
    assert_eq!(std::fs::metadata(&app).unwrap().permissions().mode() & 0o777, 0o755, "still a program");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing left behind");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Both official feeds over the internet, with this system's certificates. Before the first
/// release they don't exist; any answer from the server shows that the connection works.
#[test]
#[ignore = "contacts github.com"]
fn live_official_feeds_are_reachable_over_https() {
    for config in [include_str!("../tauri.release.stable.conf.json"), include_str!("../tauri.release.preview.conf.json")] {
        let config: serde_json::Value = serde_json::from_str(config).unwrap();
        let url: Url = config["plugins"]["updater"]["endpoints"][0].as_str().unwrap().parse().unwrap();
        let got = tauri::async_runtime::block_on(get(url.clone(), MAX_FEED_BYTES, FEED_TIMEOUT, |_, _| true));
        println!("{url}: {:?}", got.as_ref().map(Vec::len));
        assert!(got.as_ref().map_or_else(|e| e.contains("(404)"), |_| true), "{got:?}");
    }
}
