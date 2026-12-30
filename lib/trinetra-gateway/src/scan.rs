//! Reads usage metadata out of a response while it is being forwarded.
//!
//! Nothing here buffers a document or a line: the scanner is a small state machine that keeps only
//! the field it is looking at, and only if that field is on the short list below. Prompts, outputs
//! and tool arguments are stepped over byte by byte and never copied. Memory use is constant,
//! however long a line is and wherever a chunk ends.

use serde_json::{Map, Number, Value};

/// Longest string kept (model names, response ids).
const MAX_STRING: usize = 200;
/// Longest number or field name kept.
const MAX_TOKEN: usize = 64;
/// Most usage fields kept for one document.
const MAX_FIELDS: usize = 64;
/// Deepest nesting followed inside a usage object.
const MAX_USAGE_DEPTH: usize = 3;

/// Top-level numbers of Ollama's own API.
const OLLAMA_FIELDS: [&str; 7] = [
    "prompt_eval_count",
    "prompt_eval_cached_count",
    "eval_count",
    "prompt_eval_duration",
    "eval_duration",
    "load_duration",
    "total_duration",
];

/// What was found in one JSON object.
#[derive(Default)]
pub(crate) struct Doc {
    pub kind: Option<String>,
    pub id: Option<String>,
    pub model: Option<String>,
    pub done: bool,
    /// numeric fields of the usage object, nested as the provider nested them
    pub usage: Map<String, Value>,
    /// Ollama's top-level counters
    pub counters: Map<String, Value>,
    fields: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Root,
    /// the object that wraps id, model and usage in stream events (`response`, `message`)
    Envelope,
    Usage,
}

/// Incremental scanner over a sequence of JSON objects.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // independent flags of the state machine
pub(crate) struct Scanner {
    stack: Vec<Level>,
    /// names of the objects entered below `usage`
    path: Vec<String>,
    /// depth inside a value nobody asked for
    skip: u32,
    in_string: bool,
    escaped: bool,
    expect_key: bool,
    in_scalar: bool,
    capture: bool,
    too_long: bool,
    bad: bool,
    key: Vec<u8>,
    token: Vec<u8>,
    pub doc: Doc,
}

impl Scanner {
    /// Forgets the current document. True if it was cut short or malformed.
    pub fn reset(&mut self) -> bool {
        let unfinished = self.bad || self.in_string || self.skip > 0 || !self.stack.is_empty();
        self.stack.clear();
        self.path.clear();
        self.skip = 0;
        self.in_string = false;
        self.in_scalar = false;
        self.bad = false;
        self.doc = Doc::default();
        unfinished
    }

    pub fn push(&mut self, data: &[u8], on_doc: &mut dyn FnMut(&Doc)) {
        let mut rest = data;
        while let Some((&c, tail)) = rest.split_first() {
            if self.bad {
                return;
            }
            if self.in_string {
                if !self.capture && !self.escaped {
                    // the bulk of every response: text nobody reads
                    match rest.iter().position(|b| matches!(b, b'"' | b'\\')) {
                        None => return,
                        Some(n) => {
                            let (_, from) = rest.split_at(n);
                            self.string_byte(from.first().copied().unwrap_or_default());
                            rest = from.get(1..).unwrap_or_default();
                        }
                    }
                    continue;
                }
                self.string_byte(c);
            } else if self.skip > 0 {
                match c {
                    b'"' => self.start_string(false),
                    b'{' | b'[' => self.skip += 1,
                    b'}' | b']' => self.skip -= 1,
                    _ => {}
                }
            } else {
                self.structure_byte(c, on_doc);
            }
            rest = tail;
        }
    }

    fn start_string(&mut self, capture: bool) {
        self.in_string = true;
        self.escaped = false;
        self.capture = capture;
        self.too_long = false;
        self.token.clear();
    }

    fn string_byte(&mut self, c: u8) {
        if self.escaped {
            self.escaped = false;
        } else if c == b'\\' {
            self.escaped = true;
        } else if c == b'"' {
            self.in_string = false;
            if self.skip == 0 {
                self.end_string();
            }
            return;
        }
        if self.capture {
            if self.token.len() < MAX_STRING {
                self.token.push(c);
            } else {
                self.too_long = true;
            }
        }
    }

    fn end_string(&mut self) {
        if self.expect_key {
            self.key.clear();
            if !self.too_long && self.token.len() <= MAX_TOKEN {
                self.key.extend_from_slice(&self.token);
            }
            return;
        }
        if !self.capture || self.too_long {
            return;
        }
        let Some(text) = unescape(&self.token) else { return };
        match self.key.as_slice() {
            b"type" => self.doc.kind = Some(text),
            b"id" => self.doc.id = Some(text).filter(|t| is_id(t)),
            b"model" => self.doc.model = Some(text).filter(|t| is_label(t)),
            _ => {}
        }
    }

    fn wants_string(&self) -> bool {
        match self.stack.last() {
            Some(Level::Root) => matches!(self.key.as_slice(), b"id" | b"model" | b"type"),
            Some(Level::Envelope) => matches!(self.key.as_slice(), b"id" | b"model"),
            _ => false,
        }
    }

    fn structure_byte(&mut self, c: u8, on_doc: &mut dyn FnMut(&Doc)) {
        let Some(&level) = self.stack.last() else {
            match c {
                b'{' => {
                    self.doc = Doc::default();
                    self.stack.push(Level::Root);
                    self.expect_key = true;
                }
                b'[' => self.skip = 1,
                b' ' | b'\t' | b'\r' | b'\n' => {}
                _ => self.bad = true,
            }
            return;
        };
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => self.end_scalar(level),
            b'"' => {
                let capture = self.expect_key || self.wants_string();
                self.start_string(capture);
            }
            b':' => {
                self.expect_key = false;
                self.token.clear();
            }
            b',' => {
                self.end_scalar(level);
                self.expect_key = true;
            }
            b'{' => self.enter(level),
            b'[' => self.skip = 1,
            b'}' => {
                self.end_scalar(level);
                self.stack.pop();
                if level == Level::Usage {
                    self.path.pop();
                }
                self.expect_key = false;
                if self.stack.is_empty() {
                    on_doc(&self.doc);
                    self.doc = Doc::default();
                }
            }
            b']' => self.bad = true,
            _ => {
                if !self.in_scalar {
                    self.in_scalar = true;
                    self.token.clear();
                }
                if self.token.len() < MAX_TOKEN {
                    self.token.push(c);
                }
            }
        }
    }

    fn enter(&mut self, level: Level) {
        let next = match (level, self.key.as_slice()) {
            (Level::Root | Level::Envelope, b"usage") => Some(Level::Usage),
            (Level::Root, b"response" | b"message") => Some(Level::Envelope),
            (Level::Usage, _) if self.path.len() <= MAX_USAGE_DEPTH => Some(Level::Usage),
            _ => None,
        };
        let Some(next) = next else {
            self.skip = 1;
            return;
        };
        if next == Level::Usage {
            // the first entry stands for the usage object itself
            let Some(name) = field_name(&self.key) else {
                self.skip = 1;
                return;
            };
            self.path.push(name);
        }
        self.stack.push(next);
        self.expect_key = true;
    }

    fn end_scalar(&mut self, level: Level) {
        if !std::mem::take(&mut self.in_scalar) || self.expect_key {
            return;
        }
        match level {
            Level::Root if self.key == b"done" => self.doc.done = self.token == b"true",
            Level::Root => {
                if let Some(name) = OLLAMA_FIELDS.iter().find(|f| f.as_bytes() == self.key)
                    && let Some(n) = number(&self.token)
                {
                    self.doc.counters.insert((*name).to_owned(), Value::Number(n));
                }
            }
            Level::Usage => {
                if self.doc.fields < MAX_FIELDS
                    && let Some(name) = field_name(&self.key)
                    && let Some(n) = number(&self.token)
                {
                    self.doc.fields += 1;
                    let mut at = &mut self.doc.usage;
                    for step in self.path.iter().skip(1) {
                        let slot = at.entry(step.clone()).or_insert_with(|| Value::Object(Map::new()));
                        if !slot.is_object() {
                            *slot = Value::Object(Map::new());
                        }
                        let Some(inner) = slot.as_object_mut() else { return };
                        at = inner;
                    }
                    at.insert(name, Value::Number(n));
                }
            }
            Level::Envelope => {}
        }
    }
}

fn number(token: &[u8]) -> Option<Number> {
    let text = std::str::from_utf8(token).ok()?;
    match text.parse::<u64>() {
        Ok(n) => Some(n.into()),
        Err(_) => text.parse::<f64>().ok().and_then(Number::from_f64),
    }
}

fn unescape(raw: &[u8]) -> Option<String> {
    if !raw.contains(&b'\\') {
        return String::from_utf8(raw.to_vec()).ok();
    }
    let mut quoted = Vec::with_capacity(raw.len() + 2);
    quoted.push(b'"');
    quoted.extend_from_slice(raw);
    quoted.push(b'"');
    serde_json::from_slice(&quoted).ok()
}

/// A usage field's name: an identifier, so that no free text can travel in a field name.
fn field_name(key: &[u8]) -> Option<String> {
    let ok = !key.is_empty() && key.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if ok { String::from_utf8(key.to_vec()).ok() } else { None }
}

/// Identifiers (response ids, request ids, session ids): one word of a plain alphabet.
pub(crate) fn is_id(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

/// Model names: also `/`, `@`, `+`, brackets and spaces, but no control characters.
fn is_label(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

// ───────────────────────────────────────────────── framing

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Format {
    /// one object, however it is laid out
    Json,
    /// one object per line
    Lines,
    /// server-sent events
    Events,
}

pub(crate) enum Found<'a> {
    Doc(&'a Doc),
    /// `data: [DONE]`
    Done,
}

#[derive(Clone, Copy)]
enum Line {
    /// so many bytes of `data:` matched
    Prefix(usize),
    /// just after the colon, where one space is optional
    Space,
    Data,
    Other,
}

/// Splits a response into JSON documents, whatever the chunk boundaries are.
pub(crate) struct Framer {
    format: Format,
    scanner: Scanner,
    line: Line,
    after_cr: bool,
    /// bytes of `[DONE]` matched on this line; `usize::MAX` once it can't be one
    marker: usize,
    /// documents that were malformed or cut short
    pub failures: u64,
}

const PREFIX: &[u8] = b"data:";
const MARKER: &[u8] = b"[DONE]";

impl Framer {
    pub fn new(format: Format) -> Self {
        Self { format, scanner: Scanner::default(), line: Line::Prefix(0), after_cr: false, marker: 0, failures: 0 }
    }

    pub fn push(&mut self, data: &[u8], found: &mut dyn FnMut(Found)) {
        match self.format {
            Format::Json => self.scanner.push(data, &mut |d| found(Found::Doc(d))),
            Format::Lines => {
                for part in data.split_inclusive(|b| *b == b'\n') {
                    self.scanner.push(part, &mut |d| found(Found::Doc(d)));
                    if part.ends_with(b"\n") && self.scanner.reset() {
                        self.failures += 1;
                    }
                }
            }
            Format::Events => self.push_events(data, found),
        }
    }

    fn push_events(&mut self, data: &[u8], found: &mut dyn FnMut(Found)) {
        let mut rest = data;
        while let Some(&c) = rest.first() {
            if std::mem::take(&mut self.after_cr) && c == b'\n' {
                rest = rest.get(1..).unwrap_or_default();
                continue;
            }
            if matches!(c, b'\n' | b'\r') {
                self.after_cr = c == b'\r';
                self.end_line(found);
                rest = rest.get(1..).unwrap_or_default();
                continue;
            }
            let end = rest.iter().position(|b| matches!(b, b'\n' | b'\r')).unwrap_or(rest.len());
            let (mut part, next) = rest.split_at(end);
            rest = next;
            while let Some(&b) = part.first() {
                match self.line {
                    Line::Prefix(n) => {
                        self.line = match PREFIX.get(n) {
                            Some(p) if *p == b && n + 1 == PREFIX.len() => Line::Space,
                            Some(p) if *p == b => Line::Prefix(n + 1),
                            _ => Line::Other,
                        };
                        part = part.get(1..).unwrap_or_default();
                    }
                    Line::Space => {
                        self.line = Line::Data;
                        self.marker = 0;
                        if b == b' ' {
                            part = part.get(1..).unwrap_or_default();
                        }
                    }
                    Line::Data => {
                        for b in part {
                            if self.marker == usize::MAX {
                                break;
                            }
                            self.marker = if MARKER.get(self.marker) == Some(b) { self.marker + 1 } else { usize::MAX };
                        }
                        self.scanner.push(part, &mut |d| found(Found::Doc(d)));
                        part = &[];
                    }
                    Line::Other => part = &[],
                }
            }
        }
    }

    fn end_line(&mut self, found: &mut dyn FnMut(Found)) {
        match self.line {
            // a blank line ends the event
            Line::Prefix(0) => {
                if self.scanner.reset() {
                    self.failures += 1;
                }
            }
            Line::Data if self.marker == MARKER.len() => found(Found::Done),
            // an event's data may continue on another `data:` line
            Line::Data => self.scanner.push(b"\n", &mut |d| found(Found::Doc(d))),
            _ => {}
        }
        self.line = Line::Prefix(0);
        self.marker = 0;
    }
}

// ───────────────────────────────────────────────── provider semantics

/// Whose usage format an endpoint speaks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Api {
    /// Ollama `/api/chat` and `/api/generate`
    Ollama,
    /// Ollama `/api/embed`: one object without a `done` field
    OllamaEmbed,
    Chat,
    Responses,
    Embeddings,
    Anthropic,
}

/// Usage of one request, as far as the provider has stated it.
#[derive(Default)]
pub(crate) struct Tally {
    pub model: Option<String>,
    pub id: Option<String>,
    pub input: Option<u64>,
    pub cached: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
    pub prompt_eval_ms: Option<f64>,
    pub eval_ms: Option<f64>,
    pub load_ms: Option<f64>,
    pub native: Map<String, Value>,
    /// first event that carried generated content
    pub first: bool,
    /// the provider said the answer is complete
    pub complete: bool,
    /// the provider said it gave up (`response.failed`)
    pub failed: bool,
}

fn get(map: &Map<String, Value>, path: &[&str]) -> Option<u64> {
    let (last, parents) = path.split_last()?;
    let mut at = map;
    for p in parents {
        at = at.get(*p)?.as_object()?;
    }
    at.get(*last)?.as_u64()
}

fn set<T>(slot: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *slot = value;
    }
}

fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        match (into.get_mut(k), v) {
            (Some(Value::Object(a)), Value::Object(b)) => merge(a, b),
            _ => {
                into.insert(k.clone(), v.clone());
            }
        }
    }
}

impl Tally {
    pub fn add(&mut self, api: Api, found: &Found) {
        let d = match found {
            Found::Done => {
                self.complete = true;
                return;
            }
            Found::Doc(d) => d,
        };
        set(&mut self.model, d.model.clone());
        set(&mut self.id, d.id.clone());
        let kind = d.kind.as_deref().unwrap_or_default();
        self.first |= match api {
            Api::Anthropic => kind == "content_block_delta",
            Api::Responses => kind.rsplit('.').next() == Some("delta"),
            _ => true,
        };
        let u = &d.usage;
        match api {
            Api::Ollama | Api::OllamaEmbed => {
                let c = &d.counters;
                let ms = |k: &str| c.get(k).and_then(Value::as_f64).map(|ns| ns / 1e6);
                set(&mut self.input, get(c, &["prompt_eval_count"]));
                set(&mut self.cached, get(c, &["prompt_eval_cached_count"]));
                set(&mut self.output, get(c, &["eval_count"]));
                set(&mut self.prompt_eval_ms, ms("prompt_eval_duration"));
                set(&mut self.eval_ms, ms("eval_duration"));
                set(&mut self.load_ms, ms("load_duration"));
                self.complete |= d.done;
                merge(&mut self.native, c);
                return;
            }
            Api::Chat | Api::Embeddings => {
                set(&mut self.input, get(u, &["prompt_tokens"]));
                set(&mut self.cached, get(u, &["prompt_tokens_details", "cached_tokens"]));
                set(&mut self.cache_write, get(u, &["prompt_tokens_details", "cache_write_tokens"]));
                if api == Api::Chat {
                    set(&mut self.output, get(u, &["completion_tokens"]));
                    set(&mut self.reasoning, get(u, &["completion_tokens_details", "reasoning_tokens"]));
                }
            }
            Api::Responses => {
                set(&mut self.input, get(u, &["input_tokens"]));
                set(&mut self.cached, get(u, &["input_tokens_details", "cached_tokens"]));
                set(&mut self.cache_write, get(u, &["input_tokens_details", "cache_write_tokens"]));
                set(&mut self.output, get(u, &["output_tokens"]));
                set(&mut self.reasoning, get(u, &["output_tokens_details", "reasoning_tokens"]));
                self.complete |= matches!(kind, "response.completed" | "response.incomplete" | "response.failed");
                self.failed |= kind == "response.failed";
            }
            Api::Anthropic => {
                set(&mut self.input, get(u, &["input_tokens"]));
                set(&mut self.cached, get(u, &["cache_read_input_tokens"]));
                set(&mut self.cache_write, get(u, &["cache_creation_input_tokens"]));
                set(&mut self.output, get(u, &["output_tokens"]));
                set(&mut self.reasoning, get(u, &["output_tokens_details", "thinking_tokens"]));
                self.complete |= kind == "message_stop";
            }
        }
        merge(&mut self.native, u);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn run(format: Format, api: Api, text: &[u8], chunk: usize) -> (Tally, u64) {
        let mut f = Framer::new(format);
        let mut t = Tally::default();
        for part in text.chunks(chunk) {
            f.push(part, &mut |x| t.add(api, &x));
        }
        (t, f.failures)
    }

    #[test]
    fn every_split_gives_the_same_counts() {
        let sse = "event: message_start\r\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"model\":\"claude-x\",\"content\":[],\"usage\":{\"input_tokens\":12,\"cache_creation_input_tokens\":3,\"cache_read_input_tokens\":900,\"cache_creation\":{\"ephemeral_5m_input_tokens\":3},\"service_tier\":\"standard\",\"output_tokens\":1}}}\r\n\r\n: ping \u{e9}\r\n\r\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"\u{1f600} \\\"usage\\\":{\\\"input_tokens\\\":7} \\\\\"}}\r\n\r\ndata:{\"type\":\"message_delta\",\r\ndata: \"usage\":{\"output_tokens\":42,\"output_tokens_details\":{\"thinking_tokens\":5}}}\r\n\r\ndata: {\"type\":\"message_stop\"}\r\n\r\n";
        for chunk in 1..=sse.len() {
            let (t, bad) = run(Format::Events, Api::Anthropic, sse.as_bytes(), chunk);
            assert_eq!((t.input, t.cached, t.cache_write, t.output, t.reasoning), (Some(12), Some(900), Some(3), Some(42), Some(5)), "chunk {chunk}");
            assert_eq!((t.id.as_deref(), t.model.as_deref(), t.complete, bad), (Some("msg_1"), Some("claude-x"), true, 0));
            assert_eq!(
                Value::Object(t.native),
                serde_json::json!({"input_tokens":12,"cache_creation_input_tokens":3,"cache_read_input_tokens":900,"cache_creation":{"ephemeral_5m_input_tokens":3},"output_tokens":42,"output_tokens_details":{"thinking_tokens":5}})
            );
        }
    }

    #[test]
    fn content_can_not_pose_as_usage() {
        // a tool argument and an answer that contain usage objects, model names and terminal markers
        let line = r#"{"model":"real","message":{"role":"assistant","content":"{\"done\":true,\"eval_count\":9}","tool_calls":[{"function":{"name":"f","arguments":{"usage":{"prompt_tokens":1},"model":"fake","done":true,"eval_count":5}}}]},"done":false}"#;
        let text = format!("{line}\n");
        for chunk in [1, 7, text.len()] {
            let (t, _) = run(Format::Lines, Api::Ollama, text.as_bytes(), chunk);
            assert_eq!((t.model.as_deref(), t.output, t.complete), (Some("real"), None, false));
            assert!(t.native.is_empty());
        }
    }

    #[test]
    fn malformed_line_is_skipped_and_the_next_one_counts() {
        let text = b"{\"model\":\"a\",\"broken\":\"no end\n]garbage\n{\"model\":\"a\",\"done\":true,\"prompt_eval_count\":3,\"eval_count\":4,\"eval_duration\":2500000}\n";
        let (t, bad) = run(Format::Lines, Api::Ollama, text, 5);
        assert_eq!((t.input, t.output, t.eval_ms, bad), (Some(3), Some(4), Some(2.5), 2));
    }

    #[test]
    fn huge_document_and_pretty_printing() {
        let mut text = String::from("{\n  \"id\": \"resp_1\",\n  \"output\": [\"");
        text.push_str(&"x".repeat(3 << 20));
        text.push_str("\"],\n  \"model\": \"org\\/m\",\n  \"usage\": {\n    \"input_tokens\": 10,\n    \"output_tokens\": 20,\n    \"bad key with text\": 3,\n    \"note\": \"free text\",\n    \"cost\": 0.5\n  }\n}");
        let (t, _) = run(Format::Json, Api::Responses, text.as_bytes(), 4096);
        assert_eq!((t.input, t.output, t.model.as_deref()), (Some(10), Some(20), Some("org/m")));
        assert_eq!(Value::Object(t.native), serde_json::json!({"input_tokens":10,"output_tokens":20,"cost":0.5}));
    }

    #[test]
    fn missing_is_unknown_not_zero() {
        let (t, _) = run(Format::Events, Api::Chat, b"data: {\"id\":\"chatcmpl-1\",\"choices\":[],\"usage\":null}\n\ndata: [DONE]\n\n", 3);
        assert_eq!((t.input, t.output, t.complete), (None, None, true));
    }

    #[test]
    fn arbitrary_bytes_do_not_panic() {
        // a fixed pseudo-random sequence over the bytes that drive the state machines
        let alphabet = b"{}[]\",:\\ \n\rdat1.eusag\xff\xc3-";
        let mut x: u32 = 1;
        let bytes: Vec<u8> = (0..200_000)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                alphabet[(x >> 16) as usize % alphabet.len()]
            })
            .collect();
        for format in [Format::Json, Format::Lines, Format::Events] {
            run(format, Api::Anthropic, &bytes, 13);
        }
    }
}
