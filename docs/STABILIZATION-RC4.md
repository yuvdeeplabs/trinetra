# Stabilization for v0.5.0-rc.4

Branch `stabilization/v0.5.0-rc.4`, created from `ddcab08`. That commit is two documentation commits after tag
`v0.5.0-rc.3` (`9ab994c`), so the starting point has exactly rc.3's code. Not pushed, not merged.

The independent review was run against `main` at `84edf20`. Main and this branch share the code up to `d7e76e8`.
Each finding below was checked against this branch's own code, and no patch was copied from main.

The scope is privacy, data integrity, accounting correctness, resource management and reliability. Feature work,
Bindu changes and Phase 0 are suspended.

## Findings

| # | Finding | Applies here? | Root cause | Correction | Tests | Commit |
|---|---|---|---|---|---|---|
| 1 | Accounting worker resilience (`accounting/engine.rs`) | Yes: `engine.rs` is the same file as at `d7e76e8` | `cur.boot.clamp(p.at, cur.at)` panics after a reboot when the stored sample is dated in the future, and the panic ended the worker thread. There was no panic boundary or heartbeat, and `running` stayed true. A successful sample cleared a save error. A restart after the clock was set back placed bytes in the future. Suspend (wall clock ahead of the monotonic clock) was counted as "measured" | Bounds that can't panic. Rollback across a restart lands at the present. Wall clock running ahead is recorded as recovered. Spans are capped at 31 days and the arithmetic saturates. Each worker iteration is wrapped in `catch_unwind`. Opening the store is retried. Errors are kept per stage. Health comes from a heartbeat, so a stall shows as stopped | `engine::tests` (+4), `worker_tests` (+3). The 4 engine tests failed before the fix, one of them with the panic | `4663d06` |
| 2 | Historical bandwidth integrity (`history.rs`) | Yes | When the clock was set back, a new in-memory bucket replaced the stored row with the same start (`DELETE` + `INSERT OR REPLACE`), and that bucket's bytes were lost. The daily totals used a single "counted up to" marker, which skips buckets created out of order. Save errors were ignored | Buckets stay in time order. Sealed periods are never rewritten: late bytes go to the open bucket. Changed buckets are saved together in one transaction, a failed save is retried and shown, and a set of counted buckets replaces the marker. rc.3 databases are migrated in place | `history::tests` (+6). Before the fix the rollback test lost 100 of 340 bytes and the daily test lost 3 of 116. Repeated saves and restarts are idempotent. An rc.3 database is migrated without double counting | `8cf0527` |
| 3 | Capture privacy (`packets/mod.rs`) | Yes | `Bpf::compile(..).ok()` turned "can't compile for this link type" into "no filter", so frames went through unfiltered into the ring and into full-packet recordings | Admission fails closed: such frames are discarded and counted, a running recording is stopped, and the Lab shows the reason. The compile result is cached per link type. Filter and mode are not kept across a restart, and the Lab starts in Everyday mode, so a restart can't resume an unfiltered capture | `packets::tests::a_filter_that_cannot_be_applied…` | `ed67313` |
| 4 | Reliable history deletion (`history.rs`) | Yes | `delete_all` ignored errors and cleared memory first. `VACUUM` was in the same batch as the deletes | The deletion runs on disk in one transaction before memory is cleared. The error reaches the UI, and Settings now shows it. `VACUUM` is separate and its failure doesn't count as a failed deletion. A save after deletion can't bring rows back | `deleting_history_reports_a_database_failure…`, `a_failed_save_is_reported_and_retried` | `8cf0527` |

## Test counts (`cargo test -p sniffnet --lib`, Windows)

| Build | Before (`ddcab08`) | After P0 |
|---|---|---|
| `--features ai` | 415 passed, 1 failed, 25 ignored | 429 passed, 1 failed, 25 ignored |
| default | 367 passed, 1 failed, 14 ignored | 379 passed, 1 failed, 14 ignored |

The one failure is the known upstream test `gui::types::export_pcap::tests::test_full_path`, unrelated to this work.
Clippy (`-D warnings`) is clean for `sniffnet --lib` with and without `ai`, and `tsc --noEmit` is clean.
`cargo fmt --check` already reported differences in most files before this work. Formatting isn't enforced in CI
and wasn't changed.

## Remaining limitations

- A sample dated in the future while the clock runs ahead is stored at that future time. The wall clock is the only
  reference.
- A bucket sealed while its daily roll keeps failing for longer than the retention period is not counted in the
  daily totals.
- On a restart the capture filter is not restored. Capture doesn't restart either: the Lab begins in Everyday mode.
