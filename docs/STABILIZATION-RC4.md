# Stabilization for v0.5.0-rc.4

Branch `stabilization/v0.5.0-rc.4`, created from `ddcab08`. That commit is two documentation commits after tag
`v0.5.0-rc.3` (`9ab994c`), so the starting point has exactly rc.3's code. Local only: not pushed, not merged, not
tagged, not released. `experimental/ai-observability` is unchanged.

The independent review was run against `main` at `84edf20`. Main and this branch share the code up to `d7e76e8`, and
main's two extra commits only rename GitHub references. Each finding below was checked against this branch's own
code, and no patch was copied from main.

The scope is privacy, data integrity, accounting correctness, resource management and reliability. Feature work,
Bindu changes and Phase 0 are suspended.

## Reported findings

| # | Finding | Applies here? | Root cause on this branch | Correction | Regression tests | Commit |
|---|---|---|---|---|---|---|
| 1 | Accounting worker resilience | Yes: `engine.rs` is the same file as at `d7e76e8` | `cur.boot.clamp(p.at, cur.at)` **panics** after a reboot when the stored sample is dated in the future, and the panic ended the worker thread. There was no panic boundary or heartbeat, and `running` stayed true. A successful sample cleared a save error. A restart after the clock was set back placed bytes in the future. Suspend (wall clock ahead of the monotonic clock) was counted as "measured" | Bounds that can't panic. Rollback across a restart lands at the present. Wall clock running ahead is recorded as recovered. Spans are capped at 31 days and the arithmetic saturates. Each worker iteration is wrapped in `catch_unwind`, with backoff. Opening the store is retried. Errors are kept per stage. Health comes from a heartbeat, so a stall shows as stopped | `engine::tests` +4 (all 4 failed before; one panicked), `worker_tests` +3 | `4663d06` |
| 2 | Historical bandwidth integrity | Yes | When the clock was set back, a new in-memory bucket replaced the stored row with the same start (`DELETE` + `INSERT OR REPLACE`), and that bucket's bytes were lost. The daily totals used a single "counted up to" marker, which skips buckets created out of order. Save errors were ignored | Buckets stay in time order. Sealed periods are never rewritten: late bytes go to the open bucket. Every changed bucket is saved in one transaction, which is idempotent because a bucket in memory holds all of its stored rows. A failed save stays dirty, is retried and is shown. A set of counted buckets replaces the marker. rc.3 databases are migrated in place | `history::tests` +6. Before the fix the rollback test lost 100 of 340 bytes and the daily test lost 3 of 116. Repeated saves and restarts are idempotent. The rc.3 database migration counts nothing twice | `8cf0527` |
| 3 | Capture privacy | Yes | `Bpf::compile(..).ok()` turned "can't compile for this link type" into "no filter", so frames went **unfiltered** into the ring and into full-packet recordings | Admission fails closed: such frames are discarded and counted, a running recording is stopped, and the Lab shows an actionable error. The compile result is cached per link type. Filter and mode are not kept across a restart, and the Lab starts in Everyday mode, so a restart can't resume an unfiltered capture | `packets::tests::a_filter_that_cannot_be_applied…` | `ed67313` |
| 4 | Reliable history deletion | Yes | `delete_all` ignored errors and cleared memory first. `VACUUM` was in the same batch as the deletes | The deletion runs on disk in one transaction (5-minute detail, apps, daily totals, counted set) before memory is cleared. The error reaches the UI, and Settings now shows it. A failed `VACUUM` doesn't count as a failed deletion. A save after deletion can't bring rows back | `deleting_history_reports_a_database_failure…` (with an exclusive lock held), `a_failed_save_is_reported_and_retried` | `8cf0527` |
| 5 | Linux attribution of long-lived connections | Yes | eBPF reports connects only, so the table's 30-second window dropped a connection's owner 30 seconds after it connected | A table fed only by connect events keeps an open TCP flow until it closes or another process connects on the same tuple (PID reuse or a missed close), from that connect on | `a_long_lived_connection…`, `a_reused_tuple…` | `5c0505a` |
| 6 | Connection lifecycle vs accumulated usage | Yes | `ProgramLookup::reconcile` and `update` recomputed an owner's totals from the **live** connections, so expiring connections erased app and unattributed session totals | Only the moved connection's data is transferred (`DataInfo::subtract`, `move_data`) | `moving_a_connection_keeps_what_expired_connections_carried` | `1c98395` |
| 7 | Coverage with inactive adapters | Yes | Measured seconds were divided by the number of physical interfaces ever seen, so an unplugged Ethernet port halved Wi-Fi's coverage | Coverage is that of the best-covered interface, as the code's own comment intended | `an_idle_adapter_used_before_does_not_lower_coverage` | `28f199d` |
| 8 | Address privacy in measurements | Yes | The `measure` command called `intel::measure` without the guard that `atlas_trace` applies | `intel::measure` refuses private and special-purpose addresses itself, including IPv4-mapped IPv6, so no caller can skip the check | `measurements_refuse_private_and_special_addresses` | `053ffb9` |
| 9 | Flow-table memory | Yes | The table was purged only once it held more than 50,000 entries, and live entries could take it past that | A purge every 60 seconds, a hard cap of 50,000 entries (the least recently seen go first), and 24-hour retention for connect-only open flows | `the_table_stays_bounded_under_sustained_activity` (70,000 flows) | `5c0505a` |
| 10 | Malformed packet decoding | Partly: no panic was found | Debug builds check for overflow and release builds don't, and the decoder thread had no panic boundary | A per-frame panic boundary: a frame the decoder can't handle is dropped and counted as malformed, in both builds | `malformed_frames_never_panic_the_decoder` (60,000 deterministic truncated, mutated and random frames, 9 link types, with debug overflow checks on) | `38cee91` |

## Additional engineering corrections

| Item | Correction | Commit |
|---|---|---|
| The Linux attribution label said ETW | The label names the running collector (eBPF, ETW or generic) | `7ce9c7b` |
| Traceroute had no time limit | Runs through `tools::run_bounded`: no shell, no console window, a 100-second deadline, 64 KiB of output | `053ffb9` |
| Measurement commands and the privacy policy | Policy enforced in the core for both entry points (finding 8) | `053ffb9` |
| Minimum supported Rust version | `rust-version = "1.98"` in the workspace and desktop crate, with a CI check on Linux and the build docs updated. The lower bound comes from `Option::map_or_default`, which became stable in 1.98.0; 1.95.0 fails with 7 errors. The workspace compiles with `cargo +1.98.0 check` | `918f453` |
| Endurance tests | Simulated 90-day accounting and 86-day history runs, plus an ignored real-time run | `5ee076e` |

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

`cargo test -p sniffnet --lib` on Windows 11, Rust 1.100.1:

| Build | Before (`ddcab08`) | After |
|---|---|---|
| `--features ai` | 415 passed, 1 failed, 25 ignored | 438 passed, 1 failed, 26 ignored |
| default | 367 passed, 1 failed, 14 ignored | 387 passed, 1 failed, 15 ignored |

The one failure is the known upstream test `gui::types::export_pcap::tests::test_full_path`, unrelated to this work.
Clippy with `-D warnings` is clean for `sniffnet --lib` with and without `ai` and for `trinetra --features ai`.
`tsc --noEmit` is clean. The frontend production build (`npm run build`) and `cargo build --release -p trinetra --features ai` succeed.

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

None of the real-time runs has been executed yet.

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
  supported (implemented and unit-tested) but not run there. CI (`ai-experimental.yml`) builds Linux and macOS
  only after a push, and nothing has been pushed.
