# Acceptance results, Observability V2

December 29, 2026. One Windows 11 computer with an NVIDIA and an AMD GPU. **Real** means run in the real app
on that computer's own data; **synthetic** means tests with made-up records or temporary databases.

## The twelve questions

| # | Question | Where | Evidence | Source | Limits |
|---|---|---|---|---|---|
| 1 | Why is my GPU busy? | Now, GPU | Real: a local model run showed the engine at 87 % with its memory | Windows GPU counters, NVML | Windows only per program. Programs' figures are their busiest engine and don't add up to the total |
| 2 | Which program is asking Ollama? | Now, GPU memory; Apps, Dependencies | Real: the requesting program was named while it was connected, nothing configured | Local connection table | Per connection, not per request, unless it goes through the gateway. Very short connections can be missed |
| 3 | Which model is loaded and holds GPU memory? | Now, GPU memory | Real: model, 5.3 GB, context length, clients, worker process | Ollama's local interface, GPU counters | Ollama only. The worker process is inferred from its memory |
| 4 | Where did my memory go? | Now, Memory | Real: about 2.1 GB of 8.9 GB stayed unnamed (6.5 GB before) | Windows memory counters | The remainder is shared libraries, mapped files, drivers; it is shown as such |
| 5 | Which AI session used most yesterday? | AI & Tokens, Yesterday | Real for 7 and 30 days; the day before the test had no recorded calls | The programs' own records | Claude Code, Codex, Ollama, the gateway, OpenTelemetry. Web chats: unavailable |
| 6 | How much was repeated context? | AI & Tokens | Real: 97 % of input over 7 days was read from cache | Same | Ollama's log tells reuse; other local engines may not |
| 7 | Which agents and projects? | AI & Tokens, Group by; a session | Real | Same | Codex records don't name sub-agents as fully |
| 8 | Which files did a program change? | Apps, Files | Real: create, change, rename, delete in a chosen folder; edits reported by Claude Code carry its name | File notifications; AI programs' records | Without administrator rights Windows doesn't say who changed a file: otherwise "unavailable", seldom "inferred" |
| 9 | Which destinations did it contact? | Apps, Network | Real: networks and services with bytes both ways | Captured packet headers | 5-minute steps. Program files shared by several applications (WebView2) stay unassigned |
| 10 | What was unusual overnight? | Insights | Synthetic only | Stored history | Needs 48 recorded hours first; not yet seen on real data |
| 11 | What happened in yesterday's spike? | History | Synthetic for days; real for the minutes since installation | Stored minutes and hours | Starts with this version. Earlier CPU, memory and GPU minutes are used where they exist |
| 12 | Without Task Manager? | All of the above | Real for 1 to 9 | | Not covered: ending a program, start-up programs, services control, disk per physical drive |

## Token counts against an independent count

A separate script counted the same record files.

| Source | Calls | Result |
|---|---|---|
| Claude Code | 10,615 with counts | New input 567,578; cache write 44,573,469; cache read 2,404,562,544; output 11,911,187: all equal |
| Codex | 2,896 | Total 561,658,090: equal |
| Ollama log | 885 | No second count exists; parser tested on synthetic logs |
| Gateway, local model | 4 kinds of request | Equal to the engine's own counts; each counted once; a cancelled call has no counts and is one call |

API-equivalent values are what the calls would cost at public prices, not money spent. No paid provider was
called; the OpenAI and Anthropic routes of the gateway were tested only against a stand-in server.

## Drill-down and names

Real: each of the 155 programs running at the time opened its own page, the slowest in 33 ms. Windows' own
programs have readable names; a program whose file can't be read takes the name of its service when it runs
exactly one. Some helper programs still show their file name because nothing better is published. After a
restart the live graphs, also those of each GPU, continue from the stored minutes.

## Bindu and River

Real, December 30: both open from the navigation in 27 to 44 ms; a program selected in Bindu stayed selected on all
eight pages; a block clicked in River showed the same moment, program and period in Bindu and Now. Over 6 hours River,
its details and Bindu gave the same number of bytes (the traffic traced to no program, 0.26 %, is said beside it).
Mosaic, Halo, Timeline and Metro each opened on real data in Labs.
Synthetic only: AI relationships of a past period (the test copy had recorded none), and the past of a paused monitor.

## Tests

- Engine: all 222 backend tests passed; one more was added since, and the system tests were repeated with it (24 more need a live system and are run by hand).
- Gateway: 9 unit, 16 integration, 6 settings-file tests. File activity: 20 and 5; continuous
  integration repeats the 5 live ones 15 times on each system. Process data: 11.
- The build without the `ai` feature compiles and passes the same lints.
- Continuous integration builds and tests Windows, Linux and macOS.
- Endurance (engine before this work): the 8-hour run passed. The 24-hour run **failed**: three
  "stalled worker" rows around a computer suspend, probably the harness; traffic was 0.0091 % below the
  counters. V2 itself has had no endurance run.

An independent review of the integrated code found 24 points. One would have frozen the app a minute after
start; another broke the build without `ai`. All are fixed except the default shortcut
Ctrl+Shift+Space, which other programs also use and which can be changed in Settings.

## Performance

See `PERFORMANCE.md`. Missed: tray CPU (2.2 % of a core, target 1 %), memory with the window open (395 MB,
target 350 MB), and content after opening from the tray (about 0.6 s, target 0.3 s).

## Not done

- No endurance run, and no insights observed over real days.
- Linux and macOS: compiled and unit-tested by CI only. Per-program GPU and memory composition are unavailable there.
- Connecting Continue through the app was tested on copies of a settings file, not on a real one.
