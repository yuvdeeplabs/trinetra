//! Local AI gateway: an optional loopback reverse proxy for inference requests.
//!
//! Requests and responses are forwarded byte for byte; only usage metadata is recorded (token
//! counts, model, timings, ids). Prompts, outputs, tool arguments, headers and query strings never
//! reach an event, an error, a log or a `Debug` output. See `docs/LOCAL-GATEWAY.md`.

pub mod profiles;
mod proxy;
mod scan;

use std::collections::HashSet;
use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub struct Config {
    /// Preferred port. If it is taken, an ephemeral one is used unless `fixed`.
    pub port: u16,
    pub fixed: bool,
    pub upstreams: Vec<Upstream>,
    pub clients: Vec<ClientKey>,
}

/// Which API an upstream speaks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ollama,
    OpenAi,
    Anthropic,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Upstream {
    pub id: String,
    pub kind: Kind,
    /// `http://127.0.0.1:11434`, `https://api.openai.com`; a path is allowed, credentials are not
    pub base: String,
}

/// One client application. The key is a local secret: it authenticates and identifies the client.
#[derive(Clone, PartialEq, Eq)]
pub struct ClientKey {
    pub id: String,
    pub name: String,
    pub key: String,
}

impl fmt::Debug for ClientKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientKey").field("id", &self.id).field("name", &self.name).field("key", &"****").finish()
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // an upstream's base may have been refused because it holds a password
        let upstreams: Vec<_> = self.upstreams.iter().map(|u| (&u.id, u.kind)).collect();
        f.debug_struct("Config")
            .field("port", &self.port)
            .field("fixed", &self.fixed)
            .field("upstreams", &upstreams)
            .field("clients", &self.clients)
            .finish()
    }
}

/// Finds the process behind a loopback peer address. Runs on a thread of its own and may block.
pub type Identify = Arc<dyn Fn(SocketAddr) -> Option<PeerProcess> + Send + Sync>;

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PeerProcess {
    pub pid: u32,
    pub start_ms: Option<i64>,
    pub exe: Option<String>,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// the upstream answered with this status (400 or above)
    HttpError(u16),
    /// the client went away before the answer was complete
    Cancelled,
    /// no connection to the upstream
    UpstreamUnreachable,
    /// the upstream (or the gateway, when stopped) ended before the answer was complete
    Interrupted,
}

/// Usage of one inference request. A count the provider didn't state is `None`, never 0.
/// Times are Unix milliseconds.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct UsageEvent {
    pub client_id: String,
    pub client_name: String,
    pub peer: Option<PeerProcess>,
    pub upstream_id: String,
    pub provider: Kind,
    /// template such as `/v1/chat/completions`, never the path the client sent
    pub endpoint: String,
    pub started_ms: i64,
    /// first generated content of a streamed answer
    pub first_token_ms: Option<i64>,
    pub finished_ms: Option<i64>,
    pub status: Status,
    pub model_requested: Option<String>,
    pub model: Option<String>,
    /// the response's own id (`msg_…`, `resp_…`, `chatcmpl-…`)
    pub provider_id: Option<String>,
    /// `request-id` or `x-request-id` response header
    pub request_id: Option<String>,
    /// the answer arrived as a stream
    pub streaming: bool,
    /// exactly as the provider stated it: see `input_includes_cache`
    pub input: Option<u64>,
    pub cached_input: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: Option<u64>,
    /// part of `output`
    pub reasoning: Option<u64>,
    /// true: cached tokens are part of `input`; false: they come on top
    pub input_includes_cache: bool,
    pub prompt_eval_ms: Option<f64>,
    pub eval_ms: Option<f64>,
    pub load_ms: Option<f64>,
    /// `x-stainless-retry-count` of the official SDKs: the client's own retries
    pub retry_hint: Option<u32>,
    /// from well-known session id headers only
    pub session: Option<String>,
    /// numeric fields of the provider's usage object
    pub native: serde_json::Value,
}

/// Counters since the gateway started.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    /// open client connections
    pub connections: u64,
    /// accounted requests in progress
    pub active: u64,
    /// requests forwarded
    pub requests: u64,
    /// forwarded requests to endpoints without usage (model lists and so on): no event
    pub passthrough: u64,
    /// requests refused: bad key, unknown route, browser origin or foreign host
    pub rejected: u64,
    pub events: u64,
    /// events lost because the receiver was full or gone
    pub dropped_events: u64,
    /// answers forwarded without counts because they were compressed
    pub unparsed_encoded: u64,
    /// malformed or truncated documents seen while accounting
    pub parse_failures: u64,
    /// requests the upstream couldn't be reached for, or that broke before an answer
    pub upstream_errors: u64,
}

/// A running gateway. Dropping it stops it at once.
pub struct Gateway {
    addr: SocketAddr,
    shared: Arc<proxy::Shared>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl fmt::Debug for Gateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gateway").field("addr", &self.addr).field("stats", &self.stats()).finish_non_exhaustive()
    }
}

impl Gateway {
    /// Binds 127.0.0.1 and starts serving on threads of its own.
    ///
    /// # Errors
    /// Invalid configuration, no port, or no TLS verifier. Messages never contain keys.
    pub fn start(cfg: Config, sink: SyncSender<UsageEvent>, identify: Option<Identify>) -> Result<Gateway, String> {
        check(&cfg)?;
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, cfg.port)) {
            Ok(l) => l,
            Err(_) if !cfg.fixed && cfg.port != 0 => {
                TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| format!("No local port is available: {e}"))?
            }
            Err(e) => return Err(format!("Port {} is not available: {e}", cfg.port)),
        };
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        for u in &cfg.upstreams {
            if proxy::points_at(&u.base, addr.port()) {
                return Err(format!("Upstream {} points at the gateway itself", u.id));
            }
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(16)
            .thread_name("trinetra-gateway")
            .enable_io()
            .enable_time()
            .build()
            .map_err(|e| e.to_string())?;
        let shared = proxy::Shared::new(cfg, sink, identify, addr.port(), runtime.handle().clone())?;
        let listener = {
            let _guard = runtime.enter();
            tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?
        };
        runtime.spawn(proxy::accept(listener, Arc::clone(&shared)));
        Ok(Gateway { addr, shared, runtime: Some(runtime) })
    }

    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        self.shared.stats()
    }

    /// Stops accepting, lets running requests finish for up to `timeout`, then cuts the rest off
    /// (their events say `Interrupted`). True if everything finished by itself. Blocks.
    #[must_use]
    pub fn stop(mut self, timeout: Duration) -> bool {
        self.shared.drain();
        let done = self.wait(timeout, |s| s.connections == 0 && s.active == 0);
        self.cut();
        done
    }

    fn wait(&self, timeout: Duration, done: impl Fn(&Stats) -> bool) -> bool {
        let until = Instant::now() + timeout;
        loop {
            if done(&self.stats()) {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn cut(&mut self) {
        let Some(runtime) = self.runtime.take() else { return };
        self.shared.drain();
        self.shared.stopping.store(true, Ordering::SeqCst);
        // drops every task without blocking, so this is also allowed on an async thread
        runtime.shutdown_background();
        // the dropped requests send their last event
        self.wait(Duration::from_secs(1), |s| s.active == 0);
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.cut();
    }
}

/// A new random client key (160 bits, URL-safe).
///
/// # Errors
/// The operating system's random generator failed.
pub fn new_key() -> Result<String, String> {
    let mut bytes = [0u8; 20];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| "No random numbers from the operating system".to_owned())?;
    Ok(hex(&bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
        out
    })
}

fn check(cfg: &Config) -> Result<(), String> {
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let mut ids = HashSet::new();
    for u in &cfg.upstreams {
        if !plain(&u.id) || !ids.insert(&u.id) {
            return Err("Upstream ids must be unique and use only letters, digits, - and _".into());
        }
        if !proxy::valid_base(&u.base) {
            return Err(format!("Upstream {}: the address must be http(s)://host[:port][/path], without credentials", u.id));
        }
    }
    let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
    for c in &cfg.clients {
        if !ids.insert(&c.id) {
            return Err("Client ids must be unique".into());
        }
        if !plain(&c.key) || !(16..=128).contains(&c.key.len()) || !keys.insert(&c.key) {
            return Err(format!("Client {}: the key must be unique, 16 to 128 letters, digits, - and _", c.id));
        }
    }
    Ok(())
}
