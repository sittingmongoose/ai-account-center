//! The page's model rates: `model-rates.mjs`'s `modelRates`/`reconcile` — the lookup order the Analytics view's
//! per-type cost split and its "reconciles / shares" words are built on.
//!
//! This is the *page's* order, not the server resolver's: the canonical table's exact id, then its normalised id,
//! then the table's alias ids, each also after the provider prefix is stripped and after a Claude date or
//! reasoning-effort suffix is removed; then the models.dev rows the approved concept carries; then the known id
//! a model id ends with; then the unknown-model fallback. The table itself is the same `pricing/data.json` the
//! resolver reads, through [`crate::pricing::table::Table`] — one copy of the rates, two lookup policies.
//!
//! The view records this module's `source` word (`builtin` / `models-dev` / `fallback`): a model at a listed rate and
//! a model at the fallback are different claims, and only the first may be called listed.

use crate::pricing::table::Table;
use serde_json::{Map, Value};

/// `UNKNOWN_MODEL_PRICING`: the rate CCS uses for a model it does not list, USD per million tokens.
pub const FALLBACK_RATES: [f64; 4] = [3.0, 15.0, 3.75, 0.3];

/// The models.dev rows the page's mirror carries (the approved concept's recorded Codex resolutions), keyed by the
/// normalised model id. They are not in the static table; a models.dev cache that moved leaves these rows alone,
/// and a model the mirror has no row for is no listed rate.
pub const MODELS_DEV: [(&str, [f64; 4]); 1] = [("gpt-6-sol", [2.0, 10.0, 2.5, 0.2])];

/// A model's rate: USD per million tokens for input, output, cache write and cache read, and where it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelRates {
    /// `in`.
    pub input: f64,
    /// `out`.
    pub output: f64,
    /// `cw`.
    pub cache_write: f64,
    /// `cr`.
    pub cache_read: f64,
    /// `'builtin'`, `'models-dev'` or `'fallback'`.
    pub source: &'static str,
}

fn named(rate: [f64; 4], source: &'static str) -> ModelRates {
    ModelRates {
        input: rate[0],
        output: rate[1],
        cache_write: rate[2],
        cache_read: rate[3],
        source,
    }
}

fn strip_provider(model: &str) -> &str {
    let text = model.trim();
    match text.find('/') {
        Some(index) if index > 0 => &text[index + 1..],
        _ => text,
    }
}

fn normalise(model: &str) -> String {
    strip_provider(model).to_lowercase()
}

fn strip_date(model: &str) -> String {
    if !model.starts_with("claude-") {
        return model.to_owned();
    }
    let bytes = model.as_bytes();
    let mut out = String::with_capacity(model.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'-'
            && i + 9 <= bytes.len()
            && bytes[i + 1..i + 9].iter().all(u8::is_ascii_digit)
        {
            let after = &model[i + 9..];
            let thinking = after
                .strip_prefix("-thinking")
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'));
            let plain = after.is_empty() || after.starts_with(':');
            if thinking || plain {
                i += 9;
                continue;
            }
        }
        let ch = model[i..].chars().next().expect("a character");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_effort(model: &str) -> String {
    if !model.starts_with("claude-") {
        return model.to_owned();
    }
    let mut out = String::with_capacity(model.len());
    let mut rest = model;
    while let Some(index) = rest.find('-') {
        let after = &rest[index + 1..];
        let mut stripped = None;
        for effort in ["xhigh", "medium", "high", "max", "low"] {
            if let Some(tail) = after.strip_prefix(effort)
                && (tail.is_empty()
                    || tail.starts_with(':')
                    || tail
                        .strip_prefix("-thinking")
                        .is_some_and(|t| t.is_empty() || t.starts_with(':')))
            {
                stripped = Some(tail);
                break;
            }
        }
        match stripped {
            Some(tail) => {
                out.push_str(&rest[..index]);
                return format!("{out}{tail}");
            }
            None => {
                out.push_str(&rest[..=index]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn candidates(model: &str) -> Vec<String> {
    let normalised = normalise(model);
    let base = normalised.split(':').next().unwrap_or("").to_owned();
    let mut list = vec![normalised.clone()];
    if base != normalised {
        list.push(base.clone());
    }
    for value in [&normalised, &base] {
        for variant in [strip_date(value), strip_effort(&strip_date(value))] {
            if !list.contains(&variant) {
                list.push(variant);
            }
        }
    }
    list
}

fn direct(model: &str, at_ms: i64) -> Option<[f64; 4]> {
    let table = Table::get();
    if let Some(pricing) = table.direct(model) {
        return Some(rates(&pricing.rates_at(at_ms)));
    }
    for candidate in candidates(model) {
        if let Some(pricing) = table.normalized(&candidate) {
            return Some(rates(&pricing.rates_at(at_ms)));
        }
        if let Some(alias) = table.alias(&candidate)
            && let Some(pricing) = table.normalized(alias)
        {
            return Some(rates(&pricing.rates_at(at_ms)));
        }
    }
    None
}

fn rates(rate: &crate::pricing::resolver::Rates) -> [f64; 4] {
    [
        rate.input_per_million,
        rate.output_per_million,
        rate.cache_creation_per_million,
        rate.cache_read_per_million,
    ]
}

/// `modelRates`: the rate CCS prices a model at, with where it came from. `at_ms` is the moment the
/// page names, so a model whose price changed is named at the price that holds now.
pub fn model_rates(model: &str, at_ms: i64) -> ModelRates {
    let text = model.trim();
    if text.is_empty() {
        return named(FALLBACK_RATES, "fallback");
    }
    let found = direct(text, at_ms).or_else(|| {
        let stripped = strip_provider(text);
        (stripped != text)
            .then(|| direct(stripped, at_ms))
            .flatten()
    });
    if let Some(found) = found {
        return named(found, "builtin");
    }
    let normalised = normalise(text);
    if let Some((_, dev)) = MODELS_DEV.iter().find(|(key, _)| *key == normalised) {
        return named(*dev, "models-dev");
    }
    for candidate in candidates(text) {
        for (key, pricing) in Table::get().normalized_entries() {
            if candidate.ends_with(key.as_str()) {
                return named(rates(&pricing.rates_at(at_ms)), "builtin");
            }
        }
    }
    named(FALLBACK_RATES, "fallback")
}

/// The per-type cost of one logged model row at its rates (`reconcile`): the four parts and whether they add up to
/// the logged estimate, never rescaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reconciled {
    /// `in`.
    pub input: f64,
    /// `out`.
    pub output: f64,
    /// `cw`.
    pub cache_write: f64,
    /// `cr`.
    pub cache_read: f64,
    /// `sum`: the four parts.
    pub sum: f64,
    /// `logged`: `estimatedCostUsd`, when it is a finite number.
    pub logged: Option<f64>,
    /// `reconciled`: the parts add up to the logged estimate (half a cent, or one part in a million).
    pub reconciled: bool,
}

/// `reconcile`: the row's token counts at its model's rates.
pub fn reconcile(row: &Map<String, Value>, at_ms: i64) -> Reconciled {
    let rates = model_rates(
        row.get("model").and_then(Value::as_str).unwrap_or(""),
        at_ms,
    );
    let num = |key: &str| {
        row.get(key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    let input = num("inputTokens") * rates.input / 1e6;
    let output = num("outputTokens") * rates.output / 1e6;
    let cache_write = num("cacheCreationTokens") * rates.cache_write / 1e6;
    let cache_read = num("cacheReadTokens") * rates.cache_read / 1e6;
    let sum = input + output + cache_write + cache_read;
    let logged = row
        .get("estimatedCostUsd")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite());
    let reconciled =
        logged.is_some_and(|logged| (sum - logged).abs() <= 0.005_f64.max(logged * 1e-6));
    Reconciled {
        input,
        output,
        cache_write,
        cache_read,
        sum,
        logged,
        reconciled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A December afternoon: the price of the day these rows were read.
    const NOW: i64 = 1_797_724_800_000;

    #[test]
    fn the_rates_are_the_pages_mirror() {
        for (model, rates, source) in [
            ("claude-opus-4-7", [5.0, 25.0, 6.25, 0.5], "builtin"),
            ("claude-sonnet-4-6", [3.0, 15.0, 3.75, 0.3], "builtin"),
            ("claude-haiku-4-5", [1.0, 5.0, 1.25, 0.1], "builtin"),
            ("gpt-5-codex", [1.25, 10.0, 0.0, 0.125], "builtin"),
            ("gpt-5", [1.25, 10.0, 0.0, 0.125], "builtin"),
            ("glm-5.3", [1.4, 4.4, 0.0, 0.26], "builtin"),
            ("qwen3-coder-plus", [1.0, 5.0, 1.0, 0.2], "builtin"),
            ("local-vllm-qwen", FALLBACK_RATES, "fallback"),
            ("gpt-6-sol", [2.0, 10.0, 2.5, 0.2], "models-dev"),
            ("", FALLBACK_RATES, "fallback"),
            ("  ", FALLBACK_RATES, "fallback"),
        ] {
            let got = model_rates(model, NOW);
            assert_eq!(
                [got.input, got.output, got.cache_write, got.cache_read],
                rates,
                "modelRates({model:?}) rates"
            );
            assert_eq!(got.source, source, "modelRates({model:?}).source");
        }
    }

    #[test]
    fn the_page_names_the_makers_rate_for_recorded_spellings() {
        for (model, rates) in [
            ("gemini-4-neon", [3.0, 15.0, 0.0, 0.15]),
            ("GLM-5.4", [1.4, 4.4, 0.0, 0.26]),
            ("qwen4-max-preview", [1.5, 4.5, 1.875, 0.075]),
            ("swe-2-1-max", [0.5, 2.5, 0.0, 0.05]),
            ("gemini-4-argon-trial", [4.0, 20.0, 0.0, 0.2]),
            ("gpt-6-astra", [10.0, 50.0, 12.5, 1.0]),
            ("gpt-6.1-sol", [2.0, 10.0, 2.5, 0.1]),
            ("gpt-6-luna", [0.1, 0.5, 0.125, 0.01]),
        ] {
            let got = model_rates(model, NOW);
            assert_eq!(
                [got.input, got.output, got.cache_write, got.cache_read],
                rates,
                "modelRates({model:?}) rates"
            );
            assert_eq!(got.source, "builtin", "modelRates({model:?}).source");
        }
        assert_eq!(model_rates("muse-wonder-full-1.0", NOW).source, "fallback");
    }

    #[test]
    fn the_page_names_the_price_that_holds_now() {
        let november = 1_795_910_400_000;
        let january = 1_798_790_400_000;
        let february = 1_801_468_800_000;
        for (model, moment, rates) in [
            ("gemini-3.8-flash", NOW, [0.75, 3.75, 0.0, 0.075]),
            ("gemini-3.8-flash", january, [1.5, 7.5, 0.0, 0.15]),
            ("gemini-4-argon-a", november, [2.0, 10.0, 0.0, 0.1]),
            ("gemini-4-argon-a", NOW, [4.0, 20.0, 0.0, 0.2]),
            ("swe-2-1-max", NOW, [0.5, 2.5, 0.0, 0.05]),
            ("swe-2-1-max", february, [2.0, 10.0, 0.0, 0.2]),
            ("claude-sonnet-4-6", november, [3.0, 15.0, 3.75, 0.3]),
            ("claude-sonnet-4-6", february, [3.0, 15.0, 3.75, 0.3]),
        ] {
            let got = model_rates(model, moment);
            assert_eq!(
                [got.input, got.output, got.cache_write, got.cache_read],
                rates,
                "modelRates({model:?}) at {moment}"
            );
            assert_eq!(got.source, "builtin", "modelRates({model:?}) source");
        }
        assert_eq!(
            model_rates("muse-wonder-full-1.0", november).source,
            "fallback"
        );
        assert_eq!(
            model_rates("muse-wonder-full-1.0", february).source,
            "fallback"
        );
    }

    #[test]
    fn the_date_and_effort_suffixes_price_at_the_model() {
        assert_eq!(
            model_rates("claude-opus-4-7-20260101", NOW).source,
            "builtin"
        );
        assert_eq!(
            model_rates("claude-opus-4-7", NOW).input,
            model_rates("claude-opus-4-7-20260101", NOW).input
        );
        assert_eq!(model_rates("anthropic/claude-sonnet-4-6", NOW).input, 3.0);
        assert_eq!(
            model_rates("claude-opus-4-7-high", NOW).input,
            model_rates("claude-opus-4-7", NOW).input
        );
    }
}
