//! Usage Explorer, AI side: stored telemetry and stored AI traffic summed into the caller's time
//! bins and every dimension at once, so the UI can group and filter without another query.
//!
//! Two accounts that are never mixed:
//! * model calls and tool calls **reported** by AI software (OTLP, kept 30 days): tokens, costs;
//! * **network evidence** (kept 90 days): bytes to AI services and answers seen from packet timing.
//!
//! An absent token count, duration or cost is counted as unknown, never added as zero.

use super::telemetry::attrib::{self, Billing, ModelCall};
use super::telemetry::{self, Record};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Bins of one query.
pub const MAX_BINS: usize = 1_000;
/// Telemetry records read by one query (the store keeps at most this many).
const MAX_RECORDS: i64 = telemetry::MAX_RECORDS;
/// Cells returned per table; the smallest are dropped beyond it and `truncated` says so.
const MAX_CELLS: usize = 20_000;

/// Model calls of one bin with the same application, provider, model, place and billing.
#[derive(Clone, Debug, Default, Serialize)]
pub struct CallCell {
    pub bin: usize,
    /// The program that reported the call (OTLP service name)
    pub app: String,
    pub provider: String,
    /// None: not reported
    pub model: Option<String>,
    /// `local` (this computer or network), `cloud`, or `unknown`
    pub place: &'static str,
    pub billing: &'static str,
    pub calls: u64,
    pub failed: u64,
    /// Sums over the calls that stated a count; None when none did. `inp` leaves out cached input.
    pub inp: Option<u64>,
    pub out: Option<u64>,
    pub cached: Option<u64>,
    /// Calls that stated no input, output or cached count
    pub inp_unknown: u64,
    pub out_unknown: u64,
    pub cached_unknown: u64,
    /// Cost stated by the software
    pub usd_reported: Option<f64>,
    /// Price table applied to reported tokens
    pub usd_estimated: Option<f64>,
    /// Calls that should have a price but none is known (local and web calls aren't counted)
    pub usd_unknown: u64,
    pub ms: Option<f64>,
    pub timed: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ToolCell {
    pub bin: usize,
    pub app: String,
    pub tool: String,
    pub server: Option<String>,
    pub calls: u64,
    pub failed: u64,
    pub ms: Option<f64>,
    pub timed: u64,
}

/// Network evidence of one bin (stored per hour).
#[derive(Clone, Debug, Default, Serialize)]
pub struct TrafficCell {
    pub bin: usize,
    pub app: String,
    pub service: String,
    pub provider: String,
    /// `local`, `remote` (your network) or `cloud`
    pub place: String,
    /// None: not measured (traffic to an engine on this computer is seen as answers only)
    pub bytes_in: Option<u64>,
    pub bytes_out: Option<u64>,
    /// Answers inferred from packet timing
    pub answers: u64,
    /// The service was recognised by name or process at least once (otherwise inferred from a port)
    pub observed: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AiUsage {
    pub calls: Vec<CallCell>,
    pub tools: Vec<ToolCell>,
    pub traffic: Vec<TrafficCell>,
    /// Oldest stored telemetry record and traffic hour (unix seconds); None: nothing stored
    pub reported_since: Option<i64>,
    pub traffic_since: Option<i64>,
    pub truncated: bool,
}

/// Bin of `t` in ascending `bounds` (n+1 edges for n bins).
fn bin_of(bounds: &[i64], t: i64) -> Option<usize> {
    let k = bounds.partition_point(|b| *b <= t);
    (k > 0 && k < bounds.len()).then(|| k - 1)
}

/// Whether `bounds` are usable: 2 to [`MAX_BINS`]+1 strictly ascending unix seconds.
///
/// # Errors
/// When they are not.
pub fn check_bounds(bounds: &[i64]) -> Result<(), String> {
    if bounds.len() < 2 || bounds.len() > MAX_BINS + 1 || bounds.windows(2).any(|w| w[0] >= w[1]) {
        return Err(format!("the time range must have 1 to {MAX_BINS} ascending periods"));
    }
    Ok(())
}

fn tag(b: Billing) -> &'static str {
    match b {
        Billing::Charged => "charged",
        Billing::Subscription => "subscription",
        Billing::Web => "web",
        Billing::Local => "local",
        Billing::Unknown => "unknown",
    }
}

fn plus<T: std::ops::Add<Output = T>>(sum: &mut Option<T>, v: T) {
    *sum = Some(match sum.take() {
        Some(x) => x + v,
        None => v,
    });
}

#[allow(clippy::cast_precision_loss)]
fn millis(ts: i64, te: i64) -> Option<f64> {
    // some agents report only the end of a call: its duration is unknown, not zero
    (te > ts).then(|| (te - ts) as f64 / 1e6)
}

fn call_cells(calls: &[ModelCall], bounds: &[i64]) -> Vec<CallCell> {
    let mut by: BTreeMap<(usize, &str, &str, Option<&str>, &str), CallCell> = BTreeMap::new();
    for c in calls {
        let Some(bin) = bin_of(bounds, c.ts / 1_000_000_000) else { continue };
        let billing = tag(c.billing);
        let place = match c.billing {
            Billing::Local => "local",
            Billing::Charged | Billing::Subscription | Billing::Web => "cloud",
            Billing::Unknown => "unknown",
        };
        let e = by.entry((bin, &c.service, &c.provider, c.model.as_deref(), billing)).or_insert_with(|| CallCell {
            bin,
            app: c.service.clone(),
            provider: c.provider.clone(),
            model: c.model.clone(),
            place,
            billing,
            ..CallCell::default()
        });
        e.calls += 1;
        e.failed += u64::from(!c.ok);
        for (known, v, sum, unknown) in [
            (c.stated.0, c.new_inp, &mut e.inp, &mut e.inp_unknown),
            (c.stated.1, c.out, &mut e.out, &mut e.out_unknown),
            (c.stated.2, c.cached, &mut e.cached, &mut e.cached_unknown),
        ] {
            if known {
                plus(sum, v);
            } else {
                *unknown += 1;
            }
        }
        if !matches!(c.billing, Billing::Local | Billing::Web) {
            match c.cost {
                Some(x) if c.how == "ESTIMATED" => plus(&mut e.usd_estimated, x),
                Some(x) => plus(&mut e.usd_reported, x),
                None => e.usd_unknown += 1,
            }
        }
        if let Some(ms) = millis(c.ts, c.te) {
            plus(&mut e.ms, ms);
            e.timed += 1;
        }
    }
    by.into_values().collect()
}

fn tool_cells(tools: &[attrib::Tool], bounds: &[i64]) -> Vec<ToolCell> {
    let mut cells: BTreeMap<(usize, &str, &str), ToolCell> = BTreeMap::new();
    for t in tools {
        let Some(bin) = bin_of(bounds, t.ts / 1_000_000_000) else { continue };
        let e = cells.entry((bin, &t.service, &t.name)).or_insert_with(|| ToolCell {
            bin,
            app: t.service.clone(),
            tool: t.name.clone(),
            server: t.mcp_server.clone(),
            ..ToolCell::default()
        });
        e.calls += 1;
        e.failed += u64::from(!t.ok);
        if let Some(ms) = millis(t.ts, t.te) {
            plus(&mut e.ms, ms);
            e.timed += 1;
        }
    }
    cells.into_values().collect()
}

/// Records that can be a model call or a tool call in `[from, to)` seconds.
fn relevant(c: &Connection, from: i64, to: i64) -> rusqlite::Result<Vec<Record>> {
    let mut st = c.prepare(
        "select kind, ts_ns, end_ns, service, name, span_id, parent_id, session_id, task_id, attrs, status from record
         where (ts_ns >= ?1 or name = 'codex.conversation_starts') and ts_ns < ?2 and kind in ('span', 'event') and (
           name = 'codex.conversation_starts' or
           name in ('claude_code.llm_request', 'api_request', 'claude_code.api_request', 'codex.sse_event', 'claude_code.tool')
           or name like 'chat %' or name like '%tool_result' or attrs like '%gen_ai.operation.name%' or attrs like '%mcp.method.name%')
         order by ts_ns limit ?3",
    )?;
    let rows = st.query_map(params![from.saturating_mul(1_000_000_000), to.saturating_mul(1_000_000_000), MAX_RECORDS], |r| {
        Ok(Record {
            kind: if r.get::<_, String>(0)? == "span" { "span" } else { "event" },
            ts_ns: r.get(1)?,
            end_ns: r.get(2)?,
            service: r.get(3)?,
            name: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            trace_id: None,
            span_id: r.get(5)?,
            parent_id: r.get(6)?,
            session_id: r.get(7)?,
            task_id: r.get(8)?,
            attrs: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default(),
            status: r.get(10)?,
        })
    })?;
    rows.collect()
}

/// Key of one traffic cell: bin, app, service, provider, place.
type TrafficKey = (usize, String, String, String, String);

fn traffic_cells(c: &Connection, bounds: &[i64]) -> rusqlite::Result<Vec<TrafficCell>> {
    let (from, to) = (bounds[0], bounds[bounds.len() - 1]);
    let mut cells: BTreeMap<TrafficKey, TrafficCell> = BTreeMap::new();
    let fresh = |k: &TrafficKey| TrafficCell {
        bin: k.0,
        app: k.1.clone(),
        service: k.2.clone(),
        provider: k.3.clone(),
        place: k.4.clone(),
        ..TrafficCell::default()
    };
    let mut st = c.prepare("select hour, app, service, provider, location, bytes_in, bytes_out, observed from usage where hour >= ?1 and hour <= ?2")?;
    let mut rows = st.query([from.div_euclid(3600), to.div_euclid(3600)])?;
    while let Some(r) = rows.next()? {
        let Some(bin) = bin_of(bounds, r.get::<_, i64>(0)? * 3600) else { continue };
        let key = (bin, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
        let e = cells.entry(key).or_insert_with_key(fresh);
        plus(&mut e.bytes_in, u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0));
        plus(&mut e.bytes_out, u64::try_from(r.get::<_, i64>(6)?).unwrap_or(0));
        e.observed |= r.get::<_, i64>(7)? != 0;
    }
    let mut st = c.prepare("select start_us, app, service, provider, location from answer where start_us >= ?1 and start_us < ?2")?;
    let mut rows = st.query([from.saturating_mul(1_000_000), to.saturating_mul(1_000_000)])?;
    while let Some(r) = rows.next()? {
        let Some(bin) = bin_of(bounds, r.get::<_, i64>(0)? / 1_000_000) else { continue };
        let key = (bin, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get(2)?, r.get(3)?, r.get(4)?);
        cells.entry(key).or_insert_with_key(fresh).answers += 1;
    }
    Ok(cells.into_values().collect())
}

/// AI usage of the bins between consecutive `bounds` (unix seconds).
///
/// # Errors
/// When the bounds are invalid or the database can't be read.
pub fn ai_usage(db: &Path, bounds: &[i64]) -> Result<AiUsage, String> {
    check_bounds(bounds)?;
    if !db.exists() {
        return Ok(AiUsage::default());
    }
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let _ = c.busy_timeout(std::time::Duration::from_secs(3));
    // tables appear with the first use of AI tracking: without them nothing was ever stored
    let has = |t: &str| {
        c.query_row("select count(*) from sqlite_master where type = 'table' and name = ?1", [t], |r| r.get::<_, i64>(0)).is_ok_and(|n| n > 0)
    };
    let oldest = |sql: &str| c.query_row(sql, [], |r| r.get::<_, Option<i64>>(0)).ok().flatten();
    let mut out = AiUsage::default();
    if has("record") {
        let recs = relevant(&c, bounds[0], bounds[bounds.len() - 1]).map_err(|e| e.to_string())?;
        out.truncated = i64::try_from(recs.len()).unwrap_or(i64::MAX) >= MAX_RECORDS;
        let at = attrib::attribute(&recs);
        out.calls = call_cells(&at.calls, bounds);
        out.tools = tool_cells(&at.tools, bounds);
        out.reported_since = oldest("select min(ts_ns) from record where ts_ns > 0").map(|t| t / 1_000_000_000);
    }
    if has("usage") && has("answer") {
        out.traffic = traffic_cells(&c, bounds).map_err(|e| e.to_string())?;
        out.traffic_since = oldest("select min(hour) from usage").map(|h| h * 3600);
    }
    if out.calls.len() > MAX_CELLS || out.tools.len() > MAX_CELLS || out.traffic.len() > MAX_CELLS {
        out.truncated = true;
        out.calls.sort_by_key(|c| std::cmp::Reverse(c.calls));
        out.calls.truncate(MAX_CELLS);
        out.tools.sort_by_key(|c| std::cmp::Reverse(c.calls));
        out.tools.truncate(MAX_CELLS);
        out.traffic.sort_by_key(|c| std::cmp::Reverse(c.bytes_in.unwrap_or(0) + c.bytes_out.unwrap_or(0)));
        out.traffic.truncate(MAX_CELLS);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(name: &str) -> (std::path::PathBuf, Connection) {
        let p = std::env::temp_dir().join(format!("trinetra-usage-{name}-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let c = Connection::open(&p).unwrap();
        c.execute_batch(
            "create table record(id integer primary key, kind text, ts_ns integer, end_ns integer, service text, name text, trace_id text, span_id text,
               parent_id text, session_id text, task_id text, attrs text, status integer);
             create table usage(hour integer, app text, service text, provider text, kind text, location text, bytes_in integer, bytes_out integer, observed integer);
             create table answer(start_us integer, app text, service text, provider text, kind text, location text);",
        )
        .unwrap();
        (p, c)
    }
    fn rec(c: &Connection, t: i64, dur_ms: i64, service: &str, name: &str, attrs: &str) {
        c.execute(
            "insert into record(kind, ts_ns, end_ns, service, name, attrs) values ('span', ?1, ?2, ?3, ?4, ?5)",
            params![t * 1_000_000_000, t * 1_000_000_000 + dur_ms * 1_000_000, service, name, attrs],
        )
        .unwrap();
    }

    #[test]
    fn bins_are_half_open() {
        let b = [100, 200, 300];
        assert_eq!([99, 100, 199, 200, 299, 300].map(|t| bin_of(&b, t)), [None, Some(0), Some(0), Some(1), Some(1), None]);
        assert!(check_bounds(&b).is_ok());
        assert!(check_bounds(&[5]).is_err() && check_bounds(&[5, 5]).is_err() && check_bounds(&[9, 5]).is_err());
    }

    #[test]
    fn absent_counts_and_costs_stay_unknown() {
        let (p, c) = db("unknown");
        // a priced cloud call, one without a price; a library call without a cached count; a web answer
        rec(&c, 110, 500, "claude-code", "claude_code.llm_request", r#"{"model":"claude-x","input_tokens":100,"output_tokens":20,"cache_read_tokens":7,"cost_usd":0.5,"anthropic.provider":"firstParty"}"#);
        rec(&c, 120, 500, "claude-code", "claude_code.llm_request", r#"{"model":"claude-x","input_tokens":10,"output_tokens":2,"cache_read_tokens":0,"anthropic.provider":"firstParty"}"#);
        rec(&c, 210, 900, "my-app", "chat m", r#"{"gen_ai.operation.name":"chat","gen_ai.provider.name":"openai","gen_ai.request.model":"m","gen_ai.usage.input_tokens":5,"gen_ai.usage.output_tokens":6}"#);
        rec(&c, 220, 900, "trinetra-browser", "chat", r#"{"gen_ai.operation.name":"chat","trinetra.app":"ChatGPT","trinetra.source":"browser-extension"}"#);
        // Codex counts the cached tokens inside its input: they must not be added twice
        c.execute(
            "insert into record(kind, ts_ns, service, name, attrs) values ('event', 230000000000, 'codex_exec', 'codex.sse_event', ?1)",
            [r#"{"event.kind":"response.completed","model":"no-such-model","conversation.id":"c1","input_token_count":50,"cached_token_count":40,"output_token_count":3}"#],
        )
        .unwrap();
        // outside the range
        rec(&c, 400, 500, "claude-code", "claude_code.llm_request", r#"{"model":"claude-x","input_tokens":999}"#);
        let u = ai_usage(&p, &[100, 200, 300]).unwrap();
        let _ = std::fs::remove_file(&p);
        let of = |app: &str| u.calls.iter().find(|x| x.app == app).unwrap();
        let cc = of("claude-code");
        assert_eq!((cc.bin, cc.calls, cc.inp, cc.out, cc.cached), (0, 2, Some(110), Some(22), Some(7)));
        assert_eq!((cc.usd_reported, cc.usd_estimated, cc.usd_unknown, cc.place), (Some(0.5), None, 1, "cloud"));
        let lib = of("my-app");
        assert_eq!((lib.bin, lib.cached, lib.cached_unknown, lib.usd_reported, lib.usd_unknown, lib.place), (1, None, 1, None, 1, "unknown"));
        let web = of("trinetra-browser");
        assert_eq!((web.inp, web.out, web.inp_unknown, web.out_unknown, web.usd_unknown), (None, None, 1, 1, 0));
        let cx = of("codex_exec");
        assert_eq!((cx.inp, cx.cached, cx.out, cx.ms, cx.timed, cx.usd_unknown), (Some(10), Some(40), Some(3), None, 0, 1));
        assert_eq!(u.calls.iter().map(|x| x.calls).sum::<u64>(), 5);
    }

    /// What real runs of Claude Code 2.1 and Codex 0.174 reported (December 15, 2026)
    #[test]
    fn real_agents_cache_writes_failures_and_local_providers() {
        let (p, c) = db("real");
        let ev = |t: i64, name: &str, attrs: &str| {
            c.execute("insert into record(kind, ts_ns, service, name, attrs) values ('event', ?1, 'codex_exec', ?2, ?3)", params![t * 1_000_000_000, name, attrs]).unwrap();
        };
        let done = |id: &str, model: &str, rest: &str| format!(r#"{{"event.kind":"response.completed","auth_mode":"Chatgpt","conversation.id":"{id}","model":"{model}"{rest}}}"#);
        let counts = r#","input_token_count":1000,"cached_token_count":400,"output_token_count":10"#;
        let failed = r#","error.message":"[redacted 174 chars]""#;
        rec(&c, 110, 900, "claude-code", "claude_code.llm_request", r#"{"model":"claude-haiku-5-5","gen_ai.provider.name":"anthropic","anthropic.custom_base_url":false,"anthropic.provider":"firstParty","input_tokens":2,"output_tokens":95,"cache_read_tokens":15409,"cache_creation_tokens":11697,"cost_usd":0.0025}"#);
        rec(&c, 111, 900, "claude-code", "claude_code.llm_request", r#"{"model":"qwen3.5:9b","gen_ai.provider.name":"anthropic","anthropic.custom_base_url":true,"anthropic.provider":"firstParty","input_tokens":121,"output_tokens":132,"cache_read_tokens":13474,"cache_creation_tokens":0,"cost_usd":0.01}"#);
        // the conversation may have started before the range asked for
        ev(50, "codex.conversation_starts", r#"{"conversation.id":"cloud","provider_name":"OpenAI"}"#);
        ev(51, "codex.conversation_starts", r#"{"conversation.id":"oss","provider_name":"gpt-oss"}"#);
        ev(120, "codex.sse_event", &done("cloud", "gpt-6.2-sol", failed));
        ev(121, "codex.sse_event", &done("cloud", "gpt-6.2-sol", counts));
        ev(122, "codex.sse_event", &done("oss", "qwen3.5:9b", counts));
        ev(123, "codex.sse_event", &done("not-seen", "some-model", counts));
        let u = ai_usage(&p, &[100, 200]).unwrap();
        let _ = std::fs::remove_file(&p);
        let of = |app: &str, model: &str| u.calls.iter().find(|x| x.app == app && x.model.as_deref() == Some(model)).unwrap();
        let x = of("claude-code", "claude-haiku-5-5");
        assert_eq!((x.inp, x.cached, x.provider.as_str(), x.usd_reported), (Some(11_699), Some(15_409), "anthropic", Some(0.0025)));
        let x = of("claude-code", "qwen3.5:9b");
        assert_eq!((x.provider.as_str(), x.place, x.usd_reported, x.usd_unknown), ("local (via Anthropic API)", "local", None, 0));
        let x = of("codex_exec", "gpt-6.2-sol");
        assert_eq!((x.calls, x.failed, x.inp, x.inp_unknown, x.usd_unknown, x.place, x.billing), (2, 1, Some(600), 1, 1, "cloud", "subscription"));
        assert!(x.usd_estimated.is_none_or(|v| v > 0.0), "a failed request has no estimate, not an estimate of zero");
        let x = of("codex_exec", "qwen3.5:9b");
        assert_eq!((x.provider.as_str(), x.place, x.billing, x.usd_estimated, x.usd_unknown, x.inp), ("local (via Codex)", "local", "local", None, 0, Some(600)));
        let x = of("codex_exec", "some-model");
        assert_eq!((x.provider.as_str(), x.place, x.billing, x.usd_unknown), ("unknown", "unknown", "unknown", 1));
    }

    #[test]
    fn local_calls_have_no_charge_and_tools_keep_outcomes() {
        let (p, c) = db("local");
        rec(&c, 110, 1500, "my-app", "chat q", r#"{"gen_ai.operation.name":"chat","gen_ai.provider.name":"ollama","gen_ai.request.model":"q","gen_ai.usage.input_tokens":5,"gen_ai.usage.output_tokens":6}"#);
        rec(&c, 111, 250, "claude-code", "claude_code.tool", r#"{"tool_name":"mcp__files__read"}"#);
        c.execute("update record set status = 2 where name = 'claude_code.tool'", []).unwrap();
        c.execute("insert into usage values (0, 'browser', 'Claude', 'Anthropic', 'web', 'cloud', 900, 100, 1)", []).unwrap();
        c.execute("insert into answer values (115000000, 'ollama-client', 'Ollama', 'Ollama', 'engine', 'local')", []).unwrap();
        let u = ai_usage(&p, &[0, 200]).unwrap();
        let _ = std::fs::remove_file(&p);
        let l = &u.calls[0];
        assert_eq!((l.place, l.billing, l.usd_reported, l.usd_unknown, l.ms), ("local", "local", None, 0, Some(1500.0)));
        let t = &u.tools[0];
        assert_eq!((t.calls, t.failed, t.server.as_deref(), t.ms), (1, 1, Some("files"), Some(250.0)));
        assert_eq!(u.traffic.iter().map(|x| (x.app.as_str(), x.bytes_in, x.answers)).collect::<Vec<_>>(), [("browser", Some(900), 0), ("ollama-client", None, 1)]);
    }

    #[test]
    fn a_database_without_ai_tables_is_empty_not_an_error() {
        let p = std::env::temp_dir().join(format!("trinetra-usage-empty-{}.sqlite", std::process::id()));
        Connection::open(&p).unwrap().execute_batch("create table hw_minute(minute integer)").unwrap();
        let u = ai_usage(&p, &[0, 10]).unwrap();
        let _ = std::fs::remove_file(&p);
        assert!(u.calls.is_empty() && u.reported_since.is_none() && u.traffic_since.is_none());
    }
}
