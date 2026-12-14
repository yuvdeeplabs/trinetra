# Windows validation kit

## True idle and long-running stability
`./idle-soak.ps1 -Hours 8` samples Trinetra once a minute (CPU, memory, handles, threads, data folder
size, machine CPU) into `soak-<timestamp>.csv`. Start the review build, close its window to the tray,
close other applications that generate AI traffic (including Claude Code), start the script and leave the
computer alone. Leaks show as steady growth in memory, handles or threads; the data folder should
grow slowly and level off. Afterwards, About > Lifecycle diagnostics shows any unclean exit.

## CS2 overhead benchmark: Trinetra running versus not running

Measures what Trinetra costs a game: FPS, frame times, CPU, GPU and memory, in alternating rounds
(off, on, off, on, ...) so that run-to-run noise is visible next to any difference. Windows only.

## You need
- Counter-Strike 2 and a repeatable scene: the Steam Workshop map "CS2 FPS BENCHMARK" (fixed camera
  path, about 60 s), or a demo played with `playdemo <name>` from the same tick every round.
- PresentMon console (Intel, MIT licence) from https://github.com/GameTechDev/PresentMon/releases.
  Capturing another process's frames needs an administrator terminal or membership of the
  "Performance Log Users" group. Trinetra itself never needs administrator rights.
- Python 3 (standard library only) for the analysis.
- The Trinetra build to test (the review build: `target/ai-review/trinetra-ai-review.exe`).

## Run
1. Fixed conditions: plugged in, same power mode, same CS2 settings and resolution, nothing else
   heavy running (close browsers if possible), the same Trinetra window state in every "on" round
   (closed to the tray is the everyday case; `-OnState pulse` notes that the window is open on Pulse).
2. In an administrator PowerShell:
   `./cs2-overhead.ps1 -PresentMon C:\path\PresentMon.exe -Trinetra C:\path\trinetra-ai-review.exe -Rounds 6 -Seconds 60`
3. The script starts or stops Trinetra itself, then asks you to start the benchmark pass and press
   Enter at the same moment each round (the capture starts 3 s later, giving the camera path time to settle).
   Stopping Trinetra is forced (no graceful quit from a script), so its lifecycle log will show
   those runs as unclean exits; that is expected here.
4. `python analyze.py results-<timestamp>` prints per round and per condition: average FPS, 1 % low (both the 99th-percentile frame time and the slowest 1 % averaged),
   frame time p50/p99/p99.9, CPU, GPU, and Trinetra's own CPU and memory.

## Reading the result
A difference smaller than the spread between rounds of the same condition is not a measurable
overhead. Report both. Record CS2 settings, resolution, driver versions and the Trinetra commit.
