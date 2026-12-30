//! Pointing client applications at the gateway, and back.
//!
//! Only Continue is changed automatically. The edit touches the `apiBase` lines of its Ollama
//! models and nothing else, so comments, order, line endings and unrelated settings survive byte
//! for byte. Nothing is written without a preview, and a backup is written first. Text returned
//! for display never contains a key.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::hex;

/// The only client whose configuration this module changes.
pub const CONTINUE: &str = "continue";

/// Largest configuration file or record read.
const MAX_FILE: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub id: String,
    pub name: String,
    /// its configuration folder or file exists; `None` where there is nothing to look for
    pub installed: Option<bool>,
    pub config_path: Option<PathBuf>,
    /// its configuration points at a Trinetra gateway (of whatever port and key)
    pub connected: Option<bool>,
    /// `preview` and `apply` support it
    pub can_connect: bool,
    pub note: String,
}

/// A proposed change. Safe to show: secrets are masked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: PathBuf,
    /// unified diff; empty if nothing would change
    pub diff: String,
    pub warnings: Vec<String>,
    /// SHA-256 of the file the preview was made from: pass it to `apply`
    pub before_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub path: PathBuf,
    /// `None` if there was nothing to change
    pub backup: Option<PathBuf>,
    pub after_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Restored {
    /// the file is byte for byte what it was before
    Exact,
    /// the file had been edited since: only the gateway's own lines were reverted
    LinesOnly,
}

/// A way to configure a client by hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instruction {
    pub client: String,
    pub setting: String,
    pub value: String,
    pub note: String,
}

#[must_use]
pub fn clients(home: &Path) -> Vec<ClientInfo> {
    let path = continue_path(home);
    let (connected, can_connect, note) = match read(&path) {
        Ok(text) => match models(&text) {
            Ok(found) => {
                let ollama: Vec<_> = found.iter().filter(|m| m.is_ollama()).collect();
                (
                    Some(ollama.iter().any(|m| m.base.as_ref().is_some_and(|b| is_gateway(&b.value)))),
                    !ollama.is_empty(),
                    if ollama.is_empty() { "No Ollama model is configured." } else { "Changes the apiBase of its Ollama models only." }.to_owned(),
                )
            }
            Err(e) => (None, false, e),
        },
        Err(_) if !path.exists() => (None, false, "No config.yaml was found.".to_owned()),
        Err(e) => (None, false, e),
    };
    let native = |id: &str, name: &str, dir: &str, file: &str, note: &str| ClientInfo {
        id: id.into(),
        name: name.into(),
        installed: Some(home.join(dir).is_dir()),
        config_path: Some(home.join(dir).join(file)),
        connected: None,
        can_connect: false,
        note: note.into(),
    };
    vec![
        ClientInfo {
            id: CONTINUE.into(),
            name: "Continue".into(),
            installed: Some(home.join(".continue").is_dir()),
            config_path: Some(path),
            connected,
            can_connect,
            note,
        },
        native("codex", "Codex CLI", ".codex", "config.toml", "Not offered: its own session records already give exact counts."),
        native(
            "claude-code",
            "Claude Code",
            ".claude",
            "settings.json",
            "Not offered: its own session records already give exact counts, and another base URL can affect a subscription login.",
        ),
        ClientInfo {
            id: "manual".into(),
            name: "Aider, OpenAI SDKs, Ollama CLI and others".into(),
            installed: None,
            config_path: None,
            connected: None,
            can_connect: false,
            note: "Set the base URL by hand, for one program at a time.".into(),
        },
    ]
}

/// Settings for clients configured by hand. `root` is `http://127.0.0.1:PORT/k/KEY`, `ollama`,
/// `openai` and `anthropic` are upstream ids where one exists. The values contain the key.
#[must_use]
pub fn instructions(root: &str, ollama: Option<&str>, openai: Option<&str>, anthropic: Option<&str>) -> Vec<Instruction> {
    let root = root.trim_end_matches('/');
    let item = |client: &str, setting: &str, value: String, note: &str| Instruction {
        client: client.into(),
        setting: setting.into(),
        value,
        note: note.into(),
    };
    let mut out = Vec::new();
    if let Some(id) = openai {
        out.push(item("OpenAI SDKs", "OPENAI_BASE_URL", format!("{root}/{id}/v1"), "Your API key stays where it is and is passed on unchanged."));
        out.push(item("Aider with OpenAI", "OPENAI_API_BASE", format!("{root}/{id}/v1"), ""));
    }
    if let Some(id) = anthropic {
        out.push(item("Anthropic SDKs", "ANTHROPIC_BASE_URL", format!("{root}/{id}"), "Not for Claude Code: its own records are exact."));
    }
    if let Some(id) = ollama {
        out.push(item("OpenAI SDKs with Ollama", "OPENAI_BASE_URL", format!("{root}/{id}/v1"), ""));
        out.push(item("Aider with Ollama", "OLLAMA_API_BASE", format!("{root}/{id}"), ""));
        out.push(item(
            "Ollama CLI",
            "OLLAMA_HOST",
            format!("{root}/{id}"),
            "Only in the terminal that runs the client. Never as a permanent setting: the Ollama server reads the same variable as its own listen address.",
        ));
    }
    out
}

/// What `apply` would change. `base_url` is `http://127.0.0.1:PORT/k/KEY/UPSTREAM`.
///
/// # Errors
/// Unsupported client, unreadable file or a layout that can't be edited safely.
pub fn preview(client: &str, home: &Path, base_url: &str) -> Result<Change, String> {
    let path = supported(client, home)?;
    let text = read(&path)?;
    let plan = plan(&text, &checked_url(base_url)?)?;
    let mut warnings = plan.warnings;
    if plan.edits.is_empty() {
        warnings.push("Nothing to change.".into());
    } else {
        warnings.push("The file will contain the gateway's client key. If the gateway is off, these models stop answering until you restore the file.".into());
    }
    Ok(Change { path, diff: diff(&text, &plan.edits), warnings, before_hash: hash(text.as_bytes()) })
}

/// Makes the previewed change. The backup is written before the file is touched.
///
/// # Errors
/// The file changed since the preview, or can't be read, backed up or written. The file is then
/// as it was.
pub fn apply(client: &str, home: &Path, base_url: &str, before_hash: &str, backup_dir: &Path) -> Result<Applied, String> {
    let path = supported(client, home)?;
    let text = read(&path)?;
    let before = hash(text.as_bytes());
    if before != before_hash {
        return Err("The file changed since the preview. Preview the change again.".into());
    }
    let edits = plan(&text, &checked_url(base_url)?)?.edits;
    if edits.is_empty() {
        return Ok(Applied { path, backup: None, after_hash: before });
    }
    let after = edited(&text, &edits);
    let after_hash = hash(after.as_bytes());

    // connecting again with another port or key: what to go back to is still the first original
    let earlier = latest_record(backup_dir, client, &path);
    let untouched = earlier.as_ref().is_some_and(|(_, r)| r.after_hash == before);
    let mut olds: VecDeque<Original> = earlier.as_ref().map_or_default(|(_, r)| r.originals.clone().into());
    let mut originals = Vec::new();
    for e in &edits {
        let old = if e.old.as_deref().is_some_and(is_gateway) {
            take(&mut olds, &e.model).and_then(|o| o.api_base)
        } else {
            e.old.clone()
        };
        originals.push(Original { model: e.model.clone(), api_base: old });
    }
    // models of the earlier change that this one leaves alone
    if untouched {
        originals.extend(olds);
    }
    let already_ours = edits.iter().any(|e| e.old.as_deref().is_some_and(is_gateway));

    private_dir(backup_dir)?;
    let stem = format!("{client}-{}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let backup = backup_dir.join(format!("{stem}.bak"));
    write_new(&backup, text.as_bytes())?;
    let record = Record {
        client: client.into(),
        path: path.clone(),
        after_hash: after_hash.clone(),
        // the file to go back to, unless the only copy at hand already pointed at a gateway
        original: match &earlier {
            Some((_, r)) if untouched => r.original.clone(),
            _ if already_ours => None,
            _ => Some(format!("{stem}.bak")),
        },
        originals,
    };
    let json = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
    let record_path = backup_dir.join(format!("{stem}.json"));
    write_new(&record_path, &json)?;
    if let Err(e) = replace(&path, &before, after.as_bytes()) {
        let _ = fs::remove_file(&record_path);
        let _ = fs::remove_file(&backup);
        return Err(e);
    }
    if let Some((old, _)) = earlier {
        let _ = fs::rename(&old, old.with_extension("superseded"));
    }
    Ok(Applied { path, backup: Some(backup), after_hash })
}

/// Undoes `apply`: exactly, or, if the file was edited since, only the gateway's own lines.
///
/// # Errors
/// No recorded change, or the file can't be read or written.
pub fn restore(client: &str, home: &Path, backup_dir: &Path) -> Result<Restored, String> {
    let path = supported(client, home)?;
    let (record_path, record) = latest_record(backup_dir, client, &path).ok_or("There is no recorded change to undo.")?;
    let text = read(&path)?;
    let current = hash(text.as_bytes());
    let mut how = Restored::LinesOnly;
    let mut restored = None;
    if current == record.after_hash
        && let Some(name) = record.original.as_deref().filter(|n| Path::new(n).file_name().is_some_and(|f| f == *n))
        && let Ok(original) = read(&backup_dir.join(name))
    {
        how = Restored::Exact;
        restored = Some(original);
    }
    let restored = match restored {
        Some(r) => r,
        None => reverted(&text, record.originals)?,
    };
    replace(&path, &current, restored.as_bytes())?;
    let _ = fs::rename(&record_path, record_path.with_extension("restored"));
    // the original is back in place: copies of it, which can hold keys, have no more use
    if matches!(how, Restored::Exact)
        && let Ok(list) = fs::read_dir(backup_dir)
    {
        let ours = |n: &str| n.strip_prefix(client).and_then(|r| r.strip_prefix('-')?.strip_suffix(".bak")).is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit()));
        for f in list.flatten().filter(|f| f.file_name().to_str().is_some_and(ours)) {
            let _ = fs::remove_file(f.path());
        }
    }
    Ok(how)
}

// ───────────────────────────────────────────────── records and files

/// What a model's `apiBase` was.
#[derive(Clone, Serialize, Deserialize)]
struct Original {
    /// the model entry's `name` and `model`, to find it again after other edits
    model: String,
    api_base: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    client: String,
    path: PathBuf,
    after_hash: String,
    /// file name of the backup that `restore` may put back
    original: Option<String>,
    originals: Vec<Original>,
}

fn take(olds: &mut VecDeque<Original>, model: &str) -> Option<Original> {
    let at = olds.iter().position(|o| o.model == model)?;
    olds.remove(at)
}

fn latest_record(dir: &Path, client: &str, path: &Path) -> Option<(PathBuf, Record)> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(client)))
        .collect();
    found.sort();
    found.into_iter().rev().find_map(|p| {
        let record: Record = serde_json::from_str(&read(&p).ok()?).ok()?;
        (record.client == client && record.path == path).then_some((p, record))
    })
}

fn continue_path(home: &Path) -> PathBuf {
    let path = home.join(".continue").join("config.yaml");
    // the file itself, so that a link to it stays a link; not canonicalize where it is a plain
    // file, which would show Windows paths as \\?\C:\…
    match fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(&path).unwrap_or(path),
        _ => path,
    }
}

fn supported(client: &str, home: &Path) -> Result<PathBuf, String> {
    if client == CONTINUE { Ok(continue_path(home)) } else { Err("This client's configuration isn't changed automatically.".into()) }
}

fn read(path: &Path) -> Result<String, String> {
    // messages name the kind of failure only
    let size = fs::metadata(path).map_err(|e| format!("The file can't be read: {}", e.kind()))?.len();
    if size > MAX_FILE {
        return Err("The file is too large.".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("The file can't be read: {}", e.kind()))?;
    String::from_utf8(bytes).map_err(|_| "The file isn't UTF-8 text.".into())
}

fn hash(bytes: &[u8]) -> String {
    hex(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref())
}

fn private_dir(dir: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).map_err(|e| format!("The backup folder can't be created: {}", e.kind()))
}

/// Creates a file only its owner can read (on Windows: with the rights of its folder).
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(path).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    written.map_err(|e| format!("A file can't be written: {}", e.kind()))
}

/// Replaces the file in one step, if it still is what was read.
fn replace(path: &Path, expected: &str, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!("trinetra-{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    write_new(&temporary, bytes)?;
    let result = (|| {
        let meta = fs::metadata(path).map_err(|e| format!("The file can't be read: {}", e.kind()))?;
        fs::set_permissions(&temporary, meta.permissions()).map_err(|e| format!("A file can't be written: {}", e.kind()))?;
        if hash(read(path)?.as_bytes()) != expected {
            return Err("The file changed in the meantime. Nothing was written.".to_owned());
        }
        fs::rename(&temporary, path).map_err(|e| format!("The file can't be replaced: {}", e.kind()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

// ───────────────────────────────────────────────── Continue's YAML, by lines

/// `http://127.0.0.1:PORT/k/KEY/UPSTREAM/`. Nothing else may be written into the file.
fn checked_url(url: &str) -> Result<String, String> {
    let url = format!("{}/", url.trim_end_matches('/'));
    if is_gateway(&url) { Ok(url) } else { Err("This isn't a gateway address.".into()) }
}

fn is_gateway(url: &str) -> bool {
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    (|| {
        let (port, rest) = url.strip_prefix("http://127.0.0.1:")?.split_once("/k/")?;
        let (key, id) = rest.trim_end_matches('/').split_once('/')?;
        Some(port.parse::<u16>().is_ok() && plain(key) && plain(id))
    })()
    .unwrap_or(false)
}

/// Ollama's own address on this computer, which is what the gateway forwards to.
fn is_local_ollama(url: &str) -> bool {
    let url = url.trim_end_matches('/').to_ascii_lowercase();
    ["http://localhost:11434", "http://127.0.0.1:11434", "http://[::1]:11434"].contains(&url.as_str())
}

struct Field {
    line: usize,
    value: String,
}

#[derive(Default)]
#[allow(clippy::struct_field_names)] // `model` is the setting's name
struct Model {
    /// column of the entry's keys
    indent: usize,
    provider: Option<Field>,
    base: Option<Field>,
    name: String,
    model: String,
}

impl Model {
    fn is_ollama(&self) -> bool {
        self.provider.as_ref().is_some_and(|p| p.value == "ollama")
    }

    fn label(&self) -> String {
        format!("{}\n{}", self.name, self.model)
    }
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn body(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

/// `key: value` at the start of `text`; the value without quotes and comment.
fn key_value(text: &str) -> Option<(&str, String)> {
    let (key, rest) = text.split_once(':')?;
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) || !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let (start, end) = value_span(rest);
    let raw = rest.get(start..end).unwrap_or_default();
    let quoted = ['"', '\''].iter().find_map(|q| raw.strip_prefix(*q)?.strip_suffix(*q));
    Some((key, quoted.unwrap_or(raw).to_owned()))
}

/// Where the value is in what follows a key's colon: not the comment, not the spaces around.
fn value_span(rest: &str) -> (usize, usize) {
    let start = rest.len() - rest.trim_start().len();
    let value = rest.get(start..).unwrap_or_default();
    let quoted = value.chars().next().filter(|q| matches!(q, '"' | '\'')).and_then(|q| value.get(1..)?.find(q));
    let length = match quoted {
        Some(n) => n + 2,
        None if value.starts_with('#') => 0,
        None => value.find(" #").unwrap_or(value.len()),
    };
    (start, start + value.get(..length).unwrap_or(value).trim_end().len())
}

/// The entries of the top-level `models:` list.
fn models(text: &str) -> Result<Vec<Model>, String> {
    const UNSUPPORTED: &str = "The models list is written in a way that can't be edited safely. Set apiBase by hand.";
    let mut found: Vec<Model> = Vec::new();
    let mut inside = false;
    let mut dash = None;
    for (n, line) in lines(text).into_iter().enumerate() {
        let line = body(line);
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let item = trimmed == "-" || trimmed.starts_with("- ");
        if indent == 0 && !item {
            inside = false;
            if let Some(("models", value)) = key_value(trimmed) {
                if !value.is_empty() || !found.is_empty() {
                    return Err(UNSUPPORTED.into());
                }
                inside = true;
                dash = None;
            }
            continue;
        }
        if !inside {
            continue;
        }
        if trimmed.starts_with('\t') {
            return Err(UNSUPPORTED.into());
        }
        let at = *dash.get_or_insert(indent);
        let (field, column) = if indent == at && item {
            let rest = trimmed.get(1..).unwrap_or_default();
            let entry = rest.trim_start_matches(' ');
            if entry.starts_with(['{', '&', '*', '[']) {
                return Err(UNSUPPORTED.into());
            }
            let column = indent + 1 + rest.len() - entry.len();
            found.push(Model::default());
            if entry.is_empty() || entry.starts_with('#') {
                // the keys start on the next line
                continue;
            }
            (entry, column)
        } else {
            if indent <= at {
                return Err(UNSUPPORTED.into());
            }
            (trimmed, indent)
        };
        let Some(model) = found.last_mut() else { return Err(UNSUPPORTED.into()) };
        if model.indent == 0 {
            model.indent = column;
        }
        // deeper lines are nested settings or the text of a multi-line value
        if column != model.indent {
            continue;
        }
        match key_value(field) {
            Some(("provider", value)) => model.provider = Some(Field { line: n, value }),
            Some(("apiBase", value)) => {
                if value.is_empty() || value.starts_with(['|', '>', '&', '*', '!']) {
                    return Err(UNSUPPORTED.into());
                }
                model.base = Some(Field { line: n, value });
            }
            Some(("name", value)) => model.name = value,
            Some(("model", value)) => model.model = value,
            _ => {}
        }
    }
    Ok(found)
}

struct Edit {
    /// replaced line, or the line after which one is inserted
    line: usize,
    insert: bool,
    text: String,
    model: String,
    old: Option<String>,
}

struct Plan {
    edits: Vec<Edit>,
    warnings: Vec<String>,
}

fn plan(text: &str, url: &str) -> Result<Plan, String> {
    let all = lines(text);
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut plan = Plan { edits: Vec::new(), warnings: Vec::new() };
    let mut ollama = 0;
    for m in models(text)? {
        let Some(provider) = m.provider.as_ref().filter(|p| p.value == "ollama") else { continue };
        ollama += 1;
        let model = m.label();
        match &m.base {
            None => plan.edits.push(Edit {
                line: provider.line,
                insert: true,
                text: format!("{}apiBase: {url}{ending}", " ".repeat(m.indent)),
                model,
                old: None,
            }),
            Some(b) if b.value == url => {}
            Some(b) if is_gateway(&b.value) || is_local_ollama(&b.value) => {
                let line = all.get(b.line).copied().unwrap_or_default();
                let text = with_value(line, url).ok_or("The apiBase line can't be edited safely.")?;
                plan.edits.push(Edit { line: b.line, insert: false, text, model, old: Some(b.value.clone()) });
            }
            Some(_) => plan.warnings.push("An Ollama model with another server's address was left as it is: the gateway would send it to this computer.".into()),
        }
    }
    if ollama == 0 {
        return Err("No Ollama model is configured.".into());
    }
    plan.edits.sort_by_key(|e| e.line);
    Ok(plan)
}

/// The `apiBase` line with another value; everything around it stays.
fn with_value(line: &str, value: &str) -> Option<String> {
    let colon = line.find("apiBase:")? + "apiBase:".len();
    let (head, rest) = line.split_at(colon);
    let (start, end) = value_span(body(rest));
    Some(format!("{head}{}{value}{}", rest.get(..start)?, rest.get(end..)?))
}

fn edited(text: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(text.len() + edits.len() * 100);
    for (n, line) in lines(text).into_iter().enumerate() {
        let mut replaced = false;
        for e in edits.iter().filter(|e| e.line == n && !e.insert) {
            out.push_str(&e.text);
            replaced = true;
        }
        if !replaced {
            out.push_str(line);
        }
        for e in edits.iter().filter(|e| e.line == n && e.insert) {
            if line.ends_with('\n') {
                out.push_str(&e.text);
            } else {
                // the file's last line has no line end: keep it that way
                let new = body(&e.text);
                out.push_str(e.text.get(new.len()..).unwrap_or("\n"));
                out.push_str(new);
            }
        }
    }
    out
}

/// Puts the recorded addresses back wherever a gateway address still stands.
fn reverted(text: &str, originals: Vec<Original>) -> Result<String, String> {
    let mut olds: VecDeque<Original> = originals.into();
    let mut replace = Vec::new();
    let mut remove = Vec::new();
    for m in models(text)? {
        let Some(b) = m.base.as_ref().filter(|b| is_gateway(&b.value)) else { continue };
        match take(&mut olds, &m.label()).and_then(|o| o.api_base) {
            Some(old) => replace.push((b.line, old)),
            None => remove.push((b.line, m.indent)),
        }
    }
    let mut out = String::with_capacity(text.len());
    for (n, line) in lines(text).into_iter().enumerate() {
        if let Some((_, indent)) = remove.iter().find(|(l, _)| *l == n) {
            // `- apiBase: …` starts the entry: the dash must stay
            if line.get(..*indent).is_some_and(|s| s.contains('-')) {
                return Err("The gateway's line now starts a model entry. Remove it by hand.".into());
            }
            continue;
        }
        match replace.iter().find(|(l, _)| *l == n) {
            Some((_, old)) => out.push_str(&with_value(line, old).ok_or("The apiBase line can't be edited safely.")?),
            None => out.push_str(line),
        }
    }
    Ok(out)
}

// ───────────────────────────────────────────────── diff for display

/// Keys whose values are shown. Everything else is masked: a configuration may hold secrets
/// under any name.
const SHOWN: [&str; 8] = ["models", "name", "provider", "model", "apiBase", "roles", "schema", "version"];

fn masked(line: &str) -> String {
    let line = body(line);
    let trimmed = line.trim_start_matches([' ', '-']);
    let lead = line.get(..line.len() - trimmed.len()).unwrap_or_default();
    if trimmed.is_empty() {
        return line.to_owned();
    }
    let Some((key, value)) = key_value(trimmed) else { return format!("{lead}****") };
    if value.is_empty() {
        return format!("{lead}{key}:");
    }
    let value = if !SHOWN.contains(&key) {
        "****".to_owned()
    } else if key == "apiBase" {
        masked_url(&value)
    } else {
        value
    };
    format!("{lead}{key}: {value}")
}

fn masked_url(url: &str) -> String {
    if is_gateway(url) {
        let (root, rest) = url.split_once("/k/").unwrap_or((url, ""));
        return format!("{root}/k/****/{}", rest.split_once('/').map_or("", |r| r.1));
    }
    if is_local_ollama(url) { url.to_owned() } else { "****".to_owned() }
}

/// Unified diff with three lines of context, masked.
fn diff(text: &str, edits: &[Edit]) -> String {
    const CONTEXT: usize = 3;
    let mut rows: Vec<(char, String)> = Vec::new();
    for (n, line) in lines(text).into_iter().enumerate() {
        match edits.iter().find(|e| e.line == n && !e.insert) {
            Some(e) => {
                rows.push(('-', masked(line)));
                rows.push(('+', masked(&e.text)));
            }
            None => rows.push((' ', masked(line))),
        }
        for e in edits.iter().filter(|e| e.line == n && e.insert) {
            rows.push(('+', masked(&e.text)));
        }
    }
    let changed: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.0 != ' ').map(|(i, _)| i).collect();
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for i in changed {
        let (from, to) = (i.saturating_sub(CONTEXT), (i + CONTEXT + 1).min(rows.len()));
        match hunks.last_mut() {
            Some(h) if from <= h.1 => h.1 = to,
            _ => hunks.push((from, to)),
        }
    }
    let mut out = String::new();
    for (from, to) in hunks {
        let number = |skip: char, rows: &[(char, String)]| rows.iter().filter(|r| r.0 != skip).count();
        let (before, hunk) = (rows.get(..from).unwrap_or_default(), rows.get(from..to).unwrap_or_default());
        let _ = writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            number('+', before) + 1,
            number('+', hunk),
            number('-', before) + 1,
            number('-', hunk)
        );
        for (sign, line) in hunk {
            let _ = writeln!(out, "{sign}{line}");
        }
    }
    out
}
