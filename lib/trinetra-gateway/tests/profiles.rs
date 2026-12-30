//! Client configuration in temporary folders. The real home folder is never used.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

use trinetra_gateway::profiles::{Restored, apply, clients, instructions, preview, restore};

const KEY: &str = "0123456789abcdef-KEYMARK";

struct Home(PathBuf);

impl Home {
    fn new(name: &str, config: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("trinetra-gateway-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".continue")).unwrap();
        let home = Self(dir);
        home.write(config);
        home
    }
    fn file(&self) -> PathBuf {
        self.0.join(".continue/config.yaml")
    }
    fn read(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }
    fn write(&self, text: &str) {
        fs::write(self.file(), text).unwrap();
    }
    fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }
    fn connect(&self, url: &str) {
        let c = preview("continue", &self.0, url).unwrap();
        apply("continue", &self.0, url, &c.before_hash, &self.backups()).unwrap();
    }
    fn connected(&self) -> Option<bool> {
        clients(&self.0)[0].connected
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/k/{KEY}/ollama")
}

const CONFIG: &str = "name: Local Config   # keep\nschema: v1\nmodels:\n  - name: Local\n    provider: ollama # here\n    model: qwen:latest\n    systemMessage: |\n      provider: ollama\n      apiBase: not a setting\n  - provider: \"ollama\"\n    name: Second\n    model: other\n    apiBase:   'http://localhost:11434/'   # mine\n    requestOptions:\n      headers:\n        Authorization: Bearer HEADERMARK\n  - name: Cloud\n    provider: openai\n    model: gpt\n    apiKey: sk-APIKEYMARK\n  - name: Lan\n    provider: ollama\n    model: far\n    apiBase: http://user:PWMARK@far.example:11434\nrules:\n  - provider: ollama\n";

#[test]
fn edits_only_the_needed_lines_and_restores_exactly() {
    for (name, config) in [("lf", CONFIG.to_owned()), ("crlf", CONFIG.replace('\n', "\r\n"))] {
        let home = Home::new(name, &config);
        assert_eq!(home.connected(), Some(false));
        let change = preview("continue", &home.0, &url(4100)).unwrap();
        assert_eq!(home.read(), config, "a preview writes nothing");
        for secret in ["KEYMARK", "HEADERMARK", "APIKEYMARK", "PWMARK"] {
            assert!(!format!("{change:?}").contains(secret), "{secret} in {change:?}");
        }
        assert!(change.diff.contains("+    apiBase: http://127.0.0.1:4100/k/****/ollama/"), "{}", change.diff);
        assert!(change.diff.starts_with("@@ -3,6 +3,7 @@\n"), "{}", change.diff);

        let done = apply("continue", &home.0, &url(4100), &change.before_hash, &home.backups()).unwrap();
        assert_eq!(fs::read_to_string(done.backup.unwrap()).unwrap(), config);
        let nl = if name == "crlf" { "\r\n" } else { "\n" };
        let expected = config
            .replace(&format!("# here{nl}"), &format!("# here{nl}    apiBase: {}/{nl}", url(4100)))
            .replace("'http://localhost:11434/'", &format!("{}/", url(4100)));
        assert_eq!(home.read(), expected);
        assert_eq!(home.connected(), Some(true));

        let again = preview("continue", &home.0, &url(4100)).unwrap();
        assert!(again.diff.is_empty());
        assert_eq!(restore("continue", &home.0, &home.backups()).unwrap(), Restored::Exact);
        assert_eq!(home.read(), config);
        assert!(restore("continue", &home.0, &home.backups()).is_err(), "undone once only");
    }
}

#[test]
fn a_file_edited_later_keeps_those_edits() {
    let home = Home::new("later", CONFIG);
    home.connect(&url(4100));
    let edited = home.read().replace("name: Local Config", "name: Renamed") + "added: true\n";
    home.write(&edited);
    assert_eq!(restore("continue", &home.0, &home.backups()).unwrap(), Restored::LinesOnly);
    let expected = CONFIG.replace("name: Local Config", "name: Renamed").replace("'http://localhost:11434/'", "http://localhost:11434/") + "added: true\n";
    assert_eq!(home.read(), expected);
}

#[test]
fn connecting_again_still_restores_the_first_original() {
    let home = Home::new("again", CONFIG);
    home.connect(&url(4100));
    home.connect(&url(4200));
    assert!(home.read().contains(":4200/") && !home.read().contains(":4100/"));
    assert_eq!(restore("continue", &home.0, &home.backups()).unwrap(), Restored::Exact);
    assert_eq!(home.read(), CONFIG);

    home.connect(&url(4100));
    home.write(&(home.read() + "x: 1\n"));
    home.connect(&url(4200));
    assert_eq!(restore("continue", &home.0, &home.backups()).unwrap(), Restored::LinesOnly);
    assert_eq!(home.read(), CONFIG.replace("'http://localhost:11434/'", "http://localhost:11434/") + "x: 1\n");
}

#[test]
fn refuses_a_changed_file_and_foreign_addresses() {
    let home = Home::new("refuse", CONFIG);
    let change = preview("continue", &home.0, &url(4100)).unwrap();
    home.write(&CONFIG.replace("schema: v1", "schema: v2"));
    let e = apply("continue", &home.0, &url(4100), &change.before_hash, &home.backups()).unwrap_err();
    assert!(e.contains("changed since the preview") && !e.contains("KEYMARK"));
    assert!(!home.backups().exists());
    for bad in ["http://evil.example/k/abc/ollama", "http://127.0.0.1:1/k/a/b\n  x: y", "http://127.0.0.1:99999/k/a/b", "http://127.0.0.1:1/k/a"] {
        assert!(preview("continue", &home.0, bad).is_err(), "{bad}");
    }
    assert!(preview("codex", &home.0, &url(1)).is_err());
    assert!(preview("claude-code", &home.0, &url(1)).is_err());
}

#[test]
fn unusual_layouts() {
    // list at column 0, a dash on its own line, no line end at the end of the file
    let config = "models:\n- name: A\n  model: a\n  provider: ollama\n-\n  model: b\n  provider: ollama";
    let home = Home::new("layout", config);
    home.connect(&url(4100));
    let u = url(4100);
    assert_eq!(
        home.read(),
        format!("models:\n- name: A\n  model: a\n  provider: ollama\n  apiBase: {u}/\n-\n  model: b\n  provider: ollama\n  apiBase: {u}/")
    );
    assert_eq!(restore("continue", &home.0, &home.backups()).unwrap(), Restored::Exact);
    assert_eq!(home.read(), config);

    for bad in ["models: [{provider: ollama}]\n", "models:\n  - {provider: ollama}\n", "models:\n  - *shared\n", "models:\n  - name: x\n    provider: openai\n", "name: x\n"] {
        home.write(bad);
        assert!(preview("continue", &home.0, &url(1)).is_err(), "{bad}");
        assert!(!clients(&home.0)[0].can_connect);
    }
}

#[test]
fn clients_and_instructions() {
    let home = Home::new("list", CONFIG);
    fs::create_dir_all(home.0.join(".codex")).unwrap();
    let list = clients(&home.0);
    let codex = list.iter().find(|c| c.id == "codex").unwrap();
    assert!(codex.installed == Some(true) && !codex.can_connect);
    assert_eq!(list.iter().find(|c| c.id == "claude-code").unwrap().installed, Some(false));
    let all = instructions("http://127.0.0.1:4100/k/abc/", Some("ollama"), Some("openai"), None);
    assert!(all.iter().any(|i| i.setting == "OPENAI_BASE_URL" && i.value == "http://127.0.0.1:4100/k/abc/openai/v1"));
    assert!(all.iter().any(|i| i.setting == "OLLAMA_HOST" && i.value == "http://127.0.0.1:4100/k/abc/ollama"));
}

#[cfg(unix)]
#[test]
fn backups_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new("private", CONFIG);
    home.connect(&url(4100));
    for f in fs::read_dir(home.backups()).unwrap() {
        assert_eq!(f.unwrap().metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}
