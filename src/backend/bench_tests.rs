//! Whole-engine benchmark, the same with and without the `ai` feature (run once per build):
//! Monitor running for a fixed time under a request workload; reports process CPU, peak memory,
//! request latency (LAN engine, loopback engine, LAN generation), dropped AI frames and shutdown time.
//! `TRINETRA_BENCH_MODE=none` measures the workload without a Monitor.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout, clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use super::Monitor;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

fn req(addr: &str, path: &str, body: Option<&str>) -> Option<(f64, f64)> {
    let t0 = Instant::now();
    let mut s = TcpStream::connect_timeout(&addr.parse().ok()?, Duration::from_secs(5)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
    let head = match body {
        Some(b) => format!("POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len()),
        None => format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
    };
    s.write_all(head.as_bytes()).ok()?;
    let mut first = [0u8; 1];
    s.read_exact(&mut first).ok()?;
    let ttfb = t0.elapsed().as_secs_f64() * 1e3;
    let mut rest = Vec::with_capacity(4096);
    s.take(8 << 20).read_to_end(&mut rest).ok()?;
    Some((ttfb, t0.elapsed().as_secs_f64() * 1e3))
}

/// Minimal engine stand-in on loopback port 1234 (an engine port): reads one request and answers
/// with a small JSON body, so the loopback path is measured without any model.
fn stub_engine() -> Option<String> {
    let l = std::net::TcpListener::bind("127.0.0.1:1234").ok()?;
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf = [0u8; 2048];
            let _ = c.read(&mut buf);
            let body = r#"{"models":[{"name":"stub"}]}"#;
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    Some("127.0.0.1:1234".into())
}

fn pct(v: &mut [f64], p: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[((v.len() - 1) as f64 * p).round() as usize])
}

/// (cpu s, working set MB, peak working set MB) of this process
#[cfg(windows)]
fn proc_stats() -> Option<(f64, f64, f64)> {
    let pid = std::process::id();
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("$p=Get-Process -Id {pid}; \"$($p.TotalProcessorTime.TotalSeconds) $($p.WorkingSet64) $($p.PeakWorkingSet64)\"")])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).replace(',', ".");
    let f: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    Some((*f.first()?, f.get(1)? / 1_048_576.0, f.get(2)? / 1_048_576.0))
}

#[cfg(not(windows))]
fn proc_stats() -> Option<(f64, f64, f64)> {
    let st = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb = |k: &str| st.lines().find(|l| l.starts_with(k))?.split_whitespace().nth(1)?.parse::<f64>().ok();
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let f: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0, kb("VmRSS:")? / 1024.0, kb("VmHWM:")? / 1024.0))
}

#[test]
#[ignore = "benchmark: live capture, TRINETRA_BENCH_LAN=<host:port> of an Ollama"]
fn monitor_bench() {
    let Ok(lan) = std::env::var("TRINETRA_BENCH_LAN") else {
        println!("TRINETRA_BENCH_LAN not set; skipped");
        return;
    };
    let local = stub_engine().expect("port 1234 busy");
    let model = std::env::var("TRINETRA_BENCH_MODEL").unwrap_or_else(|_| "qwen2.5-coder:1.5b".into());
    let secs: u64 = std::env::var("TRINETRA_BENCH_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(45);
    let none = std::env::var("TRINETRA_BENCH_MODE").is_ok_and(|m| m == "none");
    let ai = cfg!(feature = "ai");
    let dir = std::env::temp_dir().join(format!("trinetra-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (base_cpu, base_ws, _) = proc_stats().unwrap();
    let t_start = Instant::now();
    #[cfg(feature = "ai")]
    if !none {
        std::fs::create_dir_all(&dir).unwrap();
        super::ai::init(Some(dir.clone())); // opt-in: on for the AI build's rounds
    }
    let monitor = (!none).then(|| Monitor::start(Some(dir.clone())));
    if let Some(m) = &monitor {
        while t_start.elapsed() < Duration::from_secs(20) && m.now().state != super::MonitorState::Running {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let startup_ms = t_start.elapsed().as_secs_f64() * 1e3;
    std::thread::sleep(Duration::from_secs(2));
    let (cpu0, _, _) = proc_stats().unwrap();
    let generate = format!(r#"{{"model":"{model}","prompt":"Count to five.","stream":false,"keep_alive":"5m","options":{{"num_predict":16,"temperature":0}}}}"#);
    let _ = req(&lan, "/api/generate", Some(&generate)); // warm the model outside the measured window
    let (mut lan_ms, mut local_ms, mut gen_ms, mut failed) = (vec![], vec![], vec![], 0u32);
    let t = Instant::now();
    let mut i = 0u64;
    while t.elapsed() < Duration::from_secs(secs) {
        i += 1;
        match req(&lan, "/api/tags", None) {
            Some((_, total)) => lan_ms.push(total),
            None => failed += 1,
        }
        match req(&local, "/api/tags", None) {
            Some((_, total)) => local_ms.push(total),
            None => failed += 1,
        }
        if i.is_multiple_of(25) {
            match req(&lan, "/api/generate", Some(&generate)) {
                Some((_, total)) => gen_ms.push(total),
                None => failed += 1,
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let elapsed = t.elapsed().as_secs_f64();
    let (cpu1, ws, peak) = proc_stats().unwrap();
    #[cfg(feature = "ai")]
    let ai_stats = monitor.as_ref().and_then(|m| {
        std::thread::sleep(Duration::from_secs(8)); // let the last answers close (outside the measured window)
        m.ai()
    })
    .map(|s| {
        let hw = crate::backend::ai::hw::snapshot();
        format!(
            "answers {} of {} generations sent (incl. warm-up); hw samples {} mean {:?} ms; cost {:?}; {:?}",
            s.answers.len(),
            gen_ms.len() + 1,
            hw.samples,
            hw.sample_ms_mean,
            s.stats.cost,
            s.stats
        )
    });
    #[cfg(not(feature = "ai"))]
    let ai_stats: Option<String> = None;
    let t_stop = Instant::now();
    if monitor.is_some() {
        super::shutdown();
    }
    let shutdown_ms = t_stop.elapsed().as_secs_f64() * 1e3;
    drop(monitor);
    let _ = std::fs::remove_dir_all(&dir);
    let r = |v: &mut Vec<f64>| format!("n {} p50 {:.2} p95 {:.2}", v.len(), pct(v, 0.5).unwrap_or(f64::NAN), pct(v, 0.95).unwrap_or(f64::NAN));
    println!(
        "BENCH mode {} | {elapsed:.0} s | cpu {:.2} s ({:.2}% of a core) | working set {ws:.0} MB (base {base_ws:.0}) peak {peak:.0} MB | startup {startup_ms:.0} ms | shutdown {shutdown_ms:.0} ms | failed {failed}",
        if none { "none" } else if ai { "ai" } else { "off" },
        cpu1 - cpu0,
        (cpu1 - cpu0) / elapsed * 100.0
    );
    println!("BENCH lan /api/tags {} | loopback /api/tags {} | lan generate {}", r(&mut lan_ms), r(&mut local_ms), r(&mut gen_ms));
    println!("BENCH ai {ai_stats:?} | cpu before start {base_cpu:.2} s");
}
