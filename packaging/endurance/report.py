"""Judges an endurance run: python report.py <folder of sample.ps1> <the app's data folder>

Opens the app's databases read-only. Prints one line per check: PASS, FAIL or CHECK (a person decides).
"""
import csv, pathlib, sqlite3, sys, time

run, data = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
rows = [[float(x) for x in r] for r in list(csv.reader(open(run / "app.csv")))[1:]]
if len(rows) < 3:
    sys.exit("fewer than three samples: nothing to judge")
t0, t1 = rows[0][0], rows[-1][0]
bad = 0


def say(state, name, text):
    global bad
    bad += state == "FAIL"
    print(f"{state:5} {name}: {text}")


def db(name):
    c = sqlite3.connect(f"file:{(data / name).as_posix()}?mode=ro", uri=True, timeout=5)
    c.execute("pragma query_only=1")
    return c


hours = (t1 - t0) / 3600
ended = (run / "ended.txt").exists()
say("FAIL" if ended else "PASS" if hours >= 47.9 else "CHECK", "Ran without ending", f"{hours:.1f} h{', the app ended early' if ended else ''}")

# spans in which the sampler itself did not run: the computer was suspended
asleep = [(a[0], b[0]) for a, b in zip(rows, rows[1:]) if b[0] - a[0] > 300]
off = sum(b - a for a, b in asleep)
print(f"      suspended or not sampled: {off / 3600:.1f} h in {len(asleep)} spans")

# processes can come and go (window opened, closed): only rises of the total count as use
cpu = sum(max(0, b[2] - a[2]) for a, b in zip(rows, rows[1:]) if b[1] == a[1])
span = sum(b[0] - a[0] for a, b in zip(rows, rows[1:]) if b[1] == a[1] and b[0] - a[0] <= 300)
share = 100 * cpu / span if span else float("nan")
say("PASS" if share < 1 else "CHECK", "Processor", f"{share:.2f} % of one core on average (target under 1 % in the tray; more while the window is open)")


def slope(col):
    """per day, least squares, after a two-hour warm-up"""
    p = [(r[0] / 86400, r[col]) for r in rows if r[0] - t0 > 7200] or [(r[0] / 86400, r[col]) for r in rows]
    mx, my = sum(x for x, _ in p) / len(p), sum(y for _, y in p) / len(p)
    d = sum((x - mx) ** 2 for x, _ in p)
    return sum((x - mx) * (y - my) for x, y in p) / d if d else 0.0


for col, name, unit, limit in ((4, "Memory of the engine", "MB", 10), (5, "Handles", "", 200), (6, "Threads", "", 5)):
    s = slope(col)
    say("PASS" if s < limit else "CHECK", name, f"{rows[0][col]:.0f} -> {rows[-1][col]:.0f} {unit}, trend {s:+.1f} a day (limit +{limit})")

# traffic: the adapters' own counters against what was stored, in whole 5-minute steps inside the run
lo, hi = (int(t0) // 300 + 1) * 300, int(t1) // 300 * 300
adapters = {}
for u, luid, rx, tx in list(csv.reader(open(run / "adapters.csv")))[1:]:
    adapters.setdefault("luid:" + luid, []).append((int(u), int(rx), int(tx)))
acc = db("accounting.sqlite")
for luid, s in adapters.items():
    s = [x for x in s if lo - 60 <= x[0] <= hi + 60]
    if len(s) < 2 or acc.execute("select 1 from series where id = ?", (luid,)).fetchone() is None:
        continue
    seen = [sum(max(0, b[i] - a[i]) for a, b in zip(s, s[1:])) for i in (1, 2)]
    kept = [acc.execute("select coalesce(sum(value), 0) from rollup where tier = 0 and series = ? and metric in (?, ?) and start >= ? and start < ?", (luid, m, "rec_" + m, lo, hi)).fetchone()[0] for m in ("rx", "tx")]
    if sum(seen) < 1_000_000:
        continue
    d = 100 * (sum(kept) - sum(seen)) / sum(seen)
    # sampled within a minute of the ends, so a short run can't be exact
    say("PASS" if abs(d) < 0.5 else "CHECK", f"Traffic of {luid}", f"stored {sum(kept):,} of {sum(seen):,} bytes ({d:+.3f} %)")
gaps = [(a, b, c) for a, b, c in acc.execute("select distinct start, end, cause from gaps where end > ? and start < ? order by start", (t0, t1))]
unexplained = [g for g in gaps if not any(a - 120 <= g[0] and g[1] <= b + 120 for a, b in asleep)]
say("PASS" if not unexplained else "CHECK", "Gaps in the accounting", f"{len(gaps)}, of which {len(unexplained)} not explained by a suspend" + "".join(f"\n        {time.ctime(a)}: {b - a} s, {c}" for a, b, c in unexplained[:10]))

obs = db("observatory.sqlite")
# span 60 are minutes; t is the Unix second the minute starts
kept = obs.execute("select count(*) from sys_use where span = 60 and t >= ? and t < ?", (t0, t1)).fetchone()[0]
want = max(1, (t1 - t0 - off) / 60)
say("PASS" if kept / want > 0.99 else "CHECK", "Minutes of system history", f"{kept} of about {want:.0f}")

log = [l for l in (data / "lifecycle.log").read_text(errors="replace").splitlines() if l[:10].isdigit() and int(l[:10]) >= t0]
wrong = [l for l in log if "UNCLEAN" in l or "panic" in l.lower()]
say("FAIL" if wrong else "PASS", "Crashes and panics", f"{len(wrong)}" + "".join("\n        " + l for l in wrong[:5]))
for name in ("accounting.sqlite", "observatory.sqlite", "ai.sqlite", "history.sqlite"):
    if (data / name).exists():
        ok = db(name).execute("pragma quick_check").fetchone()[0]
        say("PASS" if ok == "ok" else "FAIL", f"Database {name}", f"{ok}, {(data / name).stat().st_size / 1e6:.1f} MB")

found = db("observatory.sqlite").execute("select t, kind, title, what from insight where t >= ? order by t", (t0 * 1000,)).fetchall() if obs.execute("select 1 from sqlite_master where name = 'insight'").fetchone() else []
say("CHECK", "Insights", f"{len(found)} found; judge each: true, and worth telling?" + "".join(f"\n        {time.ctime(t / (1000 if t > 1e11 else 1))} [{k}] {a}: {b}" for t, k, a, b in found[:40]))
print("\nRESULT:", "FAILED" if bad else "no failure; read the CHECK lines")
sys.exit(1 if bad else 0)
