**Trinetra is a universal, local-first system observatory.** It shows what your computer is doing,
who is using it and what it is talking to: processor, memory, graphics cards, network and, if you
choose, AI activity, in one place and on your own machine.

> **Experimental pre-release, Windows 10/11 x64 only.** For people who want to try what is next and
> report what breaks. The stable release is still
> [v0.2.0](https://github.com/yuvdeeplabs/trinetra/releases/tag/v0.2.0).
> The installer is not code-signed, and games, Linux and macOS have not been validated (see below).

## New in rc.3
- **AI Bindu, redrawn around one idea:** a ring is where something runs. This computer is the centre;
  then its apps and agents; then its models, engines, graphics cards and tools; and past a bright edge,
  the cloud and your network. What runs at a place that isn't known sits on the edge.
- **Harmony** (in Halo): one clock with a ring per resource, so you can see what happened together.
- **Tools**, a place of its own, with **Live Sessions** (every connection now, searchable) and the
  **Usage Explorer** (who used what, by app, service and network, and AI use by program and model, with
  CSV export).
- **90 days of daily totals** per app, service and network. They begin when rc.3 first runs. Hours and
  minutes are still kept for 24 hours.
- **Token counts fixed** against real Claude Code and Codex runs: tokens written to a cache are counted,
  failed requests are marked as failed, and a count that wasn't reported is unknown, never zero.

## Four ways to look at your computer
- **Now:** how the computer is doing at this moment. Processor, memory, each graphics card, network
  and AI on one page, with an Instruments view and the programs using the most.
- **Bindu:** who talks to whom. Your apps, the services they reach and the networks that carry them,
  drawn as live light around a central eye.
- **River:** traffic as it flows, one lane per app, so you can go back to a moment and ask what it was.
- **Halo:** the rhythm of your days. The last hour, day or week as a clock face.

## And the closer views
- **Mosaic** (in Now): which programs hold the processor, memory, graphics cards and network, sized
  by their share. What can't be attributed is drawn as such.
- **Metro** (in Bindu): a transit map from apps to services to networks.
- **Waterfall** (*Agent runs* in Tools): an AI agent's task, step by step on its own time axis.
- **Hardware monitoring:** processor, memory and every graphics card by name, with temperature and
  power where Windows exposes them. A reading that isn't available says so and is never shown as zero.
- **Network intelligence:** the app, service, network owner and country behind each connection, address
  and domain lookup, packet headers decoded, and data used per app. Observed, inferred and unknown
  are kept apart.
- **Desktop widget:** live readings that stay on your desktop.
- **Gaming overlay:** one click-through line of processor, graphics and network readings. It is an
  ordinary window that injects nothing into the game, so it needs borderless or windowed mode.

## AI observability (experimental, off by default)
Turn it on in Settings to see which apps use AI services, where inference runs (this computer, your
network or the cloud) and, for agents that report it, model calls, tokens, costs and steps.

- It works on local capture plus an optional receiver on this computer. No external AI service is needed.
- Prompts and responses are not recorded.
- Some of it is inferred from traffic patterns and is labelled that way. Expect gaps and changes
  between versions.
- Left off, resource and network monitoring work in full.

## Install or upgrade
1. Install [Npcap](https://npcap.com/#download) if you don't have it.
2. If Trinetra is running, quit it from the tray.
3. Run `Trinetra_0.5.0-rc.3_x64-setup.exe`. It installs for your account only, without administrator
   rights, over v0.5.0-rc.2 or v0.4.0-rc.1 if you have it. History and settings are kept.

**The installer is not code-signed.** Windows SmartScreen will warn about an unknown publisher. Check
the file before you run it: `Get-FileHash .\Trinetra_0.5.0-rc.3_x64-setup.exe -Algorithm SHA256`

```
534ee9b8b2150d381d43282ae26b73e04f76f81df6821b18a168e80a1c796f83  Trinetra_0.5.0-rc.3_x64-setup.exe
```

## Privacy, stated precisely
Trinetra's own code has no account, cloud service or telemetry. It analyses and stores everything on
your computer, and makes internet lookups only when you click for them.

That does not cover everything that runs with it. Microsoft's **WebView2 runtime**, the Windows
component that draws the interface, connects to Microsoft 365 servers (`substrate.office.com`) by itself
while a Trinetra window is open. Trinetra doesn't request this. The content is encrypted and its purpose
is not known, and we found no documented setting that stops it. The connections end when all of
Trinetra's windows are closed.
[What was observed, and the controls Microsoft documents](https://github.com/yuvdeeplabs/trinetra/blob/experimental/ai-observability/docs/PRIVACY.md#microsoft-webview2-windows)

## What has been tested
On one Windows 11 laptop (GeForce RTX 4080 Laptop and Radeon 780M):
- upgrading a real rc.2 installation, with history and settings kept;
- token counts compared with what Claude Code and Codex reported themselves. The last, successful Codex
  run used a local model; its one cloud request failed at a plan limit;
- AI Bindu during a live agent run on a local model in Ollama;
- CSV files from the real save dialog, and daily totals compared byte for byte with the detailed history;
- cost: 3 to 15 % of one processor core with a window open, depending on the page, and about 2 % and 69 MB of memory
  with all windows closed.

## What has not
- **Daily totals over weeks:** checked across one midnight, not yet across 90 real days.
- **Games:** the overlay has not been tested in a game, and the effect on frame rate is unmeasured.
- **Linux and macOS:** no builds are offered yet; native testing is still to be done.
- **Other Windows hardware**, including Intel graphics and computers without a graphics card.
- **Long runs** of 8 hours or more.

Processor temperature is not available on Windows without administrator rights.
[All known issues](https://github.com/yuvdeeplabs/trinetra/blob/experimental/ai-observability/docs/KNOWN-ISSUES.md) ·
[Report a problem](https://github.com/yuvdeeplabs/trinetra/issues)

Built from [`9ab994c`](https://github.com/yuvdeeplabs/trinetra/commit/9ab994cffcd2ca875727e06c3635754a55847bc3).
Trinetra is based on [Sniffnet](https://github.com/GyulyVGC/sniffnet) by Giuliano Bellini and
contributors. MIT License.
