# Local AI gateway

An optional part of Trinetra (crate `lib/trinetra-gateway`) that sits between an AI client and its
provider on this computer. It forwards requests and answers unchanged and records usage metadata:
which client and process asked, which model answered, how many tokens, how long it took. It is a
library inside the app: no Python, no Docker, no second program, no account.

It is for clients whose usage can't be known otherwise. Claude Code and Codex CLI keep exact usage
records of their own, so they don't need it.

## Address and access

`http://127.0.0.1:PORT/k/<client key>/<upstream id>/<original path>`

The key is part of the path because many clients let you set a base URL and nothing else. It
authenticates the client and says which one it is. It is a local secret, not a provider key: the
provider's own key stays in the client and passes through in its usual header.

- Listens on 127.0.0.1 only.
- An unknown key gets 401; every other unknown route gets 404. Neither answer mentions a valid route.
- Requests with an `Origin` header or a `Host` other than this computer get 404, and there are no
  CORS headers: a web page can't use the gateway, not even through DNS rebinding. Desktop apps
  that call the provider from a browser window (and so send `Origin`) can't use it either.
- At most 256 connections at once (more wait), 64 KB and 128 request headers, idle connections
  closed after 90 s.
- Other programs of the same user can read a client's configuration file and so its key. The key
  identifies clients; it isn't protection against software already running as you.

## Forwarding

Bodies pass byte for byte and chunk by chunk, both ways. Header names keep their spelling. The
gateway changes only this:

- `Host` is set to the upstream's.
- Headers that concern a single connection are removed (`Connection` and what it names,
  `Keep-Alive`, `Transfer-Encoding`, `TE`, `Upgrade`, `Proxy-*`). Bodies are chunked again as needed.
  Trailers pass if the client asked for them and the upstream announced them.
- WebSocket upgrades aren't supported.

There are no retries of any kind, no redirects followed, no decompression and no system proxy
(`HTTP_PROXY` is ignored: a proxy would be another party that sees the traffic). If your network
needs a proxy to reach a cloud provider, that upstream is unreachable through the gateway. Upstream
connections use HTTP/1.1; TLS certificates are checked by the operating system's verifier.

Connection set-up is limited to 15 s. Answers have no time limit: a model may take minutes to load.
When a client hangs up, the upstream connection is closed at once, so the provider can stop.

If there is no answer from the upstream, the client gets a 502 in the provider's own error format.

## What is recorded

One event per request to these endpoints. Other requests (model lists, token counting, files) pass
without an event and are only counted.

| API | Endpoints | Counts from |
|---|---|---|
| Ollama | `/api/chat`, `/api/generate`, `/api/embed` | the final object |
| OpenAI and compatible | `/v1/chat/completions`, `/v1/completions`, `/v1/responses`, `/v1/embeddings` | the last `usage`; for Responses `response.completed`, `.incomplete` or `.failed` |
| Anthropic | `/v1/messages` | `message_start`, then the cumulative `message_delta` |

Ollama upstreams are also accounted for the OpenAI and Anthropic styles that Ollama serves.

An event holds: client id and name, process (if found), upstream, endpoint template, times, status,
requested and answering model, response id, request id, session id (only from
`x-claude-code-session-id`, `session_id`, `session-id`, `x-session-id`), the SDK's retry count, token
counts, Ollama's durations, and the numeric fields of the usage object.

**Never recorded, logged or put in an error:** prompts, answers, tool arguments, error bodies, other
header values, keys, query strings, paths as sent. The parser steps over text without copying it.
Tests place marker strings in all of these and search every event, statistic and error for them.

### What the counts mean

A count the provider didn't state is unknown, never 0.

| Provider | `input` | Cached tokens |
|---|---|---|
| Anthropic | without cached tokens | on top: `cache_read_input_tokens`, `cache_creation_input_tokens` |
| OpenAI | all input tokens | part of `input`: `cached_tokens`, `cache_write_tokens` |
| Ollama's own API | the whole prompt | part of `input`: `prompt_eval_cached_count` |

`input_includes_cache` says which case applies. For Ollama, the
[API reference](https://docs.ollama.com/api/usage) doesn't say outright whether `prompt_eval_count`
includes cached tokens. Its [metrics page](https://docs.ollama.com/metrics) counts prompt tokens
"including cached ones", and its source subtracts the cached count from the total to fill
Anthropic's `input_tokens`
([anthropic.go](https://github.com/ollama/ollama/blob/main/anthropic/anthropic.go)). Versions
without `prompt_eval_cached_count` leave the cached part unknown.
OpenAI: [prompt caching](https://developers.openai.com/api/docs/guides/prompt-caching).
Reasoning tokens are part of `output`; for Anthropic they are
[`output_tokens_details.thinking_tokens`](https://platform.claude.com/docs/en/build-with-claude/thinking/pricing).

### Status

`Ok`; `HttpError` with the code; `Cancelled` (the client left first: counts are what was known by
then, so `output` is a lower bound); `UpstreamUnreachable`; `Interrupted` (the upstream broke off, ended
a stream without its last event, or the gateway was stopped).

### Known gaps

- **Compression is turned off for inference requests.** `Accept-Encoding` becomes `identity`, because counts can
  only be read from an uncompressed answer. If a provider compresses anyway, the answer is passed on as it is, the
  event has no counts, and `unparsed_encoded` goes up.
- Streamed chat completions carry usage only if the client asked for it
  (`stream_options.include_usage`). The gateway doesn't add it.
- A chat completions stream that ends early but cleanly counts as `Ok`: not every compatible server
  sends `[DONE]`.
- The requested model is unknown if it isn't within the first 256 KB of the request, or the request is
  compressed.
- Anthropic's `usage.iterations` (compaction, advisor calls) is a list and isn't recorded; its tokens
  are not in the totals.
- `streaming` describes the answer: it is false for requests that failed before one.

## Accounting can't slow inference

Events go into a bounded queue without waiting; if it is full they are dropped and counted. The
process lookup runs on its own thread, and only the finished event waits for it (at most 2 s). A
defect in the parser stops the accounting of that answer, not the answer. Memory per request is
constant, whatever the length of a line.

Measured on the Windows development machine, unoptimized build, fake upstream on loopback:

| | Direct | Through the gateway | Added (median) |
|---|---|---|---|
| Request, median / 95th percentile | 0.15 / 0.24 ms | 0.52 / 0.80 ms | 0.37 ms |
| Streamed chunk, median / 95th percentile | 0.22 / 0.30 ms | 0.36 / 0.44 ms | 0.14 ms |

## Connecting clients

| Client | How |
|---|---|
| Continue | Automatic, after a preview: `apiBase` of the Ollama models in `~/.continue/config.yaml` |
| OpenAI SDKs | `OPENAI_BASE_URL=…/<upstream>/v1` |
| Anthropic SDKs | `ANTHROPIC_BASE_URL=…/<upstream>` |
| Aider | `OPENAI_API_BASE=…/<upstream>/v1` or `OLLAMA_API_BASE=…/<upstream>` |
| Ollama CLI | `OLLAMA_HOST=…/<upstream>`, in that terminal only: the Ollama server reads the same variable as its listen address |
| Codex CLI, Claude Code | Not offered: their own records are exact. For Claude Code another base URL can also affect a subscription login |

For Continue, only the needed lines change. The preview masks keys and unknown values. A backup is
written first (on Linux and macOS readable only by you; on Windows it has the rights of its folder).
The backup is a full copy, including any keys in the file; it is removed once the exact file is back. Restoring gives back the exact file, or, if
it was edited since, reverts only the gateway's lines. Ollama models on another computer are left
alone. Layouts that can't be edited safely (inline lists, anchors) are refused. While the gateway is
off, connected models don't answer.

## Why not an existing gateway

Looked at in December 2026:

| | Needs | Licence | Why not |
|---|---|---|---|
| [LiteLLM](https://github.com/BerriAI/litellm) | Python 3.10 or later | MIT, except `enterprise/` | A Python runtime to package and update. It is made to translate between providers, which is more than forwarding unchanged. |
| [Bifrost](https://github.com/maximhq/bifrost) | A separate Go program | Apache 2.0 | A second process with its own configuration; made for routing, failover and budgets. |
| [Portkey gateway](https://github.com/Portkey-AI/gateway) | Node.js | MIT | A JavaScript runtime; the latest release found was from January 2026. |

All three do much more than Trinetra needs. What it needs is small: forward bytes, read the usage
object, never keep content. The crate uses hyper, hyper-util (MIT), hyper-rustls and rustls
(Apache 2.0, ISC or MIT), which the app already contained.

## Testing

`cargo test -p trinetra-gateway` runs without a network. Ignored tests, one at a time:
`overhead` (the table above), `https_upstream` (a GET to example.com) and `live_ollama` (two tiny
requests, only to a model that is already loaded).

| | Status |
|---|---|
| Fake upstreams for all three APIs, errors, cancellation, limits | tested on Windows |
| HTTPS upstream | tested on Windows |
| Ollama command line through the gateway (`ollama ps`) | tested on Windows |
| Continue, Aider and the SDKs with their real programs | not run |
| Ollama with a real model | not run yet: no model was loaded |
| Real OpenAI and Anthropic answers | not run: it would cost money. Formats are from their documentation |
| Linux and macOS | supported, not run |
