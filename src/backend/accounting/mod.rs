//! Lightweight, persistent bandwidth accounting from the operating system's interface byte
//! counters (vnStat-style). Independent of packet capture: it keeps counting while detailed
//! capture is paused, needs no capture permission, and its totals are never mixed with
//! capture-derived attribution (apps, services, networks), which is a separate history.
//!
//! The collector samples every interface every [`SAMPLE_SECS`] on its own thread, turns counter
//! changes into measured or recovered traffic ([`engine`]), and stores per-interface totals in
//! `accounting.sqlite` ([`store`]) at 5-minute, hour, day and month resolution.

pub mod engine;
pub mod report;
pub mod store;

use engine::{Clock, CounterState, Origin, Reading, Step};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;
use store::{Gap, Retention, SeriesInfo, Store};

/// Seconds between counter samples.
pub const SAMPLE_SECS: u64 = 15;
/// Seconds between writes to disk (and at quit).
pub const FLUSH_SECS: u64 = 60;
/// Seconds between retention passes.
const RETENTION_SECS: u64 = 3_600;

/// Metrics stored per interface.
pub const RX: &str = "rx";
pub const TX: &str = "tx";
pub const REC_RX: &str = "rec_rx";
pub const REC_TX: &str = "rec_tx";
/// Seconds of measured (sampled) time, for coverage
pub const MEASURED_S: &str = "measured_s";

struct Shared {
    store: Mutex<Option<Store>>,
    status: Mutex<Status>,
    /// Flush requests: (requested, completed) sequence numbers. A request is satisfied only by a
    /// flush that started after it, so a request can never be acknowledged without being saved.
    wake: (Mutex<(u64, u64)>, Condvar),
    /// Monotonic time of the worker's last completed iteration: health is judged from it, so a
    /// worker that died or hangs is never shown as running.
    beat: Mutex<Option<std::time::Instant>>,
    /// The beat last seen too old, and when it was first seen so: a stall is reported only once
    /// it has lasted [`STALL_GRACE_SECS`] beyond that, so a wake from sleep is not a stall.
    stale_seen: Mutex<Option<(std::time::Instant, std::time::Instant)>>,
    /// Last problems, by stage: a good sample must not hide a failing save.
    errors: Mutex<Errors>,
}

#[derive(Default)]
struct Errors {
    open: Option<String>,
    sample: Option<String>,
    flush: Option<String>,
    internal: Option<String>,
}

/// After this long without a completed iteration the worker is reported as stopped.
const STALL_SECS: u64 = 3 * SAMPLE_SECS + 30;

/// How long a too-old beat must stay unchanged after it is first seen before it is reported.
/// The monotonic clock keeps running while the machine sleeps (Windows), so right after a wake
/// the beat is as old as the sleep, though the worker is fine and completes an iteration within
/// seconds. A worker that really stopped is still reported, this much later.
const STALL_GRACE_SECS: u64 = 2 * SAMPLE_SECS;

/// What the collector is doing, for the UI.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub running: bool,
    pub error: Option<String>,
    pub last_sample: Option<u64>,
    pub last_flush: Option<u64>,
    pub interfaces_seen: usize,
    /// Samples discarded as implausible since start
    pub rejected: u64,
    pub database_bytes: u64,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn encode(s: &CounterState) -> String {
    format!("{},{},{},{},{}", s.instance, s.rx, s.tx, s.at, s.boot)
}

fn decode(v: &str) -> Option<CounterState> {
    let p: Vec<u64> = v.split(',').map(str::parse).collect::<Result<_, _>>().ok()?;
    let [instance, rx, tx, at, boot] = p.as_slice() else { return None };
    Some(CounterState { instance: *instance, rx: *rx, tx: *tx, at: *at, boot: *boot })
}

/// Starts the collector once (later calls do nothing). Without a data folder nothing is stored.
pub fn start(data_dir: Option<PathBuf>) {
    let Some(dir) = data_dir else { return };
    let shared = SHARED.get_or_init(|| {
        Arc::new(Shared {
            store: Mutex::new(None),
            status: Mutex::default(),
            wake: (Mutex::new((0, 0)), Condvar::new()),
            beat: Mutex::new(None),
            stale_seen: Mutex::new(None),
            errors: Mutex::default(),
        })
    });
    let shared = Arc::clone(shared);
    let worker = Arc::clone(&shared);
    if let Err(e) = std::thread::Builder::new().name("accounting".into()).spawn(move || run(&worker, &dir.join("accounting.sqlite"))) {
        lock(&shared.errors).internal = Some(format!("Bandwidth recording couldn't start: {e}"));
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Writes pending totals now (call before the app exits). Waits at most two seconds.
pub fn shutdown() {
    let Some(shared) = SHARED.get() else { return };
    let wanted = request_flush(shared);
    let (m, cv) = &shared.wake;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let mut g = lock(m);
    while g.1 < wanted {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return;
        }
        g = cv.wait_timeout(g, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
    }
}

/// Asks the collector to sample and flush now; returns the request's sequence number.
fn request_flush(shared: &Shared) -> u64 {
    let (m, cv) = &shared.wake;
    let mut g = lock(m);
    g.0 += 1;
    cv.notify_all();
    g.0
}

/// Runs `f` with the store, if it is open.
pub fn with_store<R>(f: impl FnOnce(&mut Store) -> R) -> Option<R> {
    let shared = SHARED.get()?;
    let mut s = lock(&shared.store);
    s.as_mut().map(f)
}

#[must_use]
pub fn status() -> Status {
    let Some(shared) = SHARED.get() else { return Status::default() };
    let mut st = health(shared, std::time::Instant::now());
    st.database_bytes = with_store(|s| s.size_bytes()).unwrap_or(0);
    st
}

/// The status as the UI should see it: running only while the worker keeps completing
/// iterations, and every stage's problem, not only the latest.
fn health(shared: &Shared, now: std::time::Instant) -> Status {
    let mut st = lock(&shared.status).clone();
    let beat = *lock(&shared.beat);
    let stalled = {
        let mut seen = lock(&shared.stale_seen);
        match beat.filter(|b| now.saturating_duration_since(*b) > Duration::from_secs(STALL_SECS)) {
            None => {
                *seen = None;
                false
            }
            Some(b) => {
                let first = match *seen {
                    Some((sb, at)) if sb == b => at,
                    _ => {
                        *seen = Some((b, now));
                        now
                    }
                };
                now.saturating_duration_since(first) >= Duration::from_secs(STALL_GRACE_SECS)
            }
        }
    };
    let e = lock(&shared.errors);
    let mut problems: Vec<&str> = [&e.open, &e.internal, &e.flush, &e.sample].into_iter().flatten().map(String::as_str).collect();
    let stall_msg = "Bandwidth recording stopped responding; restart Trinetra to resume it";
    if stalled {
        st.running = false;
        problems.insert(0, stall_msg);
    }
    st.error = if problems.is_empty() { None } else { Some(problems.join(" · ")) };
    st
}

/// Turns recording on or off. Turning it off forgets the counter baselines, so traffic while it
/// was off is never counted later.
///
/// # Errors
/// When the store isn't open or SQLite fails.
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    with_store(|s| s.set_setting("enabled", if enabled { "1" } else { "0" })).ok_or("Accounting is not running")??;
    if let Some(shared) = SHARED.get() {
        lock(&shared.status).enabled = enabled;
        request_flush(shared);
    }
    Ok(())
}

/// # Errors
/// When the store isn't open or SQLite fails.
pub fn set_retention(r: Retention) -> Result<Retention, String> {
    with_store(|s| s.set_retention(r)).ok_or("Accounting is not running")?
}

fn run(shared: &Shared, path: &std::path::Path) {
    let tz = jiff::tz::TimeZone::system();
    // the database may be locked or unwritable for a while (another program, a full disk):
    // keep retrying, with the reason shown, instead of giving up for the whole session
    loop {
        *lock(&shared.beat) = Some(std::time::Instant::now());
        match Store::open(path, tz.clone()) {
            Ok(s) => {
                *lock(&shared.store) = Some(s);
                lock(&shared.errors).open = None;
                break;
            }
            Err(e) => {
                lock(&shared.errors).open = Some(format!("Bandwidth history can't be saved: {e} (retrying)"));
                wait(shared, None, Duration::from_secs(FLUSH_SECS));
            }
        }
    }
    let mut w = Worker {
        states: with_store_in(shared, |s| s.states().into_iter().filter_map(|(k, v)| decode(&v).map(|d| (k, d))).collect())
            .unwrap_or_default(),
        clock: Clock::default(),
        sampled_at: HashMap::new(),
        last_flush: 0,
        last_retention: 0,
        was_enabled: enabled(shared),
    };
    {
        let mut st = lock(&shared.status);
        st.running = true;
        st.enabled = w.was_enabled;
    }
    let mut panics = 0u32;
    loop {
        // requests up to here are satisfied by this iteration's flush
        let request = lock(&shared.wake.0).0;
        // a panic in one iteration (a bad reading, a bug) must not end recording for the session
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.iterate(shared, request))) {
            Ok(()) => {
                panics = 0;
                lock(&shared.errors).internal = None;
            }
            Err(p) => {
                panics = panics.saturating_add(1);
                let why = p.downcast_ref::<&str>().map(|s| (*s).to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                crate::backend::diag::event(&format!("accounting: iteration failed ({panics} in a row): {why}"));
                lock(&shared.errors).internal = Some(format!("Bandwidth recording hit an internal error and recovered ({why})"));
            }
        }
        *lock(&shared.beat) = Some(std::time::Instant::now());
        // repeated failures back off instead of spinning
        let pause = if panics >= 3 { Duration::from_secs(FLUSH_SECS) } else { Duration::from_secs(SAMPLE_SECS) };
        wait(shared, Some(request), pause);
    }
}

fn enabled(shared: &Shared) -> bool {
    with_store_in(shared, |s| s.setting("enabled").is_none_or(|v| v != "0")).unwrap_or(false)
}

/// Acknowledges the requests an iteration served (flushed, or nothing to flush when off), then
/// waits for the next sample or a newer request.
fn wait(shared: &Shared, served: Option<u64>, pause: Duration) {
    let (m, cv) = &shared.wake;
    let mut g = lock(m);
    if let Some(request) = served {
        g.1 = g.1.max(request);
        cv.notify_all();
    }
    if served.is_none_or(|r| g.0 == r) {
        let _ = cv.wait_timeout(g, pause).unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

/// The worker's state between iterations.
struct Worker {
    states: HashMap<String, CounterState>,
    clock: Clock,
    /// monotonic time of the last sample per interface (this process only)
    sampled_at: HashMap<String, u64>,
    last_flush: u64,
    last_retention: u64,
    was_enabled: bool,
}

impl Worker {
    fn iterate(&mut self, shared: &Shared, request: u64) {
        let on = enabled(shared);
        if self.was_enabled && !on {
            // forget baselines: nothing from the disabled period may be counted later
            self.states.clear();
            self.sampled_at.clear();
            let _ = with_store_in(shared, |s| s.set_setting("baselines_cleared", &unix_now().to_string()));
            let _ = with_store_in(shared, store_clear_states);
        }
        self.was_enabled = on;
        lock(&shared.status).enabled = on;
        if on {
            sample_once(shared, &mut self.states, &mut self.sampled_at, &mut self.clock);
        }
        let now = unix_now();
        let requested = request > lock(&shared.wake.0).1;
        // `abs_diff`: a clock set back must not postpone saving until it catches up again
        if on && (requested || now.abs_diff(self.last_flush) >= FLUSH_SECS) {
            let encoded: Vec<(String, String)> = self.states.iter().map(|(k, v)| (k.clone(), encode(v))).collect();
            match with_store_in(shared, |s| s.flush(&encoded)) {
                Some(Ok(())) => {
                    self.last_flush = now;
                    lock(&shared.status).last_flush = Some(now);
                    lock(&shared.errors).flush = None;
                }
                Some(Err(e)) => {
                    // pending totals stay in memory and are retried with the next flush
                    self.last_flush = now;
                    lock(&shared.errors).flush = Some(format!("Saving bandwidth history failed: {e} (will retry)"));
                }
                None => {}
            }
        }
        if now.abs_diff(self.last_retention) >= RETENTION_SECS {
            let _ = with_store_in(shared, |s| s.apply_retention(i(now)));
            self.last_retention = now;
        }
    }
}

fn store_clear_states(s: &mut Store) {
    let _ = s.clear_states();
}

fn with_store_in<R>(shared: &Shared, f: impl FnOnce(&mut Store) -> R) -> Option<R> {
    let mut s = lock(&shared.store);
    s.as_mut().map(f)
}

fn sample_once(shared: &Shared, states: &mut HashMap<String, CounterState>, sampled_at: &mut HashMap<String, u64>, clock: &mut Clock) {
    let readings = match trinetra_ifstats::sample() {
        Ok(r) => r,
        Err(e) => {
            lock(&shared.errors).sample = Some(format!("Interface counters unavailable: {e}"));
            return;
        }
    };
    let now = unix_now();
    let boot = trinetra_ifstats::boot_time().unwrap_or(0);
    let mono = clock.now();
    let mut rejected = 0;
    let mut store = lock(&shared.store);
    let Some(store) = store.as_mut() else { return };
    for r in readings.iter().filter(|r| r.kind != trinetra_ifstats::Kind::Loopback) {
        let reading = Reading { instance: r.instance, rx: r.rx_bytes, tx: r.tx_bytes, at: now, boot };
        let mono_elapsed = sampled_at.get(&r.id).map(|t| mono.saturating_sub(*t));
        match engine::step(states.get(&r.id), &reading, SAMPLE_SECS, mono_elapsed) {
            Step::Delta(d) => {
                let (from, to) = (i(d.from), i(d.to));
                match d.origin {
                    Origin::Measured => {
                        store.add(&r.id, RX, from, to, d.rx);
                        store.add(&r.id, TX, from, to, d.tx);
                        #[cfg(feature = "ai")]
                        if r.rx_bytes > 0 || r.tx_bytes > 0 {
                            crate::backend::ai::replay::note_counter(&r.id, from, to, d.rx, d.tx);
                        }
                        // coverage only for interfaces that carry traffic: idle adapters (WAN
                        // miniports, Teredo...) would otherwise add rows every 5 minutes for nothing
                        if r.rx_bytes > 0 || r.tx_bytes > 0 {
                            store.add(&r.id, MEASURED_S, from, to, d.to - d.from);
                        }
                    }
                    Origin::Recovered => {
                        store.add(&r.id, REC_RX, from, to, d.rx);
                        store.add(&r.id, REC_TX, from, to, d.tx);
                        store.note_gap(Gap { series: r.id.clone(), start: from, end: to, cause: d.cause.as_str().into(), a: d.rx, b: d.tx });
                    }
                }
            }
            Step::Rejected(why) => {
                rejected += 1;
                crate::backend::diag::event(&format!("accounting: {} ({}): {why}", r.name, r.id));
            }
            Step::Baseline => {}
        }
        // list interfaces that carry (or carried) traffic; idle virtual adapters stay out
        if r.rx_bytes > 0 || r.tx_bytes > 0 {
            store.note_series(SeriesInfo {
                id: r.id.clone(),
                label: r.name.clone(),
                kind: r.kind.as_str().into(),
                detail: r.description.clone(),
                first_seen: i(now),
                last_seen: i(now),
            });
        }
        states.insert(r.id.clone(), CounterState { instance: r.instance, rx: r.rx_bytes, tx: r.tx_bytes, at: now, boot });
        sampled_at.insert(r.id.clone(), mono);
    }
    let mut st = lock(&shared.status);
    st.last_sample = Some(now);
    st.interfaces_seen = readings.len();
    st.rejected += rejected;
    drop(st);
    lock(&shared.errors).sample = None;
}

/// Asks where to save, then writes `request`'s report as CSV. `Ok(None)` when cancelled.
///
/// # Errors
/// When the report or the file can't be written.
pub fn export_csv(request: &report::Request) -> Result<Option<PathBuf>, String> {
    let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
    let r = with_store(|s| report::build(s, request, now)).ok_or("Bandwidth history isn't available")??;
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export bandwidth history")
        .set_file_name("trinetra-bandwidth.csv")
        .add_filter("CSV", &["csv"])
        .save_file()
    else {
        return Ok(None);
    };
    std::fs::write(&path, report::csv(&r)).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    Ok(Some(path))
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use std::time::Instant;

    fn shared() -> Shared {
        Shared {
            store: Mutex::new(None),
            status: Mutex::new(Status { running: true, enabled: true, ..Status::default() }),
            wake: (Mutex::new((0, 0)), Condvar::new()),
            beat: Mutex::new(None),
            stale_seen: Mutex::new(None),
            errors: Mutex::default(),
        }
    }

    #[test]
    fn a_stalled_worker_is_not_reported_as_running() {
        let s = shared();
        let t0 = Instant::now();
        *lock(&s.beat) = Some(t0);
        assert!(health(&s, t0 + Duration::from_secs(10)).running);
        let first = t0 + Duration::from_secs(STALL_SECS + 1);
        assert!(health(&s, first).running, "first seen too old: given the grace");
        assert!(health(&s, first + Duration::from_secs(STALL_GRACE_SECS - 1)).running);
        let st = health(&s, first + Duration::from_secs(STALL_GRACE_SECS));
        assert!(!st.running);
        assert!(st.error.is_some_and(|e| e.contains("stopped responding")));
        // it stays reported until the worker completes an iteration again
        assert!(!health(&s, first + Duration::from_secs(3_600)).running);
        let back = first + Duration::from_secs(3_601);
        *lock(&s.beat) = Some(back);
        let st = health(&s, back + Duration::from_secs(1));
        assert!(st.running && st.error.is_none());
    }

    /// Right after a wake the beat is as old as the sleep: no warning while the worker resumes.
    #[test]
    fn a_wake_from_sleep_is_not_reported_as_a_stall() {
        let s = shared();
        let t0 = Instant::now();
        *lock(&s.beat) = Some(t0);
        let woke = t0 + Duration::from_secs(9_500);
        let st = health(&s, woke);
        assert!(st.running && st.error.is_none(), "{:?}", st.error);
        *lock(&s.beat) = Some(woke + Duration::from_secs(4));
        let st = health(&s, woke + Duration::from_secs(5));
        assert!(st.running && st.error.is_none());
        // a second sleep later: the same again, judged on the new beat
        let woke = woke + Duration::from_secs(30_000);
        assert!(health(&s, woke).running);
        *lock(&s.beat) = Some(woke + Duration::from_secs(2));
        assert!(health(&s, woke + Duration::from_secs(STALL_GRACE_SECS + 5)).running);
    }

    /// A worker that doesn't resume after a wake is reported once the grace has passed.
    #[test]
    fn a_worker_silent_after_a_wake_is_still_reported() {
        let s = shared();
        let t0 = Instant::now();
        *lock(&s.beat) = Some(t0);
        let woke = t0 + Duration::from_secs(9_500);
        assert!(health(&s, woke).running);
        let st = health(&s, woke + Duration::from_secs(STALL_GRACE_SECS));
        assert!(!st.running);
        assert!(st.error.is_some_and(|e| e.contains("stopped responding")));
    }

    #[test]
    fn a_good_sample_does_not_hide_a_failing_save() {
        let s = shared();
        lock(&s.errors).flush = Some("Saving bandwidth history failed: database is locked".into());
        lock(&s.errors).sample = None; // what a successful sample does
        assert!(health(&s, Instant::now()).error.is_some_and(|e| e.contains("database is locked")));
    }

    #[test]
    fn spans_at_the_end_of_the_clock_do_not_overflow() {
        let mut st = Store::in_memory(jiff::tz::TimeZone::UTC).unwrap();
        st.add("eth", RX, i64::MAX - 10, i64::MAX, 1_000);
        st.add("eth", RX, i64::MAX, i64::MAX, 1_000);
    }
}

#[cfg(test)]
mod live {
    //! End to end on this machine: collector thread → engine → store → flush on shutdown →
    //! report, compared with the interface counters read independently before and after.
    //! Run: `cargo test -p sniffnet --lib accounting::live -- --ignored --nocapture`
    use super::*;

    fn physical_totals() -> (u64, u64) {
        trinetra_ifstats::sample()
            .unwrap_or_default()
            .iter()
            .filter(|i| i.kind == trinetra_ifstats::Kind::Physical)
            .fold((0, 0), |(a, b), i| (a + i.rx_bytes, b + i.tx_bytes))
    }

    #[test]
    #[ignore = "samples this machine's interfaces for about 40 s and downloads ~20 MB with curl"]
    fn accounting_live() {
        let dir = std::env::temp_dir().join(format!("trinetra-acct-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let t0 = i64::try_from(unix_now()).unwrap_or(0);
        let (rx0, tx0) = physical_totals();
        start(Some(dir.clone()));
        // first sample = baseline (taken right after the reading above)
        let started = std::time::Instant::now();
        while status().last_sample.is_none() && started.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(status().last_sample.is_some(), "collector sampled");
        let ok = std::process::Command::new("curl")
            .args(["-s", "-o", if cfg!(windows) { "NUL" } else { "/dev/null" }, "-m", "60", "https://speed.cloudflare.com/__down?bytes=20000000"])
            .status()
            .is_ok_and(|s| s.success());
        println!("download ok: {ok}");
        // two more sampling intervals, then the quit path (flush)
        std::thread::sleep(Duration::from_secs(2 * SAMPLE_SECS + 2));
        shutdown();
        let (rx1, tx1) = physical_totals();
        let report = with_store(|s| {
            report::build(s, &report::Request { from: t0 - 600, to: t0 + 3_600, granularity: report::Granularity::FiveMin, interface: None }, t0 + 3_600)
        })
        .expect("store open")
        .expect("report");
        let got_rx = report.total.rx + report.total.rec_rx;
        let got_tx = report.total.tx + report.total.rec_tx;
        // traffic after the last sample isn't in the report yet; before the baseline it never is
        let (outer_rx, outer_tx) = (rx1 - rx0, tx1 - tx0);
        println!("interfaces counted: {:?}", report.included);
        println!("report  rx={got_rx} tx={got_tx} (recovered rx={} tx={})", report.total.rec_rx, report.total.rec_tx);
        println!("counter rx={outer_rx} tx={outer_tx} (independent readings around the run)");
        println!("status: {:?}", status());
        assert!(!report.included.is_empty(), "a physical interface was found");
        assert!(got_rx <= outer_rx && got_tx <= outer_tx, "never more than the counters moved");
        if ok {
            assert!(got_rx >= 20_000_000, "the 20 MB download is counted");
            // what the report misses is only traffic between the last sample and the final reading
            assert!(outer_rx - got_rx < outer_rx / 10 + 1_000_000, "within the sampling boundary: missed {} B", outer_rx - got_rx);
        }
        assert!(status().last_flush.is_some(), "flushed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
