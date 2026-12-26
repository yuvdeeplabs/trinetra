# In-app updates: development handover

Branch `feature/native-self-update`, on top of `stabilization/v0.5.0-rc.4` at `34e49cb`. Pushed; not merged, tagged or
released. **No official release can use the updater until the owner completes "Before the first release".**

## Resume here (December 25, 2026, evening)

CI run [51886227846](https://github.com/yuvdeeplabs/trinetra/actions/runs/51886227846) (`updater-ci`, first run) was **still going** when this was
written. `gh run view 51886227846` shows how it ended.

| Job | State when written |
|---|---|
| Ordinary CI can't publish | passed |
| Tests (lints, unit tests, HTTPS to the feed address): Windows, Linux, macOS | passed |
| Release rehearsal: Linux preview and stable, Windows preview | passed |
| Release rehearsal: Windows stable, macOS preview and stable, Intel Mac | running, no result |
| Update: Linux stable | **failed**, see 1 |
| Update: Linux preview, Windows and macOS on both channels | running, no result; Linux preview will probably fail like stable |

1. **Linux AppImage: the page doesn't answer.** The app starts (its backend answers), but JavaScript sent to its window gets no
   answer, so the page never finished loading. The plain program from the same source does start its web process on such a runner.
   Cause unknown: the runner's missing graphics, or the AppImage's bundled WebKit, which would affect real users.
   `e2e.mjs` threw the app's output away; a change that prints it on failure is in the worktree, **not committed**. Commit it, push, read
   the output. The rehearsal starts only the plain Linux program; make it start the AppImage as well.
2. Read the Windows and macOS update jobs. They are the first runs anywhere of `e2e.mjs`, so expect mistakes in the test too.
3. Once all jobs pass, enter the results under "Support by format" and "Status".

A push to this branch starts the workflow and cancels a running one; `[skip ci]` in the commit message prevents both.
RC.4 takes the resource-history fix itself; rebasing onto it afterwards drops the copy here (`4246643`).

Not validated yet: updating across a database format change, interrupted and failing installations, keeping data on Linux and macOS, and
AI together with the updater in a running release build. The tests are written (see "CI"), but none has got that far.

## What it does

*About > Updates*: **Check for updates**, **Download** (progress, cancel), **Install and restart**. Each waits for
its own press. On Windows the installer shows a progress bar, then Trinetra opens again.

An optional daily check is **off until the user agrees**: a box that starts unticked in the first-launch guide, and
the same switch in About. People upgrading from an older version were never asked, so nothing is requested for them.
The check only checks; a small notice says when it found something. The choice is `update.json` in the
data folder; if that is missing or damaged, there is no consent. No other setting governs requests to outside
services: Pause concerns monitoring only and doesn't stop the daily check.

| Part | Where |
|---|---|
| Steps, requests, consent | `desktop/src-tauri/src/update.rs`, tests in `update_tests.rs` |
| Shutdown before the installer | `before_update`, `exit_for_update` in `main.rs` |
| Interface | `desktop/src/update/Updates.tsx` (fixtures: `?view=about&update=available`) |
| Key, channels, feed addresses | `desktop/src-tauri/tauri.release.conf.json`, `tauri.release.{stable,preview}.conf.json` |
| Release checks and feed | `packaging/release.mjs` |
| Workflows | `.github/workflows/release.yml`, `release-feed.yml`; `updater-ci.yml` (validation only) |
| Shared release steps, publishing guard | `packaging/release-collect.sh`, `check-workflows.mjs` |
| Update test | `desktop/test/update/`; remote control `update_control.rs` (feature `update-test`) |

## Decisions

- **`tauri-plugin-updater` 2.14.1** selects the release, verifies it and starts the installer. Its requests have no size
  cap, so `update.rs` fetches the feed (at most 256 KB) and the package (at most 250 MB) itself: HTTPS only, at most
  5 redirects, 30 s stall limit, user agent `Trinetra` without a version.
- **The signature must name the version.** The feed isn't signed; without this, someone controlling it could announce an
  old, genuinely signed release as new. Packages on another site than the feed are refused.
- **No elevation.** A copy the user can't replace says why instead of asking for administrator rights.
- **Shutdown order.** A packet recording is finalized first; if that fails, nothing is installed. Then capture stops,
  and Glance settings, history, accounting and resource history are saved and the exit is logged. If the installer can't be started after that,
  Trinetra restarts itself.

- **An AppImage is replaced in one step:** written next to the old file, then renamed over it. The plugin moves the old one away first, so an
  interruption could leave no app.
- **After a failed installation** the app stays open where it can, and offers to check again.

## Support by format

"Tested" means run on a real machine; "supported" means implemented, not yet run on that platform.

| Format | In-app update | Status |
|---|---|---|
| Windows installer (`-setup.exe`) | Yes | Tested on Windows 11: debug builds with a test key and a feed on the same computer |
| Windows portable (`.zip`) | No: says to download the new version | Tested (unit test) |
| Linux AppImage | Yes, if its folder is writable | Supported: builds and unit tests pass in CI; the update itself hasn't run yet |
| Linux DEB | No: the system's package manager owns it | Supported; not run yet |
| macOS app from the DMG (Apple Silicon, Intel) | Yes, if its folder is writable | Supported: unit tests pass in CI on Apple Silicon; the update itself hasn't run yet. The app isn't signed or notarized by Apple, so what Gatekeeper does after an update must be checked on a Mac |

## Release builds

Nobody has to know about the `updater` feature: the channel's configuration file turns it on, and `release.yml` always
builds with one.

| Channel | Versions | Features | Feed |
|---|---|---|---|
| `stable` | without a suffix (0.5.0) | `ai`, `updater` | release `updates-stable` |
| `preview` | any | `ai`, `updater` | release `updates-preview` |

The channels share nothing but the key. Each build knows one feed, and refuses a feed marked for the other channel. So a
preview user isn't moved to the final 0.5.0 unless it is also released on `preview`. Both include AI observability (owner's decision),
which stays off until the user turns it on.

What stops a release with a broken update path:

1. `release.yml` first runs `release.mjs check`: public key present, secret and password present, *the secret signs what the
   public key verifies*, all version numbers equal the tag, no pre-release on stable. Nothing is built otherwise.
2. `build.rs` refuses a release build with the feature but without key, HTTPS feed, channel or signed versions, wherever it is run.
3. After building, the workflow checks that the program contains the updater, its own channel's feed address and not the other's, and no test code.
4. `release.mjs feed` verifies every package's signature and version before it writes `latest.json`.
5. The result is a **draft**. Publishing it starts `release-feed.yml`, which announces it only if every package can be
   downloaded and the version is newer than the announced one.

`build.yml` artifacts are unchanged and have no updater.

## Before the first release (owner)

1. **Generate the key** on a trusted computer: `npx tauri signer generate -w <folder outside the repository>/trinetra.key`,
   with a strong password.
2. **Back it up** in two separate offline places (e.g. a password manager and an encrypted USB drive), with the password stored apart
   from the key. Installed copies accept no other key: if it is lost, every user must install once by hand; if it leaks,
   someone else can sign updates.
3. **Public key:** put the content of `trinetra.key.pub` in `pubkey` in `tauri.release.conf.json`, by reviewed pull request.
4. **GitHub environment** (none exists yet): Settings > Environments > New environment, named exactly `release`. Required reviewers: yourself.
   Deployment branches and tags: "Selected", add the **tag** rule `v*`. Do this before the first run: GitHub creates a missing
   environment by itself, unprotected.
5. **Secrets of that environment** (not repository secrets, which every workflow could read): `TAURI_SIGNING_PRIVATE_KEY`, the content of
   `trinetra.key`, and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Neither exists yet.
6. **Protect `main` and the tags `v*`** (Settings > Rules > Rulesets; neither is protected now): changes to `main` by pull request only; only you
   may create `v*` tags, nobody may move or delete them. Whoever can create a tag chooses the code that gets signed.
7. **Merge to `main`** by reviewed pull request: GitHub offers `release` for a manual start only once it is on the default branch (now only `build.yml` is).
8. **Rehearse:** release one version on `preview`, publish it, then a second, and update an installed copy of the first.
9. rc.3 and earlier have no updater: users install the first version that has it by hand.

Then, for each release: set the version, write `docs/RELEASE-NOTES-v<version>.md`, push the tag, run *release* on that tag with
the channel, check the draft, publish it.

## CI

`updater-ci.yml` runs on pushes to this branch. Its token is read-only, it uses no secrets and keeps no packages; each job makes its own signing key and
throws it away. `check-workflows.mjs` fails if any workflow but the two release workflows could publish.

- **Update** (3 systems, 2 channels): `build.mjs` builds two release-mode versions, the older one with rc.3's history store, so
  the update crosses a real format change. `e2e.mjs` then checks: AI built in but off, the other channel, older and changed packages refused, lost and cancelled
  downloads, a package that can't be installed, an installation killed at several moments, then the update itself with
  history, preferences and consent compared.
- **Release rehearsal** (also Intel Mac): the steps of `release.yml` up to the draft, and that a build without a key is refused.

## Upgrade test with real capture (Windows, by hand)

`desktop/test/upgrade.mjs` updates a build that records real packets, which CI can't do (no Npcap there). It needs two debug builds
with a test key and `desktop/test/update/test.conf.json`.

## Status

For CI see "Resume here". No build has used a production key. Earlier, by hand on Windows:

- **Upgrade test: passed.** The real app under a test name went from 0.5.0-rc.90 to rc.91 and was open again in 6 s. Every row in the
  three databases was kept (only running totals changed), preferences too. A recording running at that moment kept 200 of 200 packets, as did one at
  a simulated Windows sign-out. Both versions were built from the same source, so a change of database format wasn't covered.
- That a recording which can't be finished blocks the
  installation is covered by unit tests only.
- `release.mjs`: 14 cases (missing, wrong or mismatched key, changed or unsigned package, wrong version, channel or tag). `build.rs`: each
  missing setting is refused; run directly, not through a full release build.

Two defects found on the way are fixed in commits of their own, usable without the updater: the packet recording's
end (`docs/CAPTURE.md`), and resource history that was never pruned.

## Known limits

- The installer isn't code-signed (unchanged); the updater's signature is separate from Windows' publisher check.
- If the installer itself fails or is closed midway, Trinetra stays closed until the user starts or reinstalls it.
- If Windows' installer is killed while it copies the program, the program may be damaged; running the installer again should repair it (not tested yet).
- There is no rollback. To undo a release, publish a higher version.
- The plugin leaves its copy of each installer in the temporary folder.
- A downloaded package is kept in memory only; quitting discards it.
