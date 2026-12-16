# Known issues and limitations (v0.5.0-rc.3, experimental pre-release)

[Published](https://github.com/yuvdeeplabs/trinetra/releases/tag/v0.5.0-rc.3) for Windows on December 16, 2026, built from `9ab994c` on
`experimental/ai-observability`.

Everything in the rc.2 list below still applies. rc.3 adds Harmony (Halo), a redrawn AI Bindu, and Tools
with Live Sessions and Usage Explorer. It adds queries over data Trinetra already tracked or stored, and
no new collector.

## Acceptance results (Windows, one laptop: RTX 4080 Laptop + Radeon 780M)

| Test | Result |
|---|---|
| **Real upgrade** | The owner's rc.2 installation upgraded in place after a hash-verified backup. Stored history, preferences, shortcut and the AI switch kept; the stored hours were added to the new daily totals. |
| **Token counts** | Equal to the figures Claude Code and Codex print themselves. The successful Codex run used a local model; its one cloud request failed at a plan limit and is shown as failed. |
| **Daily totals** | Equal to the detailed history byte for byte on a copy of real history, and correct across a real midnight. A 90-day query takes about 5 ms. Not yet run for 90 real days. |
| **CSV export** | Files written through the real save dialog: well formed, and days without a recording are listed as such. |
| **AI Bindu, live** | A Claude Code run on a local model: agent, tools, model, Ollama and GPU drawn inside this computer, cloud traffic outside it. |
| **Cost** | Now 6, Mosaic 8, Harmony 3, Live Sessions 6, Usage Explorer 4, AI Bindu 5 to 13 and network Bindu 15 % of one core. All windows closed: 1.8 to 2.2 %, 69 MB. Single 20-second readings on a computer in use. |

## AI Bindu: how a model is placed

A model sits where the service that answered it runs. Without that evidence it is inferred: in the cloud when
its calls are billed to a plan or a key, on this computer when the agent reports a local or private-network
engine and no AI engine was seen on your network. Otherwise it sits on the edge, place not known. MCP servers
always sit there, because agents don't report where they run. A tool is drawn where it is called; what it
reaches beyond this computer is not reported.

## Telemetry gaps (what the new views cannot show, and why)

| Gap | Effect today | What it would take |
|---|---|---|
| **Protocol is not kept in history** | Usage Explorer has no protocol grouping. Live Sessions filters by protocol now, River for the last 15 minutes. | A protocol dimension in the 5-minute history. |
| **Hours and minutes are kept 24 hours** (72 at most) | Older use of apps, services and networks is kept as daily totals for 90 days, so old days can't be opened into hours. Totals start with what the 5-minute history still held when this version first ran: earlier days are not recorded. | Hourly totals, at about ten times the storage. |
| **History stores pairs, not whole connections** | Two of application, service and network can be combined, not all three. | A three-way table, at a storage cost. |
| **When a connection really began** | Live Sessions says how long Trinetra has *seen* a connection; it may be older. | Connection start times from the operating system. |
| **AI programs that report nothing** | Their requests, tokens, models and costs are unknown and shown as unknown. Only bytes and inferred answers exist for them. | The program must send OpenTelemetry. |
| **Codex reports only the end of a request** | No duration for its requests. Failed requests carry no token counts and no price. | A start time in its telemetry. |
| **Claude Code on another endpoint** | A model that isn't a Claude model, on a custom address, is taken to be local. A cloud gateway serving other models would be labelled local too. | The endpoint's address in its telemetry. |
| **Bytes to an engine on this computer** | Answers of a local engine are seen, its bytes are unknown in AI traffic. | Counting loopback bytes per engine. |
| **Whether any telemetry arrived** | The AI graph has no such flag, so telemetry that holds neither model nor tool calls looks like none. | A "last record received" time per program. |
| **Time of a relationship** | AI Bindu moves light on a thread when both ends were active in the last minute; the thread itself has no timestamp. | A last-seen time per relationship. |
| **Which model ran on which GPU** | Drawn only where a process was seen on the GPU; otherwise no line. | Engine-reported placement. |

## Why Trinetra closed (lifecycle log)

Up to rc.2 the log said only "exit requested with code 0" for every Quit. It now names the source: the tray
menu, the power button in the tray panel, or a closed window without a tray icon. A sign-out, shutdown or
installer is recorded as "ended by the system". The panel's power button quits with one click, without asking.

# Known issues and limitations (v0.5.0-rc.2, experimental pre-release)

[Published](https://github.com/yuvdeeplabs/trinetra/releases/tag/v0.5.0-rc.2) for Windows on December 15, 2026, built from
`6b259a9` on `experimental/ai-observability`. Everything in the v0.4
list below still applies. Additional for v0.5.0-rc.2:

## Acceptance results (Windows, one laptop: RTX 4080 Laptop + Radeon 780M)

| Test | Result |
|---|---|
| **Real upgrade** | December 15: the owner's rc.1 installation upgraded in place with the final installer, after a hash-verified backup. All stored history periods kept; every older traffic and resource row unchanged, with only the open accounting periods still counting. Preferences and shortcut settings identical; the widget shortcut registers. Resource sampling every 2 s and network capture running, AI still off. |
| **Installer** | Run on the isolated review variant (same source, separate name, identifier and binary), with a copy of real v0.4 history. Upgrade v0.4.0-rc.1 → rc.2 and rc.1 → rc.2: history (20 periods, same first period), stored preferences, hotkey, overlay position and the AI switch were kept. Same-version reinstall: OK. Uninstall: app folder, uninstall entry and Start menu shortcut removed, no autostart entry left, data folder kept. |
| **Defect found and fixed** | `glance_settings` deadlocked on the overlay hotkey lock (since rc.1, `5624b0c`): Settings couldn't load the widget and overlay state, and hotkey changes could block. Fixed in `6b259a9`; a scan of the whole codebase found no other statement locking the same mutex twice. |
| **Widget and overlay** | Switched from Settings in the real app. The widget shows live values and reopens after a restart. The overlay shows one line, is always on top, click-through and never takes focus. Both are closed again. |
| **AI tracking off** | After switching off and restarting: AI not running; resource samples every 2 s while watched; network monitoring running (15 apps, live rates). |
| **Local-first** | Trinetra's own process made no external connection, and no AI service is needed (AI tracking works on local capture and the local receiver). The WebView2 runtime does connect to Microsoft: see below. |
| **Idle, all windows closed** | 1.7–2.1 % of one core, about 64 MB private memory; WebView2 processes exit. Resource sampling slows to 10 s. |
| **Overlay only (as during a game)** | 3.4–3.7 % of one core; 3D engine 0.04 %. |
| **Pages** | Now 4.4 %, Mosaic 5.3 %, Halo 2.7 % of one core with the window open. |
| **CI** | `ai-experimental` green on Windows, Linux and macOS for `6b259a9` and the documentation commit `bd3f420`. Linux and macOS `ai` builds made for manual testing ([VALIDATION-v0.5.md](VALIDATION-v0.5.md)). |

## Open limitations

| Area | Status |
|---|---|
| **Game performance** | **Not measured.** The CS2 benchmark needs PresentMon and an administrator terminal (steps in [VALIDATION-v0.5.md](VALIDATION-v0.5.md)). Only Trinetra's own cost while a game would run is measured (above), not its effect on frame rate or frame times. |
| **Linux and macOS** | **Native testing outstanding.** CI builds, lints and runs unit tests on every commit. On CI machines the macOS Apple Silicon app and the installed Linux package both start and draw the Welcome heading; nothing beyond that was checked. Never run on a real desktop; macOS Intel never launched. |
| **WebView2 connections to Microsoft** | While a window is open, Microsoft's WebView2 runtime keeps two HTTPS connections to `substrate.office.com` (Microsoft 365). Also in rc.1; not requested by Trinetra; none remain with all windows closed. Content and purpose unknown, and no documented setting found that stops them. Findings and controls: [PRIVACY.md](PRIVACY.md#microsoft-webview2-windows). |
| **Overlay shortcut on this laptop** | Another application holds Ctrl+Alt+Shift+O (confirmed with Trinetra stopped), so the shortcut isn't registered. Trinetra says so in Widget and overlay options, where another one can be chosen. The Settings text still names the default shortcut. |
| **Silent install** | Running the installer with `/S` adds a desktop shortcut without asking. |
| **Network pause** | Not kept across restarts, as in every version: monitoring resumes when Trinetra starts. |
| **Hardware** | One Windows laptop only; no desktop, Intel or Apple GPU, and no CPU-only system. |
| **Long-running stability** | No 8-hour idle soak for rc.2 (`experiments/validation/idle-soak.ps1`). |
| **Narrow windows** | Long Mosaic selector names are cut short (full name on hover). |
| **Halo on a new install** | Mostly a dotted ring until Trinetra has recorded some history. Correct, but it looks empty at first. |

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
