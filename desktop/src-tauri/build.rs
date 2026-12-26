/// A release build with in-app updates but without a usable key, feed or channel would strand its
/// users on that version, so it doesn't build. `TAURI_CONFIG` holds the merged `--config` files.
fn require_update_configuration() {
    println!("cargo:rerun-if-env-changed=TAURI_CONFIG");
    let config: serde_json::Value = std::env::var("TAURI_CONFIG").ok().and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default();
    let updater = &config["plugins"]["updater"];
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().trim().to_owned();
    let test = std::env::var_os("CARGO_FEATURE_UPDATE_TEST").is_some();
    let feed = if test { "http://127.0.0.1:" } else { "https://" };
    let missing = if text(&updater["pubkey"]).is_empty() {
        "the public signing key (plugins.updater.pubkey)"
    } else if !text(&updater["endpoints"][0]).starts_with(feed) {
        "an HTTPS feed address (plugins.updater.endpoints)"
    } else if !["stable", "preview"].contains(&text(&updater["channel"]).as_str()) {
        "the release channel (plugins.updater.channel)"
    } else if updater["requireSignedVersion"] != true {
        "requireSignedVersion"
    } else if !test
        && ["dangerousInsecureTransportProtocol", "dangerousAcceptInvalidCerts", "dangerousAcceptInvalidHostnames"].iter().any(|k| updater[k] == true)
    {
        "secure connections (a plugins.updater.dangerous... setting is on)"
    } else {
        return;
    };
    println!("cargo::error=release build with in-app updates, but without {missing}. See docs/AUTO-UPDATE.md, \"Release builds\".");
    std::process::exit(1);
}

fn main() {
    // Npcap's DLLs live in System32\Npcap unless it was installed in WinPcap-compatible mode.
    // Delay-loading them lets the app start (and explain what's missing) when Npcap isn't on
    // the default DLL search path or isn't installed at all; main() adds Npcap's folder first.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:wpcap.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    if std::env::var_os("CARGO_FEATURE_UPDATER").is_some() && std::env::var("PROFILE").as_deref() == Ok("release") {
        require_update_configuration();
    }
    tauri_build::build();
}
