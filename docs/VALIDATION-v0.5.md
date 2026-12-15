# v0.5.0-rc.2: manual validation on real hardware

The Windows build was accepted on one laptop (results in [KNOWN-ISSUES.md](KNOWN-ISSUES.md)). Linux and
macOS have only run in CI, so these checks need a real machine. Record the machine, OS version, GPU and
driver with each result, and mark every item **pass**, **fail** (with what happened) or **not run**.

## Artifacts

Built by CI from `6b259a9` with the `ai` feature (workflow `build`, run 49456347291; CI keeps them for
7 days, and there's a local copy in `target/rc2-unix/` with `SHA256SUMS.txt`):

| Platform | File | SHA-256 |
|---|---|---|
| Linux x86_64 | `Trinetra_0.5.0-rc.2_amd64.deb` | `6c30ce1f6057be9dd6b5001e93b165153af616a5784ecdeb8bb5e9919dd60546` |
| Linux x86_64 | `Trinetra_0.5.0-rc.2_amd64.AppImage` | `8ecfa30dff1f4bf9e01795f85e823b581e6c18a0d7307410593896819e323401` |
| macOS Apple Silicon | `Trinetra_0.5.0-rc.2_aarch64.dmg` | `507308c686b2d1cd17f9fee4ebd3207d6400f36d90520e6edce6f83542255ba8` |
| macOS Intel | `Trinetra_0.5.0-rc.2_x64.dmg` | `9d58774caf7cb7b313ff2a859b01e7cefa4646a849f113302a032dd42356ed58` |

None are signed. On macOS, open the app with right-click > Open the first time (it isn't notarized).
Capture permissions: Linux, see [INSTALL.md](INSTALL.md) (`trinetra-capture` group); macOS, `access_bpf`.

## Checks (Linux and macOS)

1. **Install and first start:** installs, starts, shows Welcome, then Now. No terminal or error dialog.
2. **Now:** CPU, memory, each GPU by name, network and AI dials show values or "Not available" with a
   reason, never a made-up zero. The detail graph moves every 2 s.
3. **Network:** the network dial shows traffic; Settings > Pause network monitoring stops it and the
   other dials keep moving; Resume restores it.
4. **Bindu, River, Halo, Mosaic, Metro, Timeline:** each opens and draws; nothing blank or frozen.
   Halo on a new install is mostly a dotted ring (unrecorded time), which is correct.
5. **Tools menu (⋯):** each tool opens and Back returns.
6. **Settings:** the widget and overlay switches open and close their windows; the widget reopens after a
   restart; "Widget and overlay options" opens.
7. **Tray or menu bar:** closing the window keeps Trinetra in the tray (on Linux GNOME, needs the
   AppIndicator extension); its menu reopens the window and quits.
8. **AI tracking off (the default):** Now, network and history work; nothing AI-related runs.
9. **Idle cost:** with every window closed for 5 minutes, Trinetra's CPU (Activity Monitor, `top`)
   stays low; note the value.
10. **Uninstall:** removes the app and leaves the data folder.

## Windows game benchmark (not yet run)

Needs Counter-Strike 2 (installed on the test laptop), PresentMon from
https://github.com/GameTechDev/PresentMon/releases and an administrator PowerShell. Steps and
analysis are in `experiments/validation/README.md`. Run it three ways: Trinetra stopped, running with
its window closed, and with the overlay on:

```
./cs2-overhead.ps1 -PresentMon <path>\PresentMon.exe -Trinetra "$env:LOCALAPPDATA\Trinetra RC review\trinetra-rc-review.exe" -Rounds 6 -Seconds 60
```

For the overlay rounds, turn the overlay on in Settings before starting.
