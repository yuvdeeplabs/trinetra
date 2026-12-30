//! Claude Code's own usage records: `~/.claude/projects/<project>/<session>.jsonl`, with sub-agents in
//! `<session>/subagents/agent-<id>.jsonl`.
//!
//! One API response is written once per content block, each time with the whole usage: rows with the
//! same message id are one call. `input_tokens` leaves out cache reads and writes; reasoning is part
//! of `output_tokens`. Text is skipped by the parser and never leaves this function: only the fields
//! named in the structs below are read.

use super::{Event, FileState, Out, ToolUse, ms};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(borrow, rename = "type")]
    kind: std::borrow::Cow<'a, str>,
    timestamp: Option<String>,
    uuid: Option<String>,
    request_id: Option<String>,
    session_id: Option<String>,
    agent_id: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    entrypoint: Option<String>,
    is_api_error_message: Option<bool>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
    #[serde(default, deserialize_with = "blocks")]
    content: Vec<Block>,
}

#[derive(Deserialize, Default)]
struct Usage {
    input_tokens: Option<i64>,
    cache_creation_input_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    output_tokens_details: Option<OutputDetails>,
    cache_creation: Option<CacheCreation>,
}
#[derive(Deserialize)]
struct OutputDetails {
    thinking_tokens: Option<i64>,
}
#[derive(Deserialize)]
struct CacheCreation {
    ephemeral_1h_input_tokens: Option<i64>,
}

#[derive(Deserialize, Default)]
struct Block {
    #[serde(rename = "type", default)]
    kind: String,
    id: Option<String>,
    name: Option<String>,
    #[serde(default)]
    input: Input,
}
/// The only argument of a tool that is kept: the file it names
#[derive(Deserialize, Default)]
#[serde(default)]
struct Input {
    file_path: Option<serde_json::Value>,
    notebook_path: Option<serde_json::Value>,
}

/// Content is a list of blocks, or plain text (which is skipped).
fn blocks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Block>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum C {
        List(Vec<Block>),
        Other(serde::de::IgnoredAny),
    }
    Ok(match C::deserialize(d)? {
        C::List(v) => v,
        C::Other(_) => vec![],
    })
}

/// Rows that can't hold usage are skipped before parsing (most of a transcript's bytes).
fn relevant(line: &[u8]) -> bool {
    memfind(line, b"\"type\":\"assistant\"")
}

pub(super) fn memfind(hay: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(hay, needle).is_some()
}

pub(super) fn line(line: &[u8], st: &mut FileState, out: &mut Out) {
    if !relevant(line) {
        return;
    }
    let Ok(r) = serde_json::from_slice::<Row>(line) else {
        out.malformed += 1;
        return;
    };
    if r.kind != "assistant" {
        return;
    }
    let (Some(m), Some(t)) = (r.message, r.timestamp.as_deref().and_then(ms)) else { return };
    let model = m.model.unwrap_or_default();
    let error = r.is_api_error_message == Some(true);
    if model == "<synthetic>" && !error {
        return; // text the program wrote itself: no call was made
    }
    let Some(id) = (if error { r.uuid.map(|u| format!("claude-error:{u}")) } else { m.id.clone().or(r.request_id) }) else { return };
    let u = m.usage.unwrap_or_default();
    let known = |v: Option<i64>| if error { None } else { v };
    let local = super::local_model(&model);
    let mut e = Event {
        id: id.clone(),
        t,
        source: "claude_code",
        app: "Claude Code".into(),
        client: r.entrypoint,
        provider: if model.starts_with("claude") { "Anthropic".into() } else if error { "Not stated".into() } else { "Custom endpoint".into() },
        place: if model.starts_with("claude") { "cloud" } else if local { "local" } else { "unknown" },
        model: (!error && !model.is_empty()).then_some(model),
        session: r.session_id.clone(),
        agent: r.agent_id.clone(),
        agent_type: r.agent_id.is_some().then(|| st.agent_type.clone()).flatten(),
        project: r.cwd,
        branch: r.git_branch.filter(|b| !b.is_empty() && b != "HEAD"),
        uncached: known(u.input_tokens),
        cache_read: known(u.cache_read_input_tokens),
        cache_write: known(u.cache_creation_input_tokens),
        cache_write_1h: known(u.cache_creation.and_then(|c| c.ephemeral_1h_input_tokens)),
        output: known(u.output_tokens),
        reasoning: known(u.output_tokens_details.and_then(|d| d.thinking_tokens)),
        status: if error { "error" } else { "ok" },
        // Claude Code doesn't write down whether a plan or an API key paid
        billing: if local { "local" } else { "not_stated" },
        ..Event::default()
    };
    if e.place == "local" {
        e.provider = "Local engine".into();
    }
    out.events.push(e);
    for b in m.content {
        let (true, Some(tid), Some(name)) = (b.kind == "tool_use", b.id, b.name) else { continue };
        let path = [b.input.file_path, b.input.notebook_path].into_iter().flatten().find_map(|v| v.as_str().map(str::to_owned));
        let op = match name.as_str() {
            "Edit" | "MultiEdit" | "NotebookEdit" | "Write" => Some("modify"),
            "Read" => Some("read"),
            _ => None,
        };
        out.tools.push(ToolUse { id: tid, t, event: id.clone(), session: r.session_id.clone(), agent: r.agent_id.clone(), name, path: op.and(path), op });
    }
}

/// The kind of a sub-agent, from the small file next to its transcript.
pub(super) fn agent_type(transcript: &std::path::Path) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Meta {
        agent_type: Option<String>,
    }
    let meta = transcript.with_extension("meta.json");
    if std::fs::metadata(&meta).ok()?.len() > 1 << 20 {
        return None;
    }
    serde_json::from_slice::<Meta>(&std::fs::read(meta).ok()?).ok()?.agent_type
}
