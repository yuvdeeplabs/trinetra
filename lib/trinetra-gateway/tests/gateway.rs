//! The gateway against deterministic fake upstreams that speak raw HTTP/1.1 over a socket, so that
//! both what the upstream received and what the client received can be compared byte for byte.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stderr, clippy::many_single_char_names)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use trinetra_gateway::{ClientKey, Config, Gateway, Identify, Kind, PeerProcess, Status, Upstream, UsageEvent, new_key};

const KEY: &str = "test-key-KEYMARK-0123456789";
/// Placed in prompts, outputs, tool arguments, headers, query strings and error bodies.
const MARKS: [&str; 7] = ["KEYMARK", "PROMPTMARK", "OUTPUTMARK", "TOOLMARK", "AUTHMARK", "QUERYMARK", "ERRORMARK"];
const WAIT: Duration = Duration::from_secs(10);

/// One step of a scripted answer.
#[derive(Clone)]
enum Do {
    Send(Vec<u8>),
    Sleep(u64),
    /// wait until the client side is gone, then set `Fake::gone`
    AwaitClose,
    /// close at once
    Die,
}

struct Fake {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    /// raw requests as received
    got: Arc<Mutex<Vec<Vec<u8>>>>,
    gone: Arc<AtomicBool>,
}

/// Reads one request: head plus a body framed by content-length or chunks.
async fn read_request(s: &mut TcpStream) -> Option<Vec<u8>> {
    let mut all = Vec::new();
    let mut buf = vec![0; 65536];
    loop {
        if let Some(end) = find(&all, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
            let body = all.len() - end - 4;
            let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")?.trim().parse::<usize>().ok());
            let done = match length {
                Some(n) => body >= n,
                None if head.contains("transfer-encoding: chunked") => all.ends_with(b"0\r\n\r\n"),
                None => true,
            };
            if done {
                return Some(all);
            }
        }
        match s.read(&mut buf).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => all.extend_from_slice(&buf[..n]),
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

async fn fake(script: Vec<Do>) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let f = Fake { addr: listener.local_addr().unwrap(), hits: Arc::default(), got: Arc::default(), gone: Arc::default() };
    let (hits, got, gone) = (f.hits.clone(), f.got.clone(), f.gone.clone());
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.set_nodelay(true);
            let (script, hits, got, gone) = (script.clone(), hits.clone(), got.clone(), gone.clone());
            tokio::spawn(async move {
                while let Some(req) = read_request(&mut s).await {
                    hits.fetch_add(1, Ordering::SeqCst);
                    got.lock().unwrap().push(req);
                    for step in &script {
                        match step {
                            Do::Send(b) => {
                                if s.write_all(b).await.is_err() {
                                    gone.store(true, Ordering::SeqCst);
                                    return;
                                }
                            }
                            Do::Sleep(ms) => tokio::time::sleep(Duration::from_millis(*ms)).await,
                            Do::AwaitClose => {
                                let mut b = [0; 16];
                                if matches!(tokio::time::timeout(WAIT, s.read(&mut b)).await, Ok(Ok(0) | Err(_))) {
                                    gone.store(true, Ordering::SeqCst);
                                }
                                return;
                            }
                            Do::Die => return,
                        }
                    }
                }
            });
        }
    });
    f
}

struct Rig {
    gw: Gateway,
    rx: Receiver<UsageEvent>,
}

fn start(upstreams: Vec<(&str, Kind, String)>, queue: usize, identify: Option<Identify>) -> Rig {
    let (tx, rx) = sync_channel(queue);
    let cfg = Config {
        port: 0,
        fixed: false,
        upstreams: upstreams.into_iter().map(|(id, kind, base)| Upstream { id: id.into(), kind, base }).collect(),
        clients: vec![
            ClientKey { id: "other".into(), name: "Other".into(), key: new_key().unwrap() },
            ClientKey { id: "c1".into(), name: "Client".into(), key: KEY.into() },
        ],
    };
    assert!(!format!("{cfg:?}").contains("KEYMARK"));
    Rig { gw: Gateway::start(cfg, tx, identify).unwrap(), rx }
}

fn rig(kind: Kind, f: &Fake) -> Rig {
    start(vec![("up", kind, format!("http://{}", f.addr))], 64, None)
}

impl Rig {
    /// The next event, checked for leaks together with everything else the gateway says.
    fn event(&self) -> UsageEvent {
        let e = self.rx.recv_timeout(WAIT).expect("an event");
        clean(&serde_json::to_string(&e).unwrap());
        clean(&format!("{e:?} {:?} {}", self.gw, serde_json::to_string(&self.gw.stats()).unwrap()));
        e
    }
    fn no_event(&self) {
        assert!(self.rx.recv_timeout(Duration::from_millis(100)).is_err());
    }
}

fn clean(text: &str) {
    for m in MARKS {
        assert!(!text.contains(m), "{m} leaked: {text}");
    }
}

fn request(rig: &Rig, path: &str, body: &str) -> Vec<u8> {
    format!(
        "POST /k/{KEY}/up{path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAuthorization: Bearer AUTHMARK\r\nX-Api-Key: AUTHMARK\r\nAccept-Encoding: gzip, br\r\nX-Stainless-Retry-Count: 2\r\nSession_id: 0199-abcd-session\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        rig.gw.addr(),
        body.len()
    )
    .into_bytes()
}

/// Sends raw bytes and returns everything received until the gateway closes.
async fn raw(rig: &Rig, bytes: &[u8]) -> Vec<u8> {
    raw_to(rig.gw.addr(), bytes).await
}

async fn raw_to(addr: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(bytes).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(WAIT, s.read_to_end(&mut out)).await.expect("the gateway closes");
    out
}

fn split(message: &[u8]) -> (String, Vec<u8>) {
    let end = find(message, b"\r\n\r\n").unwrap();
    (String::from_utf8(message[..end].to_vec()).unwrap(), message[end + 4..].to_vec())
}

fn unchunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(n) = find(b, b"\r\n") {
        let len = usize::from_str_radix(std::str::from_utf8(&b[..n]).unwrap(), 16).unwrap();
        if len == 0 {
            break;
        }
        out.extend_from_slice(&b[n + 2..n + 2 + len]);
        b = &b[n + 4 + len..];
    }
    out
}

fn with_length(status: &str, mime: &str, extra: &str, body: &str) -> Vec<Do> {
    vec![Do::Send(format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes())]
}

fn stream_head(mime: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nTransfer-Encoding: chunked\r\nrequest-id: req_abc\r\nX-Request-Id: other\r\n\r\n").into_bytes()
}

fn chunk(data: &[u8]) -> Vec<u8> {
    let mut v = format!("{:x}\r\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend_from_slice(b"\r\n");
    v
}

/// A complete stream in pieces of `size` bytes, which cut lines and characters in two.
fn streamed(mime: &str, body: &str, size: usize) -> Vec<Do> {
    let mut v = vec![Do::Send(stream_head(mime))];
    v.extend(body.as_bytes().chunks(size).map(|c| Do::Send(chunk(c))));
    v.push(Do::Send(b"0\r\n\r\n".to_vec()));
    v
}

const OLLAMA: &str = "{\"model\":\"qwen:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"OUTPUTMARK \u{1f600}\"},\"done\":false}\n{\"model\":\"qwen:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"f\",\"arguments\":{\"a\":\"TOOLMARK\"}}}]},\"done\":false}\n{\"model\":\"qwen:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"total_duration\":9000000,\"load_duration\":1000000,\"prompt_eval_count\":30,\"prompt_eval_cached_count\":20,\"prompt_eval_duration\":2000000,\"eval_count\":12,\"eval_duration\":5000000}\n";
const CHAT: &str = "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-x\",\"choices\":[{\"delta\":{\"content\":\"OUTPUTMARK \u{e9}\"}}],\"usage\":null}\n\ndata: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-x\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"arguments\":\"{\\\"q\\\":\\\"TOOLMARK\\\"}\"}}]}}],\"usage\":null}\n\ndata: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-x\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":50,\"total_tokens\":150,\"prompt_tokens_details\":{\"cached_tokens\":64},\"completion_tokens_details\":{\"reasoning_tokens\":7}}}\n\ndata: [DONE]\n\n";
const RESPONSES: &str = "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-y\",\"instructions\":\"PROMPTMARK\",\"usage\":null}}\n\nevent: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"OUTPUTMARK \u{4f60}\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"model\":\"gpt-y\",\"output\":[{\"type\":\"function_call\",\"arguments\":\"TOOLMARK\"}],\"usage\":{\"input_tokens\":200,\"input_tokens_details\":{\"cached_tokens\":128},\"output_tokens\":30,\"output_tokens_details\":{\"reasoning_tokens\":10},\"total_tokens\":230}}}\n\n";
const MESSAGES: &str = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-x\",\"content\":[],\"usage\":{\"input_tokens\":5,\"cache_creation_input_tokens\":10,\"cache_read_input_tokens\":1000,\"output_tokens\":1}}}\n\n: comment\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"OUTPUTMARK \u{1f600}\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"p\\\":\\\"TOOLMARK\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":77}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

const PROMPT: &str = "{\"messages\":[{\"role\":\"user\",\"content\":\"PROMPTMARK \u{e9}\"}],\"model\":\"asked-for\",\"stream\":true}";

type Counts = (Option<u64>, Option<u64>, Option<u64>, Option<u64>, Option<u64>);

#[tokio::test(flavor = "multi_thread")]
async fn streams_of_every_provider_at_every_kind_of_split() {
    let cases: [(Kind, &str, &str, &str, Counts, &str, bool); 6] = [
        (Kind::Ollama, "/api/chat", "application/x-ndjson", OLLAMA, (Some(30), Some(20), None, Some(12), None), "", true),
        (Kind::OpenAi, "/v1/chat/completions", "text/event-stream", CHAT, (Some(100), Some(64), None, Some(50), Some(7)), "chatcmpl-1", true),
        (Kind::OpenAi, "/v1/responses", "text/event-stream; charset=utf-8", RESPONSES, (Some(200), Some(128), None, Some(30), Some(10)), "resp_1", true),
        (Kind::Anthropic, "/v1/messages", "text/event-stream", MESSAGES, (Some(5), Some(1000), Some(10), Some(77), None), "msg_1", false),
        (Kind::Ollama, "/v1/messages", "text/event-stream", MESSAGES, (Some(5), Some(1000), Some(10), Some(77), None), "msg_1", false),
        (Kind::Ollama, "/v1/chat/completions", "text/event-stream", CHAT, (Some(100), Some(64), None, Some(50), Some(7)), "chatcmpl-1", true),
    ];
    for (kind, path, mime, body, counts, id, includes) in cases {
        for size in [1, 3, 17, 4096] {
            let f = fake(streamed(mime, body, size)).await;
            let r = rig(kind, &f);
            let answer = raw(&r, &request(&r, &format!("{path}?k=QUERYMARK"), PROMPT)).await;
            let (head, got) = split(&answer);
            assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
            assert_eq!(unchunk(&got), body.as_bytes(), "the answer is forwarded byte for byte");
            let e = r.event();
            assert_eq!((e.input, e.cached_input, e.cache_write, e.output, e.reasoning), counts, "{path} {size}");
            assert_eq!((e.status, e.streaming, e.input_includes_cache), (Status::Ok, true, includes));
            assert_eq!((e.endpoint.as_str(), e.client_id.as_str(), e.upstream_id.as_str(), e.provider), (path, "c1", "up", kind));
            assert_eq!(e.model_requested.as_deref(), Some("asked-for"));
            assert_eq!(e.provider_id.as_deref().unwrap_or(""), id);
            assert_eq!(e.request_id.as_deref(), Some("req_abc"));
            assert_eq!((e.retry_hint, e.session.as_deref()), (Some(2), Some("0199-abcd-session")));
            assert!(e.first_token_ms.unwrap() >= e.started_ms && e.finished_ms.unwrap() >= e.first_token_ms.unwrap());
            if path == "/api/chat" {
                assert_eq!((e.prompt_eval_ms, e.eval_ms, e.load_ms, e.model.as_deref()), (Some(2.0), Some(5.0), Some(1.0), Some("qwen:latest")));
            }
            assert_eq!(f.hits.load(Ordering::SeqCst), 1);
            r.no_event();
            assert!(r.gw.stop(WAIT));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_answers() {
    let cases = [
        (Kind::Ollama, "/api/generate", r#"{"model":"m","response":"OUTPUTMARK","done":true,"prompt_eval_count":3,"eval_count":4}"#, (Some(3), Some(4))),
        (Kind::Ollama, "/api/embed", r#"{"model":"m","embeddings":[[0.1,-2e3]],"total_duration":5,"prompt_eval_count":8}"#, (Some(8), None)),
        (Kind::OpenAi, "/v1/embeddings", r#"{"model":"m","data":[{"embedding":[1,2]}],"usage":{"prompt_tokens":9,"total_tokens":9}}"#, (Some(9), None)),
        (Kind::OpenAi, "/v1/responses", r#"{"id":"resp_2","model":"m","output":[{"text":"OUTPUTMARK"}],"usage":{"input_tokens":1,"output_tokens":2}}"#, (Some(1), Some(2))),
        (Kind::Anthropic, "/v1/messages", r#"{"id":"msg_2","type":"message","model":"m","content":[{"text":"OUTPUTMARK"}],"usage":{"input_tokens":1,"output_tokens":2}}"#, (Some(1), Some(2))),
        // a server that says nothing about usage
        (Kind::OpenAi, "/v1/chat/completions", r#"{"id":"chatcmpl-2","model":"m","choices":[]}"#, (None, None)),
    ];
    for (kind, path, body, counts) in cases {
        let f = fake(with_length("200 OK", "application/json", "", body)).await;
        let r = rig(kind, &f);
        assert_eq!(split(&raw(&r, &request(&r, path, PROMPT)).await).1, body.as_bytes());
        let e = r.event();
        assert_eq!(((e.input, e.output), e.status, e.streaming, e.first_token_ms), (counts, Status::Ok, false, None), "{path}");
        assert_eq!(e.model.as_deref(), Some("m"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_request_arrives_unchanged() {
    let f = fake(with_length("200 OK", "application/json", "X-MiXed: Kept\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nConnection: X-Hop\r\nX-Hop: 1\r\n", "{}")).await;
    let r = rig(Kind::OpenAi, &f);
    // a body beyond the part that is looked through, sent in chunks
    let body = format!("{{\"x\":\"{}\",\"model\":\"late\"}}", "PROMPTMARK\u{e9}".repeat(40_000));
    let mut req = format!("POST /k/{KEY}/up/v1/chat/completions?a=%2F&b=QUERYMARK HTTP/1.1\r\nHost: localhost\r\nX-CuStom: v\r\nAccept-Encoding: zstd\r\nTE: trailers\r\nConnection: close, X-Drop\r\nX-Drop: 1\r\nTransfer-Encoding: chunked\r\n\r\n").into_bytes();
    for part in body.as_bytes().chunks(10_007) {
        req.extend(chunk(part));
    }
    req.extend(b"0\r\n\r\n");
    let (head, _) = split(&raw(&r, &req).await);
    assert!(head.contains("X-MiXed: Kept\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2"), "{head}");
    assert!(!head.to_lowercase().contains("x-hop") && !head.to_lowercase().contains("\r\ndate:"), "{head}");
    let (head, got) = split(&f.got.lock().unwrap()[0]);
    assert_eq!(unchunk(&got), body.as_bytes());
    let (first, rest) = head.split_once("\r\n").unwrap();
    assert_eq!(first, "POST /v1/chat/completions?a=%2F&b=QUERYMARK HTTP/1.1");
    let host = format!("Host: {}", f.addr);
    let mut lines: Vec<_> = rest.split("\r\n").collect();
    let mut expected = vec!["Accept-Encoding: identity", "X-CuStom: v", host.as_str(), "Transfer-Encoding: chunked"];
    lines.sort_unstable();
    expected.sort_unstable();
    assert_eq!(lines, expected, "nothing added, nothing lost, spelling kept");
    assert_eq!(r.event().model_requested, None, "beyond the part looked through");
}

#[tokio::test(flavor = "multi_thread")]
async fn trailers_reach_a_client_that_asks_for_them() {
    let mut script = vec![Do::Send(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTrailer: X-Sum\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec())];
    script.push(Do::Send(chunk(CHAT.as_bytes())));
    script.push(Do::Send(b"0\r\nX-Sum: 42\r\n\r\n".to_vec()));
    let f = fake(script).await;
    let r = rig(Kind::OpenAi, &f);
    let req = String::from_utf8(request(&r, "/v1/chat/completions", PROMPT)).unwrap().replace("Connection: close", "TE: trailers\r\nConnection: close");
    let answer = String::from_utf8(raw(&r, req.as_bytes()).await).unwrap().to_lowercase();
    assert!(answer.ends_with("0\r\nx-sum: 42\r\n\r\n"), "{answer}");
    assert_eq!(r.event().output, Some(50));
}

#[tokio::test(flavor = "multi_thread")]
async fn chunks_are_passed_on_at_once() {
    let mut script = vec![Do::Send(stream_head("text/event-stream"))];
    for _ in 0..5 {
        script.push(Do::Send(chunk(b"data: {}\n\n")));
        script.push(Do::Sleep(100));
    }
    script.push(Do::Send(b"0\r\n\r\n".to_vec()));
    let f = fake(script).await;
    let r = rig(Kind::OpenAi, &f);
    let mut s = TcpStream::connect(r.gw.addr()).await.unwrap();
    s.write_all(&request(&r, "/v1/chat/completions", PROMPT)).await.unwrap();
    let mut arrivals = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let n = s.read(&mut buf).await.unwrap();
        if n == 0 {
            break;
        }
        if find(&buf[..n], b"data:").is_some() {
            arrivals.push(Instant::now());
        }
    }
    assert_eq!(arrivals.len(), 5, "no chunks were merged");
    assert!(arrivals.windows(2).all(|w| w[1] - w[0] > Duration::from_millis(40)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_leaves_cancels_the_upstream() {
    // in the middle of the answer: what was known is reported
    let part = &MESSAGES[..MESSAGES.find("event: message_delta").unwrap()];
    let f = fake(vec![Do::Send(stream_head("text/event-stream")), Do::Send(chunk(part.as_bytes())), Do::AwaitClose]).await;
    let r = rig(Kind::Anthropic, &f);
    let mut s = TcpStream::connect(r.gw.addr()).await.unwrap();
    s.write_all(&request(&r, "/v1/messages", PROMPT)).await.unwrap();
    let mut seen = Vec::new();
    while find(&seen, b"TOOLMARK").is_none() {
        s.read_buf(&mut seen).await.unwrap();
    }
    drop(s);
    let e = r.event();
    assert_eq!((e.status, e.input, e.cached_input, e.output), (Status::Cancelled, Some(5), Some(1000), Some(1)));
    until(|| f.gone.load(Ordering::SeqCst)).await;

    // before the upstream has said anything, as while a model loads
    let f = fake(vec![Do::AwaitClose]).await;
    let r = rig(Kind::Ollama, &f);
    let mut s = TcpStream::connect(r.gw.addr()).await.unwrap();
    s.write_all(&request(&r, "/api/chat", PROMPT)).await.unwrap();
    until(|| f.hits.load(Ordering::SeqCst) == 1).await;
    drop(s);
    let e = r.event();
    assert_eq!((e.status, e.input, e.model_requested.as_deref()), (Status::Cancelled, None, Some("asked-for")));
    until(|| f.gone.load(Ordering::SeqCst)).await;
    until(|| r.gw.stats().active == 0 && r.gw.stats().connections == 0).await;
}

async fn until(done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hanging_up_after_the_last_event_is_not_a_cancellation() {
    let f = fake(vec![Do::Send(stream_head("text/event-stream")), Do::Send(chunk(CHAT.as_bytes())), Do::AwaitClose]).await;
    let r = rig(Kind::OpenAi, &f);
    let mut s = TcpStream::connect(r.gw.addr()).await.unwrap();
    s.write_all(&request(&r, "/v1/chat/completions", PROMPT)).await.unwrap();
    let mut seen = Vec::new();
    while find(&seen, b"[DONE]").is_none() {
        s.read_buf(&mut seen).await.unwrap();
    }
    drop(s);
    let e = r.event();
    assert_eq!((e.status, e.output), (Status::Ok, Some(50)));
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_pass_through_and_nothing_is_sent_twice() {
    for (status, code) in [("400 Bad Request", 400), ("429 Too Many Requests", 429), ("529 Overloaded", 529), ("503 Service Unavailable", 503)] {
        let body = r#"{"error":{"message":"ERRORMARK","type":"x"},"usage":{"input_tokens":5}}"#;
        let f = fake(with_length(status, "application/json", "Retry-After: 1\r\n", body)).await;
        let r = rig(Kind::Anthropic, &f);
        let (head, got) = split(&raw(&r, &request(&r, "/v1/messages", PROMPT)).await);
        assert!(head.starts_with(&format!("HTTP/1.1 {status}\r\n")) && head.contains("Retry-After: 1"), "{head}");
        assert_eq!(got, body.as_bytes());
        let e = r.event();
        assert_eq!((e.status, e.input), (Status::HttpError(code), None));
        assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    }
    // a redirect is the client's business
    let f = fake(with_length("307 Temporary Redirect", "text/plain", "Location: http://127.0.0.1:9/\r\n", "")).await;
    let r = rig(Kind::OpenAi, &f);
    assert!(split(&raw(&r, &request(&r, "/v1/responses", PROMPT)).await).0.starts_with("HTTP/1.1 307"));
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn upstream_failures() {
    // nobody listens
    let port = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    for (kind, path) in [(Kind::Ollama, "/api/chat"), (Kind::OpenAi, "/v1/responses"), (Kind::Anthropic, "/v1/messages")] {
        let r = start(vec![("up", kind, format!("http://127.0.0.1:{port}"))], 8, None);
        let answer = String::from_utf8(raw(&r, &request(&r, path, PROMPT)).await).unwrap();
        assert!(answer.starts_with("HTTP/1.1 502"), "{answer}");
        clean(&answer);
        serde_json::from_str::<serde_json::Value>(answer.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(r.event().status, Status::UpstreamUnreachable);
        assert_eq!(r.gw.stats().upstream_errors, 1);
    }
    // closes without an answer: not retried
    let f = fake(vec![Do::Die]).await;
    let r = rig(Kind::OpenAi, &f);
    assert!(raw(&r, &request(&r, "/v1/chat/completions", PROMPT)).await.starts_with(b"HTTP/1.1 502"));
    assert_eq!(r.event().status, Status::Interrupted);
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    // dies in the middle: the client sees a broken stream, not a clean end
    let beginning = &MESSAGES.as_bytes()[..300];
    let f = fake(vec![Do::Send(stream_head("text/event-stream")), Do::Send(chunk(beginning)), Do::Sleep(50), Do::Die]).await;
    let r = rig(Kind::Anthropic, &f);
    let answer = raw(&r, &request(&r, "/v1/messages", PROMPT)).await;
    assert!(!answer.ends_with(b"0\r\n\r\n"));
    let e = r.event();
    assert_eq!((e.status, e.input), (Status::Interrupted, Some(5)));
    assert_eq!(f.hits.load(Ordering::SeqCst), 1);
    // ends cleanly, but the provider never finished the answer
    let f = fake(streamed("text/event-stream", &MESSAGES[..MESSAGES.find("event: message_delta").unwrap()], 50)).await;
    let r = rig(Kind::Anthropic, &f);
    raw(&r, &request(&r, "/v1/messages", PROMPT)).await;
    assert_eq!(r.event().status, Status::Interrupted);
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_answers_are_forwarded_without_counts() {
    let f = fake(with_length("200 OK", "application/json", "Content-Encoding: gzip\r\n", "\u{1f}pretend gzip")).await;
    let r = rig(Kind::OpenAi, &f);
    let (head, body) = split(&raw(&r, &request(&r, "/v1/responses", PROMPT)).await);
    assert!(head.contains("Content-Encoding: gzip") && body == "\u{1f}pretend gzip".as_bytes());
    let e = r.event();
    assert_eq!((e.status, e.input, r.gw.stats().unparsed_encoded), (Status::Ok, None, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_known_local_clients_get_through() {
    let f = fake(with_length("200 OK", "application/json", "", "{}")).await;
    let r = rig(Kind::OpenAi, &f);
    let a = r.gw.addr();
    let get = |path: &str, headers: &str| format!("GET {path} HTTP/1.1\r\n{headers}Connection: close\r\n\r\n").into_bytes();
    let host = format!("Host: {a}\r\n");
    let good = format!("/k/{KEY}/up/v1/models");
    let cases = [
        (get("/", &host), "404"),
        (get("/v1/models", &host), "404"),
        (get("/k/wrong-key-0123456789/up/v1/models", &host), "401"),
        (get(&format!("/k/{}/up/v1/models", &KEY[..KEY.len() - 1]), &host), "401"),
        (get("/k//up/v1/models", &host), "401"),
        (get(&format!("/k/{KEY}/nope/v1/models"), &host), "404"),
        (get(&good, &format!("{host}Origin: https://evil.example\r\n")), "404"),
        (get(&good, &format!("{host}Origin: null\r\n")), "404"),
        (get(&good, "Host: evil.example\r\n"), "404"),
        (get(&good, &format!("Host: evil.example:{}\r\n", a.port())), "404"),
        (get(&good, ""), "404"),
        (get(&format!("http://{a}{good}"), &host), "404"),
    ];
    let n = cases.len() as u64;
    for (req, code) in cases {
        let answer = String::from_utf8(raw(&r, &req).await).unwrap();
        assert!(answer.starts_with(&format!("HTTP/1.1 {code} ")), "{answer}");
        assert!(!answer.contains("/k/") && !answer.to_lowercase().contains("access-control") && answer.len() < 200, "{answer}");
        clean(&answer);
    }
    let preflight = format!("OPTIONS {good} HTTP/1.1\r\n{host}Origin: http://localhost:3000\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n");
    assert!(raw(&r, preflight.as_bytes()).await.starts_with(b"HTTP/1.1 404"));
    let huge = get(&good, &format!("{host}X-Big: {}\r\n", "a".repeat(80 << 10)));
    let answer = raw(&r, &huge).await;
    assert!(answer.is_empty() || answer.starts_with(b"HTTP/1.1 431"));
    assert_eq!(f.hits.load(Ordering::SeqCst), 0);
    assert_eq!(r.gw.stats().rejected, n + 1);
    // and a permitted request without usage passes without an event
    assert!(raw(&r, &get(&good, &host)).await.starts_with(b"HTTP/1.1 200"));
    assert_eq!((r.gw.stats().passthrough, r.gw.stats().requests), (1, 1));
    r.no_event();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_or_closed_sink_never_delays_an_answer() {
    let f = fake(streamed("text/event-stream", CHAT, 64)).await;
    let r = start(vec![("up", Kind::OpenAi, format!("http://{}", f.addr))], 1, None);
    for _ in 0..5 {
        assert_eq!(unchunk(&split(&raw(&r, &request(&r, "/v1/chat/completions", PROMPT)).await).1), CHAT.as_bytes());
    }
    until(|| r.gw.stats().dropped_events == 4).await;
    assert_eq!(r.gw.stats().events, 1);
    let Rig { gw, rx } = r;
    drop(rx);
    let r = Rig { gw, rx: sync_channel(1).1 };
    assert_eq!(unchunk(&split(&raw(&r, &request(&r, "/v1/chat/completions", PROMPT)).await).1), CHAT.as_bytes());
    until(|| r.gw.stats().dropped_events == 5).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_or_broken_process_lookup_never_delays_an_answer() {
    let f = fake(with_length("200 OK", "application/json", "", r#"{"usage":{"input_tokens":1}}"#)).await;
    let up = || vec![("up", Kind::OpenAi, format!("http://{}", f.addr))];
    let found = PeerProcess { pid: 7, start_ms: Some(1), exe: None, name: "tool".into() };
    let answer = found.clone();
    let slow: Identify = Arc::new(move |a| {
        assert!(a.ip().is_loopback());
        std::thread::sleep(Duration::from_millis(600));
        Some(answer.clone())
    });
    let r = start(up(), 8, Some(slow));
    let t = Instant::now();
    raw(&r, &request(&r, "/v1/responses", PROMPT)).await;
    assert!(t.elapsed() < Duration::from_millis(400), "{:?}", t.elapsed());
    assert_eq!(r.event().peer, Some(found));
    let broken: Identify = Arc::new(|_| std::panic::resume_unwind(Box::new(())));
    let r = start(up(), 8, Some(broken));
    raw(&r, &request(&r, "/v1/responses", PROMPT)).await;
    assert_eq!(r.event().peer, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_requests_at_once() {
    let mut script = streamed("text/event-stream", MESSAGES, 40);
    script.insert(1, Do::Sleep(150));
    let f = fake(script).await;
    let r = start(vec![("up", Kind::Anthropic, format!("http://{}", f.addr))], 1000, None);
    let (addr, req) = (r.gw.addr(), Arc::new(request(&r, "/v1/messages", PROMPT)));
    // more than the connection limit: the rest waits its turn
    let tasks: Vec<_> = (0..300)
        .map(|_| {
            let req = req.clone();
            tokio::spawn(async move { unchunk(&split(&raw_to(addr, &req).await).1) == MESSAGES.as_bytes() })
        })
        .collect();
    let mut peak = 0;
    for t in tasks {
        peak = peak.max(r.gw.stats().connections);
        assert!(t.await.unwrap());
    }
    assert!((2..=256).contains(&peak), "{peak}");
    for _ in 0..300 {
        assert_eq!(r.event().output, Some(77));
    }
    assert_eq!(f.hits.load(Ordering::SeqCst), 300);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping() {
    let f = fake(vec![Do::Send(stream_head("text/event-stream")), Do::Send(chunk(b"data: {\"id\":\"chatcmpl-9\"}\n\n")), Do::Sleep(400), Do::Send(b"0\r\n\r\n".to_vec())]).await;
    // a running answer may finish
    let r = rig(Kind::OpenAi, &f);
    let (addr, req) = (r.gw.addr(), request(&r, "/v1/chat/completions", PROMPT));
    let run = |req: Vec<u8>| async move {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&req).await.unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        out
    };
    let task = tokio::spawn(run(req));
    until(|| r.gw.stats().active == 1).await;
    assert!(tokio::task::spawn_blocking(move || r.gw.stop(WAIT)).await.unwrap());
    assert!(task.await.unwrap().ends_with(b"0\r\n\r\n"));
    assert!(TcpStream::connect(addr).await.is_err());

    // one that takes too long is cut off, and still reported
    let f = fake(vec![Do::Send(stream_head("text/event-stream")), Do::Send(chunk(b"data: {\"id\":\"chatcmpl-9\"}\n\n")), Do::AwaitClose]).await;
    let r = rig(Kind::OpenAi, &f);
    let (addr, req) = (r.gw.addr(), request(&r, "/v1/chat/completions", PROMPT));
    let task = tokio::spawn(async move {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&req).await.unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
    });
    until(|| f.hits.load(Ordering::SeqCst) == 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let Rig { gw, rx } = r;
    assert!(!gw.stop(Duration::from_millis(50)));
    let e = rx.recv_timeout(WAIT).unwrap();
    assert_eq!((e.status, e.provider_id.as_deref()), (Status::Interrupted, Some("chatcmpl-9")));
    task.await.unwrap();
}

#[test]
fn configuration_is_checked() {
    let start = |port, fixed, base: &str, key: &str| {
        let (tx, _rx) = sync_channel(1);
        let cfg = Config {
            port,
            fixed,
            upstreams: vec![Upstream { id: "up".into(), kind: Kind::Ollama, base: base.into() }],
            clients: vec![ClientKey { id: "c".into(), name: "c".into(), key: key.into() }],
        };
        Gateway::start(cfg, tx, None).map(|g| g.addr())
    };
    assert!(start(0, true, "http://127.0.0.1:1", KEY).unwrap().ip().is_loopback());
    for (base, key) in [("http://u:AUTHMARK@h", KEY), ("ftp://h", KEY), ("http://h", "KEYMARK"), ("http://h", "KEYMARK/with/slashes")] {
        clean(&start(0, false, base, key).unwrap_err());
    }
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    assert!(start(port, true, "http://h", KEY).is_err());
    assert_ne!(start(port, false, "http://h", KEY).unwrap().port(), port);
    let keys = (new_key().unwrap(), new_key().unwrap());
    assert!(keys.0.len() == 40 && keys.0 != keys.1);
}

/// TLS with the system's certificate verifier, against a public page. Sends nothing but a GET.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn https_upstream() {
    let r = start(vec![("up", Kind::OpenAi, "https://example.com".into())], 8, None);
    let get = format!("GET /k/{KEY}/up/ HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", r.gw.addr());
    let (head, _) = split(&raw(&r, get.as_bytes()).await);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
}

/// Added latency, printed. Run alone: `cargo test -p trinetra-gateway --test gateway overhead -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement"]
async fn overhead() {
    const N: usize = 1000;
    let f = fake(with_length("200 OK", "application/json", "", r#"{"id":"resp_1","model":"m","usage":{"input_tokens":1,"output_tokens":2}}"#)).await;
    let r = start(vec![("up", Kind::OpenAi, format!("http://{}", f.addr))], 2 * N, None);
    let via = String::from_utf8(request(&r, "/v1/responses", PROMPT)).unwrap().replace("Connection: close\r\n", "");
    let direct = via.replace(&format!("/k/{KEY}/up"), "");
    let mut results = Vec::new();
    for (addr, req) in [(f.addr, direct), (r.gw.addr(), via)] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.set_nodelay(true).unwrap();
        let mut times = Vec::new();
        let mut buf = [0; 4096];
        for _ in 0..N {
            let t = Instant::now();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut got = Vec::new();
            while !got.ends_with(b"}}") {
                let n = s.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            times.push(t.elapsed());
        }
        times.sort_unstable();
        results.push((times[N / 2], times[N * 95 / 100]));
    }
    eprintln!("request p50/p95: direct {:?}, through the gateway {:?}", results[0], results[1]);

    // per chunk: each chunk carries its send time; same clock, same process
    let start_at = Instant::now();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            s.set_nodelay(true).unwrap();
            tokio::spawn(async move {
                read_request(&mut s).await.unwrap();
                s.write_all(&stream_head("text/event-stream")).await.unwrap();
                for _ in 0..500 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    let line = format!("data: {{\"t\":{:020},\"choices\":[{{\"delta\":{{\"content\":\"word \"}}}}]}}\n\n", start_at.elapsed().as_nanos());
                    s.write_all(&chunk(line.as_bytes())).await.unwrap();
                }
                s.write_all(b"0\r\n\r\n").await.unwrap();
            });
        }
    });
    let r = start(vec![("up", Kind::OpenAi, format!("http://{addr}"))], 8, None);
    let via = request(&r, "/v1/chat/completions", PROMPT);
    for (name, addr, req) in [("direct", addr, via.clone()), ("through the gateway", r.gw.addr(), via)] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(&req).await.unwrap();
        let mut times = Vec::new();
        let mut buf = vec![0; 65536];
        loop {
            let n = s.read(&mut buf).await.unwrap();
            if n == 0 || buf[..n].ends_with(b"0\r\n\r\n") {
                break;
            }
            let now = start_at.elapsed().as_nanos();
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            for part in text.split("\"t\":").skip(1) {
                times.push(now - part[..20].parse::<u128>().unwrap());
            }
        }
        times.sort_unstable();
        eprintln!("chunk {name}: n {} p50 {} us, p95 {} us", times.len(), times[times.len() / 2] / 1000, times[times.len() * 95 / 100] / 1000);
    }
}

/// Two tiny requests to a model that is already loaded; compares the event with Ollama's own final
/// object. `cargo test -p trinetra-gateway --test gateway live -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a local Ollama with a loaded model"]
async fn live_ollama() {
    let r = start(vec![("up", Kind::Ollama, "http://127.0.0.1:11434".into())], 8, None);
    // Ollama's own command line accepts a path in OLLAMA_HOST; `ps` only lists loaded models
    let host = format!("http://{}/k/{KEY}/up", r.gw.addr());
    let cli = tokio::task::spawn_blocking(move || std::process::Command::new("ollama").arg("ps").env("OLLAMA_HOST", host).output()).await.unwrap();
    match cli {
        Ok(o) => eprintln!("ollama ps through the gateway: success {}, requests {}", o.status.success(), r.gw.stats().requests),
        Err(_) => eprintln!("ollama command not found"),
    }
    let mut s = TcpStream::connect("127.0.0.1:11434").await.unwrap();
    s.write_all(b"GET /api/ps HTTP/1.1\r\nHost: 127.0.0.1:11434\r\nConnection: close\r\n\r\n").await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let ps: serde_json::Value = serde_json::from_slice(&split(&out).1).unwrap();
    let Some(loaded) = ps["models"].as_array().and_then(|m| m.first()) else {
        eprintln!("NOT RUN: no model is loaded");
        return;
    };
    let (model, context) = (loaded["name"].as_str().unwrap(), &loaded["context_length"]);
    for stream in [true, false] {
        // the loaded context size, so that Ollama doesn't load the model again
        let body = format!(r#"{{"model":"{model}","stream":{stream},"think":false,"messages":[{{"role":"user","content":"Say OUTPUTMARK."}}],"options":{{"num_predict":8,"num_ctx":{context}}}}}"#);
        let (head, got) = split(&raw(&r, &request(&r, "/api/chat", &body)).await);
        let got = if head.to_lowercase().contains("transfer-encoding: chunked") { unchunk(&got) } else { got };
        let text = String::from_utf8(got).unwrap();
        let last: serde_json::Value = serde_json::from_str(text.trim_end().lines().last().unwrap()).unwrap();
        let e = r.event();
        assert_eq!((e.status, e.streaming, e.model.as_deref()), (Status::Ok, stream, last["model"].as_str()));
        assert_eq!((e.input, e.cached_input, e.output), (last["prompt_eval_count"].as_u64(), last["prompt_eval_cached_count"].as_u64(), last["eval_count"].as_u64()));
        for (ms, field) in [(e.prompt_eval_ms, "prompt_eval_duration"), (e.eval_ms, "eval_duration"), (e.load_ms, "load_duration")] {
            assert_eq!(ms, last[field].as_f64().map(|ns| ns / 1e6));
        }
        eprintln!("live, stream {stream}: input {:?} cached {:?} output {:?} prompt {:?} ms eval {:?} ms load {:?} ms", e.input, e.cached_input, e.output, e.prompt_eval_ms, e.eval_ms, e.load_ms);
    }
}
