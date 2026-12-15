# Known issues and limitations (v0.5.0-rc.2, not published)

Built locally from `experimental/ai-observability` (`c731289`, docs `c40a471`); not released. Everything in the v0.4
list below still applies. Additional for v0.5.0-rc.2:

| Area | Status |
|---|---|
| **Linux and macOS** | **Supported, not tested:** CI builds, lints and runs the unit tests on Linux and macOS (Apple Silicon) for every commit. The rc.2 interface (Now, Bindu, River, Halo, Mosaic, Settings) has never been run on a real Linux or macOS desktop. macOS Intel: never launched. |
| **Gaming benchmarks** | Not performed. The overlay's and background sampler's effect on game frame rates and frame times is unmeasured for any build. |
| **Hardware** | Tested on one Windows laptop only (RTX 4080 Laptop + Radeon 780M). No desktop GPU, Intel GPU, Apple Silicon GPU or CPU-only system has been run. |
| **Desktop widget and in-game overlay switches (Settings)** | Wired to the same commands as before, and checked in the fixtures harness only. They weren't switched in the real app, so as not to open windows on the owner's desktop. |
| **Measured cost (Windows, window visible)** | Now 4.4 %, Mosaic 5.3 %, Halo 2.7 % of one core (app plus WebView2); app private memory about 66 MB. Resource sampling is every 2 s while a live view is open, 10 s otherwise (Halo reads stored history). |
| **Halo on a new install** | Draws only the time Trinetra has recorded; unrecorded time is a dotted ring, never zero, so a fresh install shows a mostly dotted face. |
| **Narrow windows** | Long Mosaic selector names are cut short (full name on hover). |
| **Installer** | rc.2's installer was built but not run through the isolated upgrade test again (rc.1's test covers the same installer configuration). The rc.2 review variant was installed and run. |

## Carried over from v0.5.0-rc.1

| Area | Status |
|---|---|
| **Now page rendering cost (experimental "three eyes" design)** | Resolved in rc.2. Cause: each dial's 0.6 s fill transition restarted on every 2 s sample, so the page re-rendered about a third of the time (186 style recalculations in 10 s; now 5). Mosaic had the same kind of defect: its tiles animated position and size whenever the totals changed (110 layouts in 10 s; now 5). Both now update without animating. |
| **Platforms** | Windows: **tested** on one laptop (RTX 4080 Laptop + Radeon 780M). Linux, macOS (Apple Silicon): **supported**, CI builds, lints and runs the unit tests; never run on a real desktop. macOS Intel: compile check only. |
| **Unfocused window** | Animations drop to 8 fps when the window is visible but not in front (River 22.7 → 12.6 % of one core, measured by simulating loss of focus in the page). Data refresh continues every 2 s, so Bindu costs about the same (≈ 15 %) focused or not. Minimized or covered: nothing is drawn. |
| **Per-process GPU memory** | Windows' per-process counter can report impossible values (766,617 MB on a 12 GB card was seen). Readings above the device's capacity are shown as unknown. |
| **Mosaic** | Programs come from the process scan every 15 s (60 s with no live view); processor share is averaged between scans and shows "Measuring…" until the second scan. Names are executable names unless the network view knows the app. Memory not held by the listed programs is shown hatched as "Not attributed". |
| **Long Pulse ranges** | Resource history is per minute for 14 days; network history keeps its own retention (hatched beyond it). AI model calls only for the last 24 h. |
| **CPU temperature** | Unavailable on Windows without administrator rights (shown as unknown, CPU TEMP lamp hatched). |
| **Gaming overhead, true idle, shutdown and log-off** | Not measured for this build (validation kit in `experiments/validation/`). |
| **Installer** | Install, same-version reinstall, upgrade from v0.4.0-rc.1 and uninstall validated with an isolated variant (separate name, identifier and binary) on copied history. Upgrading an existing v0.4 installation in place has not been run. Not code-signed. |
| **AI observability** | Included, off until turned on in the AI page. Lifecycle diagnostics only in this (`ai`) build. |

# Known issues and limitations (v0.4.0-rc.1)

The public beta (release candidate) [v0.4.0-rc.1](https://github.com/yuvdeeplabs/trinetra/releases/tag/v0.4.0-rc.1)
is built from commit `19fa250`. The stable release is
[v0.2.0](https://github.com/yuvdeeplabs/trinetra/releases/tag/v0.2.0). This page lists what is
unresolved or unvalidated. Features are frozen while the RC is validated on real machines
([checklist](VALIDATION-v0.4.md)).

## Unresolved or unvalidated behaviour

| Area | Status |
|---|---|
| **Following a change of the default network interface** (Wi-Fi ↔ Ethernet, a full-tunnel VPN or exit node) | Implemented, but not exercised on any machine. No automated test covers the route watcher or the gap records. A Tailscale reconnect on Windows, which didn't move the default route, continued without a false gap. That doesn't validate a route change. Workaround if capture doesn't follow: quit and reopen Trinetra. |
| **Capture gaps** | Kept for the current session only. Bandwidth accounting keeps its own gap records permanently. |
| **IPv6** | IPv6 parsing has automated tests. IPv6 traffic hasn't been seen live: the test machine has no public IPv6. |
| **Sleep, reboot, clock changes** | Accounting handles them in unit tests. Not checked across a real sleep or reboot for v0.4. |
| **Start at login** | Checked by running the login command line, not across a real sign-in. |
| **Tray CPU** | 1.2–1.4 s of CPU per minute in the tray, against 0.9 s for rc.4, on the Windows test laptop. Not profiled. The new 4-second route check is the likely cause. |
| **Minimized window** | Nothing is drawn or polled, but WebView2 stays loaded (about 310 MB). Closing to the tray releases it (about 51 MB in total). |
| **Memory while the window is open** | 300–420 MB across Trinetra and WebView2. Trinetra itself is about 50 MB; the WebView2 GPU process is the largest part. See the release notes for the breakdown. |
| **Battery** | Not measured. Tests ran on mains power. |
| **Older hardware** | Not tested. Only a Radeon 780M stood in for an integrated GPU. |
| **Linux** | Built and launched in CI (DEB on a virtual display). Bindu, Sigils, Living Earth and the desktop session are untested on a real Ubuntu desktop. The tray needs a tray host (stock GNOME: the AppIndicator extension). |
| **macOS** | Built and launched in CI (Apple Silicon). Not used on a real Mac. The Intel build has never been launched. Not signed or notarized. |
| **Accounting data from rc.3** | If two rc.3 copies ran at once, some periods were counted twice. Trinetra doesn't rewrite recorded data. See [ACCOUNTING.md](ACCOUNTING.md#known-issue-in-rc3-two-instances-could-record-at-once). |
| **Rare live-display pauses** (0.25–1.3 s, seen with rc.2) | Not reproduced since rc.3. If they return, `diag.log` names the slow phase. |

## Security limitations

| Item | Exposure |
|---|---|
| `quick-xml` 0.39 (RUSTSEC-2026-0194, RUSTSEC-2026-0195), via `picon` | **Windows only.** `picon` reads a local `AppxManifest.xml` beside a running program, to find its icon. It never parses network data. **RUSTSEC-2026-0195:** `picon` doesn't use the affected `NsReader`. **RUSTSEC-2026-0194:** a crafted manifest on your own disk could slow the icon thread. Fixing it needs a `picon` release with `quick-xml` 0.41 or later. |
| Unmaintained crates: `chrono`, `paste`, `rustybuzz`, `ttf-parser` (advisory warnings) | No known vulnerability. These come in through dependencies, mostly the legacy GUI. |
| Unsigned packages | The Windows installer and Linux packages aren't signed. The macOS app isn't signed or notarized. Verify downloads with `SHA256SUMS.txt`. |
| Capture privileges | Windows: Npcap. Linux: two helpers with file capabilities, runnable only by the `trinetra-capture` group. macOS: read access to `/dev/bpf*` for `access_bpf`. The app itself never runs as root or administrator. |

The security fixes in this RC: `etherparse` 0.21.1 (RUSTSEC-2026-0596, an out-of-bounds read on
crafted IPv6 extension headers in captured traffic) and the bundled SQLite (RUSTSEC-2026-0459).

## Tests not run

- **13 live-network tests** are ignored by default. They need capture rights and run in the CI
  live jobs.
- **`test_full_path`** fails when the `HOME` variable is set, as under Git Bash on Windows. It
  isn't affected by this release and is unchanged.
- **The single-instance test's Quit step** isn't executed on the Windows CI runner, because
  WebView2 ignores the DevTools setting there. It runs on real machines.
