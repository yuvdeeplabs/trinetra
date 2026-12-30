//! The proxy itself: routing, forwarding and the accounting that rides along.

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode, Uri, Version};
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};

use crate::scan::{Api, Format, Framer, Scanner, Tally, is_id};
use crate::{ClientKey, Config, Identify, Kind, PeerProcess, Stats, Status, Upstream, UsageEvent};

/// Simultaneous client connections; more wait in the listen queue.
pub(crate) const MAX_CONNECTIONS: usize = 256;
/// Request line and headers.
const MAX_HEADER_BYTES: usize = 64 << 10;
const MAX_HEADERS: usize = 128;
/// TCP and TLS set-up together. There is no limit on how long an answer may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Also closes client connections that stay idle.
const HEADER_TIMEOUT: Duration = Duration::from_secs(90);
/// Shorter than common server limits, so that a request rarely meets a connection being closed.
const POOL_IDLE: Duration = Duration::from_secs(20);
const TCP_KEEPALIVE: Duration = Duration::from_secs(60);
/// How much of a request is looked through for its `model` field.
const SNIFF_BYTES: usize = 256 << 10;
/// How long a finished event waits for the process lookup.
const PEER_WAIT: Duration = Duration::from_secs(2);

type Error = Box<dyn std::error::Error + Send + Sync>;
type OutBody = UnsyncBoxBody<Bytes, hyper::Error>;
type Peer = watch::Receiver<Option<PeerProcess>>;
type Lookup = (SocketAddr, watch::Sender<Option<PeerProcess>>);

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

#[derive(Default)]
struct Counters {
    connections: AtomicU64,
    active: AtomicU64,
    requests: AtomicU64,
    passthrough: AtomicU64,
    rejected: AtomicU64,
    events: AtomicU64,
    dropped_events: AtomicU64,
    unparsed_encoded: AtomicU64,
    parse_failures: AtomicU64,
    upstream_errors: AtomicU64,
}

fn count(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Counts something for as long as it exists.
struct Gauge(Arc<Shared>, fn(&Counters) -> &AtomicU64);

impl Gauge {
    fn new(shared: &Arc<Shared>, which: fn(&Counters) -> &AtomicU64) -> Self {
        which(&shared.counters).fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(shared), which)
    }
}

impl Drop for Gauge {
    fn drop(&mut self) {
        (self.1)(&self.0.counters).fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) struct Shared {
    upstreams: Vec<Upstream>,
    clients: Vec<(ClientKey, [u8; 32])>,
    port: u16,
    sink: SyncSender<UsageEvent>,
    lookups: Option<SyncSender<Lookup>>,
    client: Client<Connector, Sniff>,
    handle: tokio::runtime::Handle,
    counters: Counters,
    draining: watch::Sender<bool>,
    pub stopping: AtomicBool,
}

impl Shared {
    pub fn new(
        cfg: Config,
        sink: SyncSender<UsageEvent>,
        identify: Option<Identify>,
        port: u16,
        handle: tokio::runtime::Handle,
    ) -> Result<Arc<Self>, String> {
        let lookups = match identify {
            None => None,
            Some(identify) => {
                let (tx, rx) = sync_channel::<Lookup>(MAX_CONNECTIONS);
                std::thread::Builder::new()
                    .name("trinetra-gateway-peer".into())
                    .spawn(move || {
                        while let Ok((addr, slot)) = rx.recv() {
                            // a panic in the lookup leaves the peer unknown
                            let found = catch_unwind(AssertUnwindSafe(|| identify(addr))).ok().flatten();
                            slot.send_replace(found);
                        }
                    })
                    .map_err(|e| e.to_string())?;
                Some(tx)
            }
        };
        let clients = cfg.clients.into_iter().map(|c| { let d = digest(&c.key); (c, d) }).collect();
        Ok(Arc::new(Self {
            upstreams: cfg.upstreams,
            clients,
            port,
            sink,
            lookups,
            client: client()?,
            handle,
            counters: Counters::default(),
            draining: watch::Sender::new(false),
            stopping: AtomicBool::new(false),
        }))
    }

    pub fn drain(&self) {
        self.draining.send_replace(true);
    }

    pub fn stats(&self) -> Stats {
        let c = &self.counters;
        let get = |a: &AtomicU64| a.load(Ordering::SeqCst);
        Stats {
            connections: get(&c.connections),
            active: get(&c.active),
            requests: get(&c.requests),
            passthrough: get(&c.passthrough),
            rejected: get(&c.rejected),
            events: get(&c.events),
            dropped_events: get(&c.dropped_events),
            unparsed_encoded: get(&c.unparsed_encoded),
            parse_failures: get(&c.parse_failures),
            upstream_errors: get(&c.upstream_errors),
        }
    }

    /// Compares digests, over every client, without stopping early.
    fn find_client(&self, key: &str) -> Option<&ClientKey> {
        let given = digest(key);
        let mut found = None;
        for (client, known) in &self.clients {
            let diff = given.iter().zip(known).fold(0u8, |d, (a, b)| d | (a ^ b));
            if std::hint::black_box(diff) == 0 {
                found = Some(client);
            }
        }
        found
    }
}

fn digest(key: &str) -> [u8; 32] {
    let mut out = [0; 32];
    for (o, b) in out.iter_mut().zip(ring::digest::digest(&ring::digest::SHA256, key.as_bytes()).as_ref()) {
        *o = *b;
    }
    out
}

// ───────────────────────────────────────────────── upstream client

/// Limits connection set-up as a whole, TLS included.
#[derive(Clone)]
struct Connector(HttpsConnector<HttpConnector>);

type Connected = <HttpsConnector<HttpConnector> as tower_service::Service<Uri>>::Response;

impl tower_service::Service<Uri> for Connector {
    type Response = Connected;
    type Error = Error;
    type Future = Pin<Box<dyn Future<Output = Result<Connected, Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        self.0.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let connecting = self.0.call(uri);
        Box::pin(async move { tokio::time::timeout(CONNECT_TIMEOUT, connecting).await? })
    }
}

fn client() -> Result<Client<Connector, Sniff>, String> {
    let mut tcp = HttpConnector::new();
    tcp.enforce_http(false);
    tcp.set_nodelay(true);
    tcp.set_keepalive(Some(TCP_KEEPALIVE));
    let tls = hyper_rustls::HttpsConnectorBuilder::new()
        .with_provider_and_platform_verifier(rustls::crypto::aws_lc_rs::default_provider())
        .map_err(|e| format!("No certificate verifier: {e}"))?
        .https_or_http()
        // HTTP/1.1 only: dropping a request then closes its connection, which every server
        // understands as "stop generating"
        .enable_http1()
        .wrap_connector(tcp);
    Ok(Client::builder(TokioExecutor::new())
        .pool_timer(TokioTimer::new())
        .pool_idle_timeout(POOL_IDLE)
        .retry_canceled_requests(false)
        .http1_preserve_header_case(true)
        .http1_max_headers(256)
        .build(Connector(tls)))
}

fn split_base(base: &str) -> Option<Uri> {
    let uri: Uri = base.parse().ok()?;
    let ok = matches!(uri.scheme_str(), Some("http" | "https"))
        && uri.authority().is_some_and(|a| !a.as_str().contains('@') && !a.host().is_empty())
        && uri.query().is_none();
    ok.then_some(uri)
}

pub(crate) fn valid_base(base: &str) -> bool {
    !base.contains('#') && split_base(base).is_some()
}

pub(crate) fn points_at(base: &str, port: u16) -> bool {
    split_base(base).is_some_and(|u| {
        u.port_u16() == Some(port) && matches!(u.host(), Some("127.0.0.1" | "localhost" | "[::1]"))
    })
}

// ───────────────────────────────────────────────── serving

pub(crate) async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut draining = shared.draining.subscribe();
    loop {
        let next = async {
            let permit = Arc::clone(&permits).acquire_owned().await;
            (permit, listener.accept().await)
        };
        let (permit, accepted) = tokio::select! {
            _ = draining.wait_for(|d| *d) => return,
            next = next => next,
        };
        let Ok((stream, addr)) = accepted else {
            // out of handles, or a connection that was gone at once
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        let gauge = Gauge::new(&shared, |c| &c.connections);
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            serve(stream, addr, shared).await;
            drop((gauge, permit));
        });
    }
}

async fn serve(stream: TcpStream, addr: SocketAddr, shared: Arc<Shared>) {
    let _ = stream.set_nodelay(true);
    let (slot, peer) = watch::channel(None);
    if let Some(lookups) = &shared.lookups {
        // a full queue leaves the peer unknown rather than delaying anything
        let _ = lookups.try_send((addr, slot));
    }
    let mut draining = shared.draining.subscribe();
    let service = hyper::service::service_fn(move |req| {
        let (shared, peer) = (Arc::clone(&shared), peer.clone());
        async move { Ok::<_, Infallible>(handle(&shared, peer, req).await) }
    });
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .max_headers(MAX_HEADERS)
        .max_header_size(MAX_HEADER_BYTES)
        .preserve_header_case(true)
        .auto_date_header(false)
        .serve_connection(TokioIo::new(stream), service);
    tokio::pin!(connection);
    let stop = tokio::select! {
        // the error only says how the client's connection broke
        _ = connection.as_mut() => false,
        _ = draining.wait_for(|d| *d) => true,
    };
    if stop {
        connection.as_mut().graceful_shutdown();
        let _ = connection.await;
    }
}

fn plain(status: StatusCode, content_type: &'static str, text: &'static str) -> Response<OutBody> {
    let mut r = Response::new(Full::new(Bytes::from_static(text.as_bytes())).map_err(|e| match e {}).boxed_unsync());
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    r
}

fn refuse(shared: &Shared, status: StatusCode) -> Response<OutBody> {
    count(&shared.counters.rejected);
    plain(status, "text/plain", if status == StatusCode::UNAUTHORIZED { "Unauthorized\n" } else { "Not found\n" })
}

/// 502 in the shape the provider's own clients expect.
fn bad_gateway(kind: Kind) -> Response<OutBody> {
    let text = match kind {
        Kind::Ollama => r#"{"error":"the local gateway got no answer from the upstream"}"#,
        Kind::OpenAi => r#"{"error":{"message":"The local gateway got no answer from the upstream.","type":"api_error","param":null,"code":"upstream_unreachable"}}"#,
        Kind::Anthropic => r#"{"type":"error","error":{"type":"api_error","message":"The local gateway got no answer from the upstream."}}"#,
    };
    plain(StatusCode::BAD_GATEWAY, "application/json", text)
}

/// The `Host` a program on this computer would send. A web page that reached the port through a
/// DNS name of its own sends that name.
fn local_host(headers: &HeaderMap, port: u16) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    let (Some(host), None) = (hosts.next(), hosts.next()) else { return false };
    let Ok(host) = host.to_str() else { return false };
    let host = host.to_ascii_lowercase();
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|name| {
        host.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.strip_prefix(':') == Some(port.to_string().as_str()))
    })
}

/// Splits `/k/<key>/<upstream>/<rest>`; the rest keeps its slash and its exact spelling.
fn route(path: &str) -> Option<(&str, &str, &str)> {
    let (key, rest) = path.strip_prefix("/k/")?.split_once('/')?;
    let end = rest.find('/').unwrap_or(rest.len());
    let (id, rest) = rest.split_at(end);
    Some((key, id, if rest.is_empty() { "/" } else { rest }))
}

/// Endpoints whose usage is accounted, with the template that names them in events.
fn endpoint(kind: Kind, method: &Method, path: &str) -> Option<(Api, &'static str)> {
    if method != Method::POST {
        return None;
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    if kind == Kind::Ollama {
        match path {
            "/api/chat" => return Some((Api::Ollama, "/api/chat")),
            "/api/generate" => return Some((Api::Ollama, "/api/generate")),
            "/api/embed" => return Some((Api::OllamaEmbed, "/api/embed")),
            _ => {}
        }
    }
    if kind != Kind::OpenAi && path.ends_with("/v1/messages") {
        return Some((Api::Anthropic, "/v1/messages"));
    }
    if kind == Kind::Anthropic {
        return None;
    }
    // compatible servers put these under other prefixes, and some clients leave out /v1
    [
        ("/chat/completions", Api::Chat, "/v1/chat/completions"),
        ("/completions", Api::Chat, "/v1/completions"),
        ("/responses", Api::Responses, "/v1/responses"),
        ("/embeddings", Api::Embeddings, "/v1/embeddings"),
    ]
    .into_iter()
    .find(|(suffix, ..)| path.ends_with(suffix) && !path.starts_with("/api/"))
    .map(|(_, api, name)| (api, name))
}

/// Removes what belongs to one connection only (RFC 9110, 7.6.1).
fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|n| n.trim().parse().ok())
        // these describe the message; a client can't have them removed
        .filter(|n| *n != header::CONTENT_LENGTH && *n != header::CONTENT_TYPE && *n != header::AUTHORIZATION)
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in ["connection", "keep-alive", "proxy-connection", "proxy-authorization", "proxy-authenticate", "te", "transfer-encoding", "upgrade"] {
        headers.remove(name);
    }
}

fn header_id(headers: &HeaderMap, names: &[&str]) -> Option<String> {
    names.iter().filter_map(|n| headers.get(*n)?.to_str().ok()).find(|v| is_id(v)).map(str::to_owned)
}

fn encoded(headers: &HeaderMap) -> bool {
    headers.get_all(header::CONTENT_ENCODING).iter().any(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
}

/// What the request body tells while it passes.
#[derive(Default)]
struct Seen {
    model: Mutex<Option<String>>,
    /// the client's connection broke while it was still sending
    broken: AtomicBool,
}

async fn handle(shared: &Arc<Shared>, peer: Peer, req: Request<Incoming>) -> Response<OutBody> {
    if !local_host(req.headers(), shared.port) || req.headers().contains_key(header::ORIGIN) || req.uri().authority().is_some() {
        return refuse(shared, StatusCode::NOT_FOUND);
    }
    let (mut parts, body) = req.into_parts();
    let Some((key, id, rest)) = route(parts.uri.path()) else {
        return refuse(shared, StatusCode::NOT_FOUND);
    };
    let Some(client) = shared.find_client(key) else {
        return refuse(shared, StatusCode::UNAUTHORIZED);
    };
    let Some(upstream) = shared.upstreams.iter().find(|u| u.id == id) else {
        return refuse(shared, StatusCode::NOT_FOUND);
    };
    let mut target = format!("{}{rest}", upstream.base.trim_end_matches('/'));
    if let Some(q) = parts.uri.query() {
        target.push('?');
        target.push_str(q);
    }
    let Ok(uri) = target.parse::<Uri>() else {
        return refuse(shared, StatusCode::NOT_FOUND);
    };

    count(&shared.counters.requests);
    let seen = Arc::new(Seen::default());
    let mut sniff = Sniff { inner: body, scanner: None, left: SNIFF_BYTES, seen: Arc::clone(&seen) };
    let mut record = None;
    if let Some((api, name)) = endpoint(upstream.kind, &parts.method, rest) {
        if !encoded(&parts.headers) {
            sniff.scanner = Some(Scanner::default());
        }
        record = Some(Record::new(shared, client, upstream, api, name, &parts.headers, peer, seen));
    } else {
        count(&shared.counters.passthrough);
    }

    parts.uri = uri;
    parts.version = Version::HTTP_11;
    parts.headers.remove(header::HOST);
    strip_hop_by_hop(&mut parts.headers);
    // counts can only be read from an uncompressed answer, and every client accepts one
    if record.is_some() && parts.headers.contains_key(header::ACCEPT_ENCODING) {
        parts.headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    }
    let head = parts.method == Method::HEAD;

    // if the client goes away here, hyper drops this future: the upstream request is cancelled with
    // it and the record says so
    match shared.client.request(Request::from_parts(parts, sniff)).await {
        Ok(response) => {
            let (mut parts, body) = response.into_parts();
            strip_hop_by_hop(&mut parts.headers);
            parts.version = Version::HTTP_11;
            if let Some(r) = &mut record {
                r.answered(parts.status, &parts.headers);
            }
            let empty = head || matches!(parts.status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED);
            let mut tap = Tap { left: body.size_hint().exact(), inner: body, record };
            if empty || tap.inner.is_end_stream() {
                tap.end();
            }
            Response::from_parts(parts, tap.boxed_unsync())
        }
        Err(e) => {
            count(&shared.counters.upstream_errors);
            if let Some(r) = record {
                r.failed(e.is_connect());
            }
            bad_gateway(upstream.kind)
        }
    }
}

// ───────────────────────────────────────────────── bodies

/// The request body, looked through for its `model` field on the way.
struct Sniff {
    inner: Incoming,
    scanner: Option<Scanner>,
    left: usize,
    seen: Arc<Seen>,
}

impl Sniff {
    fn look(&mut self, data: &[u8]) {
        let Some(scanner) = &mut self.scanner else { return };
        let part = data.get(..self.left).unwrap_or(data);
        self.left -= part.len();
        let mut model = None;
        let ok = catch_unwind(AssertUnwindSafe(|| {
            scanner.push(part, &mut |d| model.clone_from(&d.model));
            model.take().or_else(|| scanner.doc.model.take())
        }));
        let model = ok.unwrap_or_default();
        if model.is_some() || self.left == 0 {
            self.scanner = None;
        }
        if model.is_some() {
            *self.seen.model.lock().unwrap_or_else(PoisonError::into_inner) = model;
        }
    }
}

impl Body for Sniff {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        match &polled {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    self.look(data);
                }
            }
            Poll::Ready(Some(Err(_))) => self.seen.broken.store(true, Ordering::SeqCst),
            _ => {}
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// The response body: every frame is handed on as it arrives, after the accounting has seen it.
struct Tap {
    inner: Incoming,
    record: Option<Record>,
    /// bytes to come, where the upstream stated a length
    left: Option<u64>,
}

impl Tap {
    fn end(&mut self) {
        if let Some(r) = self.record.take() {
            r.ended();
        }
    }
}

impl Body for Tap {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        match &polled {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    if let Some(r) = &mut self.record {
                        r.feed(data);
                    }
                    self.left = self.left.map(|n| n.saturating_sub(data.len() as u64));
                }
                // hyper doesn't ask again once the stated length is through
                if self.left == Some(0) || self.inner.is_end_stream() {
                    self.end();
                }
            }
            Poll::Ready(Some(Err(_))) => {
                if let Some(r) = self.record.take() {
                    r.broke();
                }
            }
            Poll::Ready(None) => self.end(),
            Poll::Pending => {}
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

// ───────────────────────────────────────────────── accounting

/// One request's event in the making. However the request ends, including by being dropped,
/// exactly one event is sent.
struct Record {
    shared: Arc<Shared>,
    event: Option<Box<UsageEvent>>,
    api: Api,
    tally: Tally,
    framer: Option<Framer>,
    http_error: Option<u16>,
    peer: Peer,
    seen: Arc<Seen>,
    gauge: Option<Gauge>,
}

impl Record {
    #[allow(clippy::too_many_arguments)]
    fn new(
        shared: &Arc<Shared>,
        client: &ClientKey,
        upstream: &Upstream,
        api: Api,
        endpoint: &str,
        headers: &HeaderMap,
        peer: Peer,
        seen: Arc<Seen>,
    ) -> Self {
        let event = UsageEvent {
            client_id: client.id.clone(),
            client_name: client.name.clone(),
            peer: None,
            upstream_id: upstream.id.clone(),
            provider: upstream.kind,
            endpoint: endpoint.to_owned(),
            started_ms: now_ms(),
            first_token_ms: None,
            finished_ms: None,
            status: Status::Cancelled,
            model_requested: None,
            model: None,
            provider_id: None,
            request_id: None,
            streaming: false,
            input: None,
            cached_input: None,
            cache_write: None,
            output: None,
            reasoning: None,
            input_includes_cache: api != Api::Anthropic,
            prompt_eval_ms: None,
            eval_ms: None,
            load_ms: None,
            retry_hint: headers.get("x-stainless-retry-count").and_then(|v| v.to_str().ok()?.parse().ok()),
            session: header_id(headers, &["x-claude-code-session-id", "session_id", "session-id", "x-session-id"]),
            native: serde_json::Value::Null,
        };
        Self {
            shared: Arc::clone(shared),
            event: Some(Box::new(event)),
            api,
            tally: Tally::default(),
            framer: None,
            http_error: None,
            peer,
            seen,
            gauge: Some(Gauge::new(shared, |c| &c.active)),
        }
    }

    /// The response's status and headers are here.
    fn answered(&mut self, status: StatusCode, headers: &HeaderMap) {
        let mime = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_ascii_lowercase();
        let format = if mime.starts_with("text/event-stream") {
            Format::Events
        } else if mime.starts_with("application/x-ndjson") {
            Format::Lines
        } else {
            Format::Json
        };
        if let Some(e) = &mut self.event {
            e.request_id = header_id(headers, &["request-id", "x-request-id"]);
            e.streaming = format != Format::Json;
        }
        if status.as_u16() >= 400 {
            self.http_error = Some(status.as_u16());
        } else if encoded(headers) {
            count(&self.shared.counters.unparsed_encoded);
        } else {
            self.framer = Some(Framer::new(format));
        }
    }

    fn feed(&mut self, data: &[u8]) {
        let Some(mut framer) = self.framer.take() else { return };
        let (api, tally) = (self.api, &mut self.tally);
        // a defect in here must not break the answer: accounting stops, forwarding goes on
        let ok = catch_unwind(AssertUnwindSafe(|| framer.push(data, &mut |found| tally.add(api, &found)))).is_ok();
        let failures = std::mem::take(&mut framer.failures) + u64::from(!ok);
        self.shared.counters.parse_failures.fetch_add(failures, Ordering::Relaxed);
        if ok {
            self.framer = Some(framer);
        }
        if self.tally.first
            && let Some(e) = &mut self.event
            && e.streaming
            && e.first_token_ms.is_none()
        {
            e.first_token_ms = Some(now_ms());
        }
    }

    /// The upstream's answer ended as HTTP says it should.
    fn ended(mut self) {
        let streaming = self.event.as_ref().is_some_and(|e| e.streaming);
        // a stream that ends without its last event was given up by the provider. OpenAI-compatible
        // chat servers don't all send [DONE], so that one can't be told.
        let must_complete = streaming && self.framer.is_some() && matches!(self.api, Api::Ollama | Api::Responses | Api::Anthropic);
        let status = if self.tally.failed || (must_complete && !self.tally.complete) { Status::Interrupted } else { Status::Ok };
        self.send(status);
    }

    /// The upstream's connection broke in the middle of the answer.
    fn broke(mut self) {
        self.send(Status::Interrupted);
    }

    /// No answer at all.
    fn failed(mut self, connecting: bool) {
        let status = if self.seen.broken.load(Ordering::SeqCst) {
            Status::Cancelled
        } else if connecting {
            Status::UpstreamUnreachable
        } else {
            Status::Interrupted
        };
        self.send(status);
    }

    fn send(&mut self, status: Status) {
        let Some(mut e) = self.event.take() else { return };
        let t = std::mem::take(&mut self.tally);
        e.finished_ms = Some(now_ms());
        e.status = match self.http_error {
            Some(code) => Status::HttpError(code),
            // the provider had finished; clients often hang up right after the last event
            None if t.complete && !t.failed => Status::Ok,
            None => status,
        };
        e.model_requested = self.seen.model.lock().unwrap_or_else(PoisonError::into_inner).take();
        e.model = t.model;
        e.provider_id = t.id;
        e.input = t.input;
        e.cached_input = t.cached;
        e.cache_write = t.cache_write;
        e.output = t.output;
        e.reasoning = t.reasoning;
        e.prompt_eval_ms = t.prompt_eval_ms;
        e.eval_ms = t.eval_ms;
        e.load_ms = t.load_ms;
        e.native = serde_json::Value::Object(t.native);
        let mut pending = Pending { shared: Arc::clone(&self.shared), event: Some(e), _gauge: self.gauge.take() };
        let mut peer = self.peer.clone();
        // the lookup is settled once its sender is gone
        if peer.has_changed().is_err() || self.shared.stopping.load(Ordering::SeqCst) {
            pending.set_peer(&peer);
            return;
        }
        self.shared.handle.spawn(async move {
            let _ = tokio::time::timeout(PEER_WAIT, peer.changed()).await;
            pending.set_peer(&peer);
        });
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        let stopping = self.shared.stopping.load(Ordering::SeqCst);
        self.send(if stopping { Status::Interrupted } else { Status::Cancelled });
    }
}

/// A finished event that may still wait for its process. Dropping it sends it, so that not even a
/// gateway being stopped loses one.
struct Pending {
    shared: Arc<Shared>,
    event: Option<Box<UsageEvent>>,
    _gauge: Option<Gauge>,
}

impl Pending {
    fn set_peer(&mut self, peer: &Peer) {
        if let Some(e) = &mut self.event {
            e.peer.clone_from(&peer.borrow());
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let Some(event) = self.event.take() else { return };
        let c = &self.shared.counters;
        // never waits: a slow receiver loses events, not time
        count(if self.shared.sink.try_send(*event).is_ok() { &c.events } else { &c.dropped_events });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn routes_and_endpoints() {
        assert_eq!(route("/k/abc/ollama/api/chat"), Some(("abc", "ollama", "/api/chat")));
        assert_eq!(route("/k/abc/ollama"), Some(("abc", "ollama", "/")));
        assert_eq!(route("/k/abc//x"), Some(("abc", "", "/x")));
        assert_eq!(route("/k/abc"), None);
        assert_eq!(route("/api/chat"), None);
        let name = |k, p| endpoint(k, &Method::POST, p).map(|e| e.1);
        assert_eq!(name(Kind::Ollama, "/v1/messages"), Some("/v1/messages"));
        assert_eq!(name(Kind::Ollama, "/api/show"), None);
        assert_eq!(name(Kind::Ollama, "/api/embeddings"), None);
        assert_eq!(name(Kind::OpenAi, "/openai/v1/chat/completions"), Some("/v1/chat/completions"));
        assert_eq!(name(Kind::Anthropic, "/v1/messages/count_tokens"), None);
        assert_eq!(endpoint(Kind::OpenAi, &Method::GET, "/v1/responses"), None);
    }

    #[test]
    fn host_must_be_this_computer() {
        let ok = |h: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::HOST, h.parse().unwrap());
            local_host(&m, 4000)
        };
        assert!(ok("127.0.0.1:4000") && ok("LOCALHOST:4000") && ok("[::1]:4000") && ok("localhost"));
        assert!(!ok("evil.example:4000") && !ok("127.0.0.1.evil.example:4000") && !ok("127.0.0.1:80") && !ok("localhost:4000x"));
        assert!(!local_host(&HeaderMap::new(), 4000));
    }

    #[test]
    fn bases() {
        assert!(valid_base("http://127.0.0.1:11434") && valid_base("https://host/openai/") && valid_base("http://[::1]:1"));
        assert!(!valid_base("ftp://x") && !valid_base("https://user:pw@host") && !valid_base("https://h/?k=1") && !valid_base("host:80") && !valid_base("https://h/#a"));
        assert!(points_at("http://localhost:4000", 4000) && !points_at("http://localhost:4001", 4000));
    }
}
