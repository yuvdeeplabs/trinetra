//! The optional local gateway inside the app: its settings, keys and lifetime, and the way from a
//! forwarded request to a row of token accounting. Off until the user turns it on; loopback only.
//! The proxy itself is the `trinetra-gateway` crate; see `docs/LOCAL-GATEWAY.md`.

use super::{system, tokens};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use trinetra_gateway::{self as gw, Kind, UsageEvent, profiles};

pub const DEFAULT_PORT: u16 = 11535;
const QUEUE: usize = 1024;
/// Finished calls held while the store can't be written
const MAX_HELD: usize = 10_000;
/// The client whose key programs configured by hand use
const OTHER: &str = "other";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Saved {
    enabled: bool,
    port: u16,
    /// Client id to its key: a secret of this computer only, never shown in errors or logs
    keys: HashMap<String, String>,
}
impl Default for Saved {
    fn default() -> Self {
        Self { enabled: false, port: DEFAULT_PORT, keys: HashMap::new() }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub upstream: String,
    pub reachable: Option<bool>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub connected: bool,
    pub config_path: Option<String>,
    pub note: Option<String>,
    pub can_connect: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub running: bool,
    pub address: Option<String>,
    pub port: u16,
    pub error: Option<String>,
    pub requests: u64,
    pub active: u64,
    pub events_dropped: u64,
    pub providers: Vec<Provider>,
    pub clients: Vec<Client>,
    /// Settings for programs configured by hand; they contain the local key
    pub instructions: Vec<profiles::Instruction>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub client: String,
    pub path: String,
    pub diff: String,
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct Running {
    gateway: Option<gw::Gateway>,
    error: Option<String>,
    /// Client id to the file version its preview was made from
    previewed: Option<(String, String)>,
}
static RUNNING: Mutex<Running> = Mutex::new(Running { gateway: None, error: None, previewed: None });
static LOST: AtomicU64 = AtomicU64::new(0);

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn dir() -> Result<PathBuf, String> {
    tokens::db_path().and_then(|p| p.parent().map(PathBuf::from)).ok_or_else(|| "the data folder isn't available".into())
}

fn load() -> Saved {
    dir().ok().and_then(|d| std::fs::read(d.join("gateway.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(s: &Saved) -> Result<(), String> {
    let p = dir()?.join("gateway.json");
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())
}

fn upstreams() -> Vec<gw::Upstream> {
    [("ollama", Kind::Ollama, "http://127.0.0.1:11434"), ("openai", Kind::OpenAi, "https://api.openai.com"), ("anthropic", Kind::Anthropic, "https://api.anthropic.com")]
        .map(|(id, kind, base)| gw::Upstream { id: id.into(), kind, base: base.into() })
        .into()
}

/// Starts the gateway if the user turned it on.
pub fn start() {
    let s = load();
    if s.enabled {
        launch(&s);
    }
}

fn launch(s: &Saved) {
    let clients = s.keys.iter().map(|(id, key)| gw::ClientKey { id: id.clone(), name: if id == profiles::CONTINUE { "Continue".into() } else { "Another program".into() }, key: key.clone() }).collect();
    let (tx, rx) = sync_channel(QUEUE);
    // the port is part of the clients' settings, so another one would only seem to work
    let cfg = gw::Config { port: s.port, fixed: true, upstreams: upstreams(), clients };
    let mut r = running();
    match gw::Gateway::start(cfg, tx, Some(Arc::new(identify))) {
        Ok(g) => {
            (r.gateway, r.error) = (Some(g), None);
            super::spawn_resource("gateway", move || store(&rx));
        }
        Err(e) => r.error = Some(e),
    }
}

fn halt() {
    // taken out first: stopping waits for open answers and must not hold the lock
    let g = running().gateway.take();
    if let Some(g) = g {
        let _ = g.stop(Duration::from_secs(2));
    }
}

/// The program at the other end of a connection to the gateway.
fn identify(peer: std::net::SocketAddr) -> Option<gw::PeerProcess> {
    let own = std::process::id();
    let l = trinetra_procinfo::local_links().into_iter().find(|l| l.client_port == peer.port() && l.server_pid == own)?;
    let (start_ms, exe, name) = system::who(l.client_pid)?;
    Some(gw::PeerProcess { pid: l.client_pid, start_ms, exe, name })
}

/// Writes finished calls to the store. A failed write is tried again; the request never is.
fn store(rx: &Receiver<UsageEvent>) {
    let mut held: VecDeque<tokens::Event> = VecDeque::new();
    loop {
        let ended = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(e) => {
                held.push_back(event(e));
                held.extend(rx.try_iter().take(500).map(event));
                false
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => true,
        };
        if !held.is_empty() && tokens::record(held.make_contiguous()).is_ok() {
            held.clear();
        }
        while held.len() > MAX_HELD {
            held.pop_front();
            LOST.fetch_add(1, Ordering::Relaxed);
        }
        if ended {
            return;
        }
        if super::resources_stopping() {
            halt(); // closes the queue: the next turn stores what is left and returns
        }
    }
}

fn event(e: UsageEvent) -> tokens::Event {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let n = |v: Option<u64>| v.and_then(|v| i64::try_from(v).ok());
    let (input, read, write) = (n(e.input), n(e.cached_input), n(e.cache_write));
    let local = e.provider == Kind::Ollama;
    let model = e.model.or(e.model_requested);
    let cloud_model = local && model.as_deref().is_some_and(|m| m.ends_with("cloud"));
    // Ollama's OpenAI-compatible ids are random numbers below 1000: not an identity
    let id = e.provider_id.filter(|_| !local).unwrap_or_else(|| format!("gw:{}:{}:{}", std::process::id(), e.started_ms, SERIAL.fetch_add(1, Ordering::Relaxed)));
    #[allow(clippy::cast_precision_loss)]
    let since = |t: Option<i64>| t.map(|t| (t - e.started_ms).max(0) as f64);
    let peer = e.peer.as_ref().map(|p| p.name.clone());
    tokens::Event {
        id,
        t: e.started_ms,
        source: "gateway",
        app: if e.client_id == OTHER { peer.clone().unwrap_or(e.client_name) } else { e.client_name },
        client: peer,
        provider: match e.provider { Kind::Ollama => "Ollama", Kind::OpenAi => "OpenAI", Kind::Anthropic => "Anthropic" }.into(),
        place: if local && !cloud_model { "local" } else { "cloud" },
        model,
        session: e.session,
        uncached: input.map(|i| if e.input_includes_cache { (i - read.unwrap_or(0) - write.unwrap_or(0)).max(0) } else { i }),
        cache_read: read,
        cache_write: write,
        output: n(e.output),
        reasoning: n(e.reasoning),
        latency_ms: since(e.finished_ms),
        ttft_ms: since(e.first_token_ms),
        status: match e.status {
            gw::Status::Ok => "ok",
            gw::Status::Cancelled => "cancelled",
            _ => "error",
        },
        retries: e.retry_hint.map(i64::from),
        billing: if local && !cloud_model { "local" } else { "not_stated" },
        pid: e.peer.as_ref().map(|p| i64::from(p.pid)),
        proc_start_ms: e.peer.and_then(|p| p.start_ms),
        ..tokens::Event::default()
    }
}

#[must_use]
pub fn status() -> Status {
    let s = load();
    let home = std::env::home_dir().unwrap_or_default();
    let clients = profiles::clients(&home)
        .into_iter()
        .map(|c| Client { installed: c.installed.unwrap_or(false), connected: c.connected.unwrap_or(false), config_path: c.config_path.map(|p| p.display().to_string()), note: (!c.note.is_empty()).then_some(c.note), can_connect: c.can_connect, id: c.id, name: c.name })
        .collect();
    let r = running();
    let stats = r.gateway.as_ref().map(gw::Gateway::stats);
    let address = r.gateway.as_ref().map(|g| format!("http://{}", g.addr()));
    let detail = |id: &str| if id == "ollama" { "Runs on this computer" } else { "Contacted only when a program you connected sends a request; its own API key is passed on, not stored" };
    let names = HashMap::from([("ollama", "Ollama"), ("openai", "OpenAI API"), ("anthropic", "Anthropic API")]);
    Status {
        enabled: s.enabled,
        running: r.gateway.is_some(),
        port: s.port,
        error: r.error.clone(),
        requests: stats.as_ref().map_or(0, |s| s.requests),
        active: stats.as_ref().map_or(0, |s| s.active),
        events_dropped: stats.as_ref().map_or(0, |s| s.dropped_events) + LOST.load(Ordering::Relaxed),
        providers: ["ollama", "openai", "anthropic"]
            .into_iter()
            .zip(upstreams())
            .map(|(id, u)| Provider { id, name: names[id], upstream: u.base, reachable: None, detail: Some(detail(id).into()) })
            .collect(),
        clients,
        instructions: address.as_ref().zip(s.keys.get(OTHER)).map_or_else(Vec::new, |(a, k)| profiles::instructions(&format!("{a}/k/{k}"), Some("ollama"), Some("openai"), Some("anthropic"))),
        address,
    }
}

/// # Errors
/// When the choice can't be saved. A gateway that can't start says so in the status.
pub fn set(enabled: bool, port: u16) -> Result<Status, String> {
    if port < 1024 {
        return Err("choose a port from 1024 to 65535".into());
    }
    let mut s = load();
    (s.enabled, s.port) = (enabled, port);
    for id in [profiles::CONTINUE, OTHER] {
        if !s.keys.contains_key(id) {
            s.keys.insert(id.into(), gw::new_key()?);
        }
    }
    save(&s)?;
    halt();
    running().error = None;
    if enabled {
        launch(&s);
    }
    Ok(status())
}

/// Whether a provider answers; no inference and no credentials.
///
/// # Errors
/// In plain words, when it doesn't.
pub fn test(provider: &str) -> Result<String, String> {
    use std::net::ToSocketAddrs as _;
    match provider {
        "ollama" => system::get_json(11434, "/api/version").map(|v| format!("Ollama {} answers.", v["version"].as_str().unwrap_or(""))).ok_or_else(|| "Ollama doesn't answer on port 11434. Is it running?".into()),
        "openai" | "anthropic" => {
            let host = if provider == "openai" { "api.openai.com" } else { "api.anthropic.com" };
            let at = (host, 443).to_socket_addrs().map_err(|e| format!("{host} wasn't found: {e}"))?.next().ok_or("no address")?;
            std::net::TcpStream::connect_timeout(&at, Duration::from_secs(5)).map_err(|e| format!("{host} can't be reached: {e}"))?;
            Ok(format!("{host} can be reached. No request was sent, so your API key wasn't checked."))
        }
        _ => Err("unknown provider".into()),
    }
}

fn base_url(client: &str) -> Result<String, String> {
    let r = running();
    let g = r.gateway.as_ref().ok_or("turn the gateway on first")?;
    let key = load().keys.get(client).cloned().ok_or("this program can't be connected automatically")?;
    Ok(format!("http://{}/k/{key}/ollama", g.addr()))
}

/// # Errors
/// When the program can't be connected automatically.
pub fn preview(client: &str) -> Result<Change, String> {
    let c = profiles::preview(client, &std::env::home_dir().ok_or("no home folder")?, &base_url(client)?)?;
    running().previewed = Some((client.to_owned(), c.before_hash));
    Ok(Change { client: client.to_owned(), path: c.path.display().to_string(), diff: c.diff, warnings: c.warnings })
}

/// Applies exactly what was previewed.
///
/// # Errors
/// Without a preview, or when the file changed since.
pub fn apply(client: &str) -> Result<Status, String> {
    let hash = running().previewed.take().filter(|p| p.0 == client).ok_or("look at the change first")?.1;
    profiles::apply(client, &std::env::home_dir().ok_or("no home folder")?, &base_url(client)?, &hash, &dir()?.join("gateway-backups"))?;
    Ok(status())
}

/// # Errors
/// When there is nothing to undo or the file can't be written.
pub fn restore(client: &str) -> Result<Status, String> {
    profiles::restore(client, &std::env::home_dir().ok_or("no home folder")?, &dir()?.join("gateway-backups"))?;
    Ok(status())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(provider: Kind, input: u64, cached: Option<u64>, includes: bool) -> UsageEvent {
        UsageEvent {
            client_id: OTHER.into(), client_name: "Another program".into(), peer: Some(gw::PeerProcess { pid: 7, start_ms: Some(5), exe: None, name: "Editor".into() }),
            upstream_id: "x".into(), provider, endpoint: "/v1".into(), started_ms: 1000, first_token_ms: Some(1200), finished_ms: Some(3000), status: gw::Status::Ok,
            model_requested: Some("m".into()), model: None, provider_id: Some("chatcmpl-12".into()), request_id: None, streaming: true, input: Some(input), cached_input: cached,
            cache_write: None, output: Some(5), reasoning: None, input_includes_cache: includes, prompt_eval_ms: None, eval_ms: None, load_ms: None, retry_hint: None, session: None, native: serde_json::Value::Null,
        }
    }

    #[test]
    fn provider_counts_become_one_shape() {
        let o = event(usage(Kind::OpenAi, 100, Some(60), true));
        assert_eq!((o.uncached, o.cache_read, o.id.as_str(), o.app.as_str()), (Some(40), Some(60), "chatcmpl-12", "Editor"));
        assert_eq!((o.latency_ms, o.ttft_ms, o.billing), (Some(2000.0), Some(200.0), "not_stated"));
        assert_eq!(event(usage(Kind::Anthropic, 100, Some(60), false)).uncached, Some(100));
        let (a, b) = (event(usage(Kind::Ollama, 9, None, true)), event(usage(Kind::Ollama, 9, None, true)));
        assert_ne!(a.id, b.id, "Ollama's ids repeat, so they don't identify a call");
        assert_eq!((a.place, a.cache_read), ("local", None));
    }
}
