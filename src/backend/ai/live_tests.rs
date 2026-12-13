//! Live validation with a synthetic workload (no browser, no Python): starts the Monitor, sends
//! streamed and non-streamed requests to an Ollama engine on another machine of the network, and
//! compares the engine's inferred answers with the workload's own timing.
//!
//! `TRINETRA_AI_TEST_OLLAMA=<host>:11434 [TRINETRA_AI_TEST_MODEL=<model>] cargo test --release -p sniffnet
//! --lib --features ai ai_live -- --ignored --nocapture`

#![allow(clippy::items_after_statements, clippy::doc_markdown, clippy::print_stdout, clippy::unwrap_used, clippy::expect_used, clippy::cast_precision_loss)]

use crate::backend::Monitor;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Truth {
    start_us: i64,
    ttfb_ms: f64,
    duration_ms: f64,
    streamed: bool,
}

fn now_us() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros()).unwrap()
}

/// One request, on `conn` (opened if None, so callers choose fresh or kept-alive). Returns the ground truth.
fn ask(conn: &mut Option<TcpStream>, addr: &str, path: &str, body: &str, streamed: bool) -> Option<Truth> {
    if conn.is_none() {
        let s = TcpStream::connect(addr).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(120))).ok()?;
        *conn = Some(s);
    }
    let s = conn.as_mut()?;
    let start = now_us();
    let t0 = Instant::now();
    write!(s, "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
    let mut r = BufReader::new(s.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let ttfb = t0.elapsed();
    let mut chunked = false;
    let mut length = 0usize;
    loop {
        line.clear();
        r.read_line(&mut line).ok()?;
        let l = line.to_ascii_lowercase();
        chunked |= l.starts_with("transfer-encoding: chunked");
        if let Some(v) = l.strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" {
            break;
        }
    }
    if chunked {
        loop {
            line.clear();
            r.read_line(&mut line).ok()?;
            let n = usize::from_str_radix(line.trim(), 16).ok()?;
            let mut chunk = vec![0; n + 2];
            r.read_exact(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
        }
    } else {
        let mut b = vec![0; length];
        r.read_exact(&mut b).ok()?;
    }
    Some(Truth { start_us: start, ttfb_ms: ttfb.as_secs_f64() * 1e3, duration_ms: t0.elapsed().as_secs_f64() * 1e3, streamed })
}

#[test]
#[ignore = "needs TRINETRA_AI_TEST_OLLAMA and live capture"]
fn ai_live() {
    let Ok(addr) = std::env::var("TRINETRA_AI_TEST_OLLAMA") else {
        println!("TRINETRA_AI_TEST_OLLAMA not set; skipped");
        return;
    };
    let model = std::env::var("TRINETRA_AI_TEST_MODEL").unwrap_or_else(|_| "qwen2.5-coder:1.5b".into());
    let dir = std::env::temp_dir().join(format!("trinetra-ai-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::backend::ai::init(Some(dir.clone())); // AI observability is opt-in: on for this test
    let monitor = Monitor::start(Some(dir.clone()));
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) && monitor.now().state != crate::backend::MonitorState::Running {
        std::thread::sleep(Duration::from_millis(250));
    }
    let warmup = std::env::var("TRINETRA_AI_TEST_WARMUP").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    std::thread::sleep(Duration::from_secs(warmup));
    let cpu0 = cpu_seconds();
    let prompts = ["Write a haiku about rivers.", "Explain TCP slow start in two sentences.", "List three prime numbers and why.", "Describe a cat in 40 words."];
    let mut truth = vec![];
    let mut kept: Option<TcpStream> = None;
    for (i, p) in prompts.iter().cycle().take(8).enumerate() {
        let streamed = i % 4 != 3;
        let opts = r#""options":{"num_predict":120}"#;
        let (path, body) = if streamed {
            ("/api/chat", format!(r#"{{"model":"{model}","messages":[{{"role":"user","content":"{p}"}}],"stream":true,{opts}}}"#))
        } else {
            ("/api/generate", format!(r#"{{"model":"{model}","prompt":"{p}","stream":false,{opts}}}"#))
        };
        // half the requests on a fresh connection, half on one kept-alive connection (agents do that)
        let mut fresh = None;
        let conn = if i % 2 == 0 { &mut fresh } else { &mut kept };
        if let Some(t) = ask(conn, &addr, path, &body, streamed) {
            println!("workload {} {:>7.0} ms ttfb {:>6.0} ms ({})", if streamed { "streamed    " } else { "non-streamed" }, t.duration_ms, t.ttfb_ms, if i % 2 == 0 { "new connection" } else { "kept-alive" });
            truth.push(t);
        }
        // negatives: metadata calls are not answers
        let mut neg = None;
        let _ = ask(&mut neg, &addr, "/api/show", &format!(r#"{{"model":"{model}"}}"#), false);
        std::thread::sleep(Duration::from_secs(3));
    }
    drop(kept);
    // segments close after a silence; connections close after idling
    std::thread::sleep(Duration::from_secs(10));
    let snap = monitor.ai().expect("engine running");
    let cpu = cpu_seconds().zip(cpu0).map(|(a, b)| a - b);
    let found: Vec<_> = snap.answers.iter().filter(|a| a.service.service == "Ollama").collect();
    let mut used = vec![false; found.len()];
    let (mut tp, mut ttfb_err, mut dur_err) = (0, vec![], vec![]);
    for t in &truth {
        if let Some(i) = (0..found.len()).find(|&i| !used[i] && (found[i].answer.start_us - t.start_us).abs() <= 1_500_000) {
            used[i] = true;
            tp += 1;
            ttfb_err.push((found[i].answer.ttfb_ms - t.ttfb_ms).abs());
            dur_err.push((found[i].answer.duration_ms - t.duration_ms).abs());
        } else {
            println!("missed {} answer at +{:.1}s", if t.streamed { "streamed" } else { "non-streamed" }, (t.start_us - truth[0].start_us) as f64 / 1e6);
        }
    }
    for (i, a) in found.iter().enumerate().filter(|(i, _)| !used[*i]) {
        println!("extra #{i}: {:?} at +{:.1}s {:.0} ms", a.answer.kind, (a.answer.start_us - truth[0].start_us) as f64 / 1e6, a.answer.duration_ms);
    }
    ttfb_err.sort_by(f64::total_cmp);
    dur_err.sort_by(f64::total_cmp);
    let med = |v: &[f64]| v.get(v.len() / 2).copied().unwrap_or(f64::NAN);
    println!("answers {} found {tp} extra {} | TTFB err median {:.0} ms, duration err median {:.0} ms", truth.len(), found.len() - tp, med(&ttfb_err), med(&dur_err));
    for u in &snap.usage {
        println!("usage {:<20} -> {:<14} {:?}/{:?} via {} in {} out {}", u.key.app, u.key.service.service, u.key.service.location, u.key.service.kind, u.key.service.basis, u.bytes_in, u.bytes_out);
    }
    println!("stats {:?}", snap.stats);
    println!("loopback {:?}", snap.stats.loopback);
    println!("process CPU during workload: {cpu:?} s (whole Monitor, not only the AI engine)");
    let stored: i64 = rusqlite::Connection::open(dir.join("ai.sqlite"))
        .and_then(|c| c.query_row("select count(*) from answer", [], |r| r.get(0)))
        .unwrap_or(-1);
    println!("ai.sqlite answers stored: {stored}");
    crate::backend::shutdown();
    assert!(!truth.is_empty(), "workload failed (is the engine reachable?)");
    assert!(tp * 10 >= truth.len() * 8, "recall below 0.8");
}

#[cfg(windows)]
fn cpu_seconds() -> Option<f64> {
    let pid = std::process::id();
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("(Get-Process -Id {pid}).TotalProcessorTime.TotalSeconds")])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().replace(',', ".").parse().ok()
}

#[cfg(not(windows))]
fn cpu_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let f: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
}

/// Fake inference engine on loopback port 1234 (LM Studio's port; no model loaded): streamed answers
/// as chunked tokens every 15-40 ms after a delay, or one delayed block. Checks the loopback source,
/// direction by engine port, labelling and detection on this machine.
#[test]
#[ignore = "opens the loopback capture and a local server on port 1234"]
fn ai_live_loopback() {
    use std::net::TcpListener;
    let Ok(listener) = TcpListener::bind("127.0.0.1:1234") else {
        println!("port 1234 busy; skipped");
        return;
    };
    std::thread::spawn(move || {
        for (n, conn) in listener.incoming().enumerate() {
            let Ok(mut c) = conn else { continue };
            std::thread::spawn(move || {
                let mut r = BufReader::new(c.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    let mut len = 0usize;
                    loop {
                        line.clear();
                        if r.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                        if line == "\r\n" {
                            break;
                        }
                    }
                    let mut body = vec![0; len];
                    if r.read_exact(&mut body).is_err() {
                        return;
                    }
                    let streamed = !String::from_utf8_lossy(&body).contains("\"stream\":false");
                    std::thread::sleep(Duration::from_millis(150 + 97 * (n as u64 % 7)));
                    if streamed {
                        let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n");
                        for i in 0..(40 + 13 * (n % 5)) {
                            let tok = format!("{{\"message\":{{\"content\":\"token{i}\"}},\"done\":false,\"pad\":\"................................................................................\"}}\n");
                            let _ = write!(c, "{:x}\r\n{tok}\r\n", tok.len());
                            std::thread::sleep(Duration::from_millis(15 + (i as u64 * 7) % 25));
                        }
                        let _ = c.write_all(b"0\r\n\r\n");
                    } else {
                        let block = "x".repeat(900);
                        let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{block}", block.len());
                    }
                }
            });
        }
    });
    crate::backend::ai::init(None); // AI observability is opt-in: on for this test
    let monitor = Monitor::start(None);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) && monitor.now().state != crate::backend::MonitorState::Running {
        std::thread::sleep(Duration::from_millis(250));
    }
    std::thread::sleep(Duration::from_secs(3));
    let mut truth = vec![];
    let mut kept: Option<TcpStream> = None;
    for i in 0..10 {
        let streamed = i % 5 != 4;
        let body = format!(r#"{{"model":"fake","stream":{streamed}}}"#);
        let mut fresh = None;
        let conn = if i % 2 == 0 { &mut fresh } else { &mut kept };
        if let Some(t) = ask(conn, "127.0.0.1:1234", "/api/chat", &body, streamed) {
            truth.push(t);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    drop(kept);
    std::thread::sleep(Duration::from_secs(10));
    let snap = monitor.ai().expect("engine running");
    println!("loopback {:?}", snap.stats.loopback);
    let found: Vec<_> = snap.answers.iter().filter(|a| a.service.service == "LM Studio").collect();
    let tp = truth.iter().filter(|t| found.iter().any(|a| (a.answer.start_us - t.start_us).abs() <= 1_500_000)).count();
    for a in &found {
        println!("found {:?} {:?} app {} via {} ttfb {:.0} ms dur {:.0} ms", a.answer.kind, a.service.location, a.app, a.service.basis, a.answer.ttfb_ms, a.answer.duration_ms);
    }
    for u in snap.usage.iter().filter(|u| u.key.service.service == "LM Studio") {
        println!("usage {} -> {} {:?} in {} out {} (payload bytes)", u.key.app, u.key.service.service, u.key.service.location, u.bytes_in, u.bytes_out);
    }
    println!("answers {} found {tp} extra {}", truth.len(), found.len().saturating_sub(tp));
    crate::backend::shutdown();
    assert!(snap.stats.loopback.as_deref().is_some_and(|s| s.starts_with("capturing")), "loopback source not running");
    assert_eq!(tp, truth.len());
    assert_eq!(found.len(), truth.len());
}

/// Agent task end to end in Rust: Claude Code on a LAN Ollama model exports OpenTelemetry (protobuf) to
/// the in-process receiver; the task is verified (baseline fails, after passes, clean copy, twice) and
/// attributed. Needs `claude` on PATH and TRINETRA_AI_TEST_OLLAMA. Uses no cloud model.
#[test]
#[ignore = "runs Claude Code against a LAN Ollama"]
fn ai_agent_task_live() {
    use crate::backend::ai::telemetry::{Store, attrib, otlp, tasks};
    let Ok(addr) = std::env::var("TRINETRA_AI_TEST_OLLAMA") else {
        println!("TRINETRA_AI_TEST_OLLAMA not set; skipped");
        return;
    };
    let model = std::env::var("TRINETRA_AI_TEST_MODEL").unwrap_or_else(|_| "qwen2.5-coder:1.5b".into());
    let dir = std::env::temp_dir().join(format!("trinetra-ai-task-{}", std::process::id()));
    let db = dir.join("ai.sqlite");
    let spec = agent_task_spec(&addr, &model, &dir);
    drop(Store::open(&db).unwrap());
    let port = 14_332;
    otlp::start(Some(db.clone()), port);
    std::thread::sleep(Duration::from_millis(300));
    let t0 = Instant::now();
    let r = tasks::run_task(&spec, port, Some(&db)).expect("task ran");
    println!("task {} exit {} in {:.0} s", r.id, r.exit_code, t0.elapsed().as_secs_f64());
    if let Some(v) = &r.verification {
        println!("baseline {:?} {:?} -> after {:?} {:?}, protected {} changed {:?}", v.baseline_exits, v.baseline_tests, v.clean_exits, v.clean_tests, v.protected_n, v.protected_changed);
        println!("verdict: {}", v.verdict);
    }
    let st = otlp::snapshot();
    println!("receiver: {} requests ({} protobuf, {} json), {} records, {} rolled up, {} rejected", st.requests, st.protobuf, st.json, st.records, st.rolled_up, st.rejected);
    let store = Store::open(&db).unwrap();
    let recs = store.records(r.start_ns - 1_000_000_000, Some(&r.id), 100_000).unwrap();
    let at = attrib::attribute(&recs);
    println!("records tagged with the task: {}", recs.len());
    for c in &at.calls {
        println!(
            "call {:<22} in {:>6} out {:>5} cost {:?} ({}) billing {:?}/{} agent {} {}",
            c.model.as_deref().unwrap_or("?"), c.inp, c.out, c.cost, c.how, c.billing, c.billing_detail, c.agent, c.answer
        );
    }
    for k in &at.cost_by_kind {
        println!("cost kind {:?}: {} calls usd {:?} unknown {} {:?}", k.billing, k.calls, k.usd, k.unknown, k.details);
    }
    println!("tools: {:?}", at.tools.iter().map(|t| (&t.name, t.ok)).collect::<Vec<_>>());
    println!("ignored agent-reported cost for local model: {:?}", at.ignored_local_cost);
    let raw: String = store.db.query_row("select coalesce(group_concat(attrs), '') from record", [], |r| r.get(0)).unwrap();
    println!("prompt text stored: {}", raw.contains("returns a * b"));
    assert!(!raw.contains("returns a * b"), "prompt content leaked into storage");
    assert!(!at.calls.is_empty(), "no model calls attributed");
    assert!(at.calls.iter().all(|c| c.billing == attrib::Billing::Local));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A small Python project whose test fails until `mul` exists, and a Claude Code task spec that uses
/// a LAN Ollama model (no cloud model).
fn agent_task_spec(addr: &str, model: &str, dir: &std::path::Path) -> crate::backend::ai::telemetry::tasks::TaskSpec {
    let proj = dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("calc.py"), "def add(a, b):\n    return a + b\n").unwrap();
    std::fs::write(
        proj.join("test_calc.py"),
        "import unittest\nfrom calc import add, mul\n\nclass T(unittest.TestCase):\n    def test_add(self):\n        self.assertEqual(add(2, 3), 5)\n    def test_mul(self):\n        self.assertEqual(mul(2, 3), 6)\n\nif __name__ == '__main__':\n    unittest.main()\n",
    )
    .unwrap();
    let claude = if cfg!(windows) { "claude.exe" } else { "claude" };
    let env = ["ANTHROPIC_DEFAULT_HAIKU_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL", "ANTHROPIC_DEFAULT_OPUS_MODEL", "CLAUDE_CODE_SUBAGENT_MODEL", "ANTHROPIC_MODEL"]
        .iter()
        .map(|k| ((*k).to_owned(), model.to_owned()))
        .chain([
            ("ANTHROPIC_BASE_URL".to_owned(), format!("http://{addr}")),
            ("ANTHROPIC_AUTH_TOKEN".to_owned(), "ollama".to_owned()),
            ("ANTHROPIC_API_KEY".to_owned(), String::new()),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(), "1".to_owned()),
        ])
        .collect();
    crate::backend::ai::telemetry::tasks::TaskSpec {
        name: "add mul() to calc.py (Rust engine live test)".into(),
        project: "ai-live".into(),
        argv: vec![
            claude.into(),
            "-p".into(),
            "Add a function mul(a, b) to calc.py that returns a * b. Edit calc.py only.".into(),
            "--allowedTools".into(),
            "Read,Edit,Write".into(),
        ],
        cwd: Some(proj),
        verify: Some("python -m unittest -q".into()),
        protect: vec![],
        timeout: Duration::from_secs(300),
        env,
        flush: Duration::from_secs(4),
    }
}

/// Whole engine on live traffic: Monitor (capture, loopback, OTLP receiver, hardware) + Claude Code on a
/// LAN Ollama model: the network-inferred answer must be corroborated by the agent's own telemetry.
/// With TRINETRA_AI_TEST_LOCAL_MODEL, local Ollama answers are also checked for GPU energy estimates.
#[test]
#[ignore = "live capture, Claude Code on a LAN Ollama, optional local model"]
fn ai_integration_live() {
    use crate::backend::ai::telemetry::tasks;
    let Ok(addr) = std::env::var("TRINETRA_AI_TEST_OLLAMA") else {
        println!("TRINETRA_AI_TEST_OLLAMA not set; skipped");
        return;
    };
    let model = std::env::var("TRINETRA_AI_TEST_MODEL").unwrap_or_else(|_| "qwen2.5-coder:1.5b".into());
    let port: u16 = 14_333;
    let dir = std::env::temp_dir().join(format!("trinetra-ai-int-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(crate::backend::ai::otlp_port(), port, "run with TRINETRA_OTLP_PORT=14333");
    std::fs::create_dir_all(&dir).unwrap();
    crate::backend::ai::init(Some(dir.clone())); // AI observability is opt-in: on for this test
    let monitor = Monitor::start(Some(dir.clone()));
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) && monitor.now().state != crate::backend::MonitorState::Running {
        std::thread::sleep(Duration::from_millis(250));
    }
    std::thread::sleep(Duration::from_secs(3));
    let cpu0 = cpu_seconds();
    let spec = agent_task_spec(&addr, &model, &dir);
    let r = tasks::run_task(&spec, port, Some(&dir.join("ai.sqlite"))).expect("task ran");
    println!("task {} exit {} verdict {:?}", r.id, r.exit_code, r.verification.as_ref().map(|v| v.verdict.clone()));
    let mut local_truth = 0;
    if let Ok(local_model) = std::env::var("TRINETRA_AI_TEST_LOCAL_MODEL") {
        for p in ["Write a haiku about rivers.", "Explain TCP slow start in two sentences.", "Describe a cat in 40 words."] {
            let body = format!(r#"{{"model":"{local_model}","messages":[{{"role":"user","content":"{p}"}}],"stream":true,"keep_alive":"30s","options":{{"num_predict":120}}}}"#);
            let mut fresh = None;
            if ask(&mut fresh, "127.0.0.1:11434", "/api/chat", &body, true).is_some() {
                local_truth += 1;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    }
    std::thread::sleep(Duration::from_secs(10));
    let snap = monitor.ai().expect("engine");
    let cpu = cpu_seconds().zip(cpu0).map(|(a, b)| a - b);
    let hw = crate::backend::ai::hw::snapshot();
    let otlp = crate::backend::ai::telemetry::otlp::snapshot();
    for a in &snap.answers {
        println!(
            "answer {:<8} {:?}/{:?} app {:<12} ttfb {:>6.0} ms dur {:>6.0} ms | corroborated by {:?} tokens {:?}/{:?} model {:?} cost {:?} ({:?}) | energy {:?} J ({})",
            a.service.service, a.service.location, a.answer.kind, a.app, a.answer.ttfb_ms, a.answer.duration_ms,
            a.corroborated_by, a.tokens_in, a.tokens_out, a.model, a.cost_usd, a.cost_basis, a.gpu_energy_j.map(f64::round), a.energy_basis
        );
    }
    println!("hardware: devices {:?}", hw.devices.iter().map(|d| (&d.name, &d.hwid, d.collector.as_str())).collect::<Vec<_>>());
    println!("hardware: available {:?} unavailable {:?} samples {} mean {:?} ms", hw.available, hw.unavailable, hw.samples, hw.sample_ms_mean.map(f64::round));
    for p in &hw.ai_processes {
        println!("ai process {} cpu {:.1}% rss {:.0} MB on_gpu {:?}", p.name, p.cpu_pct, p.rss_mb, p.on_gpu);
    }
    println!("receiver {:?} requests {} records {}", otlp.listening, otlp.requests, otlp.records);
    println!("stats {:?}", snap.stats);
    println!("process CPU over the run: {cpu:?} s");
    // the desktop's view: every value has its evidence, and unknown is never a number
    let o = crate::backend::ai::report::overview(3600).expect("overview");
    let ag = o.agents.as_ref().expect("agent telemetry");
    println!(
        "overview: {} activity rows, {} answers, agents {} records / {} model calls / {} tasks; hw {} devices",
        o.activity.len(),
        o.answers.len(),
        ag.records,
        ag.model_calls,
        ag.tasks.len(),
        o.hardware.devices.len()
    );
    assert_eq!(otlp.stored, otlp.records, "every record received was stored (none dropped as a duplicate)");
    assert!(ag.model_calls >= 1 && ag.tasks.iter().any(|t| t.id == r.id && t.accepted.is_none()), "task missing or not pending");
    let j = serde_json::to_value(&o).unwrap();
    fn check(v: &serde_json::Value, bad: &mut usize) {
        match v {
            serde_json::Value::Object(m) => {
                if let (Some(e), Some(val)) = (m.get("evidence"), m.get("value"))
                    && (e == "unknown") != val.is_null()
                {
                    *bad += 1;
                }
                m.values().for_each(|x| check(x, bad));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| check(x, bad)),
            _ => {}
        }
    }
    let mut bad = 0;
    check(&j, &mut bad);
    assert_eq!(bad, 0, "a value and its evidence disagree");
    let t = Instant::now();
    let late = crate::backend::ai::shutdown(Duration::from_secs(5));
    println!("AI shutdown {:.0} ms, threads still running: {late:?}", t.elapsed().as_secs_f64() * 1e3);
    assert!(late.is_empty(), "AI threads did not stop: {late:?}");
    crate::backend::shutdown();
    let remote: Vec<_> = snap.answers.iter().filter(|a| a.service.location == crate::backend::ai::catalog::Location::Remote).collect();
    assert!(!remote.is_empty(), "no network answer for the agent's model call");
    assert!(remote.iter().any(|a| a.corroborated_by.as_deref() == Some("claude-code") && a.tokens_in.is_some()), "not corroborated");
    assert!(snap.answers.iter().filter(|a| a.corroborated_by.is_none()).all(|a| a.tokens_in.is_none() && a.cost_usd.is_none()));
    if local_truth > 0 {
        let local: Vec<_> = snap.answers.iter().filter(|a| a.service.location == crate::backend::ai::catalog::Location::Local).collect();
        assert_eq!(local.len(), local_truth);
        if hw.devices.iter().any(|d| d.collector == "nvidia-smi") {
            assert!(local.iter().all(|a| a.gpu_energy_j.is_some()), "GPU energy missing");
        }
    }
}

/// Product demo driver: runs a real agent task through the engine's task runner against a running
/// Trinetra (its receiver port and its `ai.sqlite`), so the app shows it like any other task.
/// Claude Code on a local Ollama model, an MCP tool server, and an independent check. No cloud model.
/// `TRINETRA_DEMO_DB=<data dir>/ai.sqlite TRINETRA_DEMO_PORT=4318 TRINETRA_DEMO_OLLAMA=127.0.0.1:11434
/// [TRINETRA_DEMO_MODEL=qwen-local:latest] cargo test --release -p sniffnet --lib --features ai ai_demo -- --ignored --nocapture`
#[test]
#[ignore = "drives a running Trinetra with a local model"]
fn ai_demo() {
    let db = std::path::PathBuf::from(std::env::var("TRINETRA_DEMO_DB").expect("TRINETRA_DEMO_DB"));
    let port: u16 = std::env::var("TRINETRA_DEMO_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(4318);
    let addr = std::env::var("TRINETRA_DEMO_OLLAMA").unwrap_or_else(|_| "127.0.0.1:11434".into());
    let model = std::env::var("TRINETRA_DEMO_MODEL").unwrap_or_else(|_| "qwen-local:latest".into());
    let dir = std::env::temp_dir().join(format!("trinetra-ai-demo-{}", std::process::id()));
    let proj = dir.join("invoice");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("invoice.py"), "def line_total(qty, unit, discount_pct=0):\n    return qty * unit  # TODO: apply the discount, round to cents\n").unwrap();
    std::fs::write(
        proj.join("test_invoice.py"),
        "import unittest\nfrom invoice import line_total\n\nclass T(unittest.TestCase):\n    def test_discount(self):\n        self.assertEqual(line_total(3, 19.99, 10), 53.97)\n    def test_plain(self):\n        self.assertEqual(line_total(2, 5.0), 10.0)\n\nif __name__ == '__main__':\n    unittest.main()\n",
    )
    .unwrap();
    let mcp_server = std::env::current_dir().unwrap().join("experiments/agentobs/demo/mcp_invoice.py");
    let mcp = proj.join("mcp.json");
    std::fs::write(&mcp, serde_json::json!({"mcpServers": {"invoice": {"command": "python", "args": [mcp_server]}}}).to_string()).unwrap();
    let mut spec = agent_task_spec(&addr, &model, &dir);
    spec.name = "Fix the invoice discount (demo)".into();
    spec.project = "invoice-demo".into();
    spec.cwd = Some(proj.clone());
    spec.verify = Some("python -m unittest -q".into());
    spec.timeout = Duration::from_secs(600);
    spec.flush = Duration::from_secs(6);
    spec.argv = vec![
        if cfg!(windows) { "claude.exe" } else { "claude" }.into(),
        "-p".into(),
        "invoice.py has a bug: line_total ignores discount_pct. First call the price_check tool with qty 3, unit 19.99, \
         discount_pct 10 to get the expected total. Then fix line_total in invoice.py so it applies the percentage \
         discount and rounds to 2 decimals. Edit invoice.py only."
            .into(),
        "--mcp-config".into(),
        mcp.to_string_lossy().into_owned(),
        "--allowedTools".into(),
        "Read,Edit,Write,mcp__invoice__price_check".into(),
    ];
    let t = Instant::now();
    let r = crate::backend::ai::telemetry::tasks::run_task(&spec, port, Some(&db)).expect("task");
    println!(
        "task {} exit {} in {:.0} s; verification {:?}",
        r.id,
        r.exit_code,
        t.elapsed().as_secs_f64(),
        r.verification.as_ref().map(|v| (&v.verdict, &v.baseline_exits, &v.clean_exits))
    );
    println!("project kept at {}", proj.display());
}
