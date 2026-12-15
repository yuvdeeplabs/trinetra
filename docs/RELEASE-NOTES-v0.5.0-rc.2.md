# Trinetra v0.5.0-rc.2 (Windows pre-release): draft notes

**Draft, not published.** A pre-release for Windows 10/11 x64, built from `6b259a9` on
`experimental/ai-observability`. v0.2.0 stays the stable *Latest* release and v0.4.0-rc.1 the public beta.

Trinetra now watches the whole computer, not only its network: processor, memory, graphics cards,
network and, if you turn it on, AI activity.

## New since v0.4.0-rc.1
- **Four main views:** **Now** (how the computer is doing), **Bindu** (apps, services and networks as
  live light), **River** (traffic over time) and **Halo** (the last hour, day or week as a clock face).
  The other tools are in the "⋯" menu, and Settings is behind the gear.
- **Resource monitoring:** processor, memory and each GPU by name, with temperature and power where
  Windows exposes them. A reading that isn't available says so and is never shown as zero.
- **Mosaic:** which programs hold the processor, memory, GPUs and network.
- **Desktop widget and overlay:** live readings on the desktop, or one click-through line on top of
  other windows. Both are off until you switch them on.
- **AI observability, off by default:** which apps use AI services, where inference runs, and what
  agents report to a receiver on this computer. Prompts and responses are not recorded, and no
  external AI service is needed.

## Fixed since v0.5.0-rc.1 (not published)
- Settings could hang while loading the widget and overlay state, and block shortcut changes.
- Now and Mosaic redrew continuously between samples.

## Install or upgrade
1. Install [Npcap](https://npcap.com/#download) if you don't have it.
2. Quit Trinetra from the tray if it is running.
3. Run `Trinetra_0.5.0-rc.2_x64-setup.exe`. It installs for your account only, over v0.4 or rc.1;
   history and settings are kept.

**The installer is not code-signed**, so Windows SmartScreen will warn about an unknown publisher.
Check the download first: `Get-FileHash .\Trinetra_0.5.0-rc.2_x64-setup.exe -Algorithm SHA256`

```
2ff2880c0393db2b9780b00cd69109ebd7292ce55c30e6cd0fcd5177c833212f  Trinetra_0.5.0-rc.2_x64-setup.exe
```

## Privacy
Trinetra is **local-first**: it analyses and stores everything on your computer, with no account,
cloud service or telemetry of its own, and it makes internet lookups only when you click for them.
That describes Trinetra's own code, not everything that runs with it. Microsoft's **WebView2 runtime**,
which draws the windows, connects to Microsoft 365 servers (`substrate.office.com`) by itself when a
window opens. Trinetra doesn't request this and can't see what is sent. Details:
[PRIVACY.md](PRIVACY.md#microsoft-webview2-windows).

## Tested
On one Windows 11 laptop (RTX 4080 Laptop and Radeon 780M): the in-place upgrade of a real rc.1
installation, and upgrades from v0.4.0-rc.1 and rc.1, reinstall and uninstall with an isolated copy.
With all windows closed, Trinetra used 1.7 to 2.1 % of one processor core and about 64 MB.

## Not tested yet
- **Games:** the effect on frame rate and frame times has not been measured.
- **Linux and macOS:** not part of this pre-release. Test builds exist, but have only run on CI machines
  ([checklist](VALIDATION-v0.5.md)).
- **Other Windows hardware**, and runs of 8 hours or more.

Everything else: [KNOWN-ISSUES.md](KNOWN-ISSUES.md).
