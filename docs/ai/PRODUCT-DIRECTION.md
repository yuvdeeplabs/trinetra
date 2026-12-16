# Trinetra product direction

## Current direction, December 16, 2026: system-level observation first (owner)

This takes precedence over everything below, which is kept as history.

- **Trinetra is a universal, system-level observatory** across networking, AI, compute, system events and
  eventually security. None is the centre.
- **System-level observation is the primary mechanism**, for AI as it already is for networking. Application
  telemetry, including OpenTelemetry, is optional enrichment. **No per-app configuration is ever required.**
- **Native collectors:** ETW on Windows, eBPF on Linux, supported system instrumentation on macOS.
- **Persistent background services** that collect independently of the desktop interface.
- **Platforms:** Windows desktops and servers, Linux desktops and headless servers, macOS.
- **Automatic discovery** of processes, AI workloads, inference engines, connections, compute, GPU use and
  system events.
- **Tokens** come from accessible runtime counters and inference metrics, always shown as measured, estimated
  or unavailable.
- **Sources:** several authenticated Trinetra installations will eventually communicate, encrypted, over the
  existing network and consolidate their observations.
- **A built-in VPN is out of scope.**
- **Permissions** are handled once, by installation and onboarding.
- **Unchanged:** local-first, bounded resource use, existing network features, and no prompts, credentials or
  private content by default.

Audit, platform matrix, phases, limits and open decisions: [SYSTEM-OBSERVATION-PLAN.md](SYSTEM-OBSERVATION-PLAN.md).

## Revision, December 13, 2026: a universal system observatory

The owner corrected the framing: Trinetra is neither network-first nor AI-first. Networking, AI,
system resources and, later, security are equal capabilities that appear together where that is
meaningful. The earlier AI-first proposal below is kept for its surface-by-surface analysis.

Three whole-product concepts were compared (each was critiqued independently by the local model as
well; both reviews favoured the same one):

| Concept | Organising idea | Strength | Weakness |
|---|---|---|---|
| **Sky** (space-first) | Bindu is home: one constellation of apps, services, agents, models, engines and devices; other screens are lenses opened from a node | Strongest identity; relationships at a glance | Weak at *when*; dense skies become unreadable; causality is invisible |
| **Pulse** (time-first) | One clock for everything: tasks, agent steps, network per app, CPU, memory, GPUs, security later; a shared focus (app, task, step, range) travels to every other view | Correlation across capabilities; the honest place for "what happened, in what order"; every lens keeps the selection | Dense; needs good defaults; resources are only sampled while AI is active today, so gaps are visible |
| **Subjects** (entity-first) | Home is a live list of subjects (apps, agents, devices); everything is a profile with tabs | Answers "what is X doing"; natural home for future rules and security | Becomes a generic admin console; loses cross-subject correlation; sidelines Bindu and Metro |

**Recommendation: Pulse,** borrowing one mechanism from Subjects (the shared focus) and keeping
Bindu as the relationship lens and Metro as the ambient network view. Patterns adopted (not visuals):
Perfetto's tracks on one axis, W/A/S/D and range selection; Langfuse's trace tree with per-step
cost and tokens; Grafana's shared time range and crosshair across panels; Little Snitch's per-process
focus that every view honours.

Built as a prototype (experimental branch): Pulse as the home of AI builds, the execution waterfall,
the shared focus (Pulse and Bindu read and write it; River opens with its app and range), a grouped sidebar (Watch, Investigate,
Inventory, Records). Not built: security collectors, Buildroom, AI inside Metro or River.

Open decisions for the owner: Pulse as home screen; whether resources should be sampled always
(today only while AI is active, to stay idle-cheap); the sidebar grouping.

---

## Earlier proposal: AI as a first-class part of Trinetra

Status: **proposal for the owner's decision.** Nothing here is designed or built. No surface
changes until the direction is agreed. Branch: `experimental/ai-observability`, feature `ai`.

## 1. The idea in one paragraph

AI should not be a place you go to. It is a property of things Trinetra already shows: an app
that talks to a model, a service that is an inference provider, a network that carries prompts, a
GPU that is busy answering, a minute in which an agent ran. Each existing experience should
show AI where it naturally belongs, using the same app, service and network identities and the
same evidence language. Bindu gains one dedicated mode, the **AI constellation**, which is the
only place that draws agents, models, tools and hardware as one connected system. The current AI
page becomes the detailed ledger behind it: tables, task acceptance and health, opened from the
other surfaces, not the front door.

## 2. What we have to work with (verified in code, December 13, 2026)

| Data | Source | Evidence | Status on this machine |
|---|---|---|---|
| AI activity per app and AI service (provider, local / LAN / cloud, bytes, first/last seen) | packets, host names, ports | observed or inferred | tested |
| Answers: start, time to first byte, duration, shape (streamed or not) | packet timing | inferred, corroborated where a client reports | tested (local engine; cloud off by default) |
| Agent telemetry: tasks, model calls, nested spans (interaction, LLM request, tool, tool execution, blocked on user), tokens, cost by billing kind, MCP servers and tools, retries | OpenTelemetry receiver (opt-in) | reported | tested with Claude Code |
| Outcomes: verifier verdict, owner acceptance | task runner | observed / owner decision | tested |
| GPU devices, utilisation, memory, power; AI processes on the GPU | NVML, PDH, DRM, IOAccelerator, nvidia-smi fallback | observed or unknown | tested Windows (NVIDIA), CI Linux and macOS (virtual GPUs) |
| Per-answer GPU energy | GPU power integrated over an answer | estimated | supported |

The join is already possible: AI activity is keyed by the same app id (`program_id`) that Metro,
River and Bindu use, and every AI value is a `Val {value, evidence, basis}`.

**Gap:** the desktop API (`ai_overview`) returns aggregates and task summaries. It does not yet
return the relationships themselves (agent to model, model to engine process, engine to GPU,
tool to MCP server) or the span timeline of a task. Every surface proposal below needs one shared
read model for that (section 5).

## 3. Each experience, enriched

Principle for all of them: AI appears as an attribute or a layer on what is already there, with
the evidence visible, and never as a new panel of tiles.

### Bindu (signature): the AI constellation mode
See section 4.

### Metro: AI as lines on the existing map
- An AI service (Anthropic, OpenAI, a LAN Ollama, the local engine) is a station like any other,
  marked as AI and labelled with its location (this computer, your network, cloud).
- The line from an app to an AI service carries answers, not just bytes: the hover text adds
  answers in the window, median time to first byte and tokens where reported. Cost appears only
  where it is reported or estimated, labelled as such.
- Local inference is mostly loopback traffic, which Metro does not draw today. It should appear
  as a short line from the app to a "this computer" engine station, so local AI is not
  invisible next to cloud AI.

### River: answers and tasks in time
- Each inferred answer becomes a mark on its app's lane, spanning request to last byte, with the
  time to first byte as a notch. Corroborated answers look firmer than inferred ones.
- An agent task becomes a band above the lanes from start to end, with its verdict at the right
  edge. Selecting it narrows River to that interval; its model calls line up with the answer
  marks below. This is where reported telemetry and observed packets visibly agree or disagree.
- An optional GPU lane (utilisation, with unknown hatched as River already does for gaps) shows
  whether the hardware was busy during that answer.

### Atlas: where prompts go
- For cloud AI, Atlas already knows the provider's network and registration country. It can
  answer "which organisations and registration countries did my AI traffic reach this week",
  with the existing caveat that registration is not server location. For enterprises this is a
  data-residency question and a selling point.
- LAN and local inference never trigger external lookups (existing private-address rule) and
  are shown as "your network" or "this computer".

### Glance: one honest line
- When AI is active, the flyout adds one line: which app is using which model now, answers per
  minute, and GPU use if local. Cost today only if reported, with its evidence word.
- The HUD can show a small inference indicator while a local model is producing tokens. No
  prompt or response text, ever.

### Buildroom
There is no Buildroom in the code, the docs or earlier sessions, so this needs the owner's
definition before anything is proposed. If it means a place to run, verify and accept agent work
(the existing task runner, verifier and acceptance), then it is where "cost per verified
outcome" lives: each task with its model calls, tools, tokens, cost, hardware time and verdict,
and a comparison across runs or models. That is a guess and is listed as an open decision.

## 4. Bindu AI constellation (proposed concept)

Bindu's grammar stays: this computer is the eye at the centre, things sit on orbits by logical
distance, threads of light are real relationships, line texture is evidence, nothing is
invented. The AI mode re-reads the orbits:

**Superseded in rc.3 (owner, December 16):** in AI mode a ring is where something runs. Centre: this
computer. First ring: its apps and agents. Second: its models, engines, GPUs and tools. Past the bright
edge: the cloud and your network. On the edge: place not known. The table below is the earlier proposal.

| Orbit | Network mode today | AI mode |
|---|---|---|
| Inner | apps | **agents and AI apps** (Claude Code, an IDE, a Python script), with their tools and MCP servers as small satellites |
| Middle | services | **models**, placed by where they run: local models sit closest to the eye, LAN models further out, cloud models on the far side |
| Outer | networks | **infrastructure**: local GPUs and inference engines on one side, provider networks on the other |

- **Threads are execution relationships:** agent to model (density by calls or tokens), agent
  to tool and MCP server, model to the engine process and GPU that ran it, cloud model to its
  provider network. The texture follows evidence, extended from three kinds to five:
  observed and reported solid, inferred broken, estimated faint, unknown sparse dots. Exact
  styling is a design decision.
- **Petals show cost and outcome:** each agent's petal grows with what it spent in the window.
  Verified outcomes are marked on the petal. Unknown cost is drawn hollow, never as a short
  petal (unknown is not zero).
- **Replay:** selecting a task replays its spans in order, so the constellation lights up step
  by step: the agent asks the model, the GPU warms, a tool runs, the model answers, the verifier
  passes. Reduced motion shows the same sequence as numbered steps.
- **Focus and drill-down:** clicking a node keeps Bindu's existing focus behaviour (everything
  off its paths dims). The side panel gives tokens, cost by kind, answers, verdicts, and links to
  River at that time, Atlas for the provider and the ledger for the task.
- **Scale:** the same fold rule as today (top six per orbit, the rest folded into "+n more").
- **Degrades by platform:** a machine without a GPU collector shows the device as "unknown" with
  the reason; a cloud-only user sees no local infrastructure, not an empty ring with zeros.

Why this can be the signature: other tools show either traces (from instrumented apps) or GPU
graphs or network flows. Trinetra can show one picture where an AI agent, the models it used,
the tools it called, the hardware that ran them, the networks they crossed and whether the work
was correct are connected, and each line says how we know it.

## 5. Shared foundation before any surface work

1. **AI graph read model** in the engine (behind `ai`, platform-independent): nodes (agent,
   model, tool, MCP server, engine process, device, service, network) and edges with counts,
   tokens, cost and an evidence mix per edge, for a time window. One API, used by every surface.
2. **Task timeline API:** spans of one task in order with parent links and the answers and GPU
   samples that overlap them (for River bands and Bindu replay).
3. **Stable identities across surfaces:** AI service to Metro service key and network ASN, so a
   click in any surface opens the same object.
4. **Bounded and private by default:** no prompt or response content; graph size capped and
   folded like Metro; cloud answer detection stays off by default.

No new collector, OS API or vendor dependency is needed for any of this.

## 6. What we will not build

- A dashboard of KPI tiles, gauges and token counters.
- A trace waterfall as the main view (it can exist inside the ledger for one task).
- A separate AI navigation tree that duplicates apps, services and networks.
- Any view that shows a missing value as zero, or hides whether a number was measured,
  reported, inferred or estimated.

## 7. Decisions for the owner

1. Accept the principle: AI enriches existing surfaces; Bindu gets the one dedicated AI mode;
   the current AI page becomes the ledger.
2. Bindu AI orbits: agents, models and infrastructure as proposed, or a different arrangement.
3. What Buildroom is.
4. Order of work. Suggested: (a) graph read model and task timeline API, (b) Bindu AI
   constellation prototype on real data, (c) River answer marks and task bands, (d) Metro, Glance
   and Atlas enrichments.
5. Whether a design mockup round (static, on recorded real data) comes before the prototype.
