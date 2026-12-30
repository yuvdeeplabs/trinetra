//! Ollama's server log (`server.log`): for every request its engine prints how many prompt tokens it
//! had, how many it had to process, and how many it generated. Exact counts for programs that use
//! Ollama directly, with nothing to configure. The log doesn't name the requesting program.
//!
//! Only lines with counts, the model file loaded and the access line are read; the rest is skipped.

use super::{Event, FileState, Out};
use std::collections::BTreeMap;

/// A request the engine finished, waiting for the access line that gives its time.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Task {
    prompt: Option<i64>,
    evaluated: Option<i64>,
    output: Option<i64>,
    total_ms: Option<f64>,
    done: bool,
}

/// Unfinished tasks kept at most (the engine runs a handful at once)
const MAX_TASKS: usize = 64;

fn after<'a>(s: &'a str, what: &str) -> Option<&'a str> {
    s.find(what).map(|i| &s[i + what.len()..])
}
fn number(s: &str) -> Option<i64> {
    let s = s.trim_start();
    s[..s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len())].parse().ok()
}

pub(super) fn line(raw: &[u8], st: &mut FileState, out: &mut Out) {
    if raw.len() > 4096 {
        return;
    }
    let s = String::from_utf8_lossy(raw);
    if s.starts_with("[GIN]") {
        return access(&s, st, out);
    }
    if s.starts_with("time=") {
        if s.contains("msg=\"loading model via llama-server\"") || s.contains("msg=\"starting runner\"") {
            st.model = after(&s, "sha256-").map(|h| h.chars().take_while(char::is_ascii_hexdigit).collect::<String>()).filter(|h| h.len() == 64);
            st.tasks.clear(); // a new engine numbers its tasks from zero
            st.several = false;
        } else if s.contains("msg=\"loaded runners\"") {
            st.several = after(&s, "count=").and_then(number).is_some_and(|n| n > 1);
        }
        return;
    }
    if !(s.starts_with("slot ") || s.starts_with("print_timing")) {
        return;
    }
    let Some(task) = after(&s, "| task ").and_then(number) else { return };
    let mut set = |f: &dyn Fn(&mut Task)| {
        if st.tasks.len() >= MAX_TASKS && !st.tasks.contains_key(&task) {
            st.tasks.pop_first();
        }
        f(st.tasks.entry(task).or_default());
    };
    let counted = |label: &str| after(&s, label).and_then(|r| after(r, "/")).and_then(number);
    if let Some(n) = after(&s, "task.n_tokens = ").and_then(number) {
        set(&|t| t.prompt = Some(n));
    } else if let Some(n) = counted("prompt eval time =") {
        set(&|t| t.evaluated = Some(n));
    } else if let Some(n) = counted(" eval time =") {
        set(&|t| t.output = Some(n));
    } else if let Some(ms) = after(&s, "total time =").and_then(|r| r.split_whitespace().next()).and_then(|v| v.parse::<f64>().ok()) {
        set(&|t| t.total_ms = Some(ms));
    } else if s.contains("stop processing") {
        set(&|t| t.done = true);
    }
}

/// `[GIN] 2026/12/29 - 19:05:49 | 200 |    9.67s |       127.0.0.1 | POST     "/api/chat"`
fn access(s: &str, st: &mut FileState, out: &mut Out) {
    let f: Vec<&str> = s.split('|').map(str::trim).collect();
    let [when, code, took, _, req, ..] = f.as_slice() else { return };
    let Some(path) = req.strip_prefix("POST").and_then(|r| r.split('"').nth(1)) else { return };
    if !matches!(path, "/api/chat" | "/api/generate" | "/v1/chat/completions" | "/v1/completions" | "/v1/responses" | "/v1/messages") {
        return;
    }
    let Some(t) = when
        .strip_prefix("[GIN]")
        .and_then(|w| jiff::civil::DateTime::strptime("%Y/%m/%d - %H:%M:%S", w.trim()).ok())
        .and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()).ok())
        .map(|z| z.timestamp().as_millisecond())
    else {
        return;
    };
    let took = duration_ms(took);
    let ok = *code == "200";
    // the finished request whose own duration is closest to, and not longer than, this answer's
    let best = st
        .tasks
        .iter()
        .filter(|(_, x)| x.done && x.output.is_some())
        .filter(|(_, x)| took.zip(x.total_ms).is_none_or(|(took, own)| own <= took + 15.0))
        .min_by(|(_, a), (_, b)| {
            let gap = |x: &Task| took.zip(x.total_ms).map_or(f64::MAX, |(t, o)| t - o);
            gap(a).total_cmp(&gap(b))
        })
        .map(|(k, _)| *k);
    let task = if ok { best.and_then(|k| st.tasks.remove(&k)) } else { None };
    if !ok {
        st.tasks.retain(|_, x| !x.done);
    }
    let n = |f: fn(&Task) -> Option<i64>| task.as_ref().and_then(f);
    let (prompt, evaluated, output) = (n(|x| x.prompt), n(|x| x.evaluated), n(|x| x.output));
    out.events.push(Event {
        id: format!("ollama:{t}:{}:{}:{}", prompt.unwrap_or(-1), output.unwrap_or(-1), took.unwrap_or(-1.0)),
        t,
        source: "ollama_log",
        app: "Ollama (program not known)".into(),
        client: Some(path.to_owned()),
        provider: "Ollama".into(),
        place: "local",
        model: st.model.as_deref().filter(|_| !st.several).map(super::blob_names),
        uncached: evaluated.or(prompt),
        cache_read: prompt.zip(evaluated).map(|(p, e)| (p - e).max(0)),
        output,
        latency_ms: took,
        status: if ok { "ok" } else { "error" },
        billing: "local",
        ..Event::default()
    });
}

/// Go's duration text: `9.67s`, `41.89ms`, `1m2.5s`, `515.4µs`, `1h2m3s`.
fn duration_ms(s: &str) -> Option<f64> {
    let (mut total, mut rest) = (0.0, s.trim());
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let n = rest.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
        let v: f64 = rest[..n].parse().ok()?;
        let unit = &rest[n..];
        let u = unit.find(|c: char| c.is_ascii_digit()).unwrap_or(unit.len());
        total += v * match unit[..u].trim() {
            "h" => 3_600_000.0,
            "m" => 60_000.0,
            "s" => 1000.0,
            "ms" => 1.0,
            "µs" | "us" => 0.001,
            "ns" => 0.000_001,
            _ => return None,
        };
        rest = &unit[u..];
    }
    Some(total)
}

pub type Tasks = BTreeMap<i64, Task>;

#[cfg(test)]
mod tests {
    #[test]
    fn durations() {
        for (s, ms) in [("9.67s", 9670.0), ("41.89ms", 41.89), ("1m2.5s", 62_500.0), ("515.4µs", 0.5154), ("0s", 0.0), ("1h2m3s", 3_723_000.0)] {
            assert!((super::duration_ms(s).expect(s) - ms).abs() < 1e-6, "{s}");
        }
        assert_eq!(super::duration_ms("soon"), None);
    }
}
