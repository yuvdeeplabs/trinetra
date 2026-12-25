# In-app updates: development handover

Branch `feature/native-self-update`, from `stabilization/v0.5.0-rc.4` at `44408de`. Local only: not
pushed, not merged, nothing published. **No official release can use it until the owner completes "Before the first release".**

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
| Workflows | `.github/workflows/release.yml`, `release-feed.yml` |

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

## Support by format

"Tested" means run on a real machine; "supported" means implemented, not yet run on that platform.

| Format | In-app update | Status |
|---|---|---|
| Windows installer (`-setup.exe`) | Yes | Tested on Windows 11: debug builds with a test key and a feed on the same computer |
| Windows portable (`.zip`) | No: says to download the new version | Tested (unit test) |
| Linux AppImage | Yes, if its folder is writable | Supported; not compiled or run on Linux yet |
| Linux DEB | No: the system's package manager owns it | Supported; not run yet |
| macOS app from the DMG (Apple Silicon, Intel) | Yes, if its folder is writable | Supported; not compiled or run on macOS yet. The app isn't signed or notarized by Apple, so what Gatekeeper does after an update must be checked on a Mac |

## Release builds

Nobody has to know about the `updater` feature: the channel's configuration file turns it on, and `release.yml` always
builds with one.

| Channel | Versions | Features | Feed |
|---|---|---|---|
| `stable` | without a suffix (0.5.0) | `updater` | release `updates-stable` |
| `preview` | any | `ai`, `updater` | release `updates-preview` |

The channels share nothing but the key. Each build knows one feed, and refuses a feed marked for the other channel. So a
preview user isn't moved to the final 0.5.0 unless it is also released on `preview`. (Whether stable builds include
`ai` is the owner's decision: `build.features` in `tauri.release.stable.conf.json`.)

What stops a release with a broken update path:

1. `release.yml` first runs `release.mjs check`: public key present, secret and password present, *the secret signs what the
   public key verifies*, all version numbers equal the tag, no pre-release on stable. Nothing is built otherwise.
2. `build.rs` refuses a release build with the feature but without key, HTTPS feed, channel or signed versions, wherever it is run.
3. After building, the workflow checks that the updater and the right feed address are in the program.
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
4. **GitHub:** create an environment named `release` (Settings > Environments) with yourself as required reviewer, limited to
   tags `v*`. In it, two secrets: `TAURI_SIGNING_PRIVATE_KEY` (the content of `trinetra.key`) and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Environment secrets, not repository secrets: other workflows can't read them.
   Without this step GitHub creates the environment unprotected.
5. The workflows must be on the default branch before they can be started by hand.
6. rc.3 and earlier have no updater: users install the first version that has it by hand.

Then, for each release: set the version, write `docs/RELEASE-NOTES-v<version>.md`, push the tag, run *release* on that tag with
the channel, check the draft, publish it.

## Upgrade test

`desktop/test/upgrade.mjs` installs an older build, uses it, lets it update itself and compares every database row and
preference. It refuses to run on the installed app's name. Two builds are needed, with a test key, their own `productName`,
`identifier` and `mainBinaryName`, empty `installerHooks` (the real ones remove the installed app's start-at-login
entry), `http://127.0.0.1:18765/latest.json` as the feed, and `tauri build --debug` (only debug builds accept a feed on this computer).

## Status

December 25, 2026. Windows only; no workflow has run on GitHub, and no build has used a production key.

- **Upgrade test: passed.** The real app under a test name went from 0.5.0-rc.90 to rc.91 and was open again in 6 s. Every row in the
  three databases was kept (only running totals changed), preferences too. A recording running at that moment kept 200 of 200 packets, as did one at
  a simulated Windows sign-out. Both versions were built from the same source, so a change of database format wasn't covered.
- Not tested in the running app: an installer that fails or is cancelled. That a recording which can't be finished blocks the
  installation is covered by unit tests only.
- `release.mjs`: 14 cases (missing, wrong or mismatched key, changed or unsigned package, wrong version, channel or tag). `build.rs`: each
  missing setting is refused; run directly, not through a full release build.

Two defects found on the way are fixed in commits of their own, usable without the updater: the packet recording's
end (`docs/CAPTURE.md`), and resource history that was never pruned.

## Known limits

- The installer isn't code-signed (unchanged); the updater's signature is separate from Windows' publisher check.
- If the installer itself fails or is closed midway, Trinetra stays closed until the user starts or reinstalls it.
- There is no rollback. To undo a release, publish a higher version.
- The plugin leaves its copy of each installer in the temporary folder.
- A downloaded package is kept in memory only; quitting discards it.
