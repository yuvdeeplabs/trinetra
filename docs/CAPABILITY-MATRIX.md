# Capability matrix

Retrieved 2026-12-29. Public documentation only; nothing was installed or tested.
"not documented" = the pages read do not state it (not proof it is absent). "not checked" = no official page was read for it.

Columns: TM = Windows Task Manager, PE = Process Explorer, SI = System Informer, HW = HWiNFO,
GW = GlassWire, LS = Little Snitch, SN = Sniffnet, ND = Netdata, CC = ccusage, LF = Langfuse,
LL = LiteLLM proxy, HC = Helicone.

## System and network

| Capability | TM | PE | SI | HW | GW | LS | SN | ND | CC | LF | LL | HC |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Per-process CPU / memory | yes [^tmai] | yes [^pev] | partly [^si] | not checked | not documented | not documented | not documented | yes, per app group [^ndapps] | not documented | not documented | not documented | not documented |
| Memory composition | not checked | partly [^pev] | not documented | not checked | not documented | not documented | not documented | partly [^ndapps] | not documented | not documented | not documented | not documented |
| Per-process GPU / VRAM | yes [^tmgpu] | partly [^pev] | partly, usage [^si] | not checked | not documented | not documented | not documented | not checked | not documented | not documented | not documented | not documented |
| Per-app network and history | not checked | not documented | partly, live [^si] | not checked | yes [^gw] | yes [^ls][^lschart] | partly [^sn] | not documented | not documented | not documented | not documented | not documented |
| Long history with zoom | not checked | partly [^sys][^pev] | not documented | not checked | partly [^gw] | yes, up to 1 year [^lschart] | not documented | partly [^ndret] | not documented | not checked | not checked | not checked |
| File activity | not checked | partly, open handles [^pe] | yes [^si] | not checked | not documented | not documented | not documented | partly, per-app I/O [^ndapps] | not documented | not documented | not documented | not documented |

## AI

| Capability | TM | PE | SI | HW | GW | LS | SN | ND | CC | LF | LL | HC |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| AI token accounting from native records | not documented | not documented | not documented | not checked | not documented | not documented | not documented | not documented | yes [^cc] | not documented [^lfagents] | not documented | not documented |
| Local gateway / proxy token accounting | not documented | not documented | not documented | not checked | not documented | not documented | not documented | not documented | not documented | partly [^lfagents] | yes [^llcost] | partly [^hc] |
| Local-engine (Ollama) token counts | not documented | not documented | not documented | not checked | not documented | not documented | not documented | not documented | not documented | partly, if sent in [^lfcost] | yes [^llollama] | not checked |
| Joins an AI call to the process / GPU / network that carried it | not documented | not documented | not documented | not checked | not documented | not documented | not documented | not documented | not documented | not documented | not documented | not documented |

## Operation

| Capability | TM | PE | SI | HW | GW | LS | SN | ND | CC | LF | LL | HC |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Anomaly / insight alerts | not documented | not documented | not documented | not checked | partly, new activity [^gw] | partly, connection alerts [^ls] | partly, custom notifications [^sn] | yes, ML [^ndml] | not documented | not checked | yes [^llperf] | partly, thresholds [^hc] |
| Local-only without account | yes | yes [^pe] | not documented | not checked | not documented | not documented | not documented | yes [^ndagent] | yes [^cc] | not checked | partly, needs database and keys for spend [^llcost] | not checked |
| Needs admin / driver | partly: WDDM 2.0 driver for GPU data [^tmgpu] | partly: own driver, elevation advised [^pev] | not documented | not checked | not documented | not documented | not checked | not documented | not documented | not documented | not documented | not documented |

Task Manager's "local-only" is from it being a built-in Windows tool, not from a page read.

## Trinetra V2 on the same rows

| Capability | Trinetra V2 |
|---|---|
| Per-process CPU / memory; memory composition; GPU / VRAM | yes on Windows; partly on Linux and macOS (`COLLECTOR-COVERAGE.md`) |
| Per-app network and history; long history with zoom | yes |
| File activity | partly: names in chosen folders, the program only with evidence |
| Tokens from native records; local gateway; Ollama counts | yes; yes, optional; yes, from its log |
| Joins an AI call to process / GPU / network | partly: client, engine process, loaded model and time are joined; GPU work is not divided between calls |
| Insight alerts | yes, shown in the app; no notifications |
| Local-only without account | yes |
| Needs admin / driver | only for network capture (Npcap on Windows) |

## Takeaways

- Worth learning: Little Snitch's traffic chart (1 s recent to 1 h over a year; dragging a range filters the connection list and map) [^lschart].
- Worth learning: Netdata's tiered retention (per-second 14 days, per-minute 3 months, per-hour 2 years, size-capped) and on-device anomaly detection [^ndret][^ndml].
- Worth learning: ccusage needs no instrumentation, reading agent CLIs' local logs with cache tokens kept separate [^cc].
- Worth learning: Task Manager warns, via Microsoft's own explanation, that per-process GPU memory does not sum to the total; label shared memory accordingly [^tmgpu].
- Worth learning: LiteLLM's alerts state their baseline and thresholds (for example, spend at least 3x the 7-day daily baseline and $50 higher) [^llperf].
- Gap: none of the pages read documents joining one AI call to the process, GPU load and network traffic that carried it.

[^tmai]: <https://techcommunity.microsoft.com/blog/windows-itpro-blog/task-manager-features-for-visibility-into-ai-workloads/4545150>
[^tmgpu]: <https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/>
[^pe]: <https://learn.microsoft.com/en-us/sysinternals/downloads/process-explorer>
[^pev]: <https://learn.microsoft.com/en-us/shows/defrag-tools/2-process-explorer> (older Microsoft video description)
[^sys]: <https://learn.microsoft.com/en-us/sysinternals/> (v17.2: "persistent process activity history")
[^si]: <https://systeminformer.io/> and <https://github.com/winsiderss/systeminformer>
[^gw]: <https://www.glasswire.com/features/>
[^ls]: <https://obdev.at/products/littlesnitch/index.html>
[^lschart]: <https://help.obdev.at/littlesnitch6/lsm-traffic-chart>
[^sn]: <https://github.com/GyulyVGC/sniffnet>
[^ndagent]: <https://learn.netdata.cloud/docs/netdata-agent/>
[^ndapps]: <https://learn.netdata.cloud/docs/collecting-metrics/processes-and-system-services/applications>
[^ndret]: <https://learn.netdata.cloud/docs/netdata-agent/resource-utilization/disk-&-retention>
[^ndml]: <https://learn.netdata.cloud/docs/netdata-ai/anomaly-detection>
[^cc]: <https://ccusage.com/>
[^lfagents]: <https://langfuse.com/coding-agents>
[^lfcost]: <https://langfuse.com/faq/all/costs-tokens-langfuse>
[^llcost]: <https://docs.litellm.ai/docs/proxy/cost_tracking>
[^llollama]: <https://docs.litellm.ai/docs/providers/ollama> (sample response carries a `usage` object)
[^llperf]: <https://docs.litellm.ai/docs/proxy/alerts/performance>
[^hc]: <https://docs.helicone.ai/features/alerts>

HWiNFO: its official "about" page refused automated fetching (HTTP 403), so that column is unverified.
