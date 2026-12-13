//! Privacy canaries through every content-bearing shape (JSON and protobuf, spans and logs, nested
//! kvlists and arrays), decoding, storage bounds, and the receiver end to end.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::unnecessary_wraps, clippy::panic, clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use super::*;
use opentelemetry_proto::tonic::common::v1::{ArrayValue, KeyValueList};
use opentelemetry_proto::tonic::logs::v1::{LogRecord, ResourceLogs, ScopeLogs};
use opentelemetry_proto::tonic::resource::v1::Resource;
use opentelemetry_proto::tonic::trace::v1::{ResourceSpans, ScopeSpans, Span};
use prost::Message;
use std::io::{Read, Write};

const CAN: &str = "CANARY7f3a9c";
const CONTENT_KEYS: &[&str] = &[
    "prompt", "user_prompt", "prompt_text", "gen_ai.prompt", "gen_ai.completion", "gen_ai.input.messages", "gen_ai.output.messages",
    "gen_ai.system_instructions", "gen_ai.tool.call.arguments", "gen_ai.tool.call.result", "tool_input", "tool_parameters", "output",
    "response", "assistant_response", "llm_request.context", "input.value", "output.value", "command", "bash_command", "stdout", "stderr",
    "body", "http.request.body", "url.full", "url.query", "http.url", "db.statement", "file_path", "cwd", "diff",
    "http.request.header.authorization", "api_key", "secret", "password", "cookie",
];
const IDENTITY_KEYS: &[&str] = &["user.email", "user.account_uuid", "organization.id", "host.name"];

fn sv(s: &str) -> Option<AnyValue> {
    Some(AnyValue { value: Some(any_value::Value::StringValue(s.into())) })
}
fn kv(k: &str, v: Option<AnyValue>) -> KeyValue {
    KeyValue { key: k.into(), value: v, ..KeyValue::default() }
}

fn canary_attrs() -> Vec<KeyValue> {
    let mut a: Vec<KeyValue> = CONTENT_KEYS.iter().chain(IDENTITY_KEYS).map(|k| kv(k, sv(&format!("{CAN} {k}")))).collect();
    a.push(kv("gen_ai.input", Some(AnyValue { value: Some(any_value::Value::KvlistValue(KeyValueList { values: vec![kv("role", sv("user")), kv("content", sv(&format!("{CAN} nested")))] })) })));
    a.push(kv("messages_list", Some(AnyValue { value: Some(any_value::Value::ArrayValue(ArrayValue { values: vec![AnyValue { value: Some(any_value::Value::KvlistValue(KeyValueList { values: vec![kv("content", sv(&format!("{CAN} in array")))] })) }] })) })));
    a.push(kv("input_tokens", Some(AnyValue { value: Some(any_value::Value::IntValue(42)) })));
    a.push(kv("model", sv("qwen2.5-coder:1.5b")));
    a
}

fn resource() -> Option<Resource> {
    Some(Resource { attributes: vec![kv("service.name", sv("privacy-test")), kv("trinetra.task.id", sv("abcdef012345"))], ..Resource::default() })
}

fn traces() -> ExportTraceServiceRequest {
    ExportTraceServiceRequest {
        resource_spans: vec![ResourceSpans {
            resource: resource(),
            scope_spans: vec![ScopeSpans {
                spans: vec![Span {
                    trace_id: vec![0xab; 16],
                    span_id: vec![0xcd; 8],
                    name: "chat test".into(),
                    start_time_unix_nano: 1,
                    end_time_unix_nano: 900_000_000,
                    attributes: canary_attrs(),
                    ..Span::default()
                }],
                ..ScopeSpans::default()
            }],
            ..ResourceSpans::default()
        }],
    }
}

fn logs() -> ExportLogsServiceRequest {
    let lr = |body: &str, with_attrs: bool| LogRecord {
        time_unix_nano: 5,
        body: sv(body),
        attributes: if with_attrs { canary_attrs() } else { vec![] },
        ..LogRecord::default()
    };
    ExportLogsServiceRequest {
        resource_logs: vec![ResourceLogs {
            resource: resource(),
            scope_logs: vec![ScopeLogs {
                log_records: vec![lr(&format!("{CAN}-short"), true), lr(&format!("free text body {CAN}"), false), lr(CAN, false)],
                ..ScopeLogs::default()
            }],
            ..ResourceLogs::default()
        }],
    }
}

fn leaks(b: &Batch) -> usize {
    b.records.iter().map(|r| serde_json::to_string(r).unwrap()).filter(|s| s.contains(CAN)).count()
}

#[test]
fn no_content_or_identity_is_stored_by_default() {
    let t = from_traces(&traces());
    let l = from_logs(&logs());
    assert_eq!(t.records.len(), 1);
    assert_eq!(l.records.len(), 3);
    assert_eq!(leaks(&t) + leaks(&l), 0);
    let a = &t.records[0].attrs;
    // control: structural values are kept
    assert_eq!(a.get("input_tokens"), Some(&Value::from(42)));
    assert_eq!(a.get("model").and_then(Value::as_str), Some("qwen2.5-coder:1.5b"));
    assert!(a.get("user.email").and_then(Value::as_str).is_some_and(|s| s.starts_with("h:")));
    assert_eq!(t.records[0].task_id.as_deref(), Some("abcdef012345"));
    assert_eq!(t.records[0].span_id.as_deref(), Some("cdcdcdcdcdcdcdcd"));
}

#[test]
fn json_and_protobuf_decode_alike() {
    let req = traces();
    let pb = req.encode_to_vec();
    let json = serde_json::to_vec(&req).unwrap();
    let a = from_traces(&ExportTraceServiceRequest::decode(&pb[..]).unwrap());
    let b = from_traces(&serde_json::from_slice::<ExportTraceServiceRequest>(&json).unwrap());
    assert_eq!(serde_json::to_string(&a.records).unwrap(), serde_json::to_string(&b.records).unwrap());
    // OTLP/JSON as exporters write it (hex ids, string int64)
    let raw = r#"{"resourceSpans":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"claude-code"}}]},
      "scopeSpans":[{"spans":[{"traceId":"0102030405060708090a0b0c0d0e0f10","spanId":"0102030405060708","name":"claude_code.llm_request",
      "startTimeUnixNano":"1700000000000000000","endTimeUnixNano":"1700000001000000000",
      "attributes":[{"key":"input_tokens","value":{"intValue":"2050"}},{"key":"cost_usd","value":{"doubleValue":0.0112}}]}]}]}]}"#;
    let c = from_traces(&serde_json::from_str::<ExportTraceServiceRequest>(raw).unwrap());
    assert_eq!(c.records[0].attrs.get("input_tokens"), Some(&Value::from(2050)));
    assert_eq!(c.records[0].span_id.as_deref(), Some("0102030405060708"));
}

#[test]
fn store_is_bounded_and_queryable() {
    let mut s = Store::open(Path::new(":memory:")).unwrap();
    let b = from_traces(&traces());
    s.add(&b).unwrap();
    let r = s.records(0, Some("abcdef012345"), 10).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].name, "chat test");
    let raw: String = s.db.query_row("select group_concat(attrs) from record", [], |r| r.get(0)).unwrap();
    assert!(!raw.contains(CAN));
}

fn post(port: u16, path: &str, ctype: &str, extra: &str, body: &[u8]) -> u16 {
    send(port, "POST", path, &format!("127.0.0.1:{port}"), ctype, extra, body)
}

fn send(port: u16, method: &str, path: &str, host: &str, ctype: &str, extra: &str, body: &[u8]) -> u16 {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", body.len()).unwrap();
    s.write_all(body).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}

#[test]
fn receiver_end_to_end() {
    let port = 14_331;
    otlp::start(None, port);
    let t0 = std::time::Instant::now();
    while otlp::snapshot().listening.is_none() && t0.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(otlp::snapshot().listening.is_some(), "{:?}", otlp::snapshot().error);
    let pb = traces().encode_to_vec();
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &pb), 200);
    let json = serde_json::to_vec(&logs()).unwrap();
    assert_eq!(post(port, "/v1/logs", "application/json", "", &json), 200);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&pb).unwrap();
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "Content-Encoding: gzip\r\n", &gz.finish().unwrap()), 200);
    // a web page must not be able to inject telemetry
    assert_eq!(post(port, "/v1/traces", "application/json", "Origin: https://example.com\r\n", &json), 403);
    assert_eq!(post(port, "/v1/traces", "text/plain", "", b"x"), 415);
    assert_eq!(post(port, "/v1/traces", "application/json", "", b"{not json"), 400);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &vec![0u8; MAX_BODY + 1]), 413);
    let st = otlp::snapshot();
    // the gzip copy of the same export is a duplicate: acknowledged, not counted or stored again
    assert_eq!((st.requests, st.protobuf, st.json, st.rejected, st.duplicates), (2, 1, 1, 4, 1));
    assert_eq!(st.records as usize, from_traces(&traces()).records.len() + from_logs(&logs()).records.len());
}

fn wait_listening(r: &otlp::Receiver) {
    let t0 = std::time::Instant::now();
    while r.status().listening.is_none() && t0.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(r.status().listening.is_some(), "{:?}", r.status().error);
}

fn wait_stored(r: &otlp::Receiver, n: u64) {
    let t0 = std::time::Instant::now();
    while r.status().stored < n && t0.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn count(db: &std::path::Path) -> i64 {
    rusqlite::Connection::open(db).unwrap().query_row("select count(*) from record", [], |r| r.get(0)).unwrap()
}

fn temp_db(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("trinetra-otlp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("ai.sqlite")
}

#[test]
fn receiver_refuses_what_is_not_a_local_exporter() {
    let port = 14_341;
    let r = otlp::Receiver::spawn(None, port, 8);
    wait_listening(&r);
    let pb = traces().encode_to_vec();
    let json = serde_json::to_vec(&logs()).unwrap();
    // a web page's own name re-pointed at 127.0.0.1 (DNS rebinding)
    assert_eq!(send(port, "POST", "/v1/traces", "evil.example:14341", "application/x-protobuf", "", &pb), 403);
    // web pages are refused; the optional browser extension is not
    assert_eq!(post(port, "/v1/logs", "application/json", "Origin: https://example.com\r\n", &json), 403);
    assert_eq!(post(port, "/v1/logs", "application/json", "Origin: null\r\n", &json), 403);
    assert_eq!(send(port, "POST", "/v1/logs", "localhost:14341", "application/json", "Origin: moz-extension://abc\r\n", &json), 200);
    // no CORS preflight approval, no other paths or methods
    assert_eq!(send(port, "OPTIONS", "/v1/traces", "127.0.0.1:14341", "application/json", "Origin: https://example.com\r\n", b""), 404);
    assert_eq!(send(port, "GET", "/v1/traces", "127.0.0.1:14341", "application/json", "", b""), 404);
    assert_eq!(post(port, "/v1/../v1/traces", "application/x-protobuf", "", &pb), 404);
    // malformed and hostile payloads
    assert_eq!(post(port, "/v1/traces", "text/plain", "", &pb), 415);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &[0xff; 64]), 400);
    let mut bomb = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    for _ in 0..64 {
        bomb.write_all(&vec![0u8; 1 << 20]).unwrap(); // 64 MiB of zeros, about 64 KB compressed
    }
    let bomb = bomb.finish().unwrap();
    assert!(bomb.len() < MAX_BODY);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "Content-Encoding: gzip\r\n", &bomb), 400);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "Content-Encoding: gzip\r\n", b"not gzip"), 400);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &vec![0u8; MAX_BODY + 1]), 413);
    // still serving after all of it
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &pb), 200);
    let st = r.status();
    assert_eq!((st.requests, st.rejected), (2, 11));
    assert!(r.stop(std::time::Duration::from_secs(5)));
}

#[test]
fn duplicate_exports_are_stored_once() {
    let port = 14_342;
    let db = temp_db("dup");
    let r = otlp::Receiver::spawn(Some(db.clone()), port, 8);
    wait_listening(&r);
    let pb = traces().encode_to_vec();
    let json_logs = serde_json::to_vec(&logs()).unwrap();
    let spans = from_traces(&traces()).records.len() as u64;
    let log_records = from_logs(&logs()).records.len() as u64;
    // an exporter retrying the same payload
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &pb), 200);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &pb), 200);
    assert_eq!(post(port, "/v1/logs", "application/json", "", &json_logs), 200);
    assert_eq!(post(port, "/v1/logs", "application/json", "", &json_logs), 200);
    // the same spans re-encoded (another batch, JSON): same trace and span ids, not stored again
    assert_eq!(post(port, "/v1/traces", "application/json", "", &serde_json::to_vec(&traces()).unwrap()), 200);
    wait_stored(&r, spans + log_records);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let st = r.status();
    assert_eq!(st.duplicates, 2);
    assert_eq!(st.stored, spans + log_records, "{st:?}");
    assert!(r.stop(std::time::Duration::from_secs(5)));
    assert_eq!(count(&db), i64::try_from(spans + log_records).unwrap());
}

#[test]
fn saturated_store_pushes_back_and_loses_nothing_accepted() {
    let port = 14_343;
    let db = temp_db("sat");
    let r = otlp::Receiver::spawn(Some(db.clone()), port, 2);
    wait_listening(&r);
    assert_eq!(post(port, "/v1/logs", "application/json", "", &serde_json::to_vec(&logs()).unwrap()), 200);
    wait_stored(&r, 1);
    let base = r.status().stored;
    // another writer holds the database (a slow disk, a backup): the store thread waits
    let blocker = rusqlite::Connection::open(&db).unwrap();
    blocker.execute_batch("begin exclusive").unwrap();
    let mut accepted = 0u64;
    let mut refused = 0;
    for i in 0..40u64 {
        let mut t = traces();
        t.resource_spans[0].scope_spans[0].spans[0].span_id = (i + 1).to_be_bytes().to_vec(); // distinct spans
        match post(port, "/v1/traces", "application/x-protobuf", "", &t.encode_to_vec()) {
            200 => accepted += 1,
            503 => refused += 1,
            c => panic!("unexpected {c}"),
        }
    }
    assert!(refused > 0, "the bounded queue never filled");
    blocker.execute_batch("commit").unwrap();
    drop(blocker);
    wait_stored(&r, base + accepted);
    let st = r.status();
    assert_eq!(st.busy, refused);
    assert_eq!(st.stored, base + accepted, "{st:?}");
    assert_eq!(st.store_error, None);
    assert!(r.stop(std::time::Duration::from_secs(5)));
}

#[test]
fn restart_keeps_data_and_dedups_across_restarts() {
    let port = 14_344;
    let db = temp_db("restart");
    let pb = traces().encode_to_vec();
    let spans = from_traces(&traces()).records.len() as i64;
    let r = otlp::Receiver::spawn(Some(db.clone()), port, 8);
    wait_listening(&r);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &pb), 200);
    wait_stored(&r, 1);
    assert!(r.stop(std::time::Duration::from_secs(5)), "receiver did not stop");
    assert_eq!(count(&db), spans);
    // same port and database again; the exporter re-sends what it was unsure about
    let r = otlp::Receiver::spawn(Some(db.clone()), port, 8);
    wait_listening(&r);
    assert_eq!(post(port, "/v1/traces", "application/x-protobuf", "", &pb), 200);
    assert_eq!(post(port, "/v1/logs", "application/json", "", &serde_json::to_vec(&logs()).unwrap()), 200);
    wait_stored(&r, 1);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(r.stop(std::time::Duration::from_secs(5)));
    assert_eq!(count(&db), spans + from_logs(&logs()).records.len() as i64);
}

#[test]
fn events_sharing_a_span_are_all_kept() {
    // an agent emits several events (API request, tool result, ...) inside one span context: each is
    // a distinct record, while a span re-sent with the same ids is the same record
    let ev = |t: u64, name: &str| LogRecord {
        time_unix_nano: t,
        trace_id: vec![0x11; 16],
        span_id: vec![0x22; 8],
        attributes: vec![kv("event.name", sv(name))],
        ..LogRecord::default()
    };
    let req = ExportLogsServiceRequest {
        resource_logs: vec![ResourceLogs {
            resource: resource(),
            scope_logs: vec![ScopeLogs { log_records: vec![ev(10, "api_request"), ev(20, "tool_result"), ev(30, "api_request")], ..ScopeLogs::default() }],
            ..ResourceLogs::default()
        }],
    };
    let b = from_logs(&req);
    assert_eq!(b.records.len(), 3);
    let mut s = Store::open(std::path::Path::new(":memory:")).unwrap();
    assert_eq!(s.add(&b).unwrap(), 3);
    let spans = from_traces(&traces());
    assert_eq!(s.add(&spans).unwrap(), spans.records.len() as u64);
    assert_eq!(s.add(&spans).unwrap(), 0, "the same span again");
    assert_eq!(s.add(&b).unwrap(), 3, "events carry no identity of their own: payload-level dedup handles retries");
}
