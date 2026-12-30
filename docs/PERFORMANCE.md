# Performance

Measured on December 29, 2026 on one Windows 11 laptop (16 GB of RAM, NVIDIA and AMD GPUs, about 65 % to
80 % of memory in use, other programs running). The build under test is the separately identified
"Trinetra V2 Test" release build. It uses thin link-time optimisation; the shipping profile uses full, so
shipped figures should be equal or slightly better. "Before" is the installed 0.5 release candidate on the
same computer.

## Against the targets

| What | Target | Before | V2 | Met |
|---|---|---|---|---|
| CPU in the tray, light traffic | under 1 % of one core | 2.52 % | 2.16 % (same 40 s) | **No** |
| Private memory in the tray | under 100 MB | 110 MB | 73 MB | Yes |
| Private memory, window open, all processes | under 350 MB | not measured | 395 MB | **No** |
| Dashboard with data in memory | under 500 ms | not measured | 40 to 48 ms | Yes |
| Switching the resource on Now | under 100 ms | no such view | 7 to 35 ms | Yes |
| Opening from the tray: window visible | under 300 ms | not measured | 47 to 117 ms | Yes |
| Opening from the tray: page present in it | under 300 ms | not measured | 556 to 787 ms | **No** |

Memory of V2 was read a few minutes after start, that of the installed app after a day: the difference is
not proof of a saving.

## Where the tray's CPU goes

Percent of one core, by thread, over 40 s:

| Thread | Before | V2 |
|---|---|---|
| Packet capture (`thread_parse_packets`) | 1.05 | 1.17 |
| Packet stream | 0.20 | 0.16 |
| CPU, memory and GPU counters (`ai-hw`) | 0.51 | 0.23 |
| Token records (`tokens`, every 10 s) | none | 0.20 |
| Processes and per-program GPU (`system`, every 10 s in the background) | none | 0.16 |

Packet capture alone is above the target, mostly in the kernel. Lowering it means changing how often the
capture wakes, which touches the traffic accounting; that needs its own endurance run, so it was left alone.

Closing to the tray ends the web view, which is why the tray needs little memory and why the page has to
start again on opening. Both times include starting a second process, which was used to open the window.

With the window open, half of the memory (about 195 MB) is the web view's GPU process, which grows with
the window's size in pixels.

## Pages

Time from the click until the data is on screen. The first opening also loads the page's code.

| Page | First | Later |
|---|---|---|
| Now | 43 ms | 40 to 48 ms |
| AI & Tokens | 519 ms | 81 to 82 ms |
| Apps | 365 ms | 39 to 48 ms |
| History | 351 ms | 49 to 72 ms |

First paint after start: 388 ms after the page began to load; the page could be reached 1.7 s after the
program was started.

## Queries

Median and worst of 7, called from the page, 14,600 stored calls:

| Query | Median | Worst |
|---|---|---|
| Everything on Now | 3.5 ms | 4.1 ms |
| Tokens, 7 days | 15 ms | 18 ms |
| Tokens, 30 days | 36 ms | 38 ms |

The first import of about 14,400 recorded calls took 14 s in an unoptimised build; a scan with nothing new
takes under 2 ms.

## How to measure again

Thread and process times come from the operating system's own counters (`Get-Process`), read twice 40 s
apart; page times from `performance.now()` in the running app until two frames after the data is shown.
Count only processes the app started: Windows reuses process numbers.
