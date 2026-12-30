//! What a call would cost at public API prices. Always an estimate, and never money spent when a
//! plan covers the calls. A model that isn't listed has no price (None), not zero.
//!
//! Sources, read 2026-12-29: <https://platform.claude.com/docs/en/about-claude/pricing>,
//! <https://developers.openai.com/api/docs/pricing>.

/// USD per million tokens.
#[derive(Clone, Copy)]
struct Tier {
    input: f64,
    write_5m: f64,
    write_1h: f64,
    read: f64,
    output: f64,
}

const fn t(input: f64, write_5m: f64, write_1h: f64, read: f64, output: f64) -> Tier {
    Tier { input, write_5m, write_1h, read, output }
}

/// (model name prefix, price, price of prompts longer than the limit)
type Row = (&'static str, Tier, Option<(i64, Tier)>);

/// The longest matching prefix wins, so dated model names (`claude-haiku-4-5-20251001`) are found.
const TABLE: &[Row] = &[
    ("claude-fable-5-2", t(8.0, 10.0, 16.0, 0.20, 40.0), None),
    ("claude-fable-5-1", t(10.0, 12.5, 20.0, 0.25, 50.0), None),
    ("claude-fable-5", t(10.0, 12.5, 20.0, 1.0, 50.0), None),
    ("claude-opus-5-6", t(4.0, 5.0, 8.0, 0.20, 20.0), None),
    ("claude-opus-5-5", t(4.0, 5.0, 8.0, 0.20, 20.0), None),
    ("claude-opus-5", t(5.0, 6.25, 10.0, 0.50, 25.0), None),
    ("claude-opus-4-8", t(5.0, 6.25, 10.0, 0.50, 25.0), None),
    ("claude-opus-4-7", t(5.0, 6.25, 10.0, 0.50, 25.0), None),
    ("claude-opus-4-6", t(5.0, 6.25, 10.0, 0.50, 25.0), None),
    ("claude-opus-4-5", t(5.0, 6.25, 10.0, 0.50, 25.0), None),
    ("claude-sonnet-5-6", t(2.0, 2.5, 4.0, 0.10, 10.0), None),
    ("claude-sonnet-5-5", t(2.0, 2.5, 4.0, 0.10, 10.0), None),
    ("claude-sonnet-5", t(2.0, 2.5, 4.0, 0.20, 10.0), None),
    ("claude-sonnet-4", t(3.0, 3.75, 6.0, 0.30, 15.0), None),
    ("claude-haiku-5-5", t(0.10, 0.125, 0.20, 0.01, 0.50), Some((100_000, t(0.50, 0.625, 1.0, 0.05, 2.50)))),
    ("claude-haiku-4-5", t(1.0, 1.25, 2.0, 0.10, 5.0), None),
    ("gpt-6.2-sol", t(2.0, 2.5, 2.5, 0.10, 10.0), Some((272_000, t(4.0, 5.0, 5.0, 0.20, 15.0)))),
    ("gpt-6.1-sol", t(2.0, 2.5, 2.5, 0.10, 10.0), Some((272_000, t(4.0, 5.0, 5.0, 0.20, 15.0)))),
    ("gpt-6.2-astra", t(8.0, 10.0, 10.0, 0.40, 40.0), Some((272_000, t(16.0, 20.0, 20.0, 0.80, 60.0)))),
];

/// Token counts of one call. `write` includes `write_1h`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub uncached: i64,
    pub read: i64,
    pub write: i64,
    pub write_1h: i64,
    pub output: i64,
}

/// USD at list price, or None for a model without a known price. A model name must end or continue
/// with `-` or `[` after the known prefix: `claude-opus-5-9` must not be priced as `claude-opus-5`.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn estimate(model: &str, c: Counts) -> Option<f64> {
    let (_, base, long) = TABLE
        .iter()
        .filter(|(p, ..)| {
            model.strip_prefix(p).is_some_and(|rest| {
                // nothing, a date (8 digits), or a bracketed variant
                rest.is_empty() || rest.starts_with('[') || rest.strip_prefix('-').is_some_and(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
            })
        })
        .max_by_key(|(p, ..)| p.len())?;
    let context = c.uncached + c.read + c.write;
    let p = long.as_ref().filter(|(limit, _)| context > *limit).map_or(base, |(_, l)| l);
    let write_5m = (c.write - c.write_1h).max(0);
    Some((c.uncached as f64 * p.input + c.read as f64 * p.read + write_5m as f64 * p.write_5m + c.write_1h as f64 * p.write_1h + c.output as f64 * p.output) / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices() {
        let c = Counts { uncached: 10_000, read: 40_000, output: 15_000, ..Counts::default() };
        // the worked example of Anthropic's price page, without the session runtime
        let usd = estimate("claude-opus-5-6", c).expect("priced");
        assert!((usd - 0.348).abs() < 1e-9, "{usd}");
        assert_eq!(estimate("claude-opus-5-9", c), None, "an unknown version isn't priced as its family");
        assert_eq!(estimate("qwen-local:latest", c), None);
        assert!(estimate("claude-haiku-4-5-20251001", c).is_some());
        // a one-hour cache write costs more than a five-minute one
        let w = |h| estimate("claude-opus-5-6", Counts { write: 1000, write_1h: h, ..Counts::default() }).expect("priced");
        assert!(w(1000) > w(0));
        // long prompts, counted with their cached part
        let long = estimate("claude-haiku-5-5", Counts { read: 100_001, ..Counts::default() }).expect("priced");
        assert!((long - 100_001.0 * 0.05 / 1e6).abs() < 1e-12);
    }
}
