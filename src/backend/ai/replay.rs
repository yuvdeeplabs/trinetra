//! Time Replay: traffic over a period in even steps, and the state of the computer at one moment.
//! Reads what the collectors already keep, at the finest resolution that exists for the time asked:
//! per-second activity (15 minutes), 20-second averages (2 hours, in memory), then the stored
//! minutes and hours. A time without a recording is unknown, never zero.

#![allow(clippy::many_single_char_names, clippy::cast_precision_loss)]

use super::system::{self, AppRow, Gpu};
use super::{hw, tokens};
use crate::backend::activity::{OTHER_APP, RETAIN_SECS, TrafficFilter};
use crate::backend::{Monitor, accounting, history};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Seconds of one step of the in-memory averages, and how many are kept (2 hours).
const STEP: i64 = 20;
const STEPS: usize = 360;
const MINUTE: i64 = 60;
const HOUR: i64 = 3600;
/// Seconds the interface counters' readings are kept in memory.
const COUNTER_KEEP: i64 = 7200;
const MAX_INTERFACES: usize = 32;

#[derive(Clone, Copy, Default)]
struct Slot {
    t: i64,
    sum: [f64; 2],
    n: f64,
}

#[derive(Default)]
struct Rings {
    /// All captured traffic
    total: VecDeque<Slot>,
    /// Interface counters: (from, to, bytes in, bytes out), unix seconds
    counters: HashMap<String, VecDeque<(i64, i64, u64, u64)>>,
}

static RINGS: std::sync::LazyLock<Mutex<Rings>> = std::sync::LazyLock::new(Mutex::default);
fn rings() -> MutexGuard<'static, Rings> {
    RINGS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The monitor's tick: bytes per second of the last interval.
pub(super) fn note(now_s: i64, bytes_in: f64, bytes_out: f64) {
    push(&mut rings().total, now_s, bytes_in, bytes_out);
}

fn push(ring: &mut VecDeque<Slot>, now_s: i64, bytes_in: f64, bytes_out: f64) {
    let t = now_s.div_euclid(STEP) * STEP;
    // after the clock went back, what lies ahead of it would be shown twice
    while ring.back().is_some_and(|s| s.t > t) {
        ring.pop_back();
    }
    if ring.back().is_none_or(|s| s.t != t) {
        ring.push_back(Slot { t, ..Slot::default() });
    }
    if let Some(s) = ring.back_mut() {
        s.sum[0] += bytes_in;
        s.sum[1] += bytes_out;
        s.n += 1.0;
    }
    while ring.len() > STEPS {
        ring.pop_front();
    }
}

/// One reading of an interface's own counters (bandwidth accounting).
pub(crate) fn note_counter(id: &str, from: i64, to: i64, rx: u64, tx: u64) {
    let mut r = rings();
    if !r.counters.contains_key(id) && r.counters.len() >= MAX_INTERFACES {
        return;
    }
    let ring = r.counters.entry(id.to_owned()).or_default();
    ring.push_back((from, to, rx, tx));
    while ring.front().is_some_and(|x| x.1 < to - COUNTER_KEEP) || ring.len() > 1000 {
        ring.pop_front();
    }
}

/// Forgets the averages kept in memory (the user deleted the history).
pub(super) fn clear() {
    *rings() = Rings::default();
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesQuery {
    pub from_ms: i64,
    pub to_ms: i64,
    pub bins: i64,
    /// An interface of the bandwidth accounting; None: all captured traffic
    pub interface: Option<String>,
}

/// Bytes per second in and out; None: nothing was recorded then.
type Rate = Option<(f64, f64)>;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    pub start_ms: i64,
    pub step_ms: i64,
    /// Seconds of the finest recording these steps are made of
    pub resolution_s: i64,
    pub bins: Vec<Rate>,
    pub oldest_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moment {
    pub t_ms: i64,
    /// Start of the reading or average that covers it, and how many seconds that is (0: a reading)
    pub from_ms: Option<i64>,
    pub resolution_s: i64,
    pub cpu_pct: Option<f64>,
    pub mem_mb: Option<f64>,
    pub mem_total_mb: Option<f64>,
    pub gpus: Vec<Gpu>,
    pub net_in_bps: Option<f64>,
    pub net_out_bps: Option<f64>,
    pub apps: Vec<AppRow>,
    /// Seconds the programs' processor and GPU figures are averaged over (None: not recorded)
    pub apps_s: Option<i64>,
    /// The same for their traffic
    pub apps_net_s: Option<i64>,
}

/// Whole multiples of `unit` seconds, so that at most `bins` steps cover the period.
fn step_of(span: i64, bins: i64, unit: i64) -> i64 {
    let want = span.max(1).div_euclid(bins.clamp(10, 1000)).max(1);
    (want + unit - 1).div_euclid(unit) * unit
}

struct Bins {
    start: i64,
    step: i64,
    sum: Vec<(f64, f64, f64)>,
}
impl Bins {
    fn new(from: i64, to: i64, step: i64) -> Self {
        let start = from.div_euclid(step) * step;
        let n = usize::try_from((to - start + step - 1).div_euclid(step)).unwrap_or(1).clamp(1, 1100);
        Self { start, step, sum: vec![(0.0, 0.0, 0.0); n] }
    }
    fn end(&self) -> i64 {
        self.start + self.step * i64::try_from(self.sum.len()).unwrap_or(1)
    }
    /// Adds a rate that held from `a` to `b`, weighted by the time it shares with each step.
    fn add(&mut self, a: i64, b: i64, rate: (f64, f64)) {
        let (a, b) = (a.max(self.start), b.min(self.end()));
        let mut t = a;
        while t < b {
            let i = (t - self.start).div_euclid(self.step);
            let edge = (self.start + (i + 1) * self.step).min(b);
            if let Some(s) = usize::try_from(i).ok().and_then(|i| self.sum.get_mut(i)) {
                let w = (edge - t) as f64;
                *s = (rate.0.mul_add(w, s.0), rate.1.mul_add(w, s.1), s.2 + w);
            }
            t = edge;
        }
    }
    fn rates(&self) -> Vec<Rate> {
        self.sum.iter().map(|s| (s.2 > 0.0).then_some((s.0 / s.2, s.1 / s.2))).collect()
    }
}

fn stored(db: &Connection, b: &mut Bins, span: i64, before: i64) -> rusqlite::Result<()> {
    let mut st = db.prepare("select t, net_in, net_out from sys_use where span = ?1 and t > ?2 and t < ?3 and net_in is not null and net_out is not null")?;
    let mut rows = st.query(params![span, b.start - span, b.end().min(before)])?;
    while let Some(r) = rows.next()? {
        let t: i64 = r.get(0)?;
        b.add(t, (t + span).min(before), (r.get(1)?, r.get(2)?));
    }
    Ok(())
}

fn unix() -> i64 {
    super::unix_us() / 1_000_000
}

impl Monitor {
    /// Traffic in even steps.
    ///
    /// # Errors
    /// For an invalid period or when the store can't be read.
    pub fn traffic_series(&self, q: &SeriesQuery) -> Result<Series, String> {
        let now = unix();
        let (from, to) = (q.from_ms.div_euclid(1000), q.to_ms.div_euclid(1000).min(now + 1));
        if to <= from || to - from > 4000 * 86_400 {
            return Err("not a valid period".into());
        }
        if let Some(id) = &q.interface {
            return interface_series(id, from, to, q.bins, now);
        }
        let db = tokens::db_path().and_then(|p| tokens::query::read_only(&p).ok());
        let oldest_ms = db.as_ref().and_then(|d| d.query_row("select min(t) from sys_use where net_in is not null", [], |r| r.get::<_, Option<i64>>(0)).ok().flatten()).map(|t| t * 1000);
        let done = |b: &Bins, resolution_s: i64| Series { start_ms: b.start * 1000, step_ms: b.step * 1000, resolution_s, bins: b.rates(), oldest_ms };
        let kept = i64::try_from(RETAIN_SECS).unwrap_or(900);
        if from > now - kept {
            let mut b = Bins::new(from, to, step_of(to - from, q.bins, 1));
            let w = self.activity_window(u64::try_from(b.start).unwrap_or(0), u64::try_from(to).unwrap_or(0), &TrafficFilter::default());
            let first = i64::try_from(w.from).unwrap_or(b.start);
            for (k, (v, covered)) in w.total.iter().zip(&w.covered).enumerate() {
                let t = first + i64::try_from(k).unwrap_or(0);
                if *covered {
                    b.add(t, t + 1, (v[0] as f64, v[1] as f64));
                }
            }
            // just after a start the seconds don't reach back far enough: the stored minutes do
            let begun = b.sum.iter().position(|s| s.2 > 0.0).map_or(b.end(), |i| b.start + i64::try_from(i).unwrap_or(0) * b.step);
            if begun > b.start + b.step
                && let Some(d) = &db
            {
                let _ = stored(d, &mut b, MINUTE, begun);
            }
            return Ok(done(&b, 1));
        }
        let db = db.ok_or("the stored history can't be read")?;
        let e = |e: rusqlite::Error| e.to_string();
        if from > now - STEP * i64::try_from(STEPS).unwrap_or(360) {
            let mut b = Bins::new(from, to, step_of(to - from, q.bins, STEP));
            let ring: Vec<Slot> = rings().total.iter().copied().collect();
            // the first slot can be a part of its 20 seconds only
            let begun = ring.first().map_or(i64::MAX, |s| s.t);
            stored(&db, &mut b, MINUTE, begun).map_err(e)?;
            for s in ring {
                b.add(s.t, s.t + STEP, (s.sum[0] / s.n, s.sum[1] / s.n));
            }
            return Ok(done(&b, STEP));
        }
        let (span, _) = system::bin_width(from, to, q.bins, now);
        let mut b = Bins::new(from, to, step_of(to - from, q.bins, span));
        stored(&db, &mut b, span, i64::MAX).map_err(e)?;
        if span == HOUR {
            // the hour that isn't over has no row yet
            let hour = now.div_euclid(HOUR) * HOUR;
            let mut last = Bins::new(hour, now, HOUR);
            stored(&db, &mut last, MINUTE, i64::MAX).map_err(e)?;
            if let Some(Some(r)) = last.rates().first() {
                b.add(hour, now, *r);
            }
        }
        let mut rates = b.rates();
        // before the minutes were stored: the 5-minute history, where the steps are wide enough
        if b.step >= 300 && rates.iter().any(Option::is_none) {
            let bounds: Vec<i64> = (0..=rates.len()).map(|i| b.start + b.step * i64::try_from(i).unwrap_or(0)).collect();
            let usage = self.lock().history.usage(history::Pair::AppNetwork, &bounds);
            let mut sums = vec![(0u64, 0u64); rates.len()];
            for c in &usage.cells {
                sums[c.bin].0 += c.bytes_in;
                sums[c.bin].1 += c.bytes_out;
            }
            for ((r, s), covered) in rates.iter_mut().zip(sums).zip(&usage.covered) {
                if r.is_none() && *covered > 0.0 {
                    let secs = b.step as f64 * f64::from(*covered);
                    *r = Some((s.0 as f64 / secs, s.1 as f64 / secs));
                }
            }
        }
        Ok(Series { bins: rates, ..done(&b, span) })
    }

    /// The computer at `t_ms`. `step_ms`: the width of the step it was chosen in.
    #[must_use]
    pub fn moment(&self, t_ms: i64, step_ms: i64) -> Moment {
        let t = t_ms.div_euclid(1000);
        let mut m = Moment { t_ms, ..Moment::default() };
        let db = tokens::db_path().and_then(|p| tokens::query::read_only(&p).ok());
        let (reading, live_gpus, total) = system::reading_at(t_ms);
        m.mem_total_mb = total;
        m.gpus = live_gpus;
        if let Some(p) = reading {
            #[allow(clippy::cast_possible_truncation)]
            let at = p[0].map(|v| v as i64);
            (m.from_ms, m.cpu_pct, m.mem_mb, m.net_in_bps, m.net_out_bps) = (at, p[1], p[2], p[5], p[6]);
        } else {
            for g in &mut m.gpus {
                (g.util_pct, g.dedicated_used_mb, g.shared_used_mb, g.temp_c, g.power_w) = (None, None, None, None, None);
            }
            if let Some(d) = &db {
                let _ = stored_moment(d, t, &mut m);
            }
            if m.from_ms.is_none()
                && let Some(b) = system::older_minute(t)
            {
                (m.from_ms, m.resolution_s, m.cpu_pct, m.mem_mb) = (Some(b.t), MINUTE, b.cpu, b.mem_mb);
            }
        }
        temperatures(t, &mut m.gpus);
        if let Some(d) = &db
            && let Ok((apps, secs)) = stored_apps(d, t)
        {
            (m.apps, m.apps_s) = (apps, secs);
        }
        self.traffic_by_app(t, step_ms.div_euclid(1000).clamp(1, 300), &mut m);
        m
    }

    /// Each program's traffic at `t`, over `step` seconds while the per-second activity has it.
    fn traffic_by_app(&self, t: i64, step: i64, m: &mut Moment) {
        let now = unix();
        let ids = self.app_ids();
        let mut found: HashMap<String, (f64, f64)> = HashMap::new();
        let names: HashMap<String, String> = {
            let s = self.lock();
            let from = t.div_euclid(step) * step;
            if from > now - i64::try_from(RETAIN_SECS).unwrap_or(900) && s.activity.is_covered(u64::try_from(t.min(now - 1)).unwrap_or(0)) {
                m.apps_net_s = Some(step);
                let secs = (from + step).min(now) - from;
                for (_, e) in s.activity.entries_in(u64::try_from(from).unwrap_or(0), u64::try_from(from + step).unwrap_or(0)) {
                    if *e.app != *OTHER_APP {
                        let x = found.entry(e.app.to_string()).or_default();
                        x.0 += e.bytes_in as f64 / secs.max(1) as f64;
                        x.1 += e.bytes_out as f64 / secs.max(1) as f64;
                    }
                }
            } else {
                let from = t.div_euclid(300) * 300;
                let u = s.history.usage(history::Pair::AppNetwork, &[from, from + 300]);
                if u.covered.first().is_some_and(|c| *c > 0.0) {
                    m.apps_net_s = Some(300);
                    let secs = ((from + 300).min(now) - from).max(1) as f64;
                    for c in u.cells {
                        let x = found.entry(c.a).or_default();
                        x.0 += c.bytes_in as f64 / secs;
                        x.1 += c.bytes_out as f64 / secs;
                    }
                }
            }
            let meta = s.history.app_meta();
            found.keys().filter_map(|k| meta.get(k).map(|v| (k.clone(), system::readable(&v.0, None, None)))).collect()
        };
        for (net, (i, o)) in found {
            if net.is_empty() || net == "unattributed" {
                continue;
            }
            let name = names.get(&net).cloned().unwrap_or_else(|| net.clone());
            let id = ids.get(&net);
            let found = m.apps.iter().position(|a| Some(&a.id) == id || (id.is_none() && a.name == name));
            let k = found.unwrap_or_else(|| {
                m.apps.push(AppRow { id: id.cloned().unwrap_or(net), name, ..AppRow::default() });
                m.apps.len() - 1
            });
            let row = &mut m.apps[k];
            row.net_in_bps = Some(row.net_in_bps.unwrap_or(0.0) + i);
            row.net_out_bps = Some(row.net_out_bps.unwrap_or(0.0) + o);
        }
    }
}

/// The stored minute that covers `t`, else its hour.
fn stored_moment(db: &Connection, t: i64, m: &mut Moment) -> rusqlite::Result<()> {
    for span in [MINUTE, HOUR] {
        let at = t.div_euclid(span) * span;
        let row = db
            .query_row("select cpu, mem, gpu, vram, net_in, net_out from sys_use where span = ?1 and t = ?2", [span, at], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<f64>>(2)?, r.get::<_, Option<f64>>(3)?, r.get(4)?, r.get(5)?))
            })
            .optional()?;
        let Some((cpu, mem, gpu, vram, net_in, net_out)) = row else { continue };
        (m.cpu_pct, m.mem_mb, m.net_in_bps, m.net_out_bps) = (cpu, mem, net_in, net_out);
        (m.from_ms, m.resolution_s) = (Some(at * 1000), span);
        if span == MINUTE {
            let mut st = db.prepare("select util, dedicated, shared from gpu_use where t = ?1 and gpu = ?2")?;
            for (key, g) in system::keys_of(&m.gpus).into_iter().zip(&mut m.gpus) {
                if let Some(v) = st.query_row(params![at, key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()? {
                    (g.util_pct, g.dedicated_used_mb, g.shared_used_mb) = v;
                }
            }
        }
        // hours keep only the busiest GPU: it can be named when there is one
        if let [g] = m.gpus.as_mut_slice() {
            (g.util_pct, g.dedicated_used_mb) = (g.util_pct.or(gpu), g.dedicated_used_mb.or(vram));
        }
        return Ok(());
    }
    Ok(())
}

/// Programs of the stored minute that covers `t`; of the last finished one when it isn't over; else of its hour.
fn stored_apps(db: &Connection, t: i64) -> rusqlite::Result<(Vec<AppRow>, Option<i64>)> {
    let minute: Option<i64> = db.query_row("select max(t) from sys_use where span = 60 and t <= ?1 and t > ?1 - ?2", [t, if t > unix() - 130 { 190 } else { MINUTE }], |r| r.get(0))?;
    let hour = t.div_euclid(HOUR) * HOUR;
    let Some((span, at)) = minute.map(|m| (MINUTE, m)).or(db.query_row("select t from sys_use where span = 3600 and t = ?1", [hour], |r| r.get(0)).optional()?.map(|h: i64| (HOUR, h))) else {
        return Ok((vec![], None));
    };
    let mut st = db.prepare("select key, name, cpu, mem, gpu, vram from app_use join app on app.id = app_use.app where span = ?1 and t = ?2")?;
    let rows = st.query_map([span, at], |r| {
        Ok(AppRow { id: r.get(0)?, name: r.get(1)?, cpu_pct: r.get(2)?, private_mb: r.get(3)?, gpu_pct: r.get(4)?, vram_mb: r.get(5)?, ..AppRow::default() })
    })?;
    Ok((rows.collect::<Result<_, _>>()?, Some(span)))
}

/// The highest temperature of the minute, from the sensor history.
fn temperatures(t: i64, gpus: &mut [Gpu]) {
    let Some(db) = super::db_path().and_then(|p| tokens::query::read_only(&p).ok()) else { return };
    let recent = hw::samples_between((t - 15) * 1_000_000_000, (t + 15) * 1_000_000_000);
    let devices = hw::snapshot().devices;
    for g in gpus.iter_mut().filter(|g| g.temp_c.is_none()) {
        let mut same = devices.iter().enumerate().filter(|(_, d)| d.name == g.name);
        let one = same.next().filter(|_| same.next().is_none());
        g.temp_c = one.and_then(|(i, _)| recent.iter().filter(|s| s.device == i).filter_map(|s| s.temp_c).next_back()).or_else(|| {
            db.query_row("select temp_max_c from hw_minute where minute = ?1 and name = ?2", params![t.div_euclid(60), g.name], |r| r.get::<_, Option<f64>>(0)).ok().flatten()
        });
    }
}

/// One interface, from the operating system's counters: every 15 seconds for 2 hours, then as stored.
fn interface_series(id: &str, from: i64, to: i64, bins: i64, now: i64) -> Result<Series, String> {
    use accounting::store::Tier;
    let recent: Vec<(i64, i64, u64, u64)> = rings().counters.get(id).into_iter().flatten().copied().collect();
    let secs = i64::try_from(accounting::SAMPLE_SECS).unwrap_or(15);
    let short = from > now - COUNTER_KEEP;
    let (tier, unit) = if to - from > 3 * 86_400 { (Tier::Hour, HOUR) } else { (Tier::FiveMin, 300) };
    let mut b = Bins::new(from, to, step_of(to - from, bins, if short { secs } else { unit }));
    let begun = if short { recent.first().map_or(i64::MAX, |r| r.0) } else { i64::MAX };
    let (rows, oldest) = accounting::with_store(|s| (s.query(tier, b.start - unit, b.end(), &[id.to_owned()]), s.earliest(tier))).ok_or("bandwidth accounting is off")?;
    let mut periods: HashMap<i64, [f64; 3]> = HashMap::new();
    for r in rows? {
        let p = periods.entry(r.start).or_default();
        match r.metric.as_str() {
            accounting::RX => p[0] += r.value as f64,
            accounting::TX => p[1] += r.value as f64,
            accounting::MEASURED_S => p[2] += r.value as f64,
            _ => {}
        }
    }
    for (t, [rx, tx, measured]) in periods {
        if measured > 0.0 {
            b.add(t, (t + unit).min(begun).min(now), (rx / measured, tx / measured));
        }
    }
    if short {
        for (a, z, rx, tx) in recent {
            let s = (z - a).max(1) as f64;
            b.add(a, z, (rx as f64 / s, tx as f64 / s));
        }
    }
    Ok(Series { start_ms: b.start * 1000, step_ms: b.step * 1000, resolution_s: if short { secs } else { unit }, bins: b.rates(), oldest_ms: oldest.map(|o| o * 1000) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_average_by_time_and_leave_gaps() {
        let mut b = Bins::new(100, 160, 20);
        b.add(100, 120, (10.0, 1.0));
        b.add(110, 130, (30.0, 3.0));
        assert_eq!(b.rates(), [Some((50.0 / 3.0, 5.0 / 3.0)), Some((30.0, 3.0)), None], "no recording is unknown");
        let mut b = Bins::new(0, 60, 20);
        b.add(-60, 600, (5.0, 6.0));
        assert_eq!(b.rates(), [Some((5.0, 6.0)); 3], "a long average covers its steps, no more");
    }

    #[test]
    fn steps_are_whole_recordings() {
        assert_eq!(step_of(3600, 180, STEP), 20);
        assert_eq!(step_of(60, 180, 1), 1);
        assert_eq!(step_of(86_400, 180, MINUTE), 480);
        assert_eq!(step_of(7 * 86_400, 180, HOUR), 3600);
    }

    #[test]
    fn the_ring_is_bounded_and_survives_a_clock_set_back() {
        let mut r = VecDeque::new();
        for t in 0..20_000 {
            push(&mut r, t, 1.0, 2.0);
        }
        assert_eq!(r.len(), STEPS);
        assert_eq!((r[1].n, r[1].sum), (20.0, [20.0, 40.0]));
        push(&mut r, 15_000, 1.0, 1.0);
        assert!(r.iter().all(|s| s.t <= 15_000));
    }

    #[test]
    fn a_moment_reads_the_minute_then_the_hour_and_knows_what_it_lacks() {
        let s = system::Store::open(std::path::Path::new(":memory:")).expect("db");
        let db = s.connection();
        let t = 1_700_000_000 / HOUR * HOUR;
        db.execute("insert into sys_use(span,t,n,cpu,mem,net_in,net_out) values(60,?1,30,40,500,1000,null)", [t + 60]).expect("row");
        db.execute("insert into sys_use(span,t,n,cpu,gpu) values(3600,?1,60,7,33)", [t]).expect("row");
        db.execute("insert into gpu_use values(?1,'RTX#1',55,1000,null)", [t + 60]).expect("row");
        let gpu = || vec![Gpu { name: "RTX".into(), ..Gpu::default() }];
        let mut m = Moment { gpus: gpu(), ..Moment::default() };
        stored_moment(db, t + 75, &mut m).expect("read");
        assert_eq!((m.cpu_pct, m.net_in_bps, m.net_out_bps, m.resolution_s, m.gpus[0].util_pct), (Some(40.0), Some(1000.0), None, 60, Some(55.0)));
        let mut m = Moment { gpus: gpu(), ..Moment::default() };
        stored_moment(db, t + 600, &mut m).expect("read");
        assert_eq!((m.cpu_pct, m.resolution_s, m.gpus[0].util_pct), (Some(7.0), 3600, Some(33.0)));
        let mut m = Moment::default();
        stored_moment(db, t - 5000, &mut m).expect("read");
        assert_eq!((m.from_ms, m.cpu_pct), (None, None));
    }
}
