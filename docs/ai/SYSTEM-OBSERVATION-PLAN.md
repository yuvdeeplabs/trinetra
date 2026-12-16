# System observation: audit, capability matrix and plan

Owner direction, December 16, 2026 ([PRODUCT-DIRECTION.md](PRODUCT-DIRECTION.md)). Status: the direction is
decided; the phases are a **proposal, nothing built, Phase 0 not started.** v0.5.0-rc.3 is unchanged.
To continue, read section 9.
Each step needs to leave a releasable app behind it.

## 1. Conclusion

The owner's direction fits the network half of the engine and corrects the AI half. Networking already
works the intended way: the system is observed, and each fact carries its evidence. AI uses the same method
for *who talks to which AI service, when, and on which GPU*, but relies on OpenTelemetry for models, tokens,
tools and tasks. Most of the engine can be reused. Four things stand in the way:

1. **The engine lives inside the desktop app.** It ends when the app quits or the user signs out.
2. **The engine crate contains the old Iced interface.** Capture code imports its types, so a headless
   build would still carry graphics, audio and file-dialog libraries.
3. **The strongest Windows collector is normally off.** Kernel events (ETW) need rights the app doesn't have.
4. **AI is recognised by a list** of program names, ports and host names, not by behaviour.

Two limits no architecture removes:

- **Cloud token counts cannot be measured from the operating system.** They are inside encrypted traffic.
  Without the app reporting them they are *unavailable*, or at best a validated estimate.
- **macOS has no open equivalent of ETW or eBPF.** Apple gates it behind signing and entitlements.

## 2. Audit

| Area | Today | Verdict |
|---|---|---|
| Capture, packet parsing, DNS/TLS/QUIC evidence | `src/networking`, `backend/{evidence,quic,services}` | **Reuse** |
| Flow to process (`networking/attribution`) | One `FlowTable` fed by ETW (Windows) or eBPF (Linux), confirmed / inferred / unknown | **Reuse: this is the pattern to extend** |
| Linux privileges | Two helpers with only the capabilities they need, dropped after start | **Reuse as the model for every platform** |
| Interface accounting, 5-minute history, 90-day totals | Own threads, SQLite, one-writer lock | **Reuse**; needs a machine-wide location and a node id |
| CPU, memory, GPU (`hw.rs`, `gpu.rs`) | `GpuSource` interface, bounded cost, per-process GPU on Windows | **Reuse**; add per-process GPU on Linux |
| AI answer detection (`detect.rs`, `loopback.rs`) | Headers and timing only, local engines | **Reuse**; only catalogue ports are watched |
| AI recognition (`catalog.rs`, `AI_PROCESSES` in `hw.rs`) | Two separate fixed lists | **Refactor** into one behaviour-based recogniser; the list becomes one signal |
| AI graph and usage (`graph.rs`, `usage.rs`) | Pure functions with evidence per edge; models, tools and tokens exist only from telemetry | **Refactor**: observed facts first, telemetry attached to them |
| OpenTelemetry receiver | Local, scrubbed, bounded | **Reuse as optional enrichment** |
| Process identity | Name or PID | **Refactor**: boot, PID and start time, so a reused PID is never confused |
| Engine API | 88 Tauri commands over shared memory and process-wide statics | **Refactor** into one typed API that also works between processes |
| Crate layout | `sniffnet` = engine plus about 23,000 lines of old interface, not optional | **Refactor**: split out an engine crate |
| Background service, installer rights, headless build, node identity, node protocol | None | **Build** |

## 3. Target

```
 OS service or helper (least privilege, small, no network access)
   ETW / eBPF / capture ──► typed events, bounded queue, lost events counted
                                   │ local pipe or socket, access-controlled
 trinetrad (no admin rights, owns the databases, runs without a user signed in)
   sources ► identity ► recognition ► correlation ► history ► engine API
                                   │
        ┌──────────────┬───────────┴───────────┬──────────────────────┐
   desktop app     command line         optional OTLP input     other Trinetra nodes
```

- **Source:** one collector on one node. It states what it measures, its status and reason, its cost and
  how many events it lost. Today's `GpuSource` and `CollectorStatus` generalise into this.
- **Values** keep today's labels: observed, reported, inferred, estimated, unknown. For tokens the interface
  shows **measured** (a counter from the engine, or reported by the app, and which), **estimated** (method
  and tested error) or **unavailable** (reason). They are never added together.
- **Fallback:** without the service, the desktop app runs the engine in-process, as rc.3 does.
- **A machine-wide service sees every user's activity.** Reading it must be limited to administrators and
  approved users. This is new: rc.3 stores data per user.

## 4. Platform capability matrix

**T** tested on a real or CI machine · **S** implemented, not run there · **B** to build · **U** unavailable

| Capability | Windows desktop | Windows Server | Linux desktop | Linux headless | macOS |
|---|---|---|---|---|---|
| Traffic per app (packets) | T, needs Npcap | S | S | T | T (CI) |
| Connection to process, kernel-confirmed | T, only as administrator | B with service | S | T, outgoing TCP | U without a Network Extension |
| Connection to process, socket table | T | S | S | T, own user | T (CI), own user |
| Bytes per process without packet capture | B, ETW | B, ETW | B, eBPF | B, eBPF | U without a Network Extension |
| Process start and exit as events | B, ETW | B, ETW | B, eBPF | B, eBPF | U without Endpoint Security; polling works |
| CPU and memory | T | S | S | T (CI) | T (CI) |
| GPU use | T, any vendor | S | S, NVIDIA and AMD; Intel unknown | S | S; T on virtual GPUs |
| GPU use per process | T | S | B, DRM; NVIDIA lists holders | same | U |
| Known inference engines | T | S | S | S | S |
| Unknown engines, by behaviour | B | B | B | B | B, fewer signals |
| Local answers from loopback timing | T, Ollama | S | S | S | S |
| Token counters from engines | B | B | B | B | B |
| System events (sleep, crash, driver reset) | B | B | B | B | B, limited |
| Runs with the window closed | T | S | S | n/a | S |
| Runs with nobody signed in | B | B | B | B | B |
| Consolidated with other nodes | B | B | B | B | B |

**Permissions, granted once at installation**

| Platform | Needed | Basis |
|---|---|---|
| Windows | An administrator installs a service. Microsoft lists Performance Log Users and services running as LocalService among those allowed to [enable providers](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-enabletraceex2), so full administrator rights may not be needed at run time. | Documented in general; **not tested** for the kernel providers |
| Linux | Package installs a systemd unit; `CAP_BPF` and `CAP_PERFMON` ([kernel 5.8 and later](https://lwn.net/Articles/822362/)), `CAP_NET_RAW` for capture | Already used by the helpers |
| macOS | Capture access as today. Process events need Apple's [Endpoint Security entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.endpoint-security.client); it [leaves out network events](https://developer.apple.com/forums/thread/748407), for which Apple points to a Network Extension | Approval is Apple's decision, and developers report long waits |

**Npcap limits server and multi-node use.** The free edition allows
[five systems](https://raw.githubusercontent.com/nmap/npcap/master/LICENSE), may not be redistributed and has
[no silent install](https://npcap.com/oem/). If ETW can supply traffic per process, Npcap becomes an optional
extra for packet detail.

## 5. Tokens: what is really available

| Source | Result | Status |
|---|---|---|
| vLLM `/metrics` | Prompt and generated token totals ([docs](https://docs.vllm.ai/en/v0.9.0/usage/metrics.html)) | Measured; per engine, not per app |
| llama.cpp `/metrics` | Same, only if started with [`--metrics`](https://www.simplified.guide/llama-cpp/server-enable-metrics) | Measured when on, otherwise unavailable |
| Ollama | The installed 0.40.21 answers 404 on `/metrics`; a [pull request](https://github.com/ollama/ollama/pull/18508) is open. `/api/ps` lists loaded models. | No counter today |
| Local streaming rhythm (headers only) | Ollama's own API: 214 bursts for 215 tokens, one run. Through its Anthropic-style API: 133 for 569 and 144 for 232. | Estimate, possible for the first format only; **wrong for the second** |
| Usage figures at the end of a local, unencrypted answer | Exact counts, without configuring any app | Would mean reading part of the payload: decision 2 |
| App telemetry (Claude Code, Codex) | Exact, per call | Reported, optional |
| Cloud services without telemetry | Encrypted | **Unavailable.** Reading memory or hooking TLS would expose prompts: excluded |

Always measurable without any of this: which program uses which engine, when, for how long, time to first
output, GPU time and energy (estimated).

## 6. Plan

Windows first, with Linux headless tested in step, because it proves there is no hidden dependency on a UI.

| Phase | Work | Done when |
|---|---|---|
| **0. Prove the unknowns** (in `experiments/`, no change to `src/`) | ETW kernel providers under a restricted service account; ETW bytes against capture and interface counters; event loss and CPU cost under load; eBPF for incoming TCP, UDP and process events; token estimates over several engines and APIs; what macOS shows without entitlements | Each question has a measured answer and a go or no-go |
| **1. Separate the engine** | Engine crate with no interface dependencies; process-wide statics moved into an engine object; one typed API | The app behaves the same, existing tests pass, and the engine builds and runs on a Linux server without graphics libraries |
| **2. Sources and recognition** | The `Source` contract around today's collectors; stable process identity; one behaviour-based AI recogniser (GPU compute, loaded inference libraries, listening port, traffic shape, name); observed facts stored so they survive a restart | An engine missing from the catalogue is found; false positives measured on ordinary games and browsers |
| **3. Background engine** | `trinetrad` as Windows service and systemd unit; access-controlled local connection; permissions in installer and onboarding; per-user data **copied**, never moved | Recording continues with nobody signed in; uninstall is clean; without the service the app works as rc.3 |
| **4. Native collectors** | Windows: ETW process, network and DNS events. Linux: wider eBPF, per-process GPU. macOS: best unprivileged level, each gap stated. System events. | Matrix rows move from B to T, each with measured cost |
| **5. Tokens and AI Bindu** | Engine counters, validated estimates, the three labels; Bindu built from observed facts, with telemetry adding detail | With no app configured, a local run shows program, engine, GPU and timing, and tokens wherever the engine exposes them |
| **6. Sources across machines** | A key per node; pairing with a one-time code confirmed on both sides; TLS 1.3 with pinned keys over the existing network; no listening port until turned on; summaries shared by default, never packets; each node keeps its own data and can revoke access | Two machines consolidate without counting a byte twice, tolerate clock differences and disconnection, and a request on one is matched to the GPU work on the other |

macOS daemon packaging follows phase 4, once signing is settled. The node id and time source are added to the
data model in phase 2, so phase 6 needs no second migration.

**Limits kept throughout:** today's idle cost (about 2 % of one core, 69 MB) is the budget. Every queue is
bounded and reports what it dropped. No prompts, credentials, command lines or file contents by default.
Discovery uses system events, not other programs' memory.

**Out of scope:** a built-in VPN (owner). Nodes use whatever network already connects them.

## 7. Main risks

| Risk | Handling |
|---|---|
| ETW volume on busy servers | Measured in phase 0; count in the collector, forward totals |
| A privileged service is a target | Small collector, no network access, separate from the node protocol, security review before release |
| Migration damages history | Copy, verify, keep the original; rc.3 can still open its own data |
| Behaviour-based recognition mistakes a game for AI | Inferred, with reasons shown; several signals required |
| Work breaks rc.3 | New branch from tag `v0.5.0-rc.3`; fixes to rc.3 stay possible on the current one |

## 8. Owner decisions

1. **Windows service.** Allow an optional, one-time administrator install? Today's rules say no new
   privileges and no mandatory privileged collector. *Recommended: yes, optional, interface still unprivileged.*
   Needed before phase 3.
2. **Usage figures in local answers.** Allow Trinetra to read only the token numbers from unencrypted local
   traffic, discarding the rest in memory? *Recommended: opt-in, off by default.* Needed before phase 5.
3. **Apple.** Request the entitlements? Needs an Apple developer membership in the owner's name.
   *Recommended: after phase 0 shows what is missing without them.*

## 9. Resume here

**State at the close of December 16, 2026.** v0.5.0-rc.3 is published from tag `v0.5.0-rc.3` (`9ab994c`) as a
Windows pre-release; v0.2.0 is Latest. Branch `experimental/ai-observability`, not merged into `main`. The commits
after `a321b70` are documentation only and **local, not pushed**. CI was green on Windows, Linux and macOS at `a321b70`.

**Next step, only when the owner says so:** create a branch from tag `v0.5.0-rc.3`, bring these documents along,
and run Phase 0 in `experiments/` without changing `src/`. The three decisions in section 8 are open; none
blocks Phase 0.

**Outstanding investigations**

1. Can ETW Kernel-Network, Kernel-Process and DNS-Client run under LocalService or Performance Log Users? The
   collector (`src/networking/attribution/etw.rs`) has only worked as administrator. What does it cost, and how
   many events are lost under load?
2. Do ETW byte counts agree with capture and interface counters? If so, Npcap becomes optional. Is Packet
   Monitor, built into Windows Server, usable for packet detail?
3. eBPF beyond outgoing TCP (`linux-ebpf/src/bpf/connect.bpf.c`): incoming TCP, UDP, process events. Which
   distributions ship the needed kernel type data (BTF)? Not checked.
4. Why do streaming bursts match tokens on Ollama's own API but not its Anthropic-style API? Compare more
   engines before showing any estimate. The section 5 figures are single runs of `qwen3.5:9b` on Ollama 0.40.21.
5. Has Ollama merged its metrics pull request? Do LM Studio and others expose counters? Not checked.
6. What does macOS show without entitlements?

**Known gaps in the current app that this plan addresses:** models, tools and tokens appear only for programs that
send telemetry; after a restart a model's place is inferred, because its link to an engine is kept in memory
only; unknown engines are not recognised; recording stops when the app quits. The rest:
[KNOWN-ISSUES.md](../KNOWN-ISSUES.md).
