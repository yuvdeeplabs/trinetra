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

/// Real time, this machine. `TRINETRA_ENDURANCE_HOURS=8|24|72`; optional
/// `TRINETRA_ENDURANCE_LOG=<file.csv>` for the 5-minute health log.
#[test]
#[ignore = "real elapsed time: hours; run by hand (see docs/STABILIZATION-RC4.md)"]
fn real_time_accounting_endurance() {
    use super::accounting;
    use std::io::Write as _;
    use std::time::{Duration, Instant};
    let hours: u64 = std::env::var("TRINETRA_ENDURANCE_HOURS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    let dir = std::env::temp_dir().join(format!("trinetra-endurance-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let physical = || {
        trinetra_ifstats::sample()
            .unwrap_or_default()
            .iter()
            .filter(|i| i.kind == trinetra_ifstats::Kind::Physical)
            .fold((0u64, 0u64), |(a, b), i| (a + i.rx_bytes, b + i.tx_bytes))
    };
    let unix = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let t0 = unix();
    let (rx0, tx0) = physical();
    accounting::start(Some(dir.clone()));
    let mut log = std::env::var_os("TRINETRA_ENDURANCE_LOG").map(|p| std::fs::File::create(p).unwrap());
    if let Some(f) = log.as_mut() {
        writeln!(f, "elapsed_s,running,error,rss_bytes,db_bytes,last_sample_age_s").unwrap();
    }
    let mut sys = sysinfo::System::new().expect("process table");
    let pid = sysinfo::get_current_pid().unwrap();
    let started = Instant::now();
    let (mut max_rss, mut first_rss) = (0u64, None);
    while started.elapsed() < Duration::from_secs(hours * 3_600) {
        std::thread::sleep(Duration::from_secs(300));
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let rss = sys.process(pid).map_or(0, sysinfo::Process::memory);
        first_rss.get_or_insert(rss);
        max_rss = max_rss.max(rss);
        let st = accounting::status();
        let age = st.last_sample.map_or(-1, |t| unix() - t as i64);
        if let Some(f) = log.as_mut() {
            writeln!(f, "{},{},{:?},{rss},{},{age}", started.elapsed().as_secs(), st.running, st.error.unwrap_or_default(), st.database_bytes).unwrap();
        }
        assert!(st.running, "the worker kept running");
        assert!((0..=120).contains(&age), "samples keep coming: last {age} s ago");
    }
    accounting::shutdown();
    let (rx1, tx1) = physical();
    let r = accounting::with_store(|s| report::build(s, &Request { from: t0 - 600, to: unix() + 600, granularity: Granularity::Hour, interface: None }, unix() + 600))
        .unwrap()
        .unwrap();
    let got = r.total.rx + r.total.rec_rx + r.total.tx + r.total.rec_tx;
    let outer = (rx1 - rx0) + (tx1 - tx0);
    println!("hours {hours}: report {got} B, counters {outer} B, rss first {first_rss:?} max {max_rss}, db {} B", accounting::status().database_bytes);
    assert!(got <= outer, "never more than the counters moved");
    // what the report can't hold: before the first sample and after the last (15 s each side)
    assert!(outer - got <= outer / 100 + 50_000_000, "within the sampling boundary: missed {} B", outer - got);
    // bounded memory: no growth beyond 64 MiB over the run
    assert!(max_rss <= first_rss.unwrap_or(0) + 64 * 1024 * 1024, "memory bounded");
    let _ = std::fs::remove_dir_all(&dir);
}
