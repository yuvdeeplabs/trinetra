//! Codex's own usage records (command line and IDE extension): `~/.codex/sessions/**/rollout-*.jsonl`.
//!
//! `token_usage_record` holds one response with its id: these add up exactly to the thread's own
//! total. Input includes the cached part; output includes reasoning. Older versions write only
//! `token_count` events, which repeat, miss compaction calls, and in a side chat start from the parent
//! chat's running total: used only when a file has no records, by their last call, never by the total.

use super::{Event, FileState, Out, ToolUse, ms};
use serde::Deserialize;

#[derive(Deserialize)]
struct Row<T> {
    timestamp: Option<String>,
    payload: T,
}
#[derive(Deserialize)]
struct Head {
    #[serde(rename = "type")]
    kind: Option<String>,
}
#[derive(Deserialize)]
struct Meta {
    id: Option<String>,
    session_id: Option<String>,
    cwd: Option<String>,
    originator: Option<String>,
    source: Option<serde_json::Value>,
    thread_source: Option<serde_json::Value>,
    model_provider: Option<String>,
    git: Option<Git>,
}
#[derive(Deserialize)]
struct Git {
    branch: Option<String>,
}
#[derive(Deserialize)]
struct Turn {
    model: Option<String>,
    cwd: Option<String>,
}
#[derive(Deserialize)]
struct Used {
    input_tokens: Option<i64>,
    cached_input_tokens: Option<i64>,
    cache_write_input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    reasoning_output_tokens: Option<i64>,
    total_tokens: Option<i64>,
}
#[derive(Deserialize)]
struct UsageRecord {
    thread_id: Option<String>,
    session_id: Option<String>,
    response_id: Option<String>,
    usage: Used,
}
#[derive(Deserialize)]
struct Count {
    info: Option<Info>,
    rate_limits: Option<Limits>,
}
#[derive(Deserialize)]
struct Info {
    total_token_usage: Used,
    last_token_usage: Used,
}
#[derive(Deserialize)]
struct Limits {
    plan_type: Option<String>,
}
#[derive(Deserialize)]
struct Call {
    name: Option<String>,
    call_id: Option<String>,
}

/// The row's type sits at the start of the line: long rows of other types are never parsed.
fn is(line: &[u8], what: &str) -> bool {
    super::claude::memfind(&line[..line.len().min(320)], format!("\"{what}\"").as_bytes())
}

fn parse<T: serde::de::DeserializeOwned>(line: &[u8], out: &mut Out) -> Option<Row<T>> {
    serde_json::from_slice(line).inspect_err(|_| out.malformed += 1).ok()
}

pub(super) fn line(line: &[u8], st: &mut FileState, out: &mut Out) {
    if is(line, "session_meta") {
        let Some(r) = parse::<Meta>(line, out) else { return };
        let (m, written) = (r.payload, r.timestamp.as_deref().and_then(ms));
        // a forked chat repeats its parent's header after its own: the first one counts
        if st.thread.is_none() {
            st.started = written;
            st.session = m.session_id.or_else(|| m.id.clone());
            st.thread = m.id;
            st.project = m.cwd;
            st.client = m.originator;
            st.branch = m.git.and_then(|g| g.branch);
            st.provider = m.model_provider;
            let spawned = |v: &Option<serde_json::Value>| v.as_ref().is_some_and(|v| v.to_string().contains("subagent"));
            st.agent_type = (spawned(&m.source) || spawned(&m.thread_source)).then(|| "sub-agent".to_owned());
        }
    } else if is(line, "turn_context") {
        if let Some(t) = parse::<Turn>(line, out).map(|r| r.payload) {
            st.model = t.model.or_else(|| st.model.take());
            st.project = t.cwd.or_else(|| st.project.take());
        }
    } else if is(line, "token_usage_record") {
        let Some(r) = parse::<UsageRecord>(line, out) else { return };
        let (Some(id), Some(t)) = (r.payload.response_id, r.timestamp.as_deref().and_then(ms)) else { return };
        st.has_records = true;
        if r.payload.thread_id.is_some() {
            st.thread = r.payload.thread_id;
        }
        if r.payload.session_id.is_some() {
            st.session = r.payload.session_id;
        }
        out.events.push(event(st, id, t, &r.payload.usage));
    } else if is(line, "token_count") {
        let Some(r) = parse::<Count>(line, out) else { return };
        if let Some(plan) = r.payload.rate_limits.and_then(|l| l.plan_type) {
            st.plan = Some(plan);
        }
        let (Some(i), Some(t)) = (r.payload.info, r.timestamp.as_deref().and_then(ms)) else { return };
        let total = i.total_token_usage.total_tokens.unwrap_or(0);
        // rows older than the chat's own header were copied from the chat it was forked from
        if !st.has_records && st.last_total != Some(total) && st.started.is_none_or(|s| t >= s) {
            let id = format!("codex:{}:{total}", st.thread.as_deref().unwrap_or("?"));
            out.events.push(event(st, id, t, &i.last_token_usage));
        }
        st.last_total = Some(total);
    } else if is(line, "function_call") || is(line, "custom_tool_call") {
        let Ok(h) = serde_json::from_slice::<Row<Head>>(line) else { return };
        if !matches!(h.payload.kind.as_deref(), Some("function_call" | "custom_tool_call")) {
            return;
        }
        let Some(r) = parse::<Call>(line, out) else { return };
        if let (Some(name), Some(id), Some(t)) = (r.payload.name, r.payload.call_id, r.timestamp.as_deref().and_then(ms)) {
            out.tools.push(ToolUse { id, t, event: String::new(), session: st.session.clone(), agent: agent(st), name, path: None, op: None });
        }
    }
}

/// A thread that isn't the session's own is an agent of it.
fn agent(st: &FileState) -> Option<String> {
    st.thread.clone().filter(|t| st.session.as_ref() != Some(t))
}

fn event(st: &FileState, id: String, t: i64, u: &Used) -> Event {
    let part = |v: Option<i64>| v.unwrap_or(0);
    let provider = st.provider.as_deref().unwrap_or("");
    let local = matches!(provider, "gpt-oss" | "oss" | "ollama" | "lmstudio") || st.model.as_deref().is_some_and(super::local_model);
    let openai = provider == "openai" && !local;
    Event {
        id,
        t,
        source: "codex",
        app: "Codex".into(),
        client: st.client.clone(),
        provider: if openai { "OpenAI".into() } else if local { "Local engine".into() } else if provider.is_empty() { "Not stated".into() } else { provider.to_owned() },
        place: if openai { "cloud" } else if local { "local" } else { "unknown" },
        model: st.model.clone(),
        session: st.session.clone(),
        agent: agent(st),
        agent_type: st.agent_type.clone(),
        project: st.project.clone(),
        branch: st.branch.clone(),
        uncached: u.input_tokens.map(|i| (i - part(u.cached_input_tokens) - part(u.cache_write_input_tokens)).max(0)),
        cache_read: u.cached_input_tokens,
        cache_write: u.cache_write_input_tokens,
        output: u.output_tokens,
        reasoning: u.reasoning_output_tokens,
        status: "ok",
        billing: if local { "local" } else if st.plan.is_some() { "subscription" } else { "not_stated" },
        ..Event::default()
    }
}
