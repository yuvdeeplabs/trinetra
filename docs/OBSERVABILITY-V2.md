# Observability V2

One app, one installation, one set of data. The first question it answers is "what is holding this computer
back, and which program causes it"; the second is "what did AI use".

## Where things are

| Page | Answers | Code |
|---|---|---|
| Now (start page) | Which resource is under pressure, which programs cause it | `desktop/src/v2/now` |
| AI & Tokens | Tokens per app, project, branch, model, session, agent | `desktop/src/v2/tokens` |
| Bindu | Who reaches what: programs, services, networks; or the AI relationships | `desktop/src/bindu` |
| River | Traffic of every program over time, both directions | `desktop/src/river` |
| Apps | One program: processes, local connections, models, files, tokens | `desktop/src/v2/apps` |
| History | Any period, zoomed like a map, compared with the one before | `desktop/src/v2/history` |
| Insights | What was out of the ordinary, with its numbers | `desktop/src/v2/insights` |
| Tools (in Network) | Packets, sessions, lookups | existing |
| Labs (in Settings) | Mosaic, Halo, Timeline, Metro, Instruments, Monitor: kept for the owner's review | existing |

One moment (Time Replay) and one selection (program, period) hold on every page; the bar below the tabs shows
and clears the selection. Bindu and River read the past through `src/backend/ai/past.rs`: seconds for the last
15 minutes, then 5-minute steps for as long as the history is kept (24 hours, up to 72), then (Bindu) the day's totals. Not kept:
single connections and protocols after 15 minutes; GPU use and traffic amounts of past AI relationships.

`Ctrl+Shift+Space` opens Now from anywhere (changeable in Settings). `Ctrl+Shift+Escape` is left to the system.
VS Code and Visual Studio use the same keys for parameter hints; change or remove the shortcut if you need them there.

## Engine

| Module (`src/backend/ai/`) | Does | Keeps |
|---|---|---|
| `tokens/` | Reads usage records of AI programs, one row per call | 400 days, 2 million calls at most |
| `system.rs` | Processes, programs, memory, GPUs, local connections, loaded models | 15 min in memory; per minute 14 days; per hour 400 days |
| `files.rs` | File names changed in chosen folders | 30 days (changeable), 500,000 rows |
| `insights.rs` | Looks at each finished hour once | 90 days |
| `gateway.rs` | Lifetime of the optional gateway | settings only |

New data is in `observatory.sqlite`, next to the older `ai.sqlite` and `history.sqlite`, which are not changed.
"Delete history" empties all three. Helper crates: `trinetra-procinfo` (Windows counters),
`trinetra-fileactivity`, `trinetra-gateway`. All of it is behind the cargo feature `ai`.

The interface reaches all of it through one command, `v2` (`desktop/src-tauri/src/cmd_v2.rs`); the types are in
`desktop/src/v2/api.ts`. `null` always means "not available".

## Kinds of evidence

- **Measured**: a counter of the operating system or driver.
- **Reported**: stated by the provider or the program.
- **Inferred**: follows from other observations, for example the only program writing at that moment.
- **Estimated**: calculated, for example a price.
- **Unavailable**: not known. Never shown as zero.

## Decisions

- Reading usage records needs its own consent, separate from "Track AI agents".
- The shared resource sampler (`hw.rs`) is unchanged; `system.rs` runs beside it.
- The browser companion is no longer part of the product. Data it stored can still be read.
- Watching for countries was left out: the stored history is per network, not per country. Watching for
  networks by name is available.
- Traffic of a program file that several applications run (WebView2, for example) is not credited to one of them.
- GPU work done for several clients of one engine is not divided between them: nothing measures that.
