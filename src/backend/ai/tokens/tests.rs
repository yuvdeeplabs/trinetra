//! Synthetic records in the shapes the programs write, checked call by call.
use super::query::{Dim, Query, query_in, session_in, stored};
use super::*;

const TEXT: &str = "SECRET-TEXT-MARKER";

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("trinetra-tokens-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        Self(d)
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(&p, text).expect("written");
        p
    }
    fn store(&self) -> Store {
        Store::open(&self.0.join("t.sqlite")).expect("store")
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(st: &mut Store, source: &str, p: &Path) -> u64 {
    st.ingest(source, p, std::fs::metadata(p).expect("file").len(), 0, &|| true).expect("ingested")
}

fn claude_row(id: &str, at: &str, u: (i64, i64, i64, i64), extra: &str, content: &str) -> String {
    format!(
        r#"{{"parentUuid":null,"type":"assistant","timestamp":"{at}","uuid":"u-{id}","requestId":"req-{id}","sessionId":"S1","cwd":"C:\\work\\alpha","gitBranch":"main","entrypoint":"cli"{extra},"message":{{"id":"{id}","model":"claude-opus-5-6","role":"assistant","content":{content},"usage":{{"input_tokens":{},"cache_creation_input_tokens":{},"cache_read_input_tokens":{},"output_tokens":{},"output_tokens_details":{{"thinking_tokens":7}},"cache_creation":{{"ephemeral_1h_input_tokens":{},"ephemeral_5m_input_tokens":0}}}}}}}}"#,
        u.0, u.1, u.2, u.3, u.1
    ) + "\n"
}

#[test]
fn claude_blocks_of_one_answer_are_one_call() {
    let d = Dir::new("claude");
    let text = format!(r#"[{{"type":"text","text":"{TEXT}"}}]"#);
    let tool = format!(r#"[{{"type":"tool_use","id":"tool1","name":"Edit","input":{{"file_path":"C:\\work\\alpha\\a.rs","old_string":"{TEXT}","new_string":"x"}}}}]"#);
    let mut s = format!("{{\"type\":\"user\",\"message\":{{\"content\":\"{TEXT}\"}}}}\n");
    s += &claude_row("m1", "2026-12-28T10:00:00.000Z", (10, 200, 3000, 5), "", &text);
    s += &claude_row("m1", "2026-12-28T10:00:01.000Z", (10, 200, 3000, 40), "", &tool); // same answer, final count
    s += &claude_row("m2", "2026-12-28T10:01:00.000Z", (1, 2, 3, 4), "", "\"plain text\"");
    s += "{\"type\":\"assistant\",\"timestamp\":\"2026-12-28T10:02:00Z\",\"uuid\":\"e1\",\"sessionId\":\"S1\",\"isApiErrorMessage\":true,\"message\":{\"model\":\"<synthetic>\",\"usage\":{\"input_tokens\":0,\"output_tokens\":0}}}\n";
    s += "{\"type\":\"assistant\",\"timestamp\":\"2026-12-28T10:03:00Z\",\"uuid\":\"e2\",\"sessionId\":\"S1\",\"message\":{\"model\":\"<synthetic>\",\"usage\":{\"input_tokens\":0,\"output_tokens\":0}}}\n";
    s += "{\"type\":\"assistant\", broken\n";
    let p = d.write("proj/S1.jsonl", &s);
    let mut st = d.store();
    read(&mut st, "claude_code", &p);
    let v = stored(&st.db);
    assert_eq!(v.len(), 3, "two calls and one failed call; the program's own text isn't a call: {v:?}");
    assert_eq!((v[0].1, v[0].2, v[0].3, v[0].4), (Some(10), Some(3000), Some(200), Some(40)));
    assert_eq!((v[2].1, v[2].4), (None, None), "a failed call has unknown counts, not zero");
    // reading again, and reading a copy under another name, adds nothing
    read(&mut st, "claude_code", &p);
    let copy = d.write("proj/resumed.jsonl", &s);
    read(&mut st, "claude_code", &copy);
    assert_eq!(stored(&st.db).len(), 3);
    let x = session_in(&st.db, "S1").expect("session");
    assert_eq!(x.row.tok.total, 10 + 200 + 3000 + 40 + 1 + 2 + 3 + 4, "reasoning is part of output, not added");
    assert_eq!((x.row.tok.reasoning, x.row.tok.failed, x.row.tok.unknown_calls), (Some(14), 1, 1));
    assert_eq!((x.files.len(), x.files[0].op.as_str()), (1, "modify"));
    // no text reached the database
    drop(st);
    for f in ["t.sqlite", "t.sqlite-wal"] {
        let b = std::fs::read(d.0.join(f)).unwrap_or_default();
        assert!(!claude::memfind(&b, TEXT.as_bytes()), "text in {f}");
    }
}

#[test]
fn claude_partial_line_growth_and_rotation() {
    let d = Dir::new("grow");
    let a = claude_row("m1", "2026-12-28T10:00:00Z", (1, 0, 0, 1), "", "[]");
    let b = claude_row("m2", "2026-12-28T10:00:05Z", (2, 0, 0, 2), "", "[]");
    let p = d.write("p/S1.jsonl", &format!("{a}{}", &b[..b.len() / 2]));
    let mut st = d.store();
    assert_eq!(read(&mut st, "claude_code", &p), 1, "the half-written line waits");
    std::fs::write(&p, format!("{a}{b}")).expect("grown");
    assert_eq!(read(&mut st, "claude_code", &p), 1, "only what is new");
    assert_eq!(stored(&st.db).len(), 2);
    // the file is replaced by a shorter one: read from its start
    let c = claude_row("m3", "2026-12-28T11:00:00Z", (3, 0, 0, 3), "", "[]").replace("\"parentUuid\":null", "\"parentUuid\":\"x\"");
    std::fs::write(&p, &c).expect("rotated");
    assert_eq!(read(&mut st, "claude_code", &p), 1);
    assert_eq!(stored(&st.db).len(), 3);
}

#[test]
fn claude_agents_and_local_models() {
    let d = Dir::new("agents");
    let p = d.write("p/S1/subagents/agent-a1.jsonl", &claude_row("m9", "2026-12-28T10:00:00Z", (5, 0, 0, 5), ",\"isSidechain\":true,\"agentId\":\"a1\"", "[]"));
    d.write("p/S1/subagents/agent-a1.meta.json", &format!("{{\"agentType\":\"Explore\",\"description\":\"{TEXT}\"}}"));
    let mut st = d.store();
    read(&mut st, "claude_code", &p);
    let x = session_in(&st.db, "S1").expect("session");
    assert_eq!((x.agents[0].id.as_str(), x.agents[0].kind.as_deref()), ("a1", Some("Explore")));
}

fn codex_head(id: &str) -> String {
    format!(r#"{{"timestamp":"2026-12-28T09:00:00Z","ordinal":0,"type":"session_meta","payload":{{"session_id":"{id}","id":"{id}","cwd":"/work/beta","originator":"codex-tui","source":"vscode","model_provider":"openai","base_instructions":{{"text":"{TEXT}"}}}}}}"#)
        + "\n"
        + r#"{"timestamp":"2026-12-28T09:00:01Z","ordinal":1,"type":"turn_context","payload":{"turn_id":"t","cwd":"/work/beta","model":"gpt-6.2-sol"}}"#
        + "\n"
}
fn codex_count(at: &str, total: i64, last: (i64, i64, i64)) -> String {
    format!(
        r#"{{"timestamp":"{at}","ordinal":9,"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"total_tokens":{total}}},"last_token_usage":{{"input_tokens":{},"cached_input_tokens":{},"cache_write_input_tokens":0,"output_tokens":{},"reasoning_output_tokens":2,"total_tokens":{}}}}},"rate_limits":{{"plan_type":"plus"}}}}}}"#,
        last.0, last.1, last.2, last.0 + last.2
    ) + "\n"
}

#[test]
fn codex_records_win_over_running_totals() {
    let d = Dir::new("codex");
    let rec = |id: &str, at: &str| {
        format!(r#"{{"timestamp":"{at}","ordinal":2,"type":"token_usage_record","payload":{{"thread_id":"T","session_id":"T","response_id":"{id}","usage":{{"input_tokens":1000,"cached_input_tokens":900,"cache_write_input_tokens":0,"output_tokens":50,"reasoning_output_tokens":20,"total_tokens":1050}}}}}}"#) + "\n"
    };
    let s = codex_head("T") + &rec("resp_1", "2026-12-28T09:01:00Z") + &codex_count("2026-12-28T09:01:00Z", 1050, (1000, 900, 50)) + &rec("resp_2", "2026-12-28T09:02:00Z") + &codex_count("2026-12-28T09:02:00Z", 2100, (1000, 900, 50));
    let mut st = d.store();
    read(&mut st, "codex", &d.write("a.jsonl", &s));
    let x = session_in(&st.db, "T").expect("session");
    assert_eq!((x.row.tok.calls, x.row.tok.total), (2, 2100), "each call once, cached input counted once");
    assert_eq!((x.row.tok.uncached, x.row.tok.cache_read, x.row.tok.output, x.row.tok.reasoning), (200, 1800, 100, Some(40)));
    let q = Query { from_ms: 0, to_ms: 4000 * 86_400_000, group_by: Dim::Billing, filter: HashMap::new(), bins: 1 };
    assert!(query_in(&st.db, &q).is_ok());
    let billing: Vec<String> = st.db.prepare("select distinct billing from ai_event").expect("sql").query_map([], |r| r.get(0)).expect("rows").flatten().collect();
    assert_eq!(billing, ["subscription"], "the plan, stated after the first call, holds for the session");
}

#[test]
fn codex_older_files_use_last_calls_not_totals() {
    let d = Dir::new("codexold");
    // a side chat: its running total starts at the parent's 37 M; one event is repeated
    let c = codex_count("2026-12-28T09:01:00Z", 37_001_050, (1000, 900, 50));
    let s = codex_head("SIDE") + &c + &c + &codex_count("2026-12-28T09:02:00Z", 37_003_100, (2000, 1900, 50));
    let mut st = d.store();
    read(&mut st, "codex", &d.write("a.jsonl", &s));
    let t = session_in(&st.db, "SIDE").expect("session").row.tok;
    assert_eq!((t.calls, t.total), (2, 3100));
}

const LOG: &str = "time=2026-12-29T13:50:26.804-07:00 level=INFO source=llama_server.go:1 msg=\"loading model via llama-server\" model=C:\\m\\blobs\\sha256-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n\
slot   operator(): id  0 | task 7 | new prompt, n_ctx_slot = 8192, n_keep = 4, task.n_tokens = 1184\n\
slot print_timing: id  0 | task 7 | n_gen =    335, tg =  36.99 t/s, tg_3s =  34.12 t/s\n\
slot print_timing: id  0 | task 7 | prompt eval time =     347.82 ms /   672 tokens (    0.52 ms per token,  1932.03 tokens per second)\n\
slot print_timing: id  0 | task 7 |        eval time =    9267.75 ms /   345 tokens (   26.94 ms per token,    37.12 tokens per second)\n\
slot print_timing: id  0 | task 7 |       total time =    9615.57 ms /  1017 tokens\n\
slot      release: id  0 | task 7 | stop processing: n_tokens = 1528, truncated = 0\n\
[GIN] 2026/12/29 - 19:05:49 | 200 |    9.67s |       127.0.0.1 | POST     \"/api/chat\"\n\
[GIN] 2026/12/29 - 19:05:50 | 200 |    1.2ms |       127.0.0.1 | GET      \"/api/tags\"\n\
[GIN] 2026/12/29 - 19:06:50 | 500 |    3.1s |       127.0.0.1 | POST     \"/api/chat\"\n";

#[test]
fn ollama_log_gives_exact_counts() {
    let d = Dir::new("ollama");
    let mut st = d.store();
    read(&mut st, "ollama_log", &d.write("server.log", LOG));
    // Ollama renames the log when it restarts: the same lines under another name add nothing
    read(&mut st, "ollama_log", &d.write("server-1.log", LOG));
    let v = stored(&st.db);
    assert_eq!(v.len(), 2, "one answer and one failure; other requests aren't inference: {v:?}");
    assert_eq!((v[0].1, v[0].2, v[0].4), (Some(672), Some(1184 - 672), Some(345)));
    assert_eq!((v[1].1, v[1].4), (None, None));
}

#[test]
fn ollama_concurrent_answers_match_by_duration() {
    let d = Dir::new("ollama2");
    let task = |k: i64, out: i64, ms: f64| {
        format!("slot   operator(): id  0 | task {k} | new prompt, task.n_tokens = {k}\nslot print_timing: id  0 | task {k} | prompt eval time =  1.0 ms /  {k} tokens (\nslot print_timing: id  0 | task {k} |        eval time =  1.0 ms /  {out} tokens (\nslot print_timing: id  0 | task {k} |       total time =  {ms} ms /  9 tokens\nslot      release: id  0 | task {k} | stop processing: n_tokens = 1\n")
    };
    let s = task(100, 10, 1000.0) + &task(200, 20, 5000.0) + "[GIN] 2026/12/29 - 19:05:49 | 200 |    5.01s | 127.0.0.1 | POST \"/api/chat\"\n[GIN] 2026/12/29 - 19:05:49 | 200 |    1.01s | 127.0.0.1 | POST \"/api/generate\"\n";
    let mut st = d.store();
    read(&mut st, "ollama_log", &d.write("server.log", &s));
    let mut v: Vec<_> = stored(&st.db).into_iter().map(|r| (r.1, r.4)).collect();
    v.sort_unstable();
    assert_eq!(v, [(Some(100), Some(10)), (Some(200), Some(20))]);
}

#[test]
fn one_call_seen_by_gateway_and_engine_log_is_counted_once() {
    let d = Dir::new("merge");
    let mut st = d.store();
    let log = d.write("server.log", LOG);
    read(&mut st, "ollama_log", &log);
    let t: i64 = st.db.query_row("select t from ai_event where output = 345", [], |r| r.get(0)).expect("row");
    let gw = Event {
        id: "gateway:1".into(), t: t - 9000, source: "gateway", app: "Continue".into(), provider: "Ollama".into(), place: "local",
        uncached: Some(1184), output: Some(345), status: "ok", billing: "local", ..Event::default()
    };
    st.add_live(&[gw.clone(), gw], 0).expect("added");
    let v = stored(&st.db);
    assert_eq!(v.iter().filter(|r| r.4 == Some(345)).count(), 1, "{v:?}");
    assert!(v.iter().any(|r| r.0 == "gateway:1" && r.5 == "gateway,ollama_log"));
    // the log is read again after a rename: still one
    read(&mut st, "ollama_log", &d.write("server-1.log", LOG));
    assert_eq!(stored(&st.db).iter().filter(|r| r.4 == Some(345)).count(), 1);
}

#[test]
fn deleted_history_is_not_imported_again() {
    let d = Dir::new("deleted");
    let p = d.write("p/S1.jsonl", &claude_row("m1", "2026-12-28T10:00:00Z", (1, 0, 0, 1), "", "[]"));
    let mut st = d.store();
    let after = ms("2026-12-28T12:00:00Z").expect("time");
    st.ingest("claude_code", &p, std::fs::metadata(&p).expect("file").len(), after, &|| true).expect("read");
    assert!(stored(&st.db).is_empty());
}

#[test]
fn bins_groups_filters_and_previous_period() {
    let d = Dir::new("query");
    let mut st = d.store();
    let e = |id: &str, t: i64, project: &str, n: i64| Event { id: id.into(), t, source: "codex", app: "Codex".into(), provider: "OpenAI".into(), place: "cloud", model: Some("gpt-6.2-sol".into()), project: Some(project.into()), uncached: Some(n), output: Some(0), status: "ok", billing: "subscription", ..Event::default() };
    st.add_live(&[e("0", 500, "C:\\w\\a", 7), e("1", 1000, "c:/w/a", 1), e("2", 1999, "C:\\w\\a\\", 2), e("3", 1500, "/x/b", 4)], 0).expect("added");
    let q = Query { from_ms: 1000, to_ms: 2000, group_by: Dim::Project, filter: HashMap::new(), bins: 4 };
    let a = query_in(&st.db, &q).expect("answer");
    assert_eq!((a.total.total, a.previous.total), (7, 7));
    assert_eq!(a.series.iter().map(|b| b.tok.total).collect::<Vec<_>>(), [1, 0, 4, 2]);
    let g: Vec<(&str, i64)> = a.groups.iter().map(|g| (g.label.as_str(), g.tok.total)).collect();
    assert_eq!(g, [("b", 4), ("a", 3)], "one folder written three ways is one project");
    let f = Query { filter: HashMap::from([(Dim::Project, "/x/b".to_owned())]), ..q };
    assert_eq!(query_in(&st.db, &f).expect("answer").total.total, 4);
}

/// The real records of this computer, against totals computed by another program:
/// `TRINETRA_TOKENS_OUT=<dir> cargo test ... real_records -- --ignored --nocapture`
#[test]
#[ignore = "reads this user's own usage records"]
#[allow(clippy::print_stderr)]
fn real_records() {
    let Ok(dir) = std::env::var("TRINETRA_TOKENS_OUT") else { return };
    let mut st = Store::open(&Path::new(&dir).join("observatory.sqlite")).expect("store");
    let roots = Roots::of_user();
    for (id, ..) in SOURCES {
        let t = std::time::Instant::now();
        let files = roots.files(id);
        for (p, n) in &files {
            st.ingest(id, p, *n, 0, &|| true).expect("read");
        }
        let first = t.elapsed();
        let t = std::time::Instant::now();
        for (p, n) in &files {
            st.ingest(id, p, *n, 0, &|| true).expect("read");
        }
        eprintln!("{id}: {} files, first {first:?}, unchanged {:?}", files.len(), t.elapsed());
    }
    let mut s = st.db.prepare("select source, count(*), sum(uncached), sum(cache_write), sum(cache_read), sum(output) from ai_event group by source").expect("sql");
    let rows = s.query_map([], |r| Ok(format!("{:?} n={:?} in={:?} write={:?} read={:?} out={:?}", r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<i64>>(5)?))).expect("rows");
    rows.flatten().for_each(|r| eprintln!("{r}"));
    let now = unix_ms();
    let t = std::time::Instant::now();
    let a = query_in(&st.db, &Query { from_ms: now - 30 * 86_400_000, to_ms: now, group_by: Dim::Project, filter: HashMap::new(), bins: 120 }).expect("answer");
    eprintln!("30-day query {:?}: {:?}", t.elapsed(), a.total);
    let big = a.sessions.first().expect("a session");
    let t = std::time::Instant::now();
    let x = session_in(&st.db, &big.id).expect("session");
    eprintln!("session {:?}: {} calls, {} agents; {:#?}", t.elapsed(), x.calls_total, x.agents.len(), x.findings.iter().map(|f| &f.title).collect::<Vec<_>>());
}

fn unix_ms() -> i64 {
    crate::backend::ai::unix_us() / 1000
}

#[test]
fn two_loaded_ollama_models_leave_the_model_unknown() {
    let load = |c: char| format!("time=2026-12-29T19:00:00.000-07:00 level=INFO msg=\"loading model via llama-server\" model=C:\\x\\sha256-{}\n", c.to_string().repeat(64));
    let runners = |n: u8| format!("time=2026-12-29T19:00:01.000-07:00 level=INFO msg=\"loaded runners\" count={n}\n");
    let post = "[GIN] 2026/12/29 - 19:05:49 | 200 | 9.67s | 127.0.0.1 | POST \"/api/chat\"\n";
    let model = |text: String| {
        let (mut st, mut out) = (FileState::default(), Out::default());
        text.lines().for_each(|l| ollama::line(l.as_bytes(), &mut st, &mut out));
        out.events[0].model.clone()
    };
    assert!(model(load('a') + &runners(1) + post).is_some());
    assert_eq!(model(load('a') + &runners(1) + &load('b') + &runners(2) + post), None);
}

#[test]
fn a_withdrawn_source_adds_nothing_more() {
    let dir = std::env::temp_dir().join(format!("trinetra-withdrawn-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let p = dir.join("server.log");
    std::fs::write(&p, "[GIN] 2026/12/29 - 19:05:49 | 200 | 9.67s | 127.0.0.1 | POST \"/api/chat\"\n").expect("log");
    let mut st = Store::open(&dir.join("o.sqlite")).expect("db");
    st.ingest("ollama_log", &p, std::fs::metadata(&p).expect("file").len(), 0, &|| false).expect("stopped");
    let n: i64 = st.db.query_row("select (select count(*) from ai_event) + (select count(*) from ai_file)", [], |r| r.get(0)).expect("count");
    assert_eq!(n, 0);
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cancelled_call_in_gateway_and_engine_log_is_one_call() {
    let d = Dir::new("cancelled");
    let mut st = d.store();
    read(&mut st, "ollama_log", &d.write("server.log", "[GIN] 2026/12/29 - 19:05:49 | 200 | 8.39s | 127.0.0.1 | POST \"/api/chat\"\n[GIN] 2026/12/29 - 19:05:49 | 200 | 9.18ms | 127.0.0.1 | POST \"/api/generate\"\n"));
    let end: i64 = st.db.query_row("select max(t) from ai_event", [], |r| r.get(0)).expect("rows");
    let gw = Event { id: "gateway:9".into(), t: end - 8000, latency_ms: Some(8393.0), source: "gateway", app: "Aider".into(), provider: "Ollama".into(), place: "local", status: "cancelled", billing: "local", ..Event::default() };
    st.add_live(&[gw], 0).expect("added");
    let mut q = st.db.prepare("select source, status from ai_event order by latency_ms desc").expect("query");
    let v: Vec<(String, String)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).expect("rows").map(|r| r.expect("row")).collect();
    assert_eq!(v, [("gateway,ollama_log".to_owned(), "cancelled".to_owned()), ("ollama_log".to_owned(), "ok".to_owned())]);
}
