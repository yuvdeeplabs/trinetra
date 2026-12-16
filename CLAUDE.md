# Trinetra — engineering notes for agents

Trinetra is a local-first **universal system observatory** (Rust engine from Sniffnet + Tauri 2 +
React): networking, AI activity and system resources (CPU, GPU, memory) are first-class capabilities,
and security will join them; none is the product's centre and they coexist throughout the app.
Stable v0.2.0 and the v0.4 beta cover networking only; AI and resource observability are developed
on `experimental/ai-observability` behind the `ai` feature (see Branches) and published as experimental
Windows pre-releases (v0.5.0-rc.2 at `6b259a9`, v0.5.0-rc.3 at `9ab994c`).
v0.4.0-rc.1 is published (tag at `19fa250`) as the public beta; v0.2.0 stays Latest. Never move or delete release tags.

**Direction (owner, December 16, 2026):** system-level observation comes first, for AI as for networking;
application telemetry is optional enrichment and no per-app configuration is required. Read
`docs/ai/PRODUCT-DIRECTION.md`, then `docs/ai/SYSTEM-OBSERVATION-PLAN.md` (section 9: where to resume).
Phase 0 is not started and waits for the owner. A built-in VPN is out of scope.

## Branches
- `main`: the public beta. Changes only through a reviewed pull request.
- `dev/v0.4`: maintenance of the beta. **Features are frozen:** real-world validation
  (`docs/VALIDATION-v0.4.md`) and confirmed-defect fixes only. Open issues: `docs/KNOWN-ISSUES.md`.
- `experimental/ai-observability`: AI observability (network AI activity, OpenTelemetry, agent telemetry,
  hardware). Research prototypes stay under `experiments/`. Engine integration is permitted inside `src/`
  on this branch only, behind the cargo feature `ai`, which is **disabled by default**: a build without
  the feature must behave exactly like the shipped app (changes outside `#[cfg(feature = "ai")]` limited to
  visibility or naming). Optional extras (eBPF, browser extensions) stay optional; no mandatory
  privileged collector, vendor SDK or cloud dependency; cloud answer detection stays off by default;
  unknown is never reported as zero. Commits and pushes to this branch are permitted; merging into
  `main` or publishing a release needs the owner's explicit approval. The beta's CI (`build.yml`) does not build
  `experimental/*` pushes; `ai-experimental.yml` validates the `ai` build on Windows, Linux and macOS (no artifacts).

## Permanent architecture requirements (owner, December 2026)
- **OS agnostic:** Windows, Linux and macOS are first-class platforms.
- **Hardware agnostic:** NVIDIA, AMD, Intel, Apple Silicon and CPU-only systems.
- **AI provider agnostic:** local, remote (LAN) and cloud inference.
- **Standalone-first**, local and private by default.
- Platform- or vendor-specific collectors live behind common interfaces (e.g. `backend/ai/gpu.rs`
  `GpuSource`, FFI in helper crates such as `lib/trinetra-gpustats`). The core engine, storage,
  attribution, correlation and the desktop API stay platform-independent: no `cfg(target_os)` there.
- A missing collector degrades to "unknown" with a stated reason, never to zero and never to an error.
- Always state capability status as **tested** (run on real hardware or a CI machine), **supported**
  (implemented and unit-tested, not yet run on that platform) or **unavailable** (with the reason).

## Product direction: universal system observatory (owner, December 13, 2026)
- Trinetra is neither network-first nor AI-first. Networking, AI, system resources and (later)
  security are equal, first-class capabilities that appear together wherever that is meaningful.
  AI is not forced into a surface whose visual grammar cannot carry it (e.g. Metro, River).
- Windows is the development starting point; every architectural decision stays OS, hardware and
  provider agnostic.
- Prototype on the experimental branch (December 13): **Pulse**, one clock for everything (agent
  tasks and steps, network per app with inferred AI answers, CPU, memory, each GPU, a reserved
  security track) with an interactive execution waterfall; a **shared focus** (`desktop/src/focus.ts`:
  app, task, step, time range) that Pulse and Bindu read and write and River receives, so the user
  moves between relationships, timelines, traces and infrastructure without losing the selection. Bindu keeps its visual identity; its
  AI mode is the relationship lens. The AI page stays the detailed inspection surface. Buildroom is
  deferred until its purpose is defined. No security collectors yet.
- Owner-approved (December 13): Pulse as the provisional home screen, always-on resource monitoring,
  the sidebar grouping (Watch, Investigate, Inventory, Records). Resource monitoring (`backend/ai/hw.rs`)
  runs whether or not AI observability is enabled: adaptive period (2 s watched or AI active, 10 s
  in the background, backed off up to 60 s when a sample costs more than 0.5 % of one core), 15-minute
  raw ring plus per-minute history kept 14 days. Every screen that takes part reads and writes the
  shared focus (app, task, step, address, range) and shows it in `ui/FocusBar.tsx` with lenses to the
  others; Waterfall is its own page (`pulse/Traces.tsx`). Bindu's network mode marks apps the AI graph
  links to AI (no forced AI elsewhere). Lifecycle diagnostics (`desktop/src-tauri/src/lifecycle.rs`,
  `ai` builds): starts, graceful exits with reason, unclean previous exits, panics; shown in About.
- Concepts considered and the decision record: `docs/ai/PRODUCT-DIRECTION.md` (owner review pending
  for the Pulse-first navigation). Keep the evidence distinctions (observed, reported, inferred,
  estimated, unknown) visible everywhere; unknown is drawn as a gap, never as zero.

## Engineering principles (owner, December 14, 2026)
- Innovation goes into visualization, correlation, AI observability, investigation and UX, not into
  collecting CPU/GPU/RAM/temperature/throughput/latency. Library-first: mature libraries and documented
  OS APIs (sysinfo, PDH, NVML, ...) over custom code; don't replace a working collector without a
  measured benefit. Unsupported metrics stay unavailable; no chasing obscure sensors.
- **Telemetry foundation frozen** (at `95966d6`): one shared interface (`live_snapshot`, read by Now,
  widget and overlay). Cheap counters (CPU, memory, GPU) every 2 s at a fixed period; process scans and
  temperatures on their own slower schedules; a slow GPU source slows only itself (`hw::source_every`).
  Measure a collector's cost (`hw.rs sample_cost_breakdown`) before touching the scheduler.
  No collector rewrites, new architecture or speculative abstractions without the owner.
- UI work: iterate with `cd desktop && npm run fixtures` (Vite + captured fixtures, `desktop/harness`);
  no release build for frontend changes. Build the app only at integration checkpoints.
- Windows is the validation platform; keep interfaces portable and cross-platform CI green.
- Keep the record short: no long reports or proposals.

## Development policy: local inference (owner)
- Use the local Ollama (`http://127.0.0.1:11434`, `qwen-local:latest`) only where it gives a measurable
  productivity benefit, never to show it was used (Dec 14: most of its recent output was rejected).
  Deterministic work goes to scripts and existing tooling.
- Reserve cloud models for complex architecture, difficult debugging and critical code review.
- Verify all locally generated work independently (compile, test, review); treat it as untrusted.
- Check free RAM and VRAM before loading a model; don't disrupt other applications or run competing
  inference; unload the model when done (`keep_alive: 0`).
- Never silently fall back to paid API inference: if the local model is unavailable, say so.

## Layout
- `src/backend/` — the one authoritative backend (`Monitor`). Child modules may add
  `impl Monitor` blocks in their own files (they can read `State`'s private fields).
- `src/networking/parse_packets.rs` — capture loop; calls `backend::packets::tap` per frame.
- `desktop/src-tauri/src/` — Tauri shell; one command module per workstream.
- `desktop/src/` — React UI. `nav.ts` (routes), `ui/` (shared interaction parts).
- `browser/` — companion extension + native host. `linux-ebpf/`, `capture-helper/` — Linux helpers.

## Ownership (do not edit files you don't own; ask the lead)
| Workstream | Owns |
|---|---|
| Lead | `nav.ts`, `ui/target.ts`, `App.tsx`, `main.tsx`, `api.ts`, `src/backend/mod.rs`, `parse_packets.rs` hook, `main.rs` (except your handler block), `Cargo.toml` (root), `CLAUDE.md`, `THIRD_PARTY_NOTICES.md` |
| UX | `desktop/src/{metro,river,glance}/`, `ui/CopyValue.tsx`, `ui/ContextMenu.tsx`, `ui/Search.tsx`, `styles.css`, `src/backend/activity.rs` (+ new `src/backend/metro.rs`), `desktop/src-tauri/src/cmd_ux.rs` |
| Internet intelligence | `desktop/src/atlas/`, `Intel.tsx`, `src/backend/atlas/`, `src/backend/intel.rs`, `cmd_atlas.rs`, `resources/atlas/` |
| Packet engineering | `desktop/src/lab/`, `src/backend/packets/`, `cmd_lab.rs` |
| Platform | `desktop/src-tauri/src/glance.rs`, `tauri*.conf.json`, `capabilities/`, `desktop/src-tauri/Cargo.toml`, `.github/workflows/`, `browser/`, `packaging/`, `linux-ebpf/`, `capture-helper/`, `docs/COMPATIBILITY.md` |

Each workstream registers its Tauri commands only inside its own marked block in
`desktop/src-tauri/src/main.rs`, and defines its TS bindings in its own folder (`<ws>/api.ts`),
not in `desktop/src/api.ts`. New dependencies: add them to your own crate section if possible;
root `Cargo.toml` changes go in your final report for the lead to merge, with licence.

## Shared interfaces
- Navigation: `useNav()` from `nav.ts` — `investigate(target, tab?)`, `filterRiver(filter)`,
  `inspectPackets(filter, startCapture?)`, `openApp`, `openService`, `push`, `go`, `back`.
- `TrafficFilter` (nav.ts): app, service, asn, protocol, address, port, from, to.
- `Target` (ui/target.ts): `{kind: "ip"|"asn"|"prefix"|"domain", value}`; `parseTarget`,
  `isPrivateOrSpecial`.
- `<CopyValue value target? label?>` for every copyable value; `<ContextTarget target>` for
  right-click actions. Mount points (`ContextMenuHost`, `SearchHost`) are in `App.tsx`.
- Windows: `main` (App), `flyout` (`index.html#/flyout`), `hud` (`index.html#/hud`).
- Backend hooks: `activity::Activity::record(Sample)` once per connection per tick;
  `packets::init(data_dir)`; `packets::tap(header, data, link_type)` per captured frame.

## Non-negotiable rules
- No telemetry, no cloud backend, no external request unless the user explicitly asks; never on
  hover; never for private/special addresses (enforce in the backend, not only the UI). Every
  external action names its source and what is sent.
- No payload retention by default. Header mode parses and discards payload before storage.
  Full capture only after explicit consent with a privacy warning. Nothing unbounded: queues,
  caches, rings, files, subprocess output — all capped.
- Never fabricate data: no invented packets, relationships or locations. Unknown ≠ zero.
  Observed / inferred / unknown stays visible. BGP data is not the forwarding path.
  IP registration country ≠ geolocation ≠ server location.
- The UI never runs as root/admin; no new privileges, no TLS interception, no process memory
  access, no Explorer/game injection or graphics hooks.
- GPL tools (Wireshark, TShark, dumpcap) are only invoked as separate, user-installed programs
  with safe argument lists, timeouts and bounded output. No GPL code linked or copied.
- Every wait, request, subprocess and test has a timeout and a failure path. No indefinite
  polling or silent retries.
- Prefer native OS or driver APIs to spawning programs repeatedly. Every non-interactive child
  process on Windows gets `CREATE_NO_WINDOW` (the app is a GUI process; a console program would
  flash a window): see `ai::telemetry::tasks::background`.
- Rust: `unsafe` is forbidden in the main crate; clippy clean for `cargo clippy -p sniffnet --lib --features ai` and
  `cargo clippy -p trinetra --features ai` (`--all-targets` also lints the upstream Sniffnet GUI tests:
  about 460 pre-existing lints, out of scope).
  TS: `npx tsc --noEmit` clean. Respect reduced motion; stop animations when hidden.

## Build and test
- Windows, from Git Bash: `export PATH="$PATH:/c/Windows/System32"` (append, never prepend). Linking and
  running tests also needs the Npcap SDK and DLLs: `LIB=<repo>/../npcap-sdk/Lib/x64`, and
  `/c/Windows/System32/Npcap` appended to PATH.
- `cargo check -p sniffnet --lib`, `cargo test -p sniffnet --lib <filter>`,
  `cargo check -p trinetra`; frontend `cd desktop && npx tsc --noEmit`.
- Test only what you changed; deterministic fixtures for parsers; one consolidated
  cross-platform validation happens at integration.

## Local model (optional, for mechanical work)
`python <local-llm-worker>/worker.py task.json --root <repo> --out <dir>` (path given in your
task brief) — see its `RUNBOOK.md`. One task at a time (shared GPU). Give it excerpts, a scope, an output format and a
timeout. Treat its output as untrusted; never delegate security, concurrency or privileged code.
Note a task in the report only when it was used.

## Commits
`git commit`, message
ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Never push, except to
`experimental/ai-observability` (see Branches); otherwise the lead integrates. Never put personal data, private addresses or machine names in the repo.
