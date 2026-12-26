# Stabilization for v0.5.0-rc.4

Branch `stabilization/v0.5.0-rc.4`, created from `ddcab08`. That commit is two documentation commits after tag
`v0.5.0-rc.3` (`9ab994c`), so the starting point has exactly rc.3's code. Pushed to GitHub on December 24 with the
owner's approval, for CI. Not merged, not tagged, not released. `experimental/ai-observability` is unchanged.

The independent review was run against `main` at `84edf20`. Main and this branch share the code up to `d7e76e8`, and
main's two extra commits only rename GitHub references. Each finding below was checked against this branch's own
code, and no patch was copied from main.

The scope is privacy, data integrity, accounting correctness, resource management and reliability. Feature work,
Bindu changes and Phase 0 are suspended.

## Reported findings

| # | Finding | Applies here? | Root cause on this branch | Correction | Regression tests | Commit |
|---|---|---|---|---|---|---|
| 1 | Accounting worker resilience | Yes: `engine.rs` is the same file as at `d7e76e8` | `cur.boot.clamp(p.at, cur.at)` **panics** after a reboot when the stored sample is dated in the future, and the panic ended the worker thread. There was no panic boundary or heartbeat, and `running` stayed true. A successful sample cleared a save error. A restart after the clock was set back placed bytes in the future. Suspend (wall clock ahead of the monotonic clock) was counted as "measured" | Bounds that can't panic. Rollback across a restart lands at the present. Wall clock running ahead is recorded as recovered. Spans are capped at 31 days and the arithmetic saturates. Each worker iteration is wrapped in `catch_unwind`, with backoff. Opening the store is retried. Errors are kept per stage. Health comes from a heartbeat, so a stall shows as stopped | `engine::tests` +4 (all 4 failed before; one panicked), `worker_tests` +3 | `4663d06` |
| 2 | Historical bandwidth integrity | Yes | When the clock was set back, a new in-memory bucket replaced the stored row with the same start (`DELETE` + `INSERT OR REPLACE`), and that bucket's bytes were lost. The daily totals used a single "counted up to" marker, which skips buckets created out of order. Save errors were ignored | Buckets stay in time order. Sealed periods are never rewritten: late bytes go to the open bucket. Every changed bucket is saved in one transaction, which is idempotent because a bucket in memory holds all of its stored rows. A failed save stays dirty, is retried and is shown. A set of counted buckets replaces the marker. rc.3 databases are migrated in place | `history::tests` +6. Before the fix the rollback test lost 100 of 340 bytes and the daily test lost 3 of 116. Repeated saves and restarts are idempotent. The rc.3 database migration counts nothing twice. Migration hardening, see below: +4 | `8cf0527`, `39da219` |
| 3 | Capture privacy | Yes | `Bpf::compile(..).ok()` turned "can't compile for this link type" into "no filter", so frames went **unfiltered** into the ring and into full-packet recordings | Admission fails closed: such frames are discarded and counted, a running recording is stopped, and the Lab shows an actionable error. The compile result is cached per link type. Filter and mode are not kept across a restart, and the Lab starts in Everyday mode, so a restart can't resume an unfiltered capture | `packets::tests::a_filter_that_cannot_be_applied…` | `ed67313` |
| 4 | Reliable history deletion | Yes | `delete_all` ignored errors and cleared memory first. `VACUUM` was in the same batch as the deletes | The deletion runs on disk in one transaction (5-minute detail, apps, daily totals, counted set) before memory is cleared. The error reaches the UI, and Settings now shows it. A failed `VACUUM` doesn't count as a failed deletion. A save after deletion can't bring rows back | `deleting_history_reports_a_database_failure…` (with an exclusive lock held), `a_failed_save_is_reported_and_retried`, `deleted_daily_totals_do_not_come_back` | `8cf0527`, `bfd4358` |
| 5 | Linux attribution of long-lived connections | Yes | eBPF reports connects only, so the table's 30-second window dropped a connection's owner 30 seconds after it connected | A table fed only by connect events keeps an open TCP flow until it closes or another process connects on the same tuple (PID reuse or a missed close), from that connect on | `a_long_lived_connection…`, `a_reused_tuple…` | `5c0505a` |
| 6 | Connection lifecycle vs accumulated usage | Yes | `ProgramLookup::reconcile` and `update` recomputed an owner's totals from the **live** connections, so expiring connections erased app and unattributed session totals | Only the moved connection's data is transferred (`DataInfo::subtract`, `move_data`) | `moving_a_connection_keeps_what_expired_connections_carried` | `1c98395` |
| 7 | Coverage with inactive adapters | Yes | Measured seconds were divided by the number of physical interfaces ever seen, so an unplugged Ethernet port halved Wi-Fi's coverage | Coverage is that of the best-covered interface, as the code's own comment intended | `an_idle_adapter_used_before_does_not_lower_coverage` | `28f199d` |
| 8 | Address privacy in measurements | Yes | The `measure` command called `intel::measure` without the guard that `atlas_trace` applies | `intel::measure` refuses private and special-purpose addresses itself, including IPv4-mapped IPv6, so no caller can skip the check. Prefixes are refused when they overlap a special range anywhere: before, only their first and last address were checked, so `8.0.0.0/4` and `172.0.0.0/8` were allowed | `measurements_refuse_private_and_special_addresses`, `prefixes_asns_and_domains` (+17 prefixes), `the_special_prefixes_match_the_address_rules` | `053ffb9`, `a52b706` |
| 9 | Flow-table memory | Yes | The table was purged only once it held more than 50,000 entries, and live entries could take it past that | A purge every 60 seconds, a hard cap of 50,000 entries (the least recently seen go first), and 24-hour retention for connect-only open flows | `the_table_stays_bounded_under_sustained_activity` (70,000 flows) | `5c0505a` |
| 10 | Malformed packet decoding | Partly: no panic was found | Debug builds check for overflow and release builds don't, and the decoder thread had no panic boundary | A per-frame panic boundary: a frame the decoder can't handle is dropped and counted as malformed, in both builds | `malformed_frames_never_panic_the_decoder` (60,000 deterministic truncated, mutated and random frames, 9 link types, with debug overflow checks on) | `38cee91` |

## Additional engineering corrections

| Item | Correction | Commit |
|---|---|---|
| The Linux attribution label said ETW | The label names the running collector (eBPF, ETW or generic) | `7ce9c7b` |
| Traceroute had no time limit | Runs through `tools::run_bounded`: no shell, no console window, a 100-second deadline, 64 KiB of output | `053ffb9` |
| Measurement commands and the privacy policy | Policy enforced in the core for both entry points (finding 8) | `053ffb9` |
| Minimum supported Rust version | `rust-version = "1.98"` in the workspace and desktop crate, with a CI check on Linux and the build docs updated. The lower bound comes from `Option::map_or_default`, which became stable in 1.98.0; 1.95.0 fails with 7 errors. The workspace compiles with `cargo +1.98.0 check` | `918f453` |
| Endurance tests | Simulated 90-day accounting and 86-day history runs, plus an ignored real-time run that logs CPU, memory, worker health, errors, database size and reconciliation | `5ee076e`, `1f02e66` |
| PCAP export test failed on Windows | The test expected `HOME + "/" + name`; the code joins with the platform separator (`\` on Windows), which is correct. The expected value is now built the same way; every assertion is unchanged | `d5ddd00` |
| CI didn't run for this branch | `ai-experimental.yml` also runs on `stabilization/**`, and runs the shipped build's tests on Linux and macOS | `113b3f5` |
| Two lints new in Rust 1.101 (CI's stable) | Equivalent rewrites in `report/get_report_entries.rs` and `ai/gpu.rs` | `475a1a4` |
| Packet Lab recording lost its end on exit | Found on `feature/native-self-update` (`7f7fa06`), cherry-picked alone. Leaving the app never closed a full-packet recording, so up to 256 KB of buffered packets (about a second) and frames still queued for the decoder were lost; errors from the last write were ignored. Every graceful end (stop, quit, restart, sign-out) now waits up to 2 s for the queue, writes the buffer, cuts off a half-written packet, syncs and closes. A failure is shown and retried, with the packets kept in memory. A recording started in the same second as the previous one no longer fails on the file name | `be76a2a` (`packets::tests`: +4, including the whole capture thread to queue to file path) |
| Resource history never pruned in release builds | Found on `feature/native-self-update` (`c16f277`, `4246643` after that branch's rebase; same patch), cherry-picked alone. The first "an hour has passed" check subtracted `i64::MIN`: release builds (no overflow checks) wrapped to a negative number, so `sys_minute` and `hw_minute` in `ai.sqlite` grew without the documented 14-day limit; debug builds panicked and ended the resource thread. Now pruned at start, then hourly. Reviewed: it deletes only those two tables, by minute, against `HISTORY_DAYS` (14, not user-configurable); bandwidth accounting and history are separate files. After the clock is set back, pruning pauses until an hour past the last one; a clock set forward prunes against the later time (as before) | `ffd2aa1`, test `daa66d5` (isolated database file: only expired resource rows go, other tables and a bandwidth database untouched; clock set back) |
| False "recording stopped responding" after a wake | The heartbeat is judged on a monotonic clock that keeps running in Windows sleep, so for up to 15 s after a wake the status suggested a restart. A too-old beat is now reported only when it stays unchanged 30 s after it is first seen; a worker that really stopped is still reported, at most 30 s later | `7ed70ca` (`worker_tests`: wake, second wake, silent worker after a wake, stall then recovery) |
| A clock jumping forward deleted resource history | Pruning cut 14 days before the wall clock, so a clock set a year ahead deleted every resource and network-health minute. The first cut of a run is limited by the newest stored minute, later cuts by the monotonic time since then; a clock set back only cuts less. Rows are kept at most about twice the retention after a long time off, never deleted early | `03232a5` (`a_clock_jumping_forward_does_not_delete_history_early`) |
| Endurance harness judged a wake as a stall | The period is active time (suspension measured at every 15 s step and added, up to three times the period); after a wake the worker has 45 s to resume before its health is judged; too little active time fails the run | `4ae0675` |

## rc.3 database migration

The daily totals' single "counted up to" marker (rc.3) becomes a set of counted buckets. Verified with an rc.3
database (same schema as `9ab994c`) of three days, the older days' detail expired and the last buckets not yet counted:

| Check | Result | Test |
|---|---|---|
| Historical data preserved | No 5-minute row changes; no daily row loses bytes; every byte is shown once while the detail is kept and once from the daily totals alone after it expired | `the_rc3_migration_keeps_every_stored_byte_and_counts_each_once` |
| Interrupted migration | The migration commits in one transaction with the first roll, so a crash leaves the rc.3 state; a half-created table is harmless | `an_interrupted_rc3_migration_is_simply_done_again` |
| Migration that can't run at start | **Was a defect, fixed in `39da219`:** with the database busy at start, the first save counted rc.3's buckets again. Every roll now migrates first, and rc.3's marker is honoured until then | same test, busy part (fails without the fix) |
| Repeated migration | Four opens, and the migration run again with its flag removed: stored rows identical, totals unchanged | `repeating_the_migration_changes_nothing` |
| An older build run in between | **Also fixed in `39da219`:** rc.3 reopened on a migrated database counts new buckets by its marker only; they are adopted, not counted twice | `an_older_build_run_in_between_is_not_counted_twice` (fails without the fix) |

## Accounting reconciliation

These are different counters with different boundaries. They are reconciled, not forced to be equal.

| Layer | Source | Boundary and overhead |
|---|---|---|
| Live connection rates | Captured frames on the capture adapter, per tick | Frame length, link-layer header included. Only the selected adapter. None while capture is paused. Frames the capture driver drops are missing (shown in the Lab) |
| Session consumption | `ProgramLookup` totals per app since capture started | Same frames as live rates. **Now kept when connections expire** (finding 6). Unattributed traffic stays its own owner |
| Persistent app consumption | `history.sqlite` 5-minute cells (72 hours at most), then daily totals (90 days, `ai` builds) | Same frames. A grace of 5 seconds before bytes are recorded as unattributed. Pairs beyond 400 per day join their owner's "unidentified" row: bytes are kept, detail isn't |
| Unattributed consumption | Owner `unattributed` in session and history | Bytes whose process wasn't found |
| Interface-level consumption | `accounting.sqlite` from OS interface counters | All interfaces except loopback, independent of capture. Recovered spans when not sampling. Tunnels are excluded from the internet estimate, so VPN traffic isn't counted twice |
| 5-minute buckets | History totals (capture) and the accounting `FiveMin` tier (counters) | Different sources; see the two rows above |
| Day, week, month, year | Accounting tiers (week from days), history daily totals | Local calendar. Coarser tiers are written in the same transaction as finer ones |

**Results**
- Accounting, simulated over 90 days: the report equals real traffic minus the traffic no counter can show, which is
  the bytes between the last sample and a reboot or interface reset. It matches exactly at all four resolutions.
- History, simulated over 86 days, with restarts and the clock set back: the daily totals equal the sum of every
  recorded byte, exactly.
- Already covered by existing tests: in one tick every byte is counted once in each view
  (`every_byte_is_counted_once_per_view`), and each accounting tier holds the same total
  (`every_tier_holds_the_same_total`).
- Not run in this sprint: comparing capture with the interface counters on this machine. `accounting::live` downloads
  20 MB from Cloudflare, which is an external request.

## Tests

`cargo test -p sniffnet --lib` on Windows 11 (Rust 1.100.1, this machine) and in CI (Rust 1.101, December 24):

| Build | Before (`ddcab08`) | After, Windows | After, Linux (CI) | After, macOS arm64 (CI) |
|---|---|---|---|---|
| `--features ai` | 415 passed, 1 failed, 25 ignored | 445 passed, 0 failed, 26 ignored | 443 passed, 0 failed | 442 passed, 0 failed |
| default | 367 passed, 1 failed, 14 ignored | 389 passed, 0 failed, 15 ignored | 388 passed, 0 failed | 387 passed, 0 failed |

Counts differ by platform because some tests exist only on one platform. The Linux and macOS counts are from CI run
`51710060456` at `1f02e66`, without the later deletion test. The Windows CI runner can't install Npcap, so it compiles
the tests and this machine runs them.

**CI** (`ai-experimental.yml`): the first run at `113b3f5` failed its lint step on Windows and Linux, from two lints
new in Rust 1.101. After `475a1a4`, run `51710060456` passed on Windows, Linux and macOS: Clippy `-D warnings` with
and without `ai`, engine tests, the GPU counter crate, the MSRV 1.98 check, the Intel Mac check, the desktop shell
with and without `ai`, and `tsc`. Locally, Clippy is clean with Rust 1.100 and 1.101 for all three targets.

`cargo fmt --check` already reported differences in most files before this work. Formatting isn't enforced in CI
and wasn't changed.

## Endurance

Simulated time runs with every `cargo test`: `endurance_tests::simulated_*`, which takes about 35 seconds in debug.
Real elapsed time runs by hand on the machine, against a temporary database (never the user's), with a CSV health log:

```
# Git Bash, from the repository (Windows also needs LIB and the Npcap PATH entries; see CLAUDE.md)
TRINETRA_ENDURANCE_HOURS=8  TRINETRA_ENDURANCE_LOG=endurance-8h.csv  cargo test --release -p sniffnet --lib --features ai endurance_tests::real_time_accounting_endurance -- --ignored --nocapture
TRINETRA_ENDURANCE_HOURS=24 TRINETRA_ENDURANCE_LOG=endurance-24h.csv cargo test --release -p sniffnet --lib --features ai endurance_tests::real_time_accounting_endurance -- --ignored --nocapture
TRINETRA_ENDURANCE_HOURS=72 TRINETRA_ENDURANCE_LOG=endurance-72h.csv cargo test --release -p sniffnet --lib --features ai endurance_tests::real_time_accounting_endurance -- --ignored --nocapture
```

Columns of the CSV: UTC time, elapsed seconds, worker running, error, last sample age, last flush age, rejected
samples, interfaces, process CPU %, resident memory, database size, report bytes, interface counter bytes, and the
difference. A problem is logged and the run continues; the verdict comes at the end, with a `.summary.txt` beside the
log. To build with less memory, set `CARGO_PROFILE_RELEASE_LTO=false` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` and
use `-j 2`: the same code, without link-time optimisation.

**First 8-hour run (December 24, 19:54, at `1f02e66`): stopped after 65 minutes.** It went through 10 minutes of
Modern Standby. Every row was healthy: the worker was running with no errors, samples were at most 15 s old,
nothing was rejected, CPU was 0.01 to 0.02 % of one core, memory was flat at 28.7 MB, and the database grew about
82 KB per 5 minutes across 22 interfaces. After the standby, an adapter's counter had reset, and the harness (not
the product) mis-counted it: it summed all adapters before taking differences, so it counted nothing after the reset
while the worker counted correctly. The report looked 2.3 MB above the counters. Fixed in `c45b467`: deltas per
adapter, as the worker counts them, with a unit test. A late sample right after a suspension is logged as such. The
run's processes then ended about a minute after the machine woke, with no exit record. A process started through
WMI didn't prove robust, and neither did `cargo` started from a scheduled task (ended at once with `0xC000013A`).
The run's logs are kept.

**Second 8-hour run (December 24, 21:21, test binary at `c45b467`): kept running for health data; its
reconciliation is not valid.** In its first 50 minutes it went through about 83 seconds of Modern Standby and up to
30 MB/s of traffic. Worker health stayed good throughout: running, no errors, samples at most 15 s old, nothing
rejected, CPU at most 0.03 %, memory 17 to 18 MB with no growth. Two more harness flaws showed in the comparison,
again in the harness and not in the product:
- It read the counters every 5 minutes, against the worker's 15 seconds, so a reset during standby cost it up to 5
  minutes of traffic (gigabytes at these rates). It now reads every 15 seconds and logs each reset (`93adc73`).
- It forgot an interface missing from one reading, where the worker keeps the last value. The report then exceeded
  the counters by 1.4 GB with no reset. It now keeps the last value and logs each disappearance and return
  (`418e8d9`).
Short checks of the corrected harness, run against a temporary database, ended within 0.04 % of the counters at about
3 MB/s.

Its runner script (PID 16000) also disappeared, with exit code `0xC000013A` (console Ctrl+C or close). The test,
started in a console of its own, survived. Both unexplained terminations so far came just after a wake from Modern
Standby. A heartbeat canary started the same way (`Trinetra-endurance\canary`), which logs any Ctrl+C or close it
receives, is running to confirm or rule out the link at the next standby.

**Database growth:** the size these runs report grows by about 1 MB an hour, but it is SQLite's write-ahead log:
after 70 minutes the store held 182 rollup rows, the database file 4 KB and the log 1.3 MB. SQLite checkpoints the
log at about 4 MB and reuses the file, so the reported size should level off near 4 MB plus the data. A run longer than
a few hours has to confirm this.

**Unexplained terminations, December 24, 22:30:** the canary died at 22:20:10 with `0xC000013A` and **no standby**, so
the standby link is ruled out. The cause is a console event (Ctrl+C or close) reaching hidden PowerShell consoles
started by a scheduled task or WMI. Processes in a console of their own, such as the test binaries, have survived
every event so far. A second canary records the event type and the processes started just before it.

**Third 8-hour run (December 24, 22:23:32 to December 25, 12:18:40, UTC−7, test binary `418e8d9`): FAIL, not
valid as an 8-hour run.** The machine was in Modern Standby from 01:08:37 to 12:18:40 (Kernel-Power 506/507), apart
from two instantaneous wakes at 03:58:05 and 12:18:40. The harness then counted wall time, so it ended after 50,110 s
with only about 3 hours active (22:23 to about 01:20; the worker kept sampling for some minutes into standby).

| Measure | Result |
|---|---|
| Report vs counters (after the final flush) | 10,678,171,280 B vs 10,678,739,120 B: 567,840 B (0.0053 %) below, never above |
| Worker | 35 active rows: running, no errors, rejected 0, last sample at most 15 s old, flush at most 60 s old |
| CPU (one core) | min 0.00 %, average 0.025 %, peak 0.04 % |
| Memory (resident) | min 16.9 MiB, average 17.2 MiB, peak 18.4 MiB (in the first 10 minutes); flat at 17.0 to 17.6 MiB from 25 minutes on |
| Database plus WAL | 0.15 MB at 5 minutes, 3.16 MB at 2 h 55 min, 3.30 MB at the end. The second run, also mostly in standby, ended at 4.19 MB, consistent with the WAL levelling off near 4 MB |
| Counter resets | One adapter at each wake, counted correctly by the worker and the harness |
| The 2 problems | Both rows were taken the instant the machine woke, before the worker's next iteration: health is judged by a heartbeat on a clock that keeps running in standby. The worker had sampled again within about 4 s of the first wake (report +3,250 B, next sample age 30,031 s at the second wake = the time since then). A measurement artefact, not a worker failure |

Harness fixed in `4ae0675`. The second run (`c45b467`, old harness) ended the same way after 53,846 s: its comparison is
invalid as already noted.

**Product defect, corrected in `7ed70ca`:** for up to one worker iteration (15 s) after a wake, the accounting status
said bandwidth recording stopped responding and suggested a restart.

**Terminations:** at 23:48:34 the second canary received `CTRL_CLOSE` (which can't be ignored), with no standby; just
before it, other console programs (`rustc`, `node`, `cmd`, `conhost`) had started. The hidden scheduled-task consoles
are closed by something outside Trinetra. The test binaries, in consoles of their own, survived every event.

The 24-hour run and the desktop application resource test were not started then: their condition, a passing 8-hour
run, was not met.

**Fourth 8-hour run: running since December 25, 19:59:46 (UTC−7), test binary built from `34e49cb`** (release
without LTO; the accounting code is the same in `ffd2aa1` and `daa66d5`, which change only resource history). Owner
approved, on AC power. The machine is kept from sleeping automatically by a temporary execution-state request
(`SetThreadExecutionState`, system required, display not required) held by a separate keeper process. No power
setting is changed, the display turns off normally, and Windows drops the request when the keeper ends; the keeper
also releases it on battery. Verified with `CallNtPowerInformation(SystemExecutionState)`: system required set,
display required not set. Expected end about 03:59 on December 26 (8 hours active; up to 24 hours if the machine is
suspended anyway). If its summary has no problems and AC is still connected, the keeper starts the 24-hour run with
the same binary and precautions (`Trinetra-endurance\rc4-24h`).

**Desktop application resource test: running alongside, read-only,** sampling every 60 s the installed desktop app
**v0.5.0-rc.3** (`trinetra.exe`, SHA-256 `1CC737FF…15EB`) and its child processes, plus its data folder size. It
measures the shipped rc.3 app as used day to day, not rc.4 code.

## Remaining limitations

- A sample dated in the future while the clock runs ahead is stored at that future time. The wall clock is the only
  reference.
- A bucket sealed while its daily roll keeps failing for longer than the retention period is not counted in the
  daily totals.
- Bytes written into a sealed period after the clock was set back are placed in the newest open bucket, which can
  be up to the size of the correction late.
- On a restart the capture filter is not restored. Capture doesn't restart either: the Lab begins in Everyday mode.
- An entry for a Linux flow whose close is never reported stays for up to 24 hours, unless another process
  connects on the same tuple.
- **Platforms:** everything above was run on Windows only. The Linux eBPF path (findings 5 and 9) and macOS are
  supported (implemented and unit-tested) but not run there. Their unit tests now pass in CI on Linux and macOS
  arm64; that is a CI machine, not a desktop with real traffic.
- An rc.3 build run on this database after rc.4 cannot see the new counted set: a bucket it counts after the clock
  was set back may be counted twice by rc.3 itself. rc.4 adopts what rc.3 counted, but can't undo that.

## Fourth 8-hour run and desktop resource test (December 25 to 26)

**Run 4 (`34e49cb`, 19:59:46 to 04:02:54): FAIL by its criteria, from memory exhaustion outside Trinetra.** Sleep
prevention worked: 28,974 s active, 0 s suspended, the keeper held the request on AC throughout and released it at
the end. The 24-hour run was correctly not started.

| Measure | Result |
|---|---|
| Report vs counters (after the final flush) | 3,447,738,336 B vs 3,447,741,097 B: 2,761 B (0.00008 %) below |
| CPU (one core) | average 0.03 %, peak 0.09 % |
| Memory (resident) | 14.6 to 18.4 MiB before the starvation; no growth |
| Database plus WAL | 4.19 MB from about 3.5 hours on, unchanged to the end: the WAL levelled off as expected |
| Rejected samples | 0 |
| The 4 problems | Two stalls: at 17,623 s the last sample was 242 s old, at 19,073 s 660 s old. Windows logged low virtual memory at 00:45:18 (Resource-Exhaustion-Detector 2004, `llama-server.exe` about 19 GB, not part of Trinetra). Every process was starved: the test's resident memory fell to 0.4 MB (paged out), its own rows came 514 s and 850 s apart instead of 300 s, and the separate desktop sampler has gaps of 320 s and 978 s at the same times. The worker reported the stall truthfully, resumed without help and lost nothing |

**Desktop resource test (installed v0.5.0-rc.3, not rc.4 code), 8.0 hours, window closed (tray) except once:**

| Measure | `trinetra.exe` alone (450 samples) |
|---|---|
| CPU (one core) | average 2.35 %, peak 7.9 % |
| Private memory | 99.7 to 107.3 MB; first hour 106.2, last 40 minutes 104.4: no growth |
| Working set | 18.5 to 79.8 MB (trimmed under the memory pressure) |
| Handles, threads | 665 to 812 (average 706), 46 to 49 |
| Data folder | 37.45 to 37.71 MB (+0.26 MB in 8 hours) |

With the window open (one sample, 21:07): 7 processes (the app and 6 WebView2), 456 MB working set, 829 MB private,
3,869 handles, 256 threads, 17 % CPU. WebView2 exists only while the window is open, so the tray figures above are
the app's background cost. These rc.3 numbers are the shipped desktop app; the endurance figures are the rc.4 engine.

## Release readiness (December 26)

**Not ready.** The code corrections are complete and pass CI; one valid 8-hour run is missing.

- **Blockers:** an 8-hour run that passes at `03232a5` or later (the stall fix changes the accounting status code),
  with no other heavy memory load on the machine; then the 24-hour run.
- **Tested binary vs HEAD:** the endurance binary is `34e49cb`. Since then: `ffd2aa1` and `03232a5` (resource
  history), `daa66d5` (tests), `7ed70ca` (accounting status after a wake), documentation.
- **Platforms:** Windows tested on this machine; Linux and macOS arm64 tested in CI (unit tests, build, Clippy) only.
  Not run: a Linux desktop with eBPF and real traffic, a macOS desktop, an Intel Mac (compile check only).
- **To produce rc.4 artifacts:** version to `0.5.0-rc.4` (workspace and desktop `Cargo.toml`, `tauri.conf.json`),
  release notes, the Windows installer build at the approved commit, and the owner's approval for the tag and the
  pre-release. Installers remain unsigned (no certificate).
- **Towards rc.5:** bring in `feature/native-self-update` by review after rc.4 is tagged (its two isolated fixes are
  already here), test an update from rc.4 to rc.5 on Windows, then decide on signing, which in-place updates need on
  Windows and macOS.

## Fifth 8-hour run and desktop performance investigation (December 26)

**Fifth 8-hour run: waiting for memory, pinned to `bb081b8`** (a worktree at that commit; the accounting code is that
of `7ed70ca` and `03232a5`). At 11:32 commit charge was 91 % of its limit (30.6 of 33.6 GB) and another project's
audio pipeline held three Python workers of 1.1 GB each; `llama-server` was not running, Ollama had no model loaded.
Rather than start a run that the same contention would spoil, or a build that could push that pipeline out of memory,
a gate (`Trinetra-endurance\rc4-8h-d\gate.ps1`) waits until, for 10 minutes in a row, commit charge is below 75 %,
4 GB of physical memory is free, and neither `llama-server` nor a Python process above 800 MB runs. It then builds the
test binary with one job and starts the test, the keeper (sleep prevention, 24-hour follow-up after a pass) and the
desktop sampler. The keeper now also logs system memory once a minute (`system-memory.csv`: free physical memory,
commit charge and limit, the three largest processes by private memory), so contention can be told apart from a
failure. The acceptance criteria are unchanged. Nothing is terminated; Ollama is not called.

**Desktop performance: first measurements (installed rc.3).** In the tray (no window, so no WebView2) the app used
5.1 % of one core over 30 s, by thread: packet parsing (`thread_parse_packets`) 3.5 %, resource monitor 0.5 %, tray
icon 0.5 %, everything else under 0.25 % each. The background cost is therefore capture, and it scales with traffic.
The single open-window sample (829 MB private, 17 % CPU, 6 WebView2 processes) was taken as the window opened, so it
includes WebView2 start-up; per-view figures still have to be measured.

Candidates found by reading the front end (not changed: no feature or UI changes during the test):
- `App.tsx` fetches the whole live snapshot every second and re-renders from the root, whether or not the window is
  shown. Every other poll checks `isShown()`. Gating it, and splitting the snapshot so a view re-renders only what it
  shows, is the first optimisation to measure.
- Polls at 1 s on several pages (`AppDetail`, `Lab`, `OfflineData`, `PacketTable`) while visible.
- The 3D views (`cosmos/Earth.tsx`, `cosmos/perf.ts`) draw with `requestAnimationFrame`; their cost is to be measured
  per view.

**Method for the per-view figures:** `Trinetra-endurance\desktop-resource\view-profile.ps1 -View <name> -Seconds 60`
gives, for one instance, private memory, working set and CPU per role (main, WebView2 browser, renderer, GPU, utility);
`thread-profile.ps1` gives CPU per named thread. Views: tray, open idle, Now (dashboard), Bindu (network
visualisation), History, AI. An isolated rc.4 desktop build needs its own identifier (data folder) through
`tauri build --config`, and a WebView2 debugging port to switch views from a script. Building and running it beside
the endurance runs would bring back the memory contention that invalidated run 4, so it is scheduled after them.

**Gate status, 13:54:** the gate (PID 18544) is running and has not opened. Commit charge since 11:35 ranged from 75 to
97 % (97 % at 12:52, when a `llama-server` ran); the last readings were 75 to 76 %, just above the threshold. The test
has not started. No build or other development runs while memory is contended.

### Desktop optimisation sprint (after stabilisation)

Deferred to a dedicated sprint once rc.4 is stable; none of these changes features or the UI, and each is measured
before and after with `view-profile.ps1` and `thread-profile.ps1` on an isolated build.

| # | Opportunity | Evidence | Expected effect |
|---|---|---|---|
| 1 | Gate the root 1 s snapshot poll in `App.tsx` on `isShown()` | Only ungated poll; re-renders from the root | No front-end CPU while hidden |
| 2 | Split the snapshot so each view subscribes to what it shows | Whole snapshot fetched and diffed every second | Fewer re-renders in open views |
| 3 | Review the 1 s page polls (`AppDetail`, `Lab`, `OfflineData`, `PacketTable`) | Static reading | Slower or event-driven refresh where 1 s adds nothing |
| 4 | Measure and cap the 3D views' `requestAnimationFrame` loops (`cosmos/`) | Static reading; cost unmeasured | Lower GPU and renderer CPU on Bindu and Earth |
| 5 | Measure WebView2 memory per view, open idle against tray | 829 MB private at window open (includes start-up) | Know whether closing to tray should release the renderer |
| 6 | Profile packet parsing under load | 3.5 % of one core in the tray, scales with traffic | Largest background cost; optimise only with a measured benefit |
