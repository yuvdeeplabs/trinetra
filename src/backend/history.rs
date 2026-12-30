//! Traffic history: aggregated into fixed time buckets by app × service, app × network and
//! service × network, kept for a configurable retention window and, when a database path is
//! given, persisted locally in SQLite. Individual connections are never stored.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use rusqlite::{Connection, params};

use serde::Serialize;

/// Bucket width in seconds.
pub const BUCKET_SECS: u64 = 300;
pub const DEFAULT_RETENTION_HOURS: u64 = 24;
pub const MAX_RETENTION_HOURS: u64 = 72;
/// Pairs kept per bucket and table; the smallest are merged into "other" beyond this.
const MAX_PAIRS: usize = 400;

/// Unidentified service / unknown network in keys.
pub const UNKNOWN: &str = "";

#[derive(Default, Clone, Copy, Debug)]
pub struct Cell {
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Some traffic in this cell was identified from an observed server name
    pub observed: bool,
}

impl Cell {
    pub(super) fn add(&mut self, other: Cell) {
        self.bytes_in += other.bytes_in;
        self.bytes_out += other.bytes_out;
        self.observed |= other.observed;
    }
    fn total(self) -> u64 {
        self.bytes_in + self.bytes_out
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct NetworkKey {
    /// Autonomous system number, empty when unknown
    pub asn: String,
    pub organisation: String,
}

#[derive(Default)]
struct Bucket {
    start: u64,
    total: Cell,
    app_service: HashMap<(String, String), Cell>,
    app_network: HashMap<(String, NetworkKey), Cell>,
    service_network: HashMap<(String, NetworkKey), Cell>,
    /// Changed since it was last saved
    dirty: bool,
    /// Its period is over: compacted, never written to again (late bytes go to the open bucket),
    /// so the daily totals that count it once stay right
    sealed: bool,
    /// Counted into the daily totals
    rolled: bool,
}

pub struct History {
    buckets: VecDeque<Bucket>,
    retention_hours: u64,
    db: Option<Connection>,
    last_flush: u64,
    /// app id -> (display name, executable path, part of Windows), kept for restarts
    app_meta: HashMap<String, (String, String, bool)>,
    /// Start of the bucket the clock is in now: buckets before it are sealed
    current: u64,
    /// Why the last save failed; cleared by the next one that succeeds
    error: Option<String>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            buckets: VecDeque::new(),
            retention_hours: DEFAULT_RETENTION_HOURS,
            db: None,
            last_flush: 0,
            app_meta: HashMap::new(),
            current: 0,
            error: None,
        }
    }
}

/// Rows read at startup: totals, cells (start, kind, a, b, org, in, out, observed) and apps.
type Stored = (
    Vec<(u64, u64, u64)>,
    Vec<(u64, String, String, String, String, u64, u64, bool)>,
    Vec<(String, String, String, bool)>,
);

/// Writes are batched: the open bucket is saved at most this often (and when it closes).
const FLUSH_SECS: u64 = 60;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS totals (start INTEGER PRIMARY KEY, bytes_in INTEGER NOT NULL, bytes_out INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS cells (
        start INTEGER NOT NULL, kind TEXT NOT NULL, a TEXT NOT NULL, b TEXT NOT NULL, org TEXT NOT NULL,
        bytes_in INTEGER NOT NULL, bytes_out INTEGER NOT NULL, observed INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS cells_start ON cells (start);
    CREATE TABLE IF NOT EXISTS apps (id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL);
";
/// Added after the first release of the schema; failure means it already exists.
const MIGRATIONS: &str = "ALTER TABLE apps ADD COLUMN windows INTEGER NOT NULL DEFAULT 0;";

/// Daily totals per app, service and network, built from the finished 5-minute buckets and kept
/// much longer than they are. Same pairs, same privacy: no connections, no addresses, no packets.
#[cfg(feature = "ai")]
mod daily {
    use super::BUCKET_SECS;
    use rusqlite::{Connection, OptionalExtension as _, Result, params};

    pub const KEEP_DAYS: i64 = 90;
    /// Pairs kept per day and kind; the smallest join their owner's "unidentified" row
    pub const MAX_PAIRS: i64 = 400;
    const SCHEMA: &str = "
        CREATE TABLE IF NOT EXISTS daily (
            day INTEGER NOT NULL, kind TEXT NOT NULL, a TEXT NOT NULL, b TEXT NOT NULL, org TEXT NOT NULL,
            bytes_in INTEGER NOT NULL, bytes_out INTEGER NOT NULL, PRIMARY KEY (day, kind, a, b, org)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS daily_days (day INTEGER PRIMARY KEY, periods INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS daily_rolled (start INTEGER PRIMARY KEY) WITHOUT ROWID;
    ";

    /// Creates the tables and takes in what the 5-minute history still holds up to `open`.
    pub fn open(db: &Connection, open: i64) -> Result<()> {
        db.execute_batch(SCHEMA)?;
        let tx = db.unchecked_transaction()?;
        roll(&tx, open)?;
        tx.commit()
    }

    /// Records as counted what the single marker of rc.3 and earlier says is counted: once, on the
    /// first roll (a migration that failed or was cut short is simply done again, in the same
    /// transaction as the roll), and again for whatever an older build counted in between, should
    /// it have been run on this database since (it moves only the marker, and only forward).
    fn adopt_marker(db: &Connection) -> Result<()> {
        const SEED: &str = "INSERT OR IGNORE INTO daily_rolled (start)
             SELECT start FROM totals WHERE start > ?1 AND start <= ?2 UNION SELECT start FROM cells WHERE start > ?1 AND start <= ?2";
        let migrated = db.query_row("SELECT 1 FROM meta WHERE key = 'daily_rolled_v1'", [], |_| Ok(())).optional()?.is_some();
        let marker = through(db);
        if migrated {
            let ours = meta_i64(db, "daily_rolled_through")?;
            if let Some(ours) = ours
                && marker > ours
            {
                db.execute(SEED, params![ours, marker])?;
            }
        } else {
            db.execute_batch(SCHEMA)?;
            db.execute(SEED, params![i64::MIN, marker])?;
            db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('daily_rolled_v1', '1')", [])?;
        }
        Ok(())
    }

    fn meta_i64(db: &Connection, key: &str) -> Result<Option<i64>> {
        Ok(db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get::<_, String>(0))
            .optional()?
            .and_then(|v| v.parse().ok()))
    }

    /// Starts of the buckets the daily totals already count, read before the first roll: the
    /// set, or for a database not migrated yet, what the old marker covers.
    pub fn counted(db: &Connection) -> std::collections::HashSet<i64> {
        let migrated = db.query_row("SELECT 1 FROM meta WHERE key = 'daily_rolled_v1'", [], |_| Ok(())).optional();
        let (sql, upto) = if matches!(migrated, Ok(Some(()))) {
            ("SELECT start FROM daily_rolled WHERE ?1 = ?1", 0)
        } else {
            ("SELECT start FROM totals WHERE start <= ?1 UNION SELECT start FROM cells WHERE start <= ?1", through(db))
        };
        db.prepare(sql)
            .and_then(|mut q| q.query_map([upto], |r| r.get::<_, i64>(0)).and_then(|r| r.collect::<Result<_>>()))
            .unwrap_or_default()
    }

    /// Forgets the counted-bucket entries that the 5-minute detail no longer has.
    pub fn forget_before(db: &Connection, cutoff: i64) -> Result<()> {
        db.execute("DELETE FROM daily_rolled WHERE start < ?1", [cutoff]).map(|_| ())
    }

    /// Start of the last bucket already counted.
    pub fn through(db: &Connection) -> i64 {
        db.query_row("SELECT value FROM meta WHERE key = 'daily_through'", [], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .and_then(|v| v.parse().ok())
            .unwrap_or(-1)
    }

    /// Start of the local calendar day of a time.
    fn day_of(db: &Connection, t: i64) -> Result<i64> {
        db.query_row("SELECT CAST(strftime('%s', ?1, 'unixepoch', 'localtime', 'start of day', 'utc') AS INTEGER)", [t], |r| r.get(0))
    }

    /// Adds every stored bucket that ended by `before` and was not counted yet. Counted buckets are
    /// recorded in the caller's transaction, so a bucket is counted exactly once, also across a
    /// crash and in whatever order a changing clock produced the buckets.
    pub fn roll(db: &Connection, before: i64) -> Result<()> {
        const TODO: &str = "(SELECT start FROM totals WHERE start <= ?1 AND start NOT IN (SELECT start FROM daily_rolled))";
        adopt_marker(db)?;
        let done = through(db);
        let last = before - super::to_i64(BUCKET_SECS);
        db.execute(
            &format!("INSERT INTO daily (day, kind, a, b, org, bytes_in, bytes_out)
             SELECT CAST(strftime('%s', start, 'unixepoch', 'localtime', 'start of day', 'utc') AS INTEGER), kind, a, b, org, SUM(bytes_in), SUM(bytes_out)
             FROM cells WHERE start IN {TODO} AND bytes_in + bytes_out > 0 GROUP BY 1, 2, 3, 4, 5
             ON CONFLICT (day, kind, a, b, org) DO UPDATE SET bytes_in = bytes_in + excluded.bytes_in, bytes_out = bytes_out + excluded.bytes_out"),
            [last],
        )?;
        db.execute(
            &format!("INSERT INTO daily_days (day, periods)
             SELECT CAST(strftime('%s', start, 'unixepoch', 'localtime', 'start of day', 'utc') AS INTEGER), COUNT(*)
             FROM totals WHERE start IN {TODO} GROUP BY 1
             ON CONFLICT (day) DO UPDATE SET periods = periods + excluded.periods"),
            [last],
        )?;
        db.execute(&format!("INSERT INTO daily_rolled (start) SELECT start FROM {TODO}"), [last])?;
        // kept for older builds reading this database
        db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('daily_through', ?1)", [last.max(done).to_string()])?;
        db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('daily_rolled_through', ?1)", [last.max(done).to_string()])?;
        // once a day: bound the days that ended, forget the old ones
        let today = day_of(db, before)?;
        if done < today {
            let oldest = today - KEEP_DAYS * 86_400;
            db.execute("DELETE FROM daily WHERE day < ?1", [oldest])?;
            db.execute("DELETE FROM daily_days WHERE day < ?1", [oldest])?;
            bound(db, today)?;
        }
        Ok(())
    }

    fn bound(db: &Connection, today: i64) -> Result<()> {
        let big: Vec<(i64, String)> = db
            .prepare("SELECT day, kind FROM daily WHERE day < ?1 AND b <> '' GROUP BY day, kind HAVING COUNT(*) > ?2")?
            .query_map(params![today, MAX_PAIRS], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        for (day, kind) in big {
            let least: i64 = db.query_row(
                "SELECT bytes_in + bytes_out FROM daily WHERE day = ?1 AND kind = ?2 AND b <> '' ORDER BY 1 DESC LIMIT 1 OFFSET ?3",
                params![day, kind, MAX_PAIRS - 1],
                |r| r.get(0),
            )?;
            // ties with the last kept pair go too: the cap holds
            db.execute(
                "INSERT INTO daily (day, kind, a, b, org, bytes_in, bytes_out)
                 SELECT day, kind, a, '', '', SUM(bytes_in), SUM(bytes_out) FROM daily
                 WHERE day = ?1 AND kind = ?2 AND b <> '' AND bytes_in + bytes_out <= ?3 GROUP BY a
                 ON CONFLICT (day, kind, a, b, org) DO UPDATE SET bytes_in = bytes_in + excluded.bytes_in, bytes_out = bytes_out + excluded.bytes_out",
                params![day, kind, least],
            )?;
            db.execute("DELETE FROM daily WHERE day = ?1 AND kind = ?2 AND b <> '' AND bytes_in + bytes_out <= ?3", params![day, kind, least])?;
        }
        Ok(())
    }
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}
fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTotal {
    /// Service name; empty for traffic whose service couldn't be identified
    pub name: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// "high" if any of it came with an observed server name, else "medium"
    pub confidence: &'static str,
    pub apps: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetworkTotal {
    pub asn: String,
    /// Organisation registered for the autonomous system; empty when unknown
    pub organisation: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub apps: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Period {
    /// Unix seconds at the start of the bucket
    pub start: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Largest apps and identified services in the bucket, with their bytes
    pub top_apps: Vec<(String, u64)>,
    pub top_services: Vec<(String, u64)>,
}

/// One app's recent behaviour, the input of its sigil: bytes per bucket and breadth.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprint {
    pub app: String,
    /// Downloaded and uploaded bytes per bucket, oldest first, ending with the open bucket
    pub down: Vec<u64>,
    pub up: Vec<u64>,
    /// Distinct identified services and known networks (unidentified / unknown not counted)
    pub services: u32,
    pub networks: u32,
    /// Bytes in cells whose service was seen in the connection itself
    pub observed_bytes: u64,
    pub total: u64,
}

/// Which traffic a query covers.
#[derive(Clone, Copy, Default)]
pub struct Filter<'a> {
    pub app: Option<&'a str>,
    pub service: Option<&'a str>,
    pub network: Option<&'a str>,
    /// Only buckets starting at or after this unix time
    pub since: u64,
}

fn top(map: HashMap<String, u64>, n: usize) -> Vec<(String, u64)> {
    let mut v: Vec<_> = map.into_iter().filter(|(_, b)| *b > 0).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

impl History {
    /// Opens (or creates) the history database at `path` and loads what is within retention.
    ///
    /// # Errors
    /// When the database can't be created or read.
    pub fn open(path: &Path, now: u64) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let db = Connection::open(path).map_err(|e| e.to_string())?;
        db.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        let _ = db.execute_batch(MIGRATIONS);
        // before anything expires: periods that ended while Trinetra was closed count too
        #[cfg(feature = "ai")]
        if let Err(e) = daily::open(&db, to_i64(now - now % BUCKET_SECS)) {
            super::diag::event(&format!("daily usage totals: {e}"));
        }
        // which buckets the daily totals already count (from the database: the clock may have
        // been set back since they were counted)
        #[cfg(feature = "ai")]
        let rolled: std::collections::HashSet<u64> = daily::counted(&db).into_iter().map(to_u64).collect();
        let mut h = Self::default();
        if let Ok(v) = db.query_row("SELECT value FROM meta WHERE key = 'retention_hours'", [], |r| r.get::<_, String>(0))
            && let Ok(hours) = v.parse::<u64>()
        {
            h.retention_hours = hours.clamp(1, MAX_RETENTION_HOURS);
        }
        let oldest = to_i64(now.saturating_sub(h.retention_hours * 3600));
        let load = || -> rusqlite::Result<Stored> {
            let totals = db
                .prepare("SELECT start, bytes_in, bytes_out FROM totals WHERE start >= ?1 ORDER BY start")?
                .query_map([oldest], |r| Ok((to_u64(r.get(0)?), to_u64(r.get(1)?), to_u64(r.get(2)?))))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let cells = db
                .prepare("SELECT start, kind, a, b, org, bytes_in, bytes_out, observed FROM cells WHERE start >= ?1")?
                .query_map([oldest], |r| {
                    Ok((
                        to_u64(r.get(0)?),
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        to_u64(r.get(5)?),
                        to_u64(r.get(6)?),
                        r.get::<_, i64>(7)? != 0,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let apps = db
                .prepare("SELECT id, name, path, windows FROM apps")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((totals, cells, apps))
        };
        let (totals, cells, apps) = load().map_err(|e| e.to_string())?;
        let mut by_start: std::collections::BTreeMap<u64, Bucket> = std::collections::BTreeMap::new();
        for (start, bytes_in, bytes_out) in totals {
            by_start.entry(start).or_insert_with(|| Bucket { start, ..Bucket::default() }).total = Cell {
                bytes_in,
                bytes_out,
                observed: false,
            };
        }
        for (start, kind, a, b, org, bytes_in, bytes_out, observed) in cells {
            let bucket = by_start.entry(start).or_insert_with(|| Bucket { start, ..Bucket::default() });
            let cell = Cell {
                bytes_in,
                bytes_out,
                observed,
            };
            let net = |asn: String| NetworkKey { asn, organisation: org.clone() };
            match kind.as_str() {
                "as" => bucket.app_service.entry((a, b)).or_default().add(cell),
                "an" => bucket.app_network.entry((a, net(b))).or_default().add(cell),
                "sn" => bucket.service_network.entry((a, net(b))).or_default().add(cell),
                _ => {}
            }
        }
        // periods that are over are sealed; the one the clock is in (and any dated later, from a
        // clock that ran ahead) stay open
        let current = now - now % BUCKET_SECS;
        for b in by_start.values_mut() {
            #[cfg(feature = "ai")]
            {
                b.rolled = rolled.contains(&b.start);
            }
            #[cfg(not(feature = "ai"))]
            {
                b.rolled = b.start < current;
            }
            b.sealed = b.start < current || b.rolled;
        }
        h.current = current;
        h.buckets = by_start.into_values().collect();
        h.app_meta = apps.into_iter().map(|(id, name, path, windows)| (id, (name, path, windows))).collect();
        h.db = Some(db);
        h.last_flush = now;
        Ok(h)
    }

    #[must_use]
    pub fn retention_hours(&self) -> u64 {
        self.retention_hours
    }

    pub fn set_retention_hours(&mut self, hours: u64, now: u64) {
        self.retention_hours = hours.clamp(1, MAX_RETENTION_HOURS);
        if let Some(db) = &self.db {
            let _ = db.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('retention_hours', ?1)",
                [self.retention_hours.to_string()],
            );
        }
        self.expire(now);
    }

    /// Why the last save failed, while it keeps failing.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Forgets everything, on disk and then in memory. Nothing is forgotten in memory unless the
    /// deletion was written, so what is shown always matches what returns after a restart.
    ///
    /// # Errors
    /// When the database can't be changed; then nothing was deleted.
    pub fn delete_all(&mut self) -> Result<(), String> {
        if let Some(db) = &self.db {
            let delete = || -> rusqlite::Result<()> {
                let tx = db.unchecked_transaction()?;
                tx.execute_batch("DELETE FROM totals; DELETE FROM cells; DELETE FROM apps;")?;
                #[cfg(feature = "ai")]
                tx.execute_batch("DELETE FROM daily; DELETE FROM daily_days; DELETE FROM daily_rolled; DELETE FROM meta WHERE key = 'daily_through';")?;
                tx.commit()
            };
            delete().map_err(|e| format!("History couldn't be deleted: {e}"))?;
            // reclaiming the space is not part of the deletion: the rows are already gone
            if let Err(e) = db.execute_batch("VACUUM;") {
                super::diag::event(&format!("history: deleted, but the file wasn't compacted: {e}"));
            }
        }
        self.buckets.clear();
        self.app_meta.clear();
        self.error = None;
        Ok(())
    }

    /// Remembers an app's name, path and whether it is part of Windows, for display after restarts.
    pub fn note_app(&mut self, id: &str, name: &str, path: &str, windows: bool) {
        if self
            .app_meta
            .get(id)
            .is_some_and(|(n, p, w)| n == name && *w == windows && (p == path || path.is_empty()))
        {
            return;
        }
        let path = if path.is_empty() {
            self.app_meta.get(id).map_or_else(String::new, |(_, p, _)| p.clone())
        } else {
            path.to_string()
        };
        if let Some(db) = &self.db {
            let _ = db.execute(
                "INSERT OR REPLACE INTO apps (id, name, path, windows) VALUES (?1, ?2, ?3, ?4)",
                params![id, name, path, windows],
            );
        }
        self.app_meta.insert(id.to_string(), (name.to_string(), path, windows));
    }

    #[must_use]
    pub fn app_meta(&self) -> &HashMap<String, (String, String, bool)> {
        &self.app_meta
    }

    /// Saves every changed bucket, each replacing what was stored for its start time (the bucket
    /// in memory holds all of it: it was loaded at start), and counts the sealed ones into the
    /// daily totals, in one transaction. On failure nothing is marked saved: the next save retries.
    fn save(&mut self) {
        let Some(db) = &self.db else { return };
        let dirty: Vec<usize> = (0..self.buckets.len()).filter(|i| self.buckets[*i].dirty).collect();
        let unrolled = self.buckets.iter().any(|b| b.sealed && !b.rolled);
        if dirty.is_empty() && !unrolled {
            return;
        }
        let buckets = &self.buckets;
        let current = self.current;
        let write = || -> rusqlite::Result<()> {
            let tx = db.unchecked_transaction()?;
            for b in dirty.iter().map(|i| &buckets[*i]) {
                let start = to_i64(b.start);
                tx.execute("DELETE FROM cells WHERE start = ?1", [start])?;
                tx.execute(
                    "INSERT OR REPLACE INTO totals (start, bytes_in, bytes_out) VALUES (?1, ?2, ?3)",
                    params![start, to_i64(b.total.bytes_in), to_i64(b.total.bytes_out)],
                )?;
                let mut insert = tx.prepare_cached(
                    "INSERT INTO cells (start, kind, a, b, org, bytes_in, bytes_out, observed) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )?;
                for ((a, svc), c) in &b.app_service {
                    insert.execute(params![start, "as", a, svc, "", to_i64(c.bytes_in), to_i64(c.bytes_out), c.observed])?;
                }
                for (kind, table) in [("an", &b.app_network), ("sn", &b.service_network)] {
                    for ((a, net), c) in table {
                        insert.execute(params![start, kind, a, net.asn, net.organisation, to_i64(c.bytes_in), to_i64(c.bytes_out), false])?;
                    }
                }
            }
            // sealed buckets are exactly those before the current one
            #[cfg(feature = "ai")]
            daily::roll(&tx, to_i64(current))?;
            #[cfg(not(feature = "ai"))]
            let _ = current;
            tx.commit()
        };
        match write() {
            Ok(()) => {
                for b in &mut self.buckets {
                    b.dirty = false;
                    b.rolled |= b.sealed;
                }
                self.error = None;
            }
            Err(e) => {
                let msg = format!("History isn't being saved: {e} (will retry)");
                if self.error.as_deref() != Some(msg.as_str()) {
                    super::diag::event(&msg);
                }
                self.error = Some(msg);
            }
        }
    }

    /// Saves changed buckets if the last save is older than [`FLUSH_SECS`] (or `force`).
    pub fn flush(&mut self, now: u64, force: bool) {
        // `abs_diff`: a clock set back must not postpone saving until it catches up again
        if self.db.is_some() && (force || now.abs_diff(self.last_flush) >= FLUSH_SECS) {
            self.save();
            self.last_flush = now;
        }
    }

    /// The bucket to add bytes measured at `now` to. Buckets stay in time order. A clock set back
    /// adds to (or creates) the bucket of that time, never replacing one; when that period was
    /// already sealed, the bytes go to the newest open bucket instead: placed a little late,
    /// never lost and never counted twice.
    fn bucket(&mut self, now: u64) -> &mut Bucket {
        let start = now - now % BUCKET_SECS;
        if start != self.current {
            self.current = start;
            let mut sealed = false;
            for b in self.buckets.iter_mut().filter(|b| !b.sealed && b.start < start) {
                compact(b);
                b.sealed = true;
                b.dirty = true;
                sealed = true;
            }
            if sealed {
                self.save();
            }
        }
        let i = match self.buckets.binary_search_by_key(&start, |b| b.start) {
            Ok(i) if !self.buckets[i].sealed => i,
            Ok(_) => self.buckets.len() - 1,
            Err(i) => {
                self.buckets.insert(i, Bucket { start, ..Bucket::default() });
                self.expire(now);
                self.buckets.binary_search_by_key(&start, |b| b.start).unwrap_or(self.buckets.len() - 1)
            }
        };
        let b = &mut self.buckets[i];
        b.dirty = true;
        b
    }

    fn expire(&mut self, now: u64) {
        let oldest = now.saturating_sub(self.retention_hours * 3600);
        while self.buckets.front().is_some_and(|b| b.start + BUCKET_SECS <= oldest) {
            self.buckets.pop_front();
        }
        if let Some(db) = &self.db {
            let cutoff = to_i64(oldest.saturating_sub(BUCKET_SECS));
            let _ = db.execute("DELETE FROM totals WHERE start < ?1", [cutoff]);
            let _ = db.execute("DELETE FROM cells WHERE start < ?1", [cutoff]);
            #[cfg(feature = "ai")]
            let _ = daily::forget_before(db, cutoff);
        }
    }

    /// Adds the interface totals for one tick.
    pub fn record_total(&mut self, now: u64, bytes_in: u64, bytes_out: u64) {
        self.bucket(now).total.add(Cell {
            bytes_in,
            bytes_out,
            observed: false,
        });
    }

    /// Adds one connection's bytes for one tick.
    pub fn record(&mut self, now: u64, app: &str, service: Option<&str>, network: NetworkKey, cell: Cell) {
        let b = self.bucket(now);
        b.app_service
            .entry((app.to_string(), service.unwrap_or(UNKNOWN).to_string()))
            .or_default()
            .add(cell);
        b.service_network
            .entry((service.unwrap_or(UNKNOWN).to_string(), network.clone()))
            .or_default()
            .add(Cell { observed: false, ..cell });
        b.app_network
            .entry((app.to_string(), network))
            .or_default()
            .add(Cell { observed: false, ..cell });
    }

    fn buckets<'a>(&'a self, f: Filter<'a>) -> impl Iterator<Item = &'a Bucket> {
        self.buckets.iter().filter(move |b| b.start + BUCKET_SECS > f.since)
    }

    /// Services, largest first.
    #[must_use]
    pub fn services(&self, f: Filter<'_>) -> Vec<ServiceTotal> {
        let mut acc: HashMap<&str, (Cell, Vec<String>)> = HashMap::new();
        for b in self.buckets(f) {
            for ((app, service), cell) in &b.app_service {
                if f.app.is_some_and(|a| a != app) || f.service.is_some_and(|s| s != service) {
                    continue;
                }
                let e = acc.entry(service.as_str()).or_default();
                e.0.add(*cell);
                if !e.1.contains(app) {
                    e.1.push(app.clone());
                }
            }
        }
        let mut v: Vec<ServiceTotal> = acc
            .into_iter()
            .filter(|(_, (c, _))| c.total() > 0)
            .map(|(name, (c, mut apps))| {
                apps.sort();
                ServiceTotal {
                    name: name.to_string(),
                    bytes_in: c.bytes_in,
                    bytes_out: c.bytes_out,
                    confidence: if c.observed { "high" } else { "medium" },
                    apps,
                }
            })
            .collect();
        v.sort_by(|a, b| (b.bytes_in + b.bytes_out).cmp(&(a.bytes_in + a.bytes_out)).then_with(|| a.name.cmp(&b.name)));
        v
    }

    /// Networks (autonomous systems), largest first, filtered by app or by service.
    /// With a service filter, `apps` lists the services' networks without app breakdown.
    #[must_use]
    pub fn networks(&self, f: Filter<'_>) -> Vec<NetworkTotal> {
        let mut acc: HashMap<&NetworkKey, (Cell, Vec<String>)> = HashMap::new();
        for b in self.buckets(f) {
            let table = if f.service.is_some() { &b.service_network } else { &b.app_network };
            for ((owner, net), cell) in table {
                let app = owner;
                let skip = match f.service {
                    Some(s) => s != owner,
                    None => f.app.is_some_and(|a| a != owner),
                };
                if skip || f.network.is_some_and(|n| n != net.asn) {
                    continue;
                }
                let e = acc.entry(net).or_default();
                e.0.add(*cell);
                if f.service.is_none() && !e.1.contains(app) {
                    e.1.push(app.clone());
                }
            }
        }
        let mut v: Vec<NetworkTotal> = acc
            .into_iter()
            .filter(|(_, (c, _))| c.total() > 0)
            .map(|(k, (c, mut apps))| {
                apps.sort();
                NetworkTotal {
                    asn: k.asn.clone(),
                    organisation: k.organisation.clone(),
                    bytes_in: c.bytes_in,
                    bytes_out: c.bytes_out,
                    apps,
                }
            })
            .collect();
        v.sort_by(|a, b| (b.bytes_in + b.bytes_out).cmp(&(a.bytes_in + a.bytes_out)).then_with(|| a.asn.cmp(&b.asn)));
        v
    }

    /// Bytes per app.
    #[must_use]
    pub fn apps(&self, f: Filter<'_>) -> Vec<(String, u64)> {
        let mut acc: HashMap<String, u64> = HashMap::new();
        for b in self.buckets(f) {
            for ((app, service), cell) in &b.app_service {
                if f.service.is_none_or(|s| s == service) {
                    *acc.entry(app.clone()).or_default() += cell.total();
                }
            }
        }
        top(acc, usize::MAX)
    }

    /// Per-app fingerprints over the `count` buckets ending with the one containing `now`.
    /// Apps without traffic in the window are left out.
    #[must_use]
    pub fn fingerprints(&self, now: u64, count: usize) -> Vec<Fingerprint> {
        let count = count.max(1);
        let last = now - now % BUCKET_SECS;
        let first = last.saturating_sub(BUCKET_SECS * (count as u64 - 1));
        let mut acc: HashMap<&str, (Fingerprint, std::collections::HashSet<&str>, std::collections::HashSet<&str>)> = HashMap::new();
        for b in self.buckets.iter().filter(|b| b.start >= first && b.start <= last) {
            let i = usize::try_from((b.start - first) / BUCKET_SECS).unwrap_or(0).min(count - 1);
            for ((app, service), cell) in &b.app_service {
                let e = acc.entry(app.as_str()).or_insert_with(|| {
                    (
                        Fingerprint { app: app.clone(), down: vec![0; count], up: vec![0; count], services: 0, networks: 0, observed_bytes: 0, total: 0 },
                        std::collections::HashSet::new(),
                        std::collections::HashSet::new(),
                    )
                });
                e.0.down[i] += cell.bytes_in;
                e.0.up[i] += cell.bytes_out;
                e.0.total += cell.total();
                if cell.observed {
                    e.0.observed_bytes += cell.total();
                }
                if service != UNKNOWN && cell.total() > 0 {
                    e.1.insert(service.as_str());
                }
            }
            for ((app, net), cell) in &b.app_network {
                if !net.asn.is_empty()
                    && cell.total() > 0
                    && let Some(e) = acc.get_mut(app.as_str())
                {
                    e.2.insert(net.asn.as_str());
                }
            }
        }
        let mut v: Vec<Fingerprint> = acc
            .into_values()
            .filter(|(f, _, _)| f.total > 0)
            .map(|(mut f, s, n)| {
                f.services = u32::try_from(s.len()).unwrap_or(u32::MAX);
                f.networks = u32::try_from(n.len()).unwrap_or(u32::MAX);
                f
            })
            .collect();
        v.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.app.cmp(&b.app)));
        v
    }

    /// One entry per bucket in the window, oldest first.
    #[must_use]
    pub fn periods(&self, f: Filter<'_>) -> Vec<Period> {
        self.buckets(f)
            .map(|b| {
                let mut apps: HashMap<String, u64> = HashMap::new();
                let mut services: HashMap<String, u64> = HashMap::new();
                for ((app, service), cell) in &b.app_service {
                    *apps.entry(app.clone()).or_default() += cell.total();
                    if service != UNKNOWN {
                        *services.entry(service.clone()).or_default() += cell.total();
                    }
                }
                Period {
                    start: b.start,
                    bytes_in: b.total.bytes_in,
                    bytes_out: b.total.bytes_out,
                    top_apps: top(apps, 3),
                    top_services: top(services, 3),
                }
            })
            .collect()
    }
}

/// Bounds a finished bucket: small pairs are merged into the app's "unidentified"/"unknown" rows.
fn compact(b: &mut Bucket) {
    fn shrink<K: Clone + Eq + std::hash::Hash>(map: &mut HashMap<(String, K), Cell>, unknown: &K) {
        if map.len() <= MAX_PAIRS {
            return;
        }
        let mut entries: Vec<_> = map.drain().collect();
        entries.sort_by_key(|(_, c)| std::cmp::Reverse(c.total()));
        let rest = entries.split_off(MAX_PAIRS);
        map.extend(entries);
        for ((app, _), cell) in rest {
            map.entry((app, unknown.clone())).or_default().add(Cell { observed: false, ..cell });
        }
    }
    shrink(&mut b.app_service, &UNKNOWN.to_string());
    shrink(&mut b.app_network, &NetworkKey::default());
    shrink(&mut b.service_network, &NetworkKey::default());
}

/// The two dimensions a usage query is broken down by (history keeps pairs, not connections).
#[cfg(feature = "ai")]
#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Pair {
    AppService,
    AppNetwork,
    ServiceNetwork,
}

#[cfg(feature = "ai")]
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UsageCell {
    pub bin: usize,
    /// App id, or service (empty: not identified)
    pub a: String,
    /// Service, or the network's AS number (empty: unknown)
    pub b: String,
    /// The network's organisation
    pub label: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

#[cfg(feature = "ai")]
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetUsage {
    pub cells: Vec<UsageCell>,
    /// Share of each bin's history periods that were recorded (0: nothing recorded, not "no traffic")
    pub covered: Vec<f32>,
    pub retention_hours: u64,
    pub oldest: Option<u64>,
    /// How long daily totals are kept
    pub daily_days: u32,
}

/// One recorded 5-minute period, as the history keeps it.
#[cfg(feature = "ai")]
pub(super) struct PastBucket<'a> {
    pub start: u64,
    pub total: Cell,
    pub app_service: &'a HashMap<(String, String), Cell>,
    pub app_network: &'a HashMap<(String, NetworkKey), Cell>,
    pub service_network: &'a HashMap<(String, NetworkKey), Cell>,
}

#[cfg(feature = "ai")]
impl History {
    /// The recorded periods that start in [from, to).
    pub(super) fn past(&self, from: u64, to: u64) -> impl Iterator<Item = PastBucket<'_>> {
        self.buckets.iter().filter(move |b| b.start >= from && b.start < to).map(|b| PastBucket {
            start: b.start,
            total: b.total,
            app_service: &b.app_service,
            app_network: &b.app_network,
            service_network: &b.service_network,
        })
    }

    /// Traffic per bin between consecutive `bounds` (unix seconds, ascending) and pair of dimensions.
    /// Bins of a day or longer read the daily totals; shorter ones the 5-minute history.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn usage(&self, pair: Pair, bounds: &[i64]) -> NetUsage {
        let bins = bounds.len().saturating_sub(1);
        let mut acc: HashMap<(usize, &str, &str), (&str, Cell)> = HashMap::new();
        let mut seen = vec![0u32; bins];
        let mut oldest = self.buckets.front().map(|b| b.start);
        // a calendar day has at least 23 hours
        let days = bins > 0 && bounds.windows(2).all(|w| w[1] - w[0] >= 23 * 3600);
        let stored = if days { self.daily(pair, bounds) } else { None };
        if let Some(d) = &stored {
            oldest = oldest.into_iter().chain(d.oldest).min();
            seen.clone_from(&d.seen);
            for (bin, a, b, org, c) in &d.rows {
                acc.entry((*bin, a, b)).or_insert((org, Cell::default())).1.add(*c);
            }
        }
        let in_daily = stored.is_some();
        for b in self.buckets.iter().filter(|b| !(in_daily && b.rolled)) {
            let k = bounds.partition_point(|x| *x <= to_i64(b.start));
            if k == 0 || k > bins {
                continue;
            }
            let bin = k - 1;
            seen[bin] += 1;
            let nets = match pair {
                Pair::AppService => {
                    for ((app, svc), c) in &b.app_service {
                        acc.entry((bin, app, svc)).or_insert(("", Cell::default())).1.add(*c);
                    }
                    continue;
                }
                Pair::AppNetwork => &b.app_network,
                Pair::ServiceNetwork => &b.service_network,
            };
            for ((owner, net), c) in nets {
                acc.entry((bin, owner, &net.asn)).or_insert((&net.organisation, Cell::default())).1.add(*c);
            }
        }
        let now = to_i64(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
        let covered = seen
            .iter()
            .zip(bounds.windows(2))
            .map(|(n, w)| {
                // a bin still being filled is measured against the time that has passed
                let len = to_u64((w[1].min(now.max(w[0] + 1)) - w[0]).max(1));
                (*n as f32 / len.div_ceil(BUCKET_SECS) as f32).min(1.0)
            })
            .collect();
        let mut cells: Vec<UsageCell> = acc
            .into_iter()
            .filter(|(_, (_, c))| c.total() > 0)
            .map(|((bin, a, b), (label, c))| UsageCell {
                bin,
                a: a.to_string(),
                b: b.to_string(),
                label: label.to_string(),
                bytes_in: c.bytes_in,
                bytes_out: c.bytes_out,
            })
            .collect();
        cells.sort_by(|x, y| {
            let total = |c: &UsageCell| c.bytes_in + c.bytes_out;
            x.bin.cmp(&y.bin).then_with(|| total(y).cmp(&total(x))).then_with(|| (&x.a, &x.b).cmp(&(&y.a, &y.b)))
        });
        NetUsage {
            cells,
            covered,
            retention_hours: self.retention_hours,
            oldest,
            daily_days: u32::try_from(daily::KEEP_DAYS).unwrap_or(0),
        }
    }

    fn daily(&self, pair: Pair, bounds: &[i64]) -> Option<Daily> {
        let db = self.db.as_ref()?;
        let bins = bounds.len() - 1;
        // a day belongs to the bin its noon falls in, so clock changes don't move it
        let bin_of = |day: i64| bounds.partition_point(|x| *x <= day + 43_200).checked_sub(1).filter(|b| *b < bins);
        let read = || -> rusqlite::Result<Daily> {
            let range = [bounds[0] - 86_400, bounds[bins]];
            let mut d = Daily {
                oldest: db.query_row("SELECT MIN(day) FROM daily_days", [], |r| r.get::<_, Option<i64>>(0))?.map(to_u64),
                seen: vec![0; bins],
                rows: vec![],
            };
            let mut q = db.prepare("SELECT day, periods FROM daily_days WHERE day >= ?1 AND day < ?2")?;
            for row in q.query_map(range, |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?)))? {
                let (day, n) = row?;
                if let Some(bin) = bin_of(day) {
                    d.seen[bin] += n;
                }
            }
            let kind = match pair {
                Pair::AppService => "as",
                Pair::AppNetwork => "an",
                Pair::ServiceNetwork => "sn",
            };
            let mut q = db.prepare("SELECT day, a, b, org, bytes_in, bytes_out FROM daily WHERE day >= ?1 AND day < ?2 AND kind = ?3")?;
            let rows = q.query_map(params![range[0], range[1], kind], |r| {
                let cell = Cell { bytes_in: to_u64(r.get(4)?), bytes_out: to_u64(r.get(5)?), observed: false };
                Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, cell))
            })?;
            for row in rows {
                let (day, first, second, org, cell) = row?;
                if let Some(bin) = bin_of(day) {
                    d.rows.push((bin, first, second, org, cell));
                }
            }
            Ok(d)
        };
        read().ok()
    }
}

/// Daily totals read for one query.
#[cfg(feature = "ai")]
struct Daily {
    oldest: Option<u64>,
    /// Recorded buckets per bin
    seen: Vec<u32>,
    /// bin, a, b, organisation, bytes
    rows: Vec<(usize, String, String, String, Cell)>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn cell(bytes_in: u64, bytes_out: u64, observed: bool) -> Cell {
        Cell {
            bytes_in,
            bytes_out,
            observed,
        }
    }

    #[test]
    fn fingerprints_follow_buckets_and_count_each_cell_kind_once() {
        let mut h = History::default();
        let t0 = 1_000_200; // bucket start 1_000_200 (divisible by 300)
        assert_eq!(t0 % BUCKET_SECS, 0);
        h.record(t0, "firefox", Some("Mozilla"), net("15169"), cell(100, 10, true));
        h.record(t0 + 10, "firefox", Some("GitHub"), net("36459"), cell(50, 5, false));
        h.record(t0 + BUCKET_SECS * 2, "firefox", None, NetworkKey::default(), cell(7, 3, false));
        h.record(t0 + BUCKET_SECS * 2, "curl", Some("GitHub"), net("36459"), cell(1, 1, false));
        let now = t0 + BUCKET_SECS * 2 + 30;
        let f = h.fingerprints(now, 4);
        assert_eq!(f.len(), 2);
        let ff = &f[0];
        assert_eq!(ff.app, "firefox");
        // 4 buckets ending with the open one: t0 is index 1
        assert_eq!(ff.down, vec![0, 150, 0, 7]);
        assert_eq!(ff.up, vec![0, 15, 0, 3]);
        assert_eq!(ff.total, 175, "app × service cells only, not app × network as well");
        assert_eq!(ff.observed_bytes, 110);
        assert_eq!((ff.services, ff.networks), (2, 2), "unidentified service and unknown network not counted");
        // a window that ends before the traffic sees none of the later bucket
        let early = h.fingerprints(t0 + 5, 1);
        assert_eq!(early.len(), 1);
        assert_eq!(early[0].down, vec![150]);
        // nothing in range: empty, and count 0 is treated as 1
        assert_eq!(h.fingerprints(t0 + BUCKET_SECS * 40, 0).len(), 0);
    }

    fn net(asn: &str) -> NetworkKey {
        NetworkKey {
            asn: asn.into(),
            organisation: format!("Org {asn}"),
        }
    }

    #[test]
    fn aggregates_and_expires_by_retention() {
        let mut h = History::default();
        h.set_retention_hours(1, 0);
        let t0 = 10 * 3600;
        h.record(t0, "firefox", Some("YouTube"), net("15169"), cell(1000, 10, true));
        h.record(t0 + 1, "firefox", Some("YouTube"), net("852"), cell(500, 5, false));
        h.record(t0 + 2, "firefox", None, net("13335"), cell(200, 0, false));
        h.record(t0 + 3, "steam", Some("Steam"), net("32590"), cell(50, 50, false));
        let s = h.services(Filter::default());
        assert_eq!((s[0].name.as_str(), s[0].bytes_in, s[0].confidence), ("YouTube", 1500, "high"));
        assert_eq!(s.iter().find(|x| x.name == "Steam").unwrap().confidence, "medium");
        assert!(s.iter().any(|x| x.name == UNKNOWN && x.bytes_in == 200));
        let yt_apps = h.apps(Filter { service: Some("YouTube"), ..Filter::default() });
        assert_eq!(yt_apps, vec![("firefox".to_string(), 1515)]);
        let nets = h.networks(Filter { app: Some("firefox"), ..Filter::default() });
        assert_eq!(nets.iter().map(|n| n.asn.as_str()).collect::<Vec<_>>(), ["15169", "852", "13335"]);
        let yt_nets = h.networks(Filter { service: Some("YouTube"), ..Filter::default() });
        assert_eq!(yt_nets.iter().map(|n| n.asn.as_str()).collect::<Vec<_>>(), ["15169", "852"]);
        // two hours later everything from t0 has expired
        h.record(t0 + 7200, "firefox", None, net("1"), cell(1, 1, false));
        assert_eq!(h.periods(Filter::default()).len(), 1);
        assert!(h.services(Filter::default()).iter().all(|s| s.name != "YouTube"));
    }

    #[test]
    fn every_byte_is_counted_once_per_view() {
        let mut h = History::default();
        h.record(0, "firefox", Some("YouTube"), net("15169"), cell(1000, 10, true));
        h.record(1, "firefox", None, net("852"), cell(500, 5, false));
        h.record(2, "steam", Some("Steam"), net("32590"), cell(70, 30, false));
        let f = Filter::default();
        let by_service: u64 = h.services(f).iter().map(|s| s.bytes_in + s.bytes_out).sum();
        let by_network: u64 = h.networks(f).iter().map(|n| n.bytes_in + n.bytes_out).sum();
        let by_app: u64 = h.apps(f).iter().map(|(_, b)| b).sum();
        assert_eq!((by_service, by_network, by_app), (1615, 1615, 1615));
    }

    #[test]
    fn persists_and_deletes() {
        let path = std::env::temp_dir().join(format!("trinetra-history-test-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let t0 = 1_000_000;
        {
            let mut h = History::open(&path, t0).unwrap();
            h.set_retention_hours(6, t0);
            h.note_app("firefox", "Firefox", "C:\\Program Files\\Mozilla Firefox\\firefox.exe", false);
            h.record(t0, "firefox", Some("YouTube"), net("15169"), cell(1000, 10, true));
            h.record_total(t0, 1000, 10);
            h.flush(t0, true);
        }
        let mut h = History::open(&path, t0 + 10).unwrap();
        assert_eq!(h.retention_hours(), 6);
        assert_eq!(h.services(Filter::default())[0].name, "YouTube");
        assert_eq!(h.networks(Filter { service: Some("YouTube"), ..Filter::default() })[0].asn, "15169");
        assert!(h.app_meta().contains_key("firefox"));
        h.delete_all().unwrap();
        drop(h);
        let h = History::open(&path, t0 + 20).unwrap();
        assert!(h.services(Filter::default()).is_empty());
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn finished_buckets_are_bounded() {
        let mut h = History::default();
        for i in 0..(MAX_PAIRS as u64 + 50) {
            h.record(0, "app", Some(&format!("s{i}")), net(&i.to_string()), cell(i + 1, 0, false));
        }
        h.record(BUCKET_SECS, "app", None, net("x"), cell(1, 0, false)); // closes the first bucket
        let first = &h.buckets[0];
        assert!(first.app_service.len() <= MAX_PAIRS + 1);
        let total: u64 = first.app_service.values().map(|c| c.bytes_in).sum();
        assert_eq!(total, (1..=(MAX_PAIRS as u64 + 50)).sum::<u64>());
    }

    #[cfg(feature = "ai")]
    #[test]
    fn usage_bins_pairs_and_says_what_was_not_recorded() {
        let mut h = History::default();
        let net = |a: &str| NetworkKey { asn: a.into(), organisation: format!("Org {a}") };
        let cell = |i, o| Cell { bytes_in: i, bytes_out: o, observed: false };
        let t = 1_700_000_100;
        assert_eq!(t % BUCKET_SECS, 0);
        for (at, app, i) in [(t, "a", 10), (t + 300, "a", 5), (t + 300, "b", 7)] {
            h.record_total(at, i, 0);
            h.record(at, app, Some("Svc"), net("1"), cell(i, 1));
        }
        let b = [to_i64(t), to_i64(t) + 600, to_i64(t) + 1200];
        let u = h.usage(Pair::AppNetwork, &b);
        let rows: Vec<_> = u.cells.iter().map(|c| (c.bin, c.a.as_str(), c.b.as_str(), c.bytes_in, c.bytes_out)).collect();
        assert_eq!(rows, [(0, "a", "1", 15, 2), (0, "b", "1", 7, 1)]);
        assert_eq!(u.covered, [1.0, 0.0]);
        assert_eq!(h.usage(Pair::AppService, &b).cells[0].b, "Svc");
        assert_eq!(h.usage(Pair::ServiceNetwork, &b).cells.len(), 1);
        assert!(h.usage(Pair::AppService, &[0, 10]).cells.is_empty());
    }

    #[cfg(feature = "ai")]
    #[test]
    fn daily_totals_outlive_the_detail_and_count_every_byte_once() {
        const DAY: u64 = 86_400;
        let path = std::env::temp_dir().join(format!("trinetra-daily-test-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        // local midnight, so the test holds in any time zone (no clock change in this week of January)
        let t0 = {
            let db = Connection::open_in_memory().unwrap();
            let q = "SELECT CAST(strftime('%s', 1768300000, 'unixepoch', 'localtime', 'start of day', 'utc') AS INTEGER)";
            to_u64(db.query_row(q, [], |r| r.get(0)).unwrap())
        };
        let bounds: Vec<i64> = (0..=5).map(|d| to_i64(t0 + d * DAY)).collect();
        let sums = |h: &History, pair| {
            let u = h.usage(pair, &bounds);
            let mut v = vec![0u64; 5];
            u.cells.iter().for_each(|c| v[c.bin] += c.bytes_in + c.bytes_out);
            v
        };
        {
            let mut h = History::open(&path, t0).unwrap();
            for (d, bytes) in [(0, 100), (1, 20)] {
                for k in 0..4 {
                    let at = t0 + d * DAY + 3600 * 5 + k * BUCKET_SECS;
                    h.record_total(at, bytes, 1);
                    h.record(at, "firefox", Some("YouTube"), net("15169"), cell(bytes, 1, true));
                }
            }
            h.flush(t0 + DAY + 3600 * 6, true);
        }
        // closed for two days: the last period was never finished, and the detail has expired
        let mut h = History::open(&path, t0 + 4 * DAY + 60).unwrap();
        assert!(h.apps(Filter::default()).is_empty());
        for pair in [Pair::AppService, Pair::AppNetwork, Pair::ServiceNetwork] {
            assert_eq!(sums(&h, pair), [404, 84, 0, 0, 0]);
        }
        // the open period counts as well, and opening again adds nothing twice
        h.record_total(t0 + 4 * DAY + 70, 7, 0);
        h.record(t0 + 4 * DAY + 70, "curl", None, net("1"), cell(7, 0, false));
        assert_eq!(sums(&h, Pair::AppService), [404, 84, 0, 0, 7]);
        h.flush(t0 + 4 * DAY + 80, true);
        drop(h);
        let mut h = History::open(&path, t0 + 4 * DAY + 90).unwrap();
        assert_eq!(sums(&h, Pair::AppNetwork), [404, 84, 0, 0, 7]);
        let u = h.usage(Pair::AppService, &bounds);
        assert!(u.covered[0] > 0.0 && u.covered[2] == 0.0, "a day without Trinetra is not a day without traffic");
        assert_eq!(u.oldest, Some(t0));
        // hours of an old day are not made up from its daily total
        let hours: Vec<i64> = (0..=24).map(|x| to_i64(t0 + x * 3600)).collect();
        assert!(h.usage(Pair::AppService, &hours).cells.is_empty());
        // many small pairs are bounded once the day is over, without losing bytes
        let t = t0 + 4 * DAY;
        for b in 1..4u64 {
            for i in 0..300u64 {
                h.record(t + b * BUCKET_SECS, "app", Some(&format!("s{b}-{i}")), net("1"), cell(i + 1, 0, false));
            }
        }
        let before: u64 = sums(&h, Pair::AppService)[4];
        h.record(t + DAY + 10, "app", None, net("1"), cell(1, 0, false));
        h.record(t + DAY + 10 + BUCKET_SECS, "app", None, net("1"), cell(1, 0, false));
        assert_eq!(sums(&h, Pair::AppService)[4], before);
        let n: i64 = h.db.as_ref().unwrap().query_row("SELECT COUNT(*) FROM daily WHERE day = ?1 AND kind = 'as'", [to_i64(t)], |r| r.get(0)).unwrap();
        assert!(n <= daily::MAX_PAIRS + 2, "{n}");
        // past the limit they go; deleting history deletes them
        h.record(t + (90 + 2) * DAY, "app", None, net("1"), cell(1, 0, false));
        h.record(t + (90 + 2) * DAY + BUCKET_SECS, "app", None, net("1"), cell(1, 0, false));
        assert_eq!(sums(&h, Pair::AppService), [0; 5]);
        h.delete_all().unwrap();
        let left: i64 = h.db.as_ref().unwrap().query_row("SELECT COUNT(*) FROM daily", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    // --- stabilization rc.4: clock corrections, idempotent saves, reliable deletion ---

    fn tmp_db(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("trinetra-{name}-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn stored_total(path: &std::path::Path) -> (u64, u64) {
        let db = Connection::open(path).unwrap();
        db.query_row("SELECT COALESCE(SUM(bytes_in),0), COALESCE(SUM(bytes_out),0) FROM totals", [], |r| Ok((to_u64(r.get(0)?), to_u64(r.get(1)?))))
            .unwrap()
    }

    #[test]
    fn a_clock_set_back_across_a_bucket_boundary_keeps_the_earlier_bucket() {
        let path = tmp_db("rollback");
        let t0 = 1_800_000_000 - 1_800_000_000 % BUCKET_SECS;
        {
            let mut h = History::open(&path, t0).unwrap();
            h.record_total(t0 + 10, 100, 1);
            h.record(t0 + 10, "a", Some("S"), net("1"), cell(100, 1, true));
            h.record_total(t0 + BUCKET_SECS + 10, 200, 2); // next bucket: the first one closes
            h.record(t0 + BUCKET_SECS + 10, "a", Some("S"), net("1"), cell(200, 2, true));
            h.flush(t0 + BUCKET_SECS + 20, true);
            // the clock is corrected back into the first bucket
            h.record_total(t0 + 20, 40, 4);
            h.record(t0 + 20, "a", Some("S"), net("1"), cell(40, 4, true));
            h.flush(t0 + 30, true);
            assert!(h.error().is_none());
        }
        assert_eq!(stored_total(&path), (340, 7), "nothing lost, nothing counted twice");
        let h = History::open(&path, t0 + 40).unwrap();
        let apps = h.apps(Filter::default());
        assert_eq!(apps, vec![("a".to_string(), 347)]);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn repeated_saves_and_restarts_in_one_bucket_count_every_byte_once() {
        let path = tmp_db("idempotent");
        let t0 = 1_800_000_000 - 1_800_000_000 % BUCKET_SECS;
        for k in 0..3u64 {
            let mut h = History::open(&path, t0 + k * 10).unwrap();
            h.record_total(t0 + k * 10 + 1, 10, 1);
            for _ in 0..5 {
                h.flush(t0 + k * 10 + 2, true);
            }
        }
        assert_eq!(stored_total(&path), (30, 3));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn deleting_history_reports_a_database_failure_and_keeps_nothing_half_deleted() {
        let path = tmp_db("delete-locked");
        let t0 = 1_800_000_000;
        let mut h = History::open(&path, t0).unwrap();
        h.record_total(t0, 10, 1);
        h.record(t0, "a", Some("S"), net("1"), cell(10, 1, true));
        h.flush(t0, true);
        // another connection holds the database: the deletion can't be written
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        h.db.as_ref().unwrap().busy_timeout(std::time::Duration::from_millis(50)).unwrap();
        assert!(h.delete_all().is_err(), "a failed deletion is never reported as done");
        assert!(!h.apps(Filter::default()).is_empty(), "memory still matches the disk");
        other.execute_batch("ROLLBACK").unwrap();
        drop(other);
        h.delete_all().unwrap();
        // a save after deletion must not bring the deleted bucket back
        h.flush(t0 + 1, true);
        drop(h);
        let h = History::open(&path, t0 + 2).unwrap();
        assert!(h.apps(Filter::default()).is_empty());
        assert_eq!(stored_total(&path), (0, 0));
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(feature = "ai")]
    fn deleted_daily_totals_do_not_come_back() {
        let path = tmp_db("delete-daily");
        let (closed, total) = rc3_database(&path);
        let mut h = History::open(&path, closed + 60).unwrap();
        assert_eq!(bytes_seen(&h), total);
        h.delete_all().unwrap();
        assert_eq!(bytes_seen(&h), 0);
        // nothing is rolled in again from what was deleted: not by a save, not by a restart
        h.flush(closed + 3 * BUCKET_SECS, true);
        drop(h);
        let h = History::open(&path, closed + 20 * 86_400).unwrap();
        assert_eq!(bytes_seen(&h), 0);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_failed_save_is_reported_and_retried() {
        let path = tmp_db("save-locked");
        let t0 = 1_800_000_000;
        let mut h = History::open(&path, t0).unwrap();
        h.db.as_ref().unwrap().busy_timeout(std::time::Duration::from_millis(50)).unwrap();
        h.record_total(t0, 10, 1);
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        h.flush(t0, true);
        assert!(h.error().is_some());
        other.execute_batch("ROLLBACK").unwrap();
        drop(other);
        h.flush(t0 + 1, true);
        assert!(h.error().is_none());
        drop(h);
        assert_eq!(stored_total(&path), (10, 1));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(feature = "ai")]
    fn daily_totals_survive_a_clock_set_back_and_forward() {
        let path = tmp_db("daily-rollback");
        let t0 = 1_800_000_000 - 1_800_000_000 % 86_400;
        let bounds = [to_i64(t0) - 86_400 * 2, to_i64(t0) + 86_400 * 3];
        {
            let mut h = History::open(&path, t0).unwrap();
            h.record(t0 + 3600, "a", None, net("1"), cell(100, 0, false));
            // the clock jumps a day ahead, then is corrected
            h.record(t0 + 86_400 + 3600, "a", None, net("1"), cell(10, 0, false));
            h.record(t0 + 3900, "a", None, net("1"), cell(1, 0, false));
            h.record(t0 + 7200, "a", None, net("1"), cell(2, 0, false));
            h.record(t0 + 86_400 * 2, "a", None, net("1"), cell(3, 0, false));
            h.flush(t0 + 86_400 * 2, true);
        }
        // after the detail expired, only daily totals remain: every byte once
        let h = History::open(&path, t0 + 86_400 * 2 + 4 * 86_400).unwrap();
        let sum: u64 = h.usage(Pair::AppService, &bounds).cells.iter().map(|c| c.bytes_in).sum();
        let h2 = History::open(&path, t0 + 86_400 * 2 + 10).unwrap();
        let sum2: u64 = h2.usage(Pair::AppService, &bounds).cells.iter().map(|c| c.bytes_in).sum();
        assert_eq!(sum2, 116, "while the detail is kept");
        assert_eq!(sum, 116, "from the daily totals alone");
        drop((h, h2));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(feature = "ai")]
    fn a_database_from_rc3_is_taken_over_without_counting_twice() {
        let path = tmp_db("rc3-compat");
        let t0 = 1_800_000_000 - 1_800_000_000 % 86_400;
        let bounds = [to_i64(t0) - 86_400, to_i64(t0) + 86_400 * 2];
        {
            let mut h = History::open(&path, t0).unwrap();
            for k in 0..5 {
                h.record(t0 + 3600 + k * BUCKET_SECS, "a", None, net("1"), cell(10, 0, false));
            }
            h.flush(t0 + 3600 + 5 * BUCKET_SECS, true);
        }
        // what rc.3 leaves: daily rows and the single marker, no set of counted buckets
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("DROP TABLE daily_rolled; DELETE FROM meta WHERE key = 'daily_rolled_v1';").unwrap();
        }
        let sum = |h: &History| -> u64 { h.usage(Pair::AppService, &bounds).cells.iter().map(|c| c.bytes_in).sum() };
        let mut h = History::open(&path, t0 + 3600 + 5 * BUCKET_SECS + 5).unwrap();
        assert_eq!(sum(&h), 50);
        h.record(t0 + 3600 + 7 * BUCKET_SECS, "a", None, net("1"), cell(1, 0, false));
        h.flush(t0 + 3600 + 7 * BUCKET_SECS, true);
        drop(h);
        let h = History::open(&path, t0 + 86_400 + 7200).unwrap();
        assert_eq!(sum(&h), 51);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    /// The daily rows and the 5-minute rows, exactly as stored.
    #[cfg(feature = "ai")]
    fn stored_rows(path: &std::path::Path) -> (Vec<(i64, String, String, String, i64, i64)>, Vec<(i64, i64, i64)>, Vec<(i64, i64)>) {
        let db = Connection::open(path).unwrap();
        let daily = db
            .prepare("SELECT day, kind, a, b, bytes_in, bytes_out FROM daily ORDER BY 1, 2, 3, 4")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let totals = db
            .prepare("SELECT start, bytes_in, bytes_out FROM totals ORDER BY 1")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let days = db
            .prepare("SELECT day, periods FROM daily_days ORDER BY 1")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        (daily, totals, days)
    }

    /// An rc.3 database: three days of use, the older days' detail already expired (only their
    /// daily totals remain), the newest day's last buckets not counted into them yet. Returns
    /// the time it was last open and the bytes it holds in all.
    #[cfg(feature = "ai")]
    fn rc3_database(path: &std::path::Path) -> (u64, u64) {
        let t0 = 1_800_000_000 - 1_800_000_000 % 86_400;
        let mut total = 0;
        let mut h = History::open(path, t0).unwrap();
        for day in 0..3u64 {
            for k in 0..6u64 {
                let bytes = 1 + day * 100 + k;
                h.record(t0 + day * 86_400 + 3600 + k * BUCKET_SECS, "a", None, net("1"), cell(bytes, 0, false));
                total += bytes;
            }
            h.flush(t0 + day * 86_400 + 3600 + 6 * BUCKET_SECS, true);
        }
        // the last few buckets are recorded but not yet counted into the daily totals
        let last = t0 + 2 * 86_400 + 3600 + 3 * BUCKET_SECS;
        drop(h);
        let db = Connection::open(path).unwrap();
        // rc.3's marker: counted through the bucket before `last`; what this build counted after
        // it comes back out of the daily rows
        let through = to_i64(last - last % BUCKET_SECS - BUCKET_SECS);
        let after = "start > ?1 AND start IN (SELECT start FROM daily_rolled)";
        let counted: i64 =
            db.query_row(&format!("SELECT COALESCE(SUM(bytes_in), 0) FROM cells WHERE kind = 'as' AND {after}"), [through], |r| r.get(0)).unwrap();
        let periods: i64 = db.query_row(&format!("SELECT COUNT(*) FROM totals WHERE {after}"), [through], |r| r.get(0)).unwrap();
        db.execute("UPDATE daily SET bytes_in = bytes_in - ?1 WHERE day = (SELECT MAX(day) FROM daily)", [counted]).unwrap();
        db.execute("UPDATE daily_days SET periods = periods - ?1 WHERE day = (SELECT MAX(day) FROM daily_days)", [periods]).unwrap();
        db.execute("UPDATE meta SET value = ?1 WHERE key = 'daily_through'", [through.to_string()]).unwrap();
        db.execute_batch("DROP TABLE daily_rolled; DELETE FROM meta WHERE key IN ('daily_rolled_v1', 'daily_rolled_through');").unwrap();
        (t0 + 2 * 86_400 + 3600 + 6 * BUCKET_SECS, total)
    }

    #[cfg(feature = "ai")]
    fn bytes_seen(h: &History) -> u64 {
        let t0 = 1_800_000_000 - 1_800_000_000 % 86_400;
        let bounds = [to_i64(t0) - 86_400, to_i64(t0) + 86_400 * 30];
        h.usage(Pair::AppService, &bounds).cells.iter().map(|c| c.bytes_in).sum()
    }

    #[test]
    #[cfg(feature = "ai")]
    fn the_rc3_migration_keeps_every_stored_byte_and_counts_each_once() {
        let path = tmp_db("rc3-migration");
        let (closed, total) = rc3_database(&path);
        let (daily_before, totals_before, _) = stored_rows(&path);
        let h = History::open(&path, closed + 60).unwrap();
        assert_eq!(bytes_seen(&h), total, "while some detail is kept");
        drop(h);
        let (daily_after, totals_after, _) = stored_rows(&path);
        // no stored 5-minute row changed; the daily rows only gained what rc.3 had not counted yet
        assert_eq!(totals_before, totals_after);
        assert_eq!(daily_before.len(), daily_after.len());
        for (b, a) in daily_before.iter().zip(&daily_after) {
            assert_eq!((&b.0, &b.1, &b.2, &b.3), (&a.0, &a.1, &a.2, &a.3));
            assert!(a.4 >= b.4, "a daily row lost bytes: {b:?} -> {a:?}");
        }
        // weeks later the detail is gone: the daily totals alone hold every byte, once
        let h = History::open(&path, closed + 20 * 86_400).unwrap();
        assert_eq!(bytes_seen(&h), total, "from the daily totals alone");
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(feature = "ai")]
    fn an_interrupted_rc3_migration_is_simply_done_again() {
        // cut short after the new table was created, before anything was committed
        let path = tmp_db("rc3-interrupted");
        let (closed, total) = rc3_database(&path);
        Connection::open(&path).unwrap().execute_batch("CREATE TABLE daily_rolled (start INTEGER PRIMARY KEY) WITHOUT ROWID;").unwrap();
        let h = History::open(&path, closed + 60).unwrap();
        assert_eq!(bytes_seen(&h), total);
        drop(h);
        let h = History::open(&path, closed + 20 * 86_400).unwrap();
        assert_eq!(bytes_seen(&h), total);
        drop(h);
        let _ = std::fs::remove_file(&path);

        // the migration can't run at start (another program holds the database's write lock):
        // the history still opens, and the first save migrates, in the same transaction, instead
        // of counting rc.3's buckets a second time
        let path = tmp_db("rc3-busy-open");
        let (closed, total) = rc3_database(&path);
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let mut h = History::open(&path, closed + 60).unwrap();
        h.db.as_ref().unwrap().busy_timeout(std::time::Duration::from_millis(50)).unwrap();
        assert!(daily::counted(h.db.as_ref().unwrap()).len() > 3, "rc.3's marker is honoured before the migration");
        assert_eq!(bytes_seen(&h), total);
        other.execute_batch("ROLLBACK;").unwrap();
        drop(other);
        h.record(closed + 2 * BUCKET_SECS, "a", None, net("1"), cell(7, 0, false));
        h.flush(closed + 3 * BUCKET_SECS, true);
        assert_eq!(h.error(), None);
        assert_eq!(bytes_seen(&h), total + 7);
        drop(h);
        let h = History::open(&path, closed + 20 * 86_400).unwrap();
        assert_eq!(bytes_seen(&h), total + 7);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(feature = "ai")]
    fn repeating_the_migration_changes_nothing() {
        let path = tmp_db("rc3-repeated");
        let (closed, total) = rc3_database(&path);
        let mut rows = None;
        for k in 0..4 {
            let h = History::open(&path, closed + 60 + k).unwrap();
            assert_eq!(bytes_seen(&h), total, "open {k}");
            drop(h);
            let now = stored_rows(&path);
            if let Some(before) = &rows {
                assert_eq!(before, &now, "open {k} changed the stored rows");
            }
            rows = Some(now);
            // and as if the migration's flag were lost: it runs again over counted buckets
            Connection::open(&path).unwrap().execute("DELETE FROM meta WHERE key = 'daily_rolled_v1'", []).unwrap();
        }
        let h = History::open(&path, closed + 20 * 86_400).unwrap();
        assert_eq!(bytes_seen(&h), total);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[cfg(feature = "ai")]
    fn an_older_build_run_in_between_is_not_counted_twice() {
        let path = tmp_db("downgrade");
        let (closed, total) = rc3_database(&path);
        drop(History::open(&path, closed + 60).unwrap());
        // rc.3 opens it again, records a bucket and counts it by its marker alone: built here
        // with this build, then the entries rc.3 doesn't write are taken back out
        let later = closed + 2 * BUCKET_SECS;
        let ours = {
            let db = Connection::open(&path).unwrap();
            db.query_row("SELECT value FROM meta WHERE key = 'daily_rolled_through'", [], |r| r.get::<_, String>(0)).unwrap()
        };
        let mut h = History::open(&path, later).unwrap();
        h.record(later + 10, "a", None, net("1"), cell(9, 0, false));
        h.record(later + BUCKET_SECS + 10, "a", None, net("1"), cell(1, 0, false));
        h.flush(later + BUCKET_SECS + 20, true);
        drop(h);
        {
            let db = Connection::open(&path).unwrap();
            let gone = db.execute("DELETE FROM daily_rolled WHERE start = ?1", [to_i64(later)]).unwrap();
            assert_eq!(gone, 1, "the bucket rc.3 counts was counted");
            db.execute("UPDATE meta SET value = ?1 WHERE key = 'daily_rolled_through'", [ours]).unwrap();
        }
        let h = History::open(&path, later + 3 * BUCKET_SECS).unwrap();
        assert!(daily::counted(h.db.as_ref().unwrap()).contains(&to_i64(later)));
        assert_eq!(bytes_seen(&h), total + 10);
        drop(h);
        let h = History::open(&path, closed + 20 * 86_400).unwrap();
        assert_eq!(bytes_seen(&h), total + 10);
        drop(h);
        let _ = std::fs::remove_file(&path);
    }
}
