//! Endurance tests for the accounting and history layers.
//!
//! **Simulated time** (run with every `cargo test`): days of synthetic counters and a controlled
//! clock, with reboots, app restarts, sleep, clock corrections and counter resets. The tests take
//! seconds and do not depend on the machine.
//!
//! **Real time** (`#[ignore]`, run by hand): the real collector on this machine's interfaces,
//! writing to a temporary database, for `TRINETRA_ENDURANCE_HOURS` (default 8). Every 5 minutes
//! it checks the worker's health, process memory and database size, then reconciles the
//! report with independent counter readings. Commands are in `docs/STABILIZATION-RC4.md`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::cast_possible_truncation)]

use super::accounting::engine::{self, CounterState, Origin, Reading, Step};
use super::accounting::report::{self, Granularity, Request};
use super::accounting::store::{SeriesInfo, Store, Tier};
use super::accounting::{MEASURED_S, REC_RX, REC_TX, RX, TX};

/// Deterministic generator: the same run on every machine.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

const DAY: u64 = 86_400;

/// Simulated accounting over `days`. Returns (bytes counted, bytes that really crossed after the
/// first baseline, bytes unknowable: traffic between the last sample and a reboot or reset).
fn simulate_accounting(days: u64) -> (Store, u64, u64, u64, i64, i64) {
    let interval = 60; // simulated sampling period (the app samples every 15 s)
    let mut store = Store::in_memory(jiff::tz::TimeZone::UTC).unwrap();
    store.note_series(SeriesInfo { id: "eth".into(), label: "eth".into(), kind: "physical".into(), detail: String::new(), first_seen: 0, last_seen: 0 });
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let t0 = 1_800_000_000 - 1_800_000_000 % DAY;
    let (mut wall, mut mono, mut boot, mut instance) = (t0, 0u64, t0 - 3_600, 1u64);
    let (mut rx, mut tx) = (5_000_000u64, 1_000_000u64); // counters since boot
    let mut state: Option<CounterState> = None;
    let mut last_mono: Option<u64> = None; // None: a new process (restart)
    let (mut truth, mut lost, mut unsampled) = (0u64, 0u64, 0u64);
    let mut closed_until = 0u64;
    let end = t0 + days * DAY;
    let mut step_no = 0u64;
    while wall < end {
        step_no += 1;
        // events (rare; each a real-world disturbance)
        match rng.below(20_000) {
            0..=2 => {
                // reboot: counters restart, traffic since the last sample is unknowable
                lost += unsampled;
                unsampled = 0;
                rx = 0;
                tx = 0;
                boot = wall;
                last_mono = None;
            }
            3..=5 => closed_until = wall + 3_600 * (1 + rng.below(10)), // app closed for hours
            6..=7 => {
                // sleep (monotonic clock stopped, as on Linux)
                wall += 3_600 * (1 + rng.below(8));
            }
            8 => {
                // interface recreated: new instance, counters from zero
                lost += unsampled;
                unsampled = 0;
                instance += 1;
                rx = 0;
                tx = 0;
            }
            9 => wall = wall.saturating_sub(3_600), // clock set back an hour
            10 => wall += 7_200,                    // clock set forward two hours
            _ => {}
        }
        // traffic in this interval
        let (din, dout) = (rng.below(2_000_000), rng.below(300_000));
        rx += din;
        tx += dout;
        if state.is_some() {
            truth += din + dout;
            unsampled += din + dout;
        }
        wall += interval;
        mono += interval;
        if wall < closed_until {
            last_mono = None; // the next sample comes from a new process
            continue;
        }
        let cur = Reading { instance, rx, tx, at: wall, boot };
        match engine::step(state.as_ref(), &cur, interval, last_mono.map(|m| mono - m)) {
            Step::Delta(d) => {
                let (from, to) = (d.from as i64, d.to as i64);
                if d.origin == Origin::Measured {
                    store.add("eth", RX, from, to, d.rx);
                    store.add("eth", TX, from, to, d.tx);
                    store.add("eth", MEASURED_S, from, to, d.to - d.from);
                } else {
                    store.add("eth", REC_RX, from, to, d.rx);
                    store.add("eth", REC_TX, from, to, d.tx);
                }
            }
            Step::Rejected(why) => panic!("plausible traffic rejected: {why}"),
            Step::Baseline => {}
        }
        unsampled = 0;
        state = Some(CounterState { instance, rx, tx, at: wall, boot });
        last_mono = Some(mono);
        if step_no.is_multiple_of(60) {
            store.flush(&[]).unwrap();
        }
    }
    store.flush(&[]).unwrap();
    let report = report::build(&store, &Request { from: t0 as i64 - 2 * DAY as i64, to: end as i64 + 2 * DAY as i64, granularity: Granularity::Day, interface: None }, end as i64 + 2 * DAY as i64).unwrap();
    let counted = report.total.rx + report.total.tx + report.total.rec_rx + report.total.rec_tx;
    (store, counted, truth, lost, t0 as i64 - 2 * DAY as i64, end as i64 + 2 * DAY as i64)
}

fn tier_total(s: &Store, tier: Tier, from: i64, to: i64) -> u64 {
    s.query(tier, from, to, &["eth".to_string()])
        .unwrap()
        .iter()
        .filter(|r| [RX, TX, REC_RX, REC_TX].contains(&r.metric.as_str()))
        .map(|r| r.value)
        .sum()
}

/// Simulated: 90 days of accounting with every disturbance. Every byte the counters can account
/// for is counted exactly once, at every resolution.
#[test]
fn simulated_90_days_of_accounting_reconcile_exactly() {
    let (store, counted, truth, lost, from, to) = simulate_accounting(90);
    assert!(truth > 0 && lost < truth / 10, "the simulation exercised traffic: truth {truth}, lost {lost}");
    assert_eq!(counted, truth - lost, "report = real traffic − traffic unknowable at reboots and resets");
    let _ = (from, to);
    for tier in Tier::ALL {
        // the whole range, so month and day buckets that start before `from` are included
        assert_eq!(tier_total(&store, tier, 0, i64::MAX / 2), counted, "{tier:?} holds the same total");
    }
}

/// Simulated: 86 days of history with restarts and clock corrections; the daily totals (kept 90
/// days) hold every byte once after the 5-minute detail has expired.
#[test]
#[cfg(feature = "ai")]
fn simulated_86_days_of_history_keep_every_byte_once() {
    use super::history::{Cell, History, NetworkKey, Pair};
    let path = std::env::temp_dir().join(format!("trinetra-endurance-history-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let t0 = 1_800_000_000 - 1_800_000_000 % DAY;
    let mut truth = 0u64;
    let mut h = History::open(&path, t0).unwrap();
    let net = NetworkKey { asn: "1".into(), organisation: "Net".into() };
    let mut wall = t0;
    for day in 0..86 {
        // six active periods a day, a restart and a clock wobble now and then (each period is a
        // bucket sealed and saved: the cost of the test is SQLite commits)
        for k in 0..6u64 {
            wall = t0 + day * DAY + 9 * 3_600 + k * 600 + rng.below(299);
            if rng.below(40) == 0 {
                wall = wall.saturating_sub(900); // clock set back 15 minutes
            }
            let bytes = 1 + rng.below(10_000);
            let app = ["browser", "editor", "agent"][rng.below(3) as usize];
            h.record_total(wall, bytes, 0);
            h.record(wall, app, Some("svc"), net.clone(), Cell { bytes_in: bytes, bytes_out: 0, observed: false });
            truth += bytes;
        }
        if rng.below(5) == 0 {
            h.flush(wall, true);
            drop(h);
            h = History::open(&path, wall + 60).unwrap();
        }
    }
    h.flush(wall, true);
    drop(h);
    // reopened long after: only the daily totals remain
    let h = History::open(&path, wall + 2 * DAY).unwrap();
    let bounds = [t0 as i64 - DAY as i64, (wall + 2 * DAY) as i64];
    let sum: u64 = h.usage(Pair::AppService, &bounds).cells.iter().map(|c| c.bytes_in).sum();
    assert_eq!(sum, truth);
    assert!(h.error().is_none());
    drop(h);
    let _ = std::fs::remove_file(&path);
}

/// Real time, this machine, with an isolated database in a temporary folder (never the app's).
/// `TRINETRA_ENDURANCE_HOURS=8|24|72`; optional `TRINETRA_ENDURANCE_LOG=<file.csv>` for the
/// health log (a `.summary.txt` is written beside it) and `TRINETRA_ENDURANCE_EVERY_S` (default
/// 300) for its period (`TRINETRA_ENDURANCE_MINUTES` overrides the hours, for a short check). Each row: worker health and errors, sample and flush age, rejected
/// samples, this process's CPU and memory, database size, and the report against the interface
/// counters so far. A problem is logged and the run goes on; the test fails at the end.
/// The period is active time: time the machine spends suspended (sleep, Modern Standby) is
/// measured and added, up to three times the period in all. After a wake the worker has 45 s to
/// resume before its health is judged.
#[test]
#[ignore = "real elapsed time: hours; run by hand (see docs/STABILIZATION-RC4.md)"]
fn real_time_accounting_endurance() {
    use super::accounting;
    use std::io::Write as _;
    use std::time::{Duration, Instant};
    let env_u64 = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let hours = env_u64("TRINETRA_ENDURANCE_HOURS", 8);
    let every = env_u64("TRINETRA_ENDURANCE_EVERY_S", 300).max(30);
    // TRINETRA_ENDURANCE_MINUTES, for a short check of the harness itself
    let minutes = env_u64("TRINETRA_ENDURANCE_MINUTES", hours * 60);
    let dir = std::env::temp_dir().join(format!("trinetra-endurance-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // per physical interface (the report's internet estimate counts the same set)
    let physical = || -> Counters {
        trinetra_ifstats::sample()
            .unwrap_or_default()
            .iter()
            .filter(|i| i.kind == trinetra_ifstats::Kind::Physical)
            .map(|i| (i.id.clone(), i.rx_bytes + i.tx_bytes))
            .collect()
    };
    let unix = || i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).unwrap();
    let reported = |t0: i64| {
        accounting::with_store(|s| report::build(s, &Request { from: t0 - 600, to: unix() + 600, granularity: Granularity::Hour, interface: None }, unix() + 600))
            .and_then(Result::ok)
            .map_or(0, |r| r.total.rx + r.total.rec_rx + r.total.tx + r.total.rec_tx)
    };
    let log_path = std::env::var_os("TRINETRA_ENDURANCE_LOG").map(std::path::PathBuf::from);
    let mut log = log_path.as_ref().map(|p| std::fs::File::create(p).unwrap());
    let mut line = |text: &str| {
        println!("{text}");
        if let Some(f) = log.as_mut() {
            let _ = writeln!(f, "{text}");
            let _ = f.flush();
        }
    };
    line("utc,elapsed_s,running,error,last_sample_age_s,last_flush_age_s,rejected,interfaces,cpu_pct,rss_bytes,db_bytes,report_bytes,counter_bytes,unreported_bytes");
    let t0 = unix();
    let mut base = physical();
    let mut outer = 0u64;
    accounting::start(Some(dir.clone()));
    let mut sys = sysinfo::System::new().expect("process table");
    let pid = sysinfo::get_current_pid().unwrap();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    let started = Instant::now();
    let (mut max_rss, mut first_rss, mut problems) = (0u64, None, Vec::<String>::new());
    let mut slept = 0u64;
    let mut missing = std::collections::HashSet::<String>::new();
    // a sleep that took this much longer than asked: the process was suspended meanwhile
    let nap = |d: Duration| {
        let t = Instant::now();
        std::thread::sleep(d);
        let over = t.elapsed().saturating_sub(d);
        if over > Duration::from_secs(30) { over.as_secs() } else { 0 }
    };
    let active = |slept: u64| started.elapsed().as_secs().saturating_sub(slept);
    while active(slept) < minutes * 60 && started.elapsed() < Duration::from_secs(minutes * 180) {
        // the counters are read as often as the worker reads them, so a reset (sleep, adapter
        // restart) loses as little here as there
        let row_due = Instant::now() + Duration::from_secs(every);
        let mut woke = false;
        while Instant::now() < row_due {
            let s = nap(Duration::from_secs(15).min(row_due.saturating_duration_since(Instant::now())));
            if s > 0 {
                slept += s;
                woke = true;
                println!("{} s: suspended for about {s} s", started.elapsed().as_secs());
            }
            let now_counters = physical();
            for (id, v) in &now_counters {
                if let Some(b) = base.get(id).filter(|b| v < *b) {
                    println!("{} s: counter of interface {id} reset ({b} -> {v})", started.elapsed().as_secs());
                }
            }
            outer += counter_delta(&base, &now_counters).0;
            // an interface missing from one reading keeps its last value, as the worker keeps it
            for id in base.keys().filter(|id| !now_counters.contains_key(*id)) {
                if missing.insert(id.clone()) {
                    println!("{} s: interface {id} not listed", started.elapsed().as_secs());
                }
            }
            for (id, v) in now_counters {
                if missing.remove(&id) {
                    println!("{} s: interface {id} listed again", started.elapsed().as_secs());
                }
                base.insert(id, v);
            }
        }
        // after a wake the worker needs one iteration to report again; a new suspension meanwhile
        // leaves its health unjudged (the next row judges it)
        let mut unjudged = false;
        if woke {
            let deadline = Instant::now() + Duration::from_secs(45);
            while !accounting::status().running && Instant::now() < deadline {
                let s = nap(Duration::from_secs(1));
                if s > 0 {
                    slept += s;
                    unjudged = true;
                    println!("{} s: suspended again for about {s} s", started.elapsed().as_secs());
                    break;
                }
            }
        }
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let (cpu, rss) = sys.process(pid).map_or((0.0, 0), |p| (p.cpu_usage(), p.memory()));
        first_rss.get_or_insert(rss);
        max_rss = max_rss.max(rss);
        let st = accounting::status();
        let age = |t: Option<u64>| t.map_or(-1, |t| unix() - i64::try_from(t).unwrap_or(0));
        let (sample_age, flush_age) = (age(st.last_sample), age(st.last_flush));
        let got = reported(t0);
        let elapsed = started.elapsed().as_secs();
        let error = st.error.clone().unwrap_or_default().replace([',', '\n'], ";");
        line(&format!(
            "{},{elapsed},{},{error},{sample_age},{flush_age},{},{},{cpu:.2},{rss},{},{got},{outer},{}",
            unix(),
            st.running,
            st.rejected,
            st.interfaces_seen,
            st.database_bytes,
            i128::from(outer) - i128::from(got)
        ));
        if unjudged {
            continue;
        }
        if !st.running {
            problems.push(format!("{elapsed} s: worker not running ({error})"));
        }
        if !(0..=120).contains(&sample_age) {
            problems.push(format!("{elapsed} s: last sample {sample_age} s ago: a stalled worker"));
        }
    }
    let active_s = active(slept);
    if active_s < minutes * 60 {
        problems.push(format!("only {active_s} s active of {} s: suspended about {slept} s", minutes * 60));
    }
    accounting::shutdown();
    outer += counter_delta(&base, &physical()).0;
    let got = reported(t0);
    let db = accounting::status().database_bytes;
    let mut verdict = |ok: bool, what: String| {
        if !ok {
            problems.push(what);
        }
    };
    verdict(got <= outer, format!("report {got} B above the counters {outer} B"));
    // what the report can't hold: before the first sample and after the last (15 s each side)
    verdict(outer - got.min(outer) <= outer / 100 + 50_000_000, format!("missed {} B, beyond the sampling boundary", outer - got.min(outer)));
    // bounded memory: no growth beyond 64 MiB over the run
    verdict(max_rss <= first_rss.unwrap_or(0) + 64 * 1024 * 1024, format!("memory grew: first {first_rss:?} max {max_rss}"));
    let summary = format!(
        "minutes {minutes}: active {active_s} s, suspended about {slept} s, report {got} B, counters {outer} B, rss first {first_rss:?} max {max_rss}, db {db} B\nproblems: {}\n{}",
        problems.len(),
        problems.join("\n")
    );
    println!("{summary}");
    if let Some(p) = &log_path {
        let _ = std::fs::write(p.with_extension("summary.txt"), &summary);
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(problems.is_empty(), "{summary}");
}

type Counters = std::collections::HashMap<String, u64>;

/// Bytes the interfaces moved between two readings, and how many counters were reset. A counter
/// that went down was reset (sleep, adapter restart): it moved its new value since. An interface
/// seen for the first time starts from its value, like the accounting worker's first sample.
fn counter_delta(before: &Counters, now: &Counters) -> (u64, usize) {
    let mut resets = 0;
    let moved = now
        .iter()
        .filter_map(|(id, &v)| before.get(id).map(|&b| (b, v)))
        .map(|(b, v)| {
            if v < b {
                resets += 1;
                v
            } else {
                v - b
            }
        })
        .sum();
    (moved, resets)
}

#[test]
fn interface_counter_deltas_survive_resets_and_new_adapters() {
    let c = |v: &[(&str, u64)]| v.iter().map(|(k, n)| ((*k).to_string(), *n)).collect::<Counters>();
    // wifi moved 50; ethernet was reset and moved 7 since; usb is new: counted from its next reading
    let (moved, resets) = counter_delta(&c(&[("wifi", 100), ("eth", 1_000)]), &c(&[("wifi", 150), ("eth", 7), ("usb", 900)]));
    assert_eq!((moved, resets), (57, 1));
}
