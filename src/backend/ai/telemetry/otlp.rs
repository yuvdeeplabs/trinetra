//! OTLP/HTTP receiver (`/v1/traces`, `/v1/logs`, `/v1/metrics`; protobuf or JSON; optional gzip) on
//! 127.0.0.1 only. Runs on its own thread with a single-threaded tokio runtime; storage happens on a
//! second thread behind a bounded queue, so a slow disk never blocks exporters (they get 503 and retry).
//! Requests from web pages (an `Origin` that is not a browser extension) are refused, so a website
//! cannot inject telemetry.

use super::{Batch, MAX_BODY, MAX_INFLATED, Store, from_logs, from_metrics, from_traces};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use serde::Serialize;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_CONNECTIONS: usize = 16;
const QUEUE_BATCHES: usize = 256;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// Address the receiver listens on, or None
    pub listening: Option<String>,
    /// Why it is not listening (port in use, ...)
    pub error: Option<String>,
    pub requests: u64,
    pub records: u64,
    pub rolled_up: u64,
    pub rejected: u64,
    pub busy: u64,
    pub bytes: u64,
    pub json: u64,
    pub protobuf: u64,
    pub handle_us_total: u64,
    pub store_error: Option<String>,
    pub last_error: Option<String>,
    /// Exports received again (exporter retries): acknowledged, not stored twice
    pub duplicates: u64,
    /// Records written to the store (spans already stored are not written again)
    pub stored: u64,
}

/// Exports remembered for duplicate detection (an exporter that retries sends the same payload).
const RECENT_PAYLOADS: usize = 4096;

type Shared = Arc<Mutex<Status>>;

fn lock(s: &Shared) -> std::sync::MutexGuard<'_, Status> {
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The app's receiver (started by [`start`]).
static MAIN: OnceLock<Shared> = OnceLock::new();

/// Receiver state and counters of the app's receiver.
#[must_use]
pub fn snapshot() -> Status {
    MAIN.get().map(|s| lock(s).clone()).unwrap_or_default()
}

/// Starts the app's receiver once (stopped by the AI engine's shutdown). `db`: `ai.sqlite` (None: a
/// bounded in-memory database).
pub fn start(db: Option<PathBuf>, port: u16) {
    let shared = Shared::default();
    if MAIN.set(Arc::clone(&shared)).is_err() {
        return;
    }
    let r = Receiver::spawn_with(db, port, QUEUE_BATCHES, shared);
    for h in r.threads {
        crate::backend::ai::adopt(h);
    }
}

/// One receiver: a listener thread and a storage thread behind a bounded queue.
pub struct Receiver {
    status: Shared,
    stop: Arc<std::sync::atomic::AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Receiver {
    /// Starts a receiver on 127.0.0.1:`port` with a store queue of `queue` batches.
    #[must_use]
    pub fn spawn(db: Option<PathBuf>, port: u16, queue: usize) -> Self {
        Self::spawn_with(db, port, queue, Shared::default())
    }

    fn spawn_with(db: Option<PathBuf>, port: u16, queue: usize, status: Shared) -> Self {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = sync_channel::<Batch>(queue.max(1));
        let mut threads = vec![];
        let st = Arc::clone(&status);
        if let Ok(h) = std::thread::Builder::new().name("ai-otlp-store".into()).spawn(move || {
            let path = db.unwrap_or_else(|| PathBuf::from(":memory:"));
            let mut store = match Store::open(&path) {
                Ok(s) => s,
                Err(e) => {
                    lock(&st).store_error = Some(e.to_string());
                    return;
                }
            };
            // ends when the listener drops its sender, after writing everything queued
            while let Ok(b) = rx.recv() {
                let r = store.add(&b);
                let mut s = lock(&st);
                match r {
                    Ok(n) => s.stored += n,
                    Err(e) => s.store_error = Some(e.to_string()),
                }
            }
        }) {
            threads.push(h);
        }
        let (st, sp) = (Arc::clone(&status), Arc::clone(&stop));
        if let Ok(h) = std::thread::Builder::new().name("ai-otlp".into()).spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build() {
                Ok(rt) => rt,
                Err(e) => {
                    lock(&st).error = Some(e.to_string());
                    return;
                }
            };
            rt.block_on(serve(port, tx, st, sp));
        }) {
            threads.push(h);
        }
        Self { status, stop, threads }
    }

    #[must_use]
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Stops listening, lets the store write what is queued, and waits up to `timeout`.
    /// Returns false if a thread was still running.
    pub fn stop(self, timeout: Duration) -> bool {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let deadline = Instant::now() + timeout;
        let mut ok = true;
        for h in self.threads {
            while !h.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            ok &= h.is_finished();
            if h.is_finished() {
                let _ = h.join();
            }
        }
        ok
    }
}

struct Ctx {
    tx: SyncSender<Batch>,
    status: Shared,
    port: u16,
    /// Hashes of recent payloads (bounded), for duplicate exports
    seen: Mutex<(std::collections::HashSet<u128>, std::collections::VecDeque<u128>)>,
}

async fn serve(port: u16, tx: SyncSender<Batch>, status: Shared, stop: Arc<std::sync::atomic::AtomicBool>) {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            lock(&status).error = Some(format!("can't listen on {addr}: {e} (another OTLP receiver may be running)"));
            return;
        }
    };
    lock(&status).listening = Some(addr.to_string());
    let ctx = Arc::new(Ctx { tx, status, port, seen: Mutex::default() });
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        if crate::backend::ai::stopping() || stop.load(std::sync::atomic::Ordering::Relaxed) {
            lock(&ctx.status).listening = None;
            // in-flight connections end with the runtime; dropping the context drops the queue
            // sender: the store thread writes what is queued, then exits
            return;
        }
        let Ok(Ok((stream, _))) = tokio::time::timeout(Duration::from_millis(250), listener.accept()).await else { continue };
        let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
            lock(&ctx.status).busy += 1;
            continue; // dropped: the exporter retries
        };
        let ctx = Arc::clone(&ctx);
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req| {
                let ctx = Arc::clone(&ctx);
                async move { Ok::<_, std::convert::Infallible>(handle(req, &ctx).await) }
            });
            let conn = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(stream), svc);
            let _ = tokio::time::timeout(CONNECTION_TIMEOUT, conn).await;
            drop(permit);
        });
    }
}

/// Host header values a local exporter sends; anything else (a web page's name re-pointed at
/// 127.0.0.1, "DNS rebinding") is refused.
fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(h) = host else { return true }; // HTTP/1.0 clients may omit it
    let h = h.trim().to_ascii_lowercase();
    let name = h.strip_suffix(&format!(":{port}")).unwrap_or(&h);
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

fn reply(code: StatusCode, pb: bool, body: &'static [u8]) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from_static(body)));
    *r.status_mut() = code;
    if let Ok(v) = (if pb { "application/x-protobuf" } else { "application/json" }).parse() {
        r.headers_mut().insert(hyper::header::CONTENT_TYPE, v);
    }
    r
}

fn reject(st: &Shared, code: StatusCode, why: &str) -> Response<Full<Bytes>> {
    let mut s = lock(st);
    s.rejected += 1;
    s.last_error = Some(why.chars().take(200).collect());
    reply(code, false, b"")
}

async fn handle(req: Request<Incoming>, ctx: &Ctx) -> Response<Full<Bytes>> {
    let t0 = Instant::now();
    let st = &ctx.status;
    let kind = match (req.method().as_str(), req.uri().path()) {
        ("POST", "/v1/traces") => 0,
        ("POST", "/v1/logs") => 1,
        ("POST", "/v1/metrics") => 2,
        _ => return reject(st, StatusCode::NOT_FOUND, "unknown path or method"),
    };
    let h = req.headers();
    if !host_allowed(h.get(hyper::header::HOST).and_then(|v| v.to_str().ok()), ctx.port) {
        return reject(st, StatusCode::FORBIDDEN, "Host is not this machine's loopback name (refused)");
    }
    if let Some(o) = h.get(hyper::header::ORIGIN).and_then(|v| v.to_str().ok())
        && !o.starts_with("moz-extension://")
        && !o.starts_with("chrome-extension://")
    {
        return reject(st, StatusCode::FORBIDDEN, "request from a web page refused");
    }
    let ctype = h.get(hyper::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let pb = ctype.contains("protobuf");
    if !pb && !ctype.contains("json") {
        return reject(st, StatusCode::UNSUPPORTED_MEDIA_TYPE, "content type must be protobuf or JSON");
    }
    let gzip = h.get(hyper::header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()) == Some("gzip");
    let Ok(body) = Limited::new(req.into_body(), MAX_BODY).collect().await.map(http_body_util::Collected::to_bytes) else {
        return reject(st, StatusCode::PAYLOAD_TOO_LARGE, "body larger than the limit or unreadable");
    };
    let n = body.len();
    let raw: Vec<u8> = if gzip {
        let mut out = Vec::new();
        let limit = u64::try_from(MAX_INFLATED).unwrap_or(u64::MAX);
        if flate2::read::GzDecoder::new(&body[..]).take(limit).read_to_end(&mut out).is_err() {
            return reject(st, StatusCode::BAD_REQUEST, "bad gzip");
        }
        out
    } else {
        body.to_vec()
    };
    // an exporter that retries (timeout, 503) sends the same payload again: accept it, store it once
    let digest = ring::digest::digest(&ring::digest::SHA256, &raw);
    // signal kind in the first byte, then 120 bits of the payload's SHA-256
    let key = digest.as_ref().iter().take(15).fold(u128::from(kind), |a, b| (a << 8) | u128::from(*b));
    {
        let seen = ctx.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.0.contains(&key) {
            drop(seen);
            lock(st).duplicates += 1;
            return reply(StatusCode::OK, pb, if pb { b"" } else { b"{}" });
        }
    }
    let batch = match decode(kind, pb, &raw) {
        Ok(b) => b,
        Err(e) => return reject(st, StatusCode::BAD_REQUEST, &e),
    };
    let (records, rolled) = (batch.records.len() as u64, batch.rollup.values().map(|v| u64::try_from(v.0).unwrap_or(0)).sum::<u64>());
    let calls = super::calls_of(&batch);
    match ctx.tx.try_send(batch) {
        Ok(()) => {}
        Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
            // not remembered as seen: the retry must be stored
            lock(st).busy += 1;
            return reply(StatusCode::SERVICE_UNAVAILABLE, pb, b"");
        }
    }
    {
        let mut seen = ctx.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.1.len() >= RECENT_PAYLOADS
            && let Some(old) = seen.1.pop_front()
        {
            seen.0.remove(&old);
        }
        if seen.0.insert(key) {
            seen.1.push_back(key);
        }
    }
    super::note_calls(calls);
    let mut s = lock(st);
    s.requests += 1;
    s.records += records;
    s.rolled_up += rolled;
    s.bytes += n as u64;
    if pb {
        s.protobuf += 1;
    } else {
        s.json += 1;
    }
    s.handle_us_total += u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
    drop(s);
    // an empty Export*ServiceResponse
    reply(StatusCode::OK, pb, if pb { b"" } else { b"{}" })
}

fn decode(kind: u8, pb: bool, raw: &[u8]) -> Result<Batch, String> {
    use opentelemetry_proto::tonic::collector::{
        logs::v1::ExportLogsServiceRequest, metrics::v1::ExportMetricsServiceRequest, trace::v1::ExportTraceServiceRequest,
    };
    use prost::Message;
    fn get<T: Message + Default + serde::de::DeserializeOwned>(pb: bool, raw: &[u8]) -> Result<T, String> {
        if pb { T::decode(raw).map_err(|e| e.to_string()) } else { serde_json::from_slice(raw).map_err(|e| e.to_string()) }
    }
    Ok(match kind {
        0 => from_traces(&get::<ExportTraceServiceRequest>(pb, raw)?),
        1 => from_logs(&get::<ExportLogsServiceRequest>(pb, raw)?),
        _ => from_metrics(&get::<ExportMetricsServiceRequest>(pb, raw)?),
    })
}
