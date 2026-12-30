# AI token accounting

## Coverage

| Program | How | What is exact | What is missing |
|---|---|---|---|
| Claude Code, plan or API key | Its session records in `~/.claude/projects` | Input, cache read, cache write, output per answer; session, project, branch, agent | Whether a plan or a key paid; its records don't say |
| Codex CLI and IDE, plan or API key | Its session records in `~/.codex/sessions` | Input, cached input, output, reasoning per answer; plan | – |
| Ollama, used directly | Its server log | Prompt, reused prompt and output tokens, durations | Which program asked, and the session. The model, while more than one is loaded |
| Any program through the gateway | Counts in the provider's answer | What the provider states, plus the program | Programs not connected to it |
| Programs that send OpenTelemetry | The local receiver | What they report | Depends on the program |
| llama.cpp and other local engines, used directly | – | – | Tokens unavailable; process, GPU and connections are seen |
| Claude desktop and web, ChatGPT desktop and web | – | – | Tokens unavailable: no local record, and the traffic is encrypted. Their network use is seen |

Nothing is read before the user agrees, source by source. Prompts, answers, tool arguments and credentials are
never stored; of a tool call only its name and, for file tools, the file's path.

## Counting

`total = uncached input + cache read + cache write + output`. Reasoning is part of output and is never added.

- OpenAI counts cached tokens inside the input; Anthropic counts them beside it. Both are brought to the same form.
- One answer is one row, identified by the provider's response id. Claude Code writes an answer in several
  lines with growing counts: the highest is taken.
- Codex: the per-answer records are used, not the running total, which leaves out compaction calls and in a
  side chat includes the parent's use.
- A call seen by both the gateway and Ollama's log is counted once, matched by counts and duration.
- Ollama's OpenAI-compatible response ids are small random numbers and repeat, so they are not used as identity.
- Calls without counts are listed as calls with unknown tokens. They are not zero.

## Price

"At API prices" is what the same calls would cost at the public prices (`tokens/price.rs`, with date and source).
It is not what was paid: under a plan nothing is charged per token. Models without a known price are counted
separately, not as free.

## Checked against independent counts, December 29, 2026

A separate Python script read the same records at the same time.

| Source | Calls | Tokens counted | Difference |
|---|---|---|---|
| Claude Code | 10,643 | 567,578 uncached, 44,573,469 cache write, 2,404,562,544 cache read, 11,911,187 output | 0 in each |
| Codex | 2,896 | 561,658,090 in total | 0 |
| Ollama log | 885 | 786,066 evaluated, 337,918 reused, 359,297 output | not compared with a second count |

The call count of Claude Code includes failed calls that state no tokens; the script counted 10,615 answers with
tokens. Not checked: the providers' own usage pages.
