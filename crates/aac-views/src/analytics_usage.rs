//! The Analytics usage blocks' validated rows and page range: `analytics-usage.mjs`'s `buildActivityRows`,
//! `activityData`, `pageRange`, `weekBucketCount`, `stepWord`, `apiRangeFor`, `apiQueryFor` and `payloadViewKey`.
//!
//! The answer's rows are *validated* here before any block reads them: a row without a readable ISO hour, an unknown
//! provider, a missing token count or a duplicate is dropped, never counted; `<synthetic>` is Claude Code's
//! placeholder for messages that never reached a model, so it is dropped silently; and a cost that is not logged
//! stays out of `cost` (with `unk` saying so) instead of becoming a zero. The page range is cut on the display-zone
//! calendar and can never silently clip a long range: the week grows until the chart's 800 buckets cover it.

use crate::analytics_model_rates::{self, model_rates};
use crate::analytics_stats::{
    Activity, Blend, Computer, History, HourRow, ModelRow, TINY, ToolGaps,
};
use crate::analytics_time::{self, D, H, WEEK};
use crate::js::{R, Zone};
use aac_num::ecma;
use aac_num::intl;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// The dashboard's providers in its order (`PROVIDER_ORDER`): the shared table's Analytics order,
/// then "other" for a provider the table does not list.
pub fn provider_order() -> &'static [&'static str] {
    static ORDER: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    ORDER
        .get_or_init(|| {
            let mut out: Vec<&'static str> = aac_providers::analytics_provider_table()
                .into_iter()
                .map(|(id, _, _)| id)
                .collect();
            out.push("other");
            out
        })
        .as_slice()
}

fn tool_word(id: &'static str) -> &'static str {
    aac_providers::ANALYTICS_TOOLS
        .iter()
        .find(|tool| tool.id == id)
        .map(|tool| tool.label)
        .or_else(|| {
            aac_providers::SCANNER_ONLY_KINDS
                .iter()
                .find(|kind| kind.id == id)
                .map(|kind| kind.label)
        })
        .or_else(|| {
            aac_providers::USAGE_LOG_TOOLS
                .iter()
                .find(|tool| tool.id == id)
                .map(|tool| tool.label)
        })
        .unwrap_or(id)
}

/// The tools whose logs hold usage (`TOOLS`), and their words, in the page's order: the table's
/// tools with Vibe last, as the page lists it.
pub fn tools() -> &'static [(&'static str, &'static str)] {
    static TOOLS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    TOOLS
        .get_or_init(|| {
            aac_providers::activity_tools()
                .filter(|id| *id != "vibe")
                .chain(std::iter::once("vibe"))
                .map(|id| (id, tool_word(id)))
                .collect()
        })
        .as_slice()
}

/// The source tools a computer reports (`SOURCE_TOOLS`), in the grid's order: the desktop clients
/// Analytics has no reader for, then every scanner tool, then the remaining no-reader CLI tools.
pub fn source_tools() -> &'static [(&'static str, &'static str)] {
    const NO_READER_DESKTOP: [(&str, &str); 4] = [
        ("claude-desktop", "Claude desktop"),
        ("codex-app", "Codex app"),
        ("cursor-ide", "Cursor IDE"),
        ("windsurf", "Windsurf"),
    ];
    const NO_READER_CLI: [(&str, &str); 7] = [
        ("gemini-cli", "Gemini CLI"),
        ("opencode", "OpenCode"),
        ("qwen", "Qwen Code"),
        ("kimi", "Kimi Code"),
        ("kiro", "Kiro CLI"),
        ("pi", "Pi"),
        ("fx", "fx"),
    ];
    static TOOLS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    TOOLS
        .get_or_init(|| {
            let mut out: Vec<(&'static str, &'static str)> = NO_READER_DESKTOP.to_vec();
            out.extend(aac_providers::activity_tools().map(|id| (id, tool_word(id))));
            out.extend(NO_READER_CLI);
            out
        })
        .as_slice()
}

/// The four token types, in the page's order: key, field name, short label and long label.
pub const TYPES: [(&str, &str, &str, &str); 4] = [
    ("in", "inputTokens", "Input", "Input, uncached"),
    ("out", "outputTokens", "Output", "Output"),
    ("cw", "cacheCreationTokens", "Cache write", "Cache write"),
    ("cr", "cacheReadTokens", "Cache read", "Cache read"),
];

const COMPUTERS_JSON: &str = include_str!("../../../web-dashboard/public/computers.json");

/// `HOST_PAIRS`.
pub fn host_pairs() -> Vec<(String, String)> {
    let table: Map<String, Value> =
        serde_json::from_str(COMPUTERS_JSON).expect("computers.json parses");
    table
        .iter()
        .map(|(id, row)| {
            (
                id.clone(),
                row.get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_owned(),
            )
        })
        .collect()
}

/// `validProvider`: `^[a-z][a-z0-9-]{0,39}$`.
pub fn valid_provider(p: &str) -> bool {
    let bytes = p.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 40
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn provider_rank(p: &str) -> usize {
    let order = provider_order();
    order
        .iter()
        .position(|id| *id == p)
        .unwrap_or(order.len() - 1)
}

/// `byProviderOrder`: the dashboard's order, then "other" last among the unknowns.
pub fn by_provider_order(a: &str, b: &str) -> std::cmp::Ordering {
    provider_rank(a)
        .cmp(&provider_rank(b))
        .then_with(|| (a == "other").cmp(&(b == "other")))
        .then_with(|| intl::collate(a, b))
}

/// `providerLabel(p)`, the table's own word.
pub fn provider_label(p: &str) -> &str {
    if p == "other" {
        return "Other";
    }
    aac_providers::provider(p)
        .and_then(|row| row.analytics.as_ref())
        .map(|analytics| analytics.label)
        .or_else(|| aac_providers::tool_bucket_label(p))
        .unwrap_or(p)
}

/// `tokens(row)`: the four token counts are finite and non-negative.
pub fn tokens(row: Option<&Value>) -> bool {
    TYPES.iter().all(|(_, field, _, _)| {
        row.and_then(|r| r.get(*field))
            .and_then(Value::as_f64)
            .is_some_and(|v| v.is_finite() && v >= 0.0)
    })
}

/// `notLoggedPart`: the part of a row's estimate that no listed rate and no logged cost covers.
pub fn not_logged_part(row: Option<&Value>, est: Option<f64>) -> f64 {
    let Some(est) = est else { return 0.0 };
    if let Some(fallback) = row
        .and_then(|r| r.get("fallbackCostUsd"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
    {
        return est.min(fallback);
    }
    let map = row.and_then(Value::as_object);
    if let Some(map) = map
        && map.get("costByType") == Some(&Value::Null)
        && map
            .get("rates")
            .is_none_or(|r| r.get("source").and_then(Value::as_str) == Some("fallback"))
    {
        return est;
    }
    0.0
}

/// A model's listed rate (`listedRate`): the four rates and where they came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Rate {
    /// `in`.
    pub input: f64,
    /// `out`.
    pub output: f64,
    /// `cw`.
    pub cache_write: f64,
    /// `cr`.
    pub cache_read: f64,
    /// `source` (`"builtin"` when the row carries none).
    pub source: String,
    /// Every moment the price's own table changed at, in order, each with the hours of the parts
    /// whose table holds it. Empty when the table never changed, which is also what a model CCS
    /// lists no rate for carries.
    pub changed: Vec<Change>,
    /// Whether other hours of the model have other prices than this one.
    pub other_prices: bool,
    /// The earliest hour this price was used at, in milliseconds.
    pub first: i64,
    /// The hour this price was last used at, in milliseconds.
    pub used: i64,
    /// Whether a part of the model has no listed price but was logged with a cost.
    pub unlisted: bool,
    /// Whether a part of the model has no listed price and no logged cost.
    pub unlogged: bool,
}

/// One moment of a price's table, and the hours the parts whose table holds it were used at.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The moment the price changed at, in milliseconds.
    pub at: i64,
    /// The earliest hour a part whose table holds this moment was used at.
    pub first: i64,
    /// The latest hour a part whose table holds this moment was used at.
    pub last: i64,
}

/// One part of a model's price: a listed price, or the facts of a part that has none.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The part's listed price, when it has one.
    pub price: Option<Rate>,
    /// Whether the usage behind a part with no listed price was logged with a cost.
    pub logged: bool,
    /// Whether a part of the usage has no listed price and no logged cost.
    pub unlogged: bool,
}

/// The price all the parts of a model make: the later hour's, with every part's change moments, and the facts of
/// the parts that have no listed price, whichever order they come in.
pub fn join(parts: impl IntoIterator<Item = Part>) -> Option<Rate> {
    let (mut unlisted, mut unlogged) = (false, false);
    let mut kept: Option<Rate> = None;
    for part in parts {
        match part.price {
            Some(rate) => {
                kept = Some(match kept {
                    None => rate,
                    Some(held) => held.merge(rate),
                });
            }
            None => {
                unlisted |= part.logged;
                unlogged |= part.unlogged;
            }
        }
    }
    kept.map(|rate| Rate {
        unlisted: rate.unlisted || unlisted,
        unlogged: rate.unlogged || unlogged,
        ..rate
    })
}

impl Rate {
    /// The days the price changed at between the earliest and the latest hour a part that holds the
    /// moment was used at, in order: the moments of its own table where a part was used before and
    /// at or after them.
    pub fn days(&self) -> Vec<i64> {
        self.changed
            .iter()
            .filter(|moment| moment.first < moment.at && moment.at <= moment.last)
            .map(|moment| moment.at)
            .collect()
    }

    /// The JSON the view writes (`{in, out, cw, cr, source}`).
    pub fn to_json(&self) -> Value {
        let mut value = json!({ "in": self.input, "out": self.output, "cw": self.cache_write, "cr": self.cache_read, "source": self.source });
        if let Value::Object(fields) = &mut value {
            if !self.changed.is_empty() {
                fields.insert("changedAt".into(), changes_json(&self.changed));
            }
            if self.other_prices {
                fields.insert("otherPrices".into(), json!(true));
            }
        }
        value
    }

    fn merge(self, other: Rate) -> Rate {
        let (kept, other) =
            if other.used > self.used || (other.used == self.used && other.above(&self)) {
                (other, self)
            } else {
                (self, other)
            };
        let changed = merge_changes(&kept.changed, &other.changed);
        Rate {
            changed,
            first: kept.first.min(other.first),
            other_prices: kept.other_prices || other.other_prices || kept.differs(&other),
            unlisted: kept.unlisted || other.unlisted,
            unlogged: kept.unlogged || other.unlogged,
            ..kept
        }
    }

    fn above(&self, other: &Rate) -> bool {
        for (mine, theirs) in [
            (self.input, other.input),
            (self.output, other.output),
            (self.cache_write, other.cache_write),
            (self.cache_read, other.cache_read),
        ] {
            match mine.total_cmp(&theirs) {
                std::cmp::Ordering::Greater => return true,
                std::cmp::Ordering::Less => return false,
                std::cmp::Ordering::Equal => {}
            }
        }
        self.source > other.source
    }

    fn differs(&self, other: &Rate) -> bool {
        self.input != other.input
            || self.output != other.output
            || self.cache_write != other.cache_write
            || self.cache_read != other.cache_read
    }
}

/// The moments of two parts' tables, united by moment: the earlier first hour of the parts that hold
/// the moment and the later last one.
fn merge_changes(mine: &[Change], theirs: &[Change]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::with_capacity(mine.len() + theirs.len());
    for moment in mine.iter().chain(theirs) {
        match out.binary_search_by_key(&moment.at, |held| held.at) {
            Ok(at) => {
                out[at].first = out[at].first.min(moment.first);
                out[at].last = out[at].last.max(moment.last);
            }
            Err(at) => out.insert(at, moment.clone()),
        }
    }
    out
}

/// The `changedAt` the view writes: each moment with the hours the parts that hold it were used at.
pub(crate) fn changes_json(changed: &[Change]) -> Value {
    Value::Array(
        changed
            .iter()
            .map(
                |moment| json!({ "at": moment.at, "firstAt": moment.first, "usedAt": moment.last }),
            )
            .collect(),
    )
}

fn rate_fields(row: Option<&Value>) -> Option<[f64; 4]> {
    let row = row?;
    let value = |key: &str| {
        row.get(key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    Some([
        value("inputPerMillion")?,
        value("outputPerMillion")?,
        value("cacheCreationPerMillion")?,
        value("cacheReadPerMillion")?,
    ])
}

/// One moment of a served price's table, as `changedAt` carries it: `at`, `firstAt`, `usedAt`.
fn change_of(value: &Value) -> Option<Change> {
    let at = value.get("at").and_then(Value::as_i64)?;
    Some(Change {
        at,
        first: value.get("firstAt").and_then(Value::as_i64).unwrap_or(at),
        last: value.get("usedAt").and_then(Value::as_i64).unwrap_or(at),
    })
}

/// `listedRate`: the server's published rates for a model, when they are a listed rate.
pub fn listed_rate(rates: Option<&Value>) -> Option<Rate> {
    let rates = rates?;
    if rates.get("source").and_then(Value::as_str) == Some("fallback") {
        return None;
    }
    let [input, output, cache_write, cache_read] = rate_fields(Some(rates))?;
    Some(Rate {
        input,
        output,
        cache_write,
        cache_read,
        source: rates
            .get("source")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("builtin")
            .to_owned(),
        changed: rates
            .get("changedAt")
            .and_then(Value::as_array)
            .map(|moments| {
                moments
                    .iter()
                    .filter_map(change_of)
                    .collect::<Vec<Change>>()
            })
            .unwrap_or_default(),
        other_prices: rates.get("otherPrices").and_then(Value::as_bool) == Some(true),
        first: rates
            .get("firstAt")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| rates.get("usedAt").and_then(Value::as_i64).unwrap_or(0)),
        used: rates.get("usedAt").and_then(Value::as_i64).unwrap_or(0),
        unlisted: rates.get("unlisted").and_then(Value::as_bool) == Some(true),
        unlogged: rates.get("unlogged").and_then(Value::as_bool) == Some(true),
    })
}

/// A model's four token counts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tok {
    /// Uncached input.
    pub input: f64,
    /// Output.
    pub output: f64,
    /// Cache write.
    pub cache_write: f64,
    /// Cache read.
    pub cache_read: f64,
}

impl Tok {
    /// `total` = all four.
    pub fn total(&self) -> f64 {
        self.input + self.output + self.cache_write + self.cache_read
    }
    fn get(&self, key: &str) -> f64 {
        match key {
            "in" => self.input,
            "out" => self.output,
            "cw" => self.cache_write,
            _ => self.cache_read,
        }
    }
    fn to_json(self) -> Value {
        json!({ "in": self.input, "out": self.output, "cw": self.cache_write, "cr": self.cache_read })
    }
}

/// A model's per-type cost split (`modelSplit`).
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    /// The four type costs.
    pub cost: Tok,
    /// `"rates"` or `"shares"`.
    pub mode: &'static str,
    /// The rate, when the row or the mirror has a listed one.
    pub rate: Option<Rate>,
}

/// `modelSplit`: the server's own split when it reconciles, else the tokens at the listed rate when they add up,
/// else token shares of what is logged.
pub fn model_split(
    row: &Map<String, Value>,
    tok: Tok,
    total: f64,
    known: Option<f64>,
    at_ms: i64,
) -> Split {
    let shares = || Tok {
        input: if total > 0.0 {
            tok.input / total * known.unwrap_or(0.0)
        } else {
            0.0
        },
        output: if total > 0.0 {
            tok.output / total * known.unwrap_or(0.0)
        } else {
            0.0
        },
        cache_write: if total > 0.0 {
            tok.cache_write / total * known.unwrap_or(0.0)
        } else {
            0.0
        },
        cache_read: if total > 0.0 {
            tok.cache_read / total * known.unwrap_or(0.0)
        } else {
            0.0
        },
    };
    if !row.contains_key("rates") {
        let reconciled = analytics_model_rates::reconcile(row, at_ms);
        let rate = model_rates(
            row.get("model").and_then(Value::as_str).unwrap_or(""),
            at_ms,
        );
        let listed = (rate.source != "fallback").then(|| Rate {
            input: rate.input,
            output: rate.output,
            cache_write: rate.cache_write,
            cache_read: rate.cache_read,
            source: rate.source.to_owned(),
            changed: Vec::new(),
            other_prices: false,
            first: at_ms,
            used: at_ms,
            unlisted: false,
            unlogged: false,
        });
        return if listed.is_some() && reconciled.reconciled {
            Split {
                cost: Tok {
                    input: reconciled.input,
                    output: reconciled.output,
                    cache_write: reconciled.cache_write,
                    cache_read: reconciled.cache_read,
                },
                mode: "rates",
                rate: listed,
            }
        } else {
            Split {
                cost: shares(),
                mode: "shares",
                rate: listed,
            }
        };
    }
    let rate = listed_rate(row.get("rates"));
    let p = row.get("costByType").and_then(Value::as_object);
    let positive = |key: &str| {
        p.and_then(|p| p.get(key))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    if rate.is_some()
        && row.get("costByTypeReconciled").and_then(Value::as_bool) == Some(true)
        && let Some(p) = p
        && let (Some(input), Some(output), Some(cache_write), Some(cache_read)) = (
            positive("input"),
            positive("output"),
            positive("cacheWrite"),
            positive("cacheRead"),
        )
        && p.contains_key("input")
    {
        return Split {
            cost: Tok {
                input,
                output,
                cache_write,
                cache_read,
            },
            mode: "rates",
            rate,
        };
    }
    if let Some(rate) = &rate
        && let Some(known) = known
    {
        let cost = Tok {
            input: tok.input * rate.input / 1e6,
            output: tok.output * rate.output / 1e6,
            cache_write: tok.cache_write * rate.cache_write / 1e6,
            cache_read: tok.cache_read * rate.cache_read / 1e6,
        };
        if (cost.total() - known).abs() <= 0.005_f64.max(known * 1e-6) {
            return Split {
                cost,
                mode: "rates",
                rate: Some(rate.clone()),
            };
        }
    }
    Split {
        cost: shares(),
        mode: "shares",
        rate,
    }
}

/// One validated model row.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// `model`.
    pub model: String,
    /// `provider`.
    pub provider: String,
    /// `tools`: the tool ids that served it.
    pub tools: Vec<String>,
    /// The four token counts.
    pub tok: Tok,
    /// `total`.
    pub total: f64,
    /// `logged`: the logged cost, when the answer carries one.
    pub logged: Option<f64>,
    /// `hasCost`.
    pub has_cost: bool,
    /// `unk`: some of its cost is not logged.
    pub unk: bool,
    /// `cost`: the four type costs.
    pub cost: Tok,
    /// `mode`: how the four parts were found, as `Split::mode` names it.
    pub mode: &'static str,
    /// `rate`.
    pub rate: Option<Rate>,
}

/// One provider's session row (`sessions`).
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    /// `p`.
    pub provider: String,
    /// `label`.
    pub label: String,
    /// `sessions`: the count, when it is a non-negative integer.
    pub sessions: Option<f64>,
    /// `events`.
    pub events: Option<f64>,
    /// `cost`: the logged part, when there is an estimate.
    pub cost: Option<f64>,
    /// `unk`.
    pub unk: bool,
}

/// One computer the history store holds readings for (`historyOf`'s computers/backfill/incomplete/future/quality).
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryFacts {
    /// `computers`.
    pub computers: Vec<Value>,
    /// `backfill`.
    pub backfill: Vec<Value>,
    /// `incomplete`.
    pub incomplete: Vec<Value>,
    /// `future`.
    pub future: Vec<Value>,
    /// `quality`.
    pub quality: Vec<Value>,
}

fn parse(value: Option<&Value>) -> Option<i64> {
    ecma::parse_instant(value.and_then(Value::as_str).unwrap_or(""))
}

fn history_gaps(value: &Value) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|span| {
            let from = parse(span.get(0))?;
            let to = parse(span.get(1))?;
            (to > from).then(|| json!([from, to]))
        })
        .collect()
}

fn tool_label(tool: &str) -> String {
    source_tools()
        .iter()
        .find(|(id, _)| *id == tool)
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_else(|| tool.to_owned())
}

fn history_facts(raw: Option<&Value>) -> Option<HistoryFacts> {
    let raw = raw?.as_object()?;
    let computers_raw = raw.get("computers")?.as_array()?;
    let hosts = host_pairs();
    let host_label = |h: &str| {
        hosts
            .iter()
            .find(|(id, _)| id == h)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| h.to_owned())
    };
    let computers: Vec<Value> = computers_raw
        .iter()
        .filter(|c| c.get("host").and_then(Value::as_str).is_some())
        .map(|c| {
            let host = c.get("host").and_then(Value::as_str).unwrap_or("");
            let tool_gaps: Vec<Value> = c["toolGaps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    let tool = entry["tool"].as_str()?;
                    let gaps = history_gaps(&entry["gaps"]);
                    (!gaps.is_empty()).then(|| json!({"label": tool_label(tool), "gaps": gaps}))
                })
                .collect();
            let mut row = json!({
                "host": host,
                "label": host_label(host),
                "oldest": parse(c.get("oldestAt")).map_or(Value::Null, |v| json!(v)),
                "lastRead": parse(c.get("lastReadAt")).map_or(Value::Null, |v| json!(v)),
                "gaps": history_gaps(&c["gaps"]),
            });
            if !tool_gaps.is_empty() {
                row["toolGaps"] = json!(tool_gaps);
            }
            row
        })
        .collect();
    let historical: Vec<&Value> = raw
        .get("backfill")
        .and_then(|b| b.get("sources"))
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|b| b.is_object()).collect())
        .unwrap_or_default();
    let backfill: Vec<Value> = historical
        .iter()
        .filter(|b| {
            matches!(
                b.get("state").and_then(Value::as_str),
                Some("pending" | "running")
            )
        })
        .map(|b| {
            let files_read = b.get("filesRead").and_then(Value::as_i64);
            let files_total = b.get("filesTotal").and_then(Value::as_i64);
            let pct = match (files_read, files_total) {
                (Some(read), Some(total)) if total > 0 => json!(99.min(read * 100 / total)),
                _ => Value::Null,
            };
            json!({
                "host": host_label(b.get("host").and_then(Value::as_str).unwrap_or("")),
                "tool": tool_label(b.get("tool").and_then(Value::as_str).unwrap_or("")),
                "pct": pct,
            })
        })
        .collect();
    let incomplete: Vec<Value> = historical
        .iter()
        .filter(|b| {
            matches!(b.get("state").and_then(Value::as_str), Some("failed"))
                || b.get("unreadableRecords")
                    .and_then(Value::as_i64)
                    .is_some_and(|n| n > 0)
        })
        .map(|b| {
            let n = b
                .get("unreadableRecords")
                .and_then(Value::as_i64)
                .filter(|n| *n > 0)
                .unwrap_or(0);
            json!({
                "host": host_label(b.get("host").and_then(Value::as_str).unwrap_or("")),
                "tool": tool_label(b.get("tool").and_then(Value::as_str).unwrap_or("")),
                "n": n,
            })
        })
        .collect();
    let future: Vec<Value> = raw
        .get("sources")
        .and_then(Value::as_array)
        .map(|sources| {
            sources
                .iter()
                .filter(|s| {
                    s.get("futureDated")
                        .and_then(Value::as_i64)
                        .is_some_and(|n| n > 0)
                })
                .map(|s| {
                    json!({
                        "host": host_label(s.get("host").and_then(Value::as_str).unwrap_or("")),
                        "tool": tool_label(s.get("tool").and_then(Value::as_str).unwrap_or("")),
                        "n": s.get("futureDated").and_then(Value::as_i64).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let quality: Vec<Value> = raw
        .get("quality")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|q| q.get("flags").and_then(Value::as_array).is_some())
                .filter_map(|q| {
                    let from = parse(q.get("from"));
                    let to = parse(q.get("to"));
                    let (Some(from), Some(to)) = (from, to) else {
                        return None;
                    };
                    if to <= from {
                        return None;
                    }
                    let flags: Vec<String> = q
                        .get("flags")
                        .and_then(Value::as_array)
                        .map(|flags| {
                            flags
                                .iter()
                                .filter_map(|f| f.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(json!({
                        "tool": tool_label(q.get("tool").and_then(Value::as_str).unwrap_or("")),
                        "flags": flags,
                        "from": from,
                        "to": to,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(HistoryFacts {
        computers,
        backfill,
        incomplete,
        future,
        quality,
    })
}

/// The validated activity (`buildActivityRows`'s answer plus the two window ends).
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityData {
    /// Whether an answer with readable totals was given.
    pub available: bool,
    /// `act.status`.
    pub status: String,
    /// `act.refreshing`.
    pub refreshing: bool,
    /// The remote computers a scan is still waiting on (`remoteHosts`, ids).
    pub refreshing_remote: Vec<String>,
    /// `act.message`.
    pub message: String,
    /// The validated hourly rows, in time order.
    pub hours: Vec<HourRow>,
    /// The validated model rows.
    pub models: Vec<Model>,
    /// The models whose listed rate does not reconcile with their logged cost.
    pub unreconciled: Vec<Model>,
    /// Each provider's blended token rates.
    pub blend: Vec<(String, Blend)>,
    /// The provider session rows.
    pub sessions: Vec<SessionRow>,
    /// `act.sessions.total`.
    pub session_total: Option<f64>,
    /// `act.sessions.sample` (raw rows; the session table validates them).
    pub session_sample: Vec<Value>,
    /// `act.sessions.truncated`.
    pub sessions_truncated: bool,
    /// Some cost in the answer is not logged.
    pub cost_missing: bool,
    /// Some usage came from a provider other than Claude and Codex.
    pub others: bool,
    /// The providers the answer reports, in page order.
    pub providers: Vec<String>,
    /// The provider names the response's tables override (`label(p)`).
    pub names: Vec<(String, String)>,
    /// The tools whose logs hold each provider's usage (`tools(p)`).
    pub tools_of: Vec<(String, Vec<String>)>,
    /// `payload.range.preset`.
    pub api_preset: String,
    /// `payloadViewKey(payload)`.
    pub api_key: String,
    /// `Date.parse(payload.range.from)`.
    pub api_from: Option<i64>,
    /// `Date.parse(act.fetchedAt)`.
    pub fetched: Option<i64>,
    /// `"hour"` or `"day"`.
    pub resolution: &'static str,
    /// The history store's coverage.
    pub history: Option<HistoryFacts>,
    /// `Date.parse(payload.range.availableFrom)`.
    pub available_from: Option<i64>,
    /// `win0`: the first instant the logs cover.
    pub win0: i64,
    /// `win1`: the last instant the logs were read.
    pub win1: i64,
}

fn model_json(m: &Model) -> Value {
    json!({
        "model": m.model, "provider": m.provider, "tools": m.tools, "tok": m.tok.to_json(),
        "total": m.total, "logged": m.logged.map_or(Value::Null, |v| json!(v)),
        "hasCost": m.has_cost, "unk": m.unk, "cost": m.cost.to_json(),
        "mode": m.mode, "rate": m.rate.as_ref().map_or(Value::Null, Rate::to_json),
    })
}

impl ActivityData {
    /// A provider's name (`label(p)`).
    pub fn label(&self, provider: &str) -> String {
        self.names
            .iter()
            .find(|(id, _)| id == provider)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| provider_label(provider).to_owned())
    }

    /// The tools whose logs hold a provider's usage (`tools(p)`).
    pub fn tools(&self, provider: &str) -> Vec<String> {
        self.tools_of
            .iter()
            .find(|(id, _)| id == provider)
            .map(|(_, tools)| tools.clone())
            .unwrap_or_default()
    }

    /// The activity view `analytics_stats` reads: the rows, the model modes and the blend.
    pub fn activity(&self) -> Activity {
        Activity {
            hours: self.hours.clone(),
            models: self
                .models
                .iter()
                .map(|m| ModelRow {
                    provider: m.provider.clone(),
                    mode: m.mode.to_owned(),
                    total: m.total,
                    logged: m.logged.unwrap_or(0.0),
                    unk: m.unk,
                })
                .collect(),
            history: self.history_view(),
            cost_missing: self.cost_missing,
            blend: self.blend.clone(),
            gap_tools: Vec::new(),
        }
    }

    pub(crate) fn history_view(&self) -> Option<History> {
        self.history.as_ref().map(|h| History {
            computers: h
                .computers
                .iter()
                .map(|c| {
                    let oldest = c.get("oldest").and_then(Value::as_f64);
                    let label = c
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let gaps = |value: &Value| {
                        value
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|g| Some((g.get(0)?.as_f64()?, g.get(1)?.as_f64()?)))
                            .collect()
                    };
                    let tool_gaps = c["toolGaps"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|tool| {
                            Some(ToolGaps {
                                label: tool["label"].as_str()?.to_owned(),
                                gaps: gaps(&tool["gaps"]),
                            })
                        })
                        .collect();
                    Computer {
                        oldest,
                        gaps: gaps(&c["gaps"]),
                        tool_gaps,
                        label,
                    }
                })
                .collect(),
        })
    }

    pub(crate) fn gap_tools(&self, provider: &str) -> Vec<String> {
        if provider.is_empty() || provider == "all" {
            return Vec::new();
        }
        self.tools(provider)
            .iter()
            .map(|tool| tool_label(tool))
            .collect()
    }

    /// The JSON the golden records (`activityData` without its function members).
    pub fn to_json(&self) -> Value {
        json!({
            "available": self.available,
            "status": self.status,
            "refreshing": self.refreshing,
            "refreshingRemote": self.refreshing_remote,
            "message": self.message,
            "hours": self.hours.iter().map(|r| json!({
                "t": r.t, "p": r.p, "in": r.input, "out": r.output, "cw": r.cache_write, "cr": r.cache_read,
                "cost": r.cost, "unk": r.unk,
            })).collect::<Vec<_>>(),
            "models": self.models.iter().map(model_json).collect::<Vec<_>>(),
            "unreconciled": self.unreconciled.iter().map(model_json).collect::<Vec<_>>(),
            "blend": self.blend.iter().map(|(p, b)| (p.clone(), json!({ "in": b.input, "out": b.output, "cw": b.cache_write, "cr": b.cache_read }))).collect::<Map<String, Value>>(),
            "sessions": self.sessions.iter().map(|s| json!({
                "p": s.provider, "label": s.label,
                "sessions": s.sessions.map_or(Value::Null, |v| json!(v)),
                "events": s.events.map_or(Value::Null, |v| json!(v)),
                "cost": s.cost.map_or(Value::Null, |v| json!(v)),
                "unk": s.unk,
            })).collect::<Vec<_>>(),
            "sessionTotal": self.session_total.map_or(Value::Null, |v| json!(v)),
            "sessionSample": self.session_sample,
            "sessionsTruncated": self.sessions_truncated,
            "costMissing": self.cost_missing,
            "others": self.others,
            "providers": self.providers,
            "labels": self.providers.iter().map(|p| json!([p, self.label(p)])).collect::<Vec<_>>(),
            "tools": self.providers.iter().map(|p| json!([p, self.tools(p)])).collect::<Vec<_>>(),
            "apiPreset": self.api_preset,
            "apiKey": self.api_key,
            "apiFrom": self.api_from.map_or(Value::Null, |v| json!(v)),
            "fetched": self.fetched.map_or(Value::Null, |v| json!(v)),
            "resolution": self.resolution,
            "history": self.history.as_ref().map_or(Value::Null, history_json),
            "availableFrom": self.available_from.map_or(Value::Null, |v| json!(v)),
            "win0": self.win0,
            "win1": self.win1,
        })
    }
}

fn history_json(h: &HistoryFacts) -> Value {
    json!({
        "computers": h.computers,
        "backfill": h.backfill,
        "incomplete": h.incomplete,
        "future": h.future,
        "quality": h.quality,
    })
}

fn tool_list(value: Option<&Value>) -> Vec<String> {
    let list = value.and_then(Value::as_array);
    tools()
        .iter()
        .filter(|(id, _)| list.is_some_and(|l| l.iter().any(|v| v.as_str() == Some(id))))
        .map(|(id, _)| (*id).to_owned())
        .collect()
}

/// `payloadViewKey(payload)`.
pub fn payload_view_key(payload: &Value) -> String {
    let preset = payload
        .get("range")
        .and_then(|r| r.get("preset"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let days = payload.get("range").and_then(|r| r.get("days"));
    if preset == "custom"
        && let Some(days) = days
        && let (Some(from), Some(to)) = (
            days.get("from").and_then(Value::as_str),
            days.get("to").and_then(Value::as_str),
        )
    {
        return format!("custom:{from}:{to}");
    }
    preset.to_owned()
}

/// `buildActivityRows` + `activityData`: the validated answer and the window it covers at `now`.
pub fn activity_data(payload: &Value, now: i64) -> R<ActivityData> {
    activity_data_with_hours(payload, now, |_, _, _| {})
}

pub(crate) fn activity_data_with_hours(
    payload: &Value,
    now: i64,
    mut on_hour: impl FnMut(&str, i64, &Value),
) -> R<ActivityData> {
    let act = payload.get("activity").cloned().unwrap_or(Value::Null);
    let status = act.get("status").and_then(Value::as_str).unwrap_or("");
    let available = matches!(status, "ok" | "cached") && tokens(act.get("totals"));
    let mut known: Vec<String> = provider_order().iter().map(|p| (*p).to_owned()).collect();
    for key in ["providers"] {
        for row in payload
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .chain(
                act.get("providers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
        {
            let provider = row.get("provider").and_then(Value::as_str).unwrap_or("");
            if valid_provider(provider) && !known.iter().any(|k| k == provider) {
                known.push(provider.to_owned());
            }
        }
    }
    let is_known = |p: &str| valid_provider(p) && known.iter().any(|k| k == p);
    let mut hours: Vec<HourRow> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut cost_missing = false;
    if available {
        for row in act
            .get("byHour")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let value = row.get("hour").and_then(Value::as_str).unwrap_or("");
            if !is_iso_hour(value)
                || !is_known(row.get("provider").and_then(Value::as_str).unwrap_or(""))
                || !tokens(Some(row))
            {
                continue;
            }
            let Some(t) = ecma::parse_instant(value) else {
                continue;
            };
            if !ecma::to_iso_string(t)
                .is_some_and(|iso| iso.len() >= 13 && iso[..13] == value[..13])
            {
                continue;
            }
            let provider = row.get("provider").and_then(Value::as_str).unwrap_or("");
            let key = format!("{provider}|{t}");
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            on_hour(provider, t, row);
            let est = row
                .get("estimatedCostUsd")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0);
            if est.is_none() {
                cost_missing = true;
            }
            let nl = not_logged_part(Some(row), est);
            let num = |field: &str| row.get(field).and_then(Value::as_f64).unwrap_or(0.0);
            hours.push(HourRow {
                t,
                p: provider.to_owned(),
                input: num("inputTokens"),
                output: num("outputTokens"),
                cache_write: num("cacheCreationTokens"),
                cache_read: num("cacheReadTokens"),
                cost: match est {
                    Some(est) => (est - nl).max(0.0),
                    None => 0.0,
                },
                unk: nl > TINY,
            });
        }
    }
    hours.sort_by_key(|row| row.t);
    let mut models: Vec<Model> = Vec::new();
    let mut model_seen: Vec<String> = Vec::new();
    if available {
        for row in act
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let provider = row.get("provider").and_then(Value::as_str).unwrap_or("");
            let model = row.get("model").and_then(Value::as_str).unwrap_or("");
            if !is_known(provider)
                || model.is_empty()
                || !tokens(Some(row))
                || model == "<synthetic>"
            {
                continue;
            }
            let key = format!("{provider}|{model}");
            if model_seen.contains(&key) {
                continue;
            }
            model_seen.push(key);
            let tok = Tok {
                input: row
                    .get("inputTokens")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                output: row
                    .get("outputTokens")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                cache_write: row
                    .get("cacheCreationTokens")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                cache_read: row
                    .get("cacheReadTokens")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            };
            let total = tok.total();
            let est = row
                .get("estimatedCostUsd")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0);
            let legacy = row.get("fallbackCostUsd").is_none()
                && row.get("rates").is_none()
                && row.get("costByType").is_none();
            let nl = if legacy {
                if est.is_some() && model_rates(model, now).source == "fallback" {
                    est.unwrap_or(0.0)
                } else {
                    0.0
                }
            } else {
                not_logged_part(Some(row), est)
            };
            let logged = est.map(|est| (est - nl).max(0.0));
            let split = model_split(
                row.as_object().expect("a model row"),
                tok,
                total,
                logged,
                now,
            );
            models.push(Model {
                model: model.to_owned(),
                provider: provider.to_owned(),
                tools: tool_list(row.get("tools")),
                tok,
                total,
                logged,
                has_cost: est.is_some(),
                unk: nl > TINY,
                cost: split.cost,
                mode: split.mode,
                rate: split.rate,
            });
        }
    }
    let unreconciled: Vec<Model> = models
        .iter()
        .filter(|m| {
            m.mode == "shares"
                && m.rate.is_some()
                && (m.total > 0.0 || m.logged.unwrap_or(0.0) > 0.0)
        })
        .cloned()
        .collect();
    let provider_rows: Vec<&Value> = if available {
        act.get("providers")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter(|p| {
                        valid_provider(p.get("provider").and_then(Value::as_str).unwrap_or(""))
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut providers: Vec<String> = Vec::new();
    for p in hours
        .iter()
        .map(|r| r.p.clone())
        .chain(models.iter().map(|m| m.provider.clone()))
        .chain(provider_rows.iter().map(|p| {
            p.get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        }))
    {
        if !providers.contains(&p) {
            providers.push(p);
        }
    }
    providers.sort_by(|a, b| by_provider_order(a, b));
    let mut blend: Vec<(String, Blend)> = Vec::new();
    for p in &providers {
        let list: Vec<&Model> = models.iter().filter(|m| &m.provider == p).collect();
        let mut row = Blend::default();
        for (key, _, _, _) in TYPES {
            let tk: f64 = list.iter().map(|m| m.tok.get(key)).sum();
            let c: f64 = list.iter().map(|m| m.cost.get(key)).sum();
            let value = if tk > 0.0 { c / tk } else { 0.0 };
            match key {
                "in" => row.input = value,
                "out" => row.output = value,
                "cw" => row.cache_write = value,
                _ => row.cache_read = value,
            }
        }
        blend.push((p.clone(), row));
    }
    let range = payload.get("range");
    let api_from = parse(range.and_then(|r| r.get("from")));
    let fetched = parse(act.get("fetchedAt"));
    let mut names: Vec<(String, String)> = provider_order()
        .iter()
        .map(|id| ((*id).to_owned(), provider_label(id).to_owned()))
        .collect();
    for row in &provider_rows {
        let provider = row.get("provider").and_then(Value::as_str).unwrap_or("");
        let label = row.get("label").and_then(Value::as_str).unwrap_or("");
        if !label.is_empty() && !label.ends_with(" logs") {
            names.retain(|(id, _)| id != provider);
            names.push((provider.to_owned(), label.to_owned()));
        }
    }
    for row in payload
        .get("providers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let provider = row.get("provider").and_then(Value::as_str).unwrap_or("");
        let label = row.get("label").and_then(Value::as_str).unwrap_or("");
        if valid_provider(provider) && !label.is_empty() {
            names.retain(|(id, _)| id != provider);
            names.push((provider.to_owned(), label.to_owned()));
        }
    }
    let label = |p: &str| {
        names
            .iter()
            .find(|(id, _)| id == p)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| p.to_owned())
    };
    let mut tools_of: Vec<(String, Vec<String>)> = Vec::new();
    for row in &provider_rows {
        let provider = row.get("provider").and_then(Value::as_str).unwrap_or("");
        if !tools_of.iter().any(|(id, _)| id == provider) {
            tools_of.push((provider.to_owned(), tool_list(row.get("tools"))));
        }
    }
    let mut sessions: Vec<SessionRow> = Vec::new();
    let mut session_seen: Vec<String> = Vec::new();
    for p in &provider_rows {
        let provider = p.get("provider").and_then(Value::as_str).unwrap_or("");
        if session_seen.iter().any(|id| id == provider) {
            continue;
        }
        session_seen.push(provider.to_owned());
        let totals = p.get("totals");
        let est = totals
            .and_then(|t| t.get("estimatedCostUsd"))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0);
        let nl = not_logged_part(totals, est);
        sessions.push(SessionRow {
            provider: provider.to_owned(),
            label: label(provider),
            sessions: p
                .get("sessionCount")
                .and_then(Value::as_i64)
                .map(|n| n as f64),
            events: p
                .get("usageEvents")
                .and_then(Value::as_i64)
                .map(|n| n as f64),
            cost: est.map(|est| (est - nl).max(0.0)),
            unk: nl > TINY,
        });
    }
    let session_total = act
        .get("sessions")
        .and_then(|s| s.get("total"))
        .and_then(Value::as_i64)
        .map(|n| n as f64);
    let session_sample = act
        .get("sessions")
        .and_then(|s| s.get("sample"))
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|s| s.is_object()).cloned().collect())
        .unwrap_or_default();
    let sessions_truncated = act
        .get("sessions")
        .and_then(|s| s.get("truncated"))
        .and_then(Value::as_bool)
        == Some(true);
    let others = hours
        .iter()
        .any(|r| !crate::analytics_stats::own_series(&r.p))
        || models
            .iter()
            .any(|m| !crate::analytics_stats::own_series(&m.provider));
    let hosts = host_pairs();
    let refreshing_remote: Vec<String> = act
        .get("refreshingRemote")
        .and_then(Value::as_array)
        .map(|list| {
            hosts
                .iter()
                .filter(|(id, _)| id != "ubuntu")
                .filter(|(id, _)| list.iter().any(|v| v.as_str() == Some(id.as_str())))
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default();
    let resolution = if act.get("resolution").and_then(Value::as_str) == Some("day")
        || range
            .and_then(|r| r.get("resolution"))
            .and_then(Value::as_str)
            == Some("day")
    {
        "day"
    } else {
        "hour"
    };
    let history = history_facts(act.get("history"));
    let available_from = parse(range.and_then(|r| r.get("availableFrom")));
    let first_hour = hours.first().map(|r| r.t);
    let win0 = match api_from {
        Some(from) => {
            #[allow(clippy::cast_precision_loss)]
            let ceil = (from as f64 / H as f64).ceil() as i64 * H;
            first_hour.map_or(ceil, |first| ceil.min(first))
        }
        None => first_hour.unwrap_or(now - 7 * D),
    };
    let win1 = match fetched {
        Some(fetched) => fetched.min(now),
        None => match hours.last() {
            Some(last) => (last.t + H).min(now),
            None => now,
        },
    };
    Ok(ActivityData {
        available,
        status: status.to_owned(),
        refreshing: act.get("refreshing").and_then(Value::as_bool) == Some(true),
        refreshing_remote,
        message: act
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        hours,
        models,
        unreconciled,
        blend,
        sessions,
        session_total,
        session_sample,
        sessions_truncated,
        cost_missing,
        others,
        providers,
        names,
        tools_of,
        api_preset: range
            .and_then(|r| r.get("preset"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        api_key: payload_view_key(payload),
        api_from,
        fetched,
        resolution,
        history,
        available_from,
        win0,
        win1,
    })
}

fn is_iso_hour(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !(bytes.len() == 17 || bytes.len() == 20) {
        return false;
    }
    let shape = bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[14] == b'0'
        && bytes[15] == b'0'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12]
            .iter()
            .all(|i| bytes[*i].is_ascii_digit());
    if !shape {
        return false;
    }
    if bytes.len() == 17 {
        bytes[16] == b'Z'
    } else {
        bytes[16] == b':' && bytes[17] == b'0' && bytes[18] == b'0' && bytes[19] == b'Z'
    }
}

/// The page's range state (the fields `pageRange` reads).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageState {
    /// `state.range`.
    pub range: String,
    /// `state.from` (a custom range's first day, or a preset's from).
    pub from: Option<i64>,
    /// `state.to`.
    pub to: Option<i64>,
    /// `state.prov`: the provider filter (`""` reads as every provider).
    pub prov: String,
    /// `state.heat`: `"cost"` or `"tokens"`.
    pub heat: String,
    /// `state.donut`: `"tokens"` or `"cost"`.
    pub donut: String,
    /// `state.cbmSort`: `"cost"` or `"tokens"`.
    pub cbm_sort: String,
    /// `state.donutOpen`: the open legend groups.
    pub donut_open: Vec<String>,
    /// `state.split`: draw each token type as its own trend level.
    pub split: bool,
    /// `state.cache`: include the cache-read level.
    pub cache: bool,
}

/// The page range the blocks are cut from (`pageRange`): `[a2, b)` clipped to the logs read, `step` the bucket.
#[derive(Clone, Debug, PartialEq)]
pub struct PageRange {
    /// `range`.
    pub range: String,
    /// The range's own first instant.
    pub a: i64,
    /// Its exclusive end.
    pub b: i64,
    /// The first instant the logs cover.
    pub a2: i64,
    /// The exclusive end of the drawn range.
    pub end: i64,
    /// The bucket size in ms.
    pub step: i64,
    /// The request's clock.
    pub now: i64,
    /// The range starts before the logs do.
    pub clipped: bool,
    /// Time the logs do not cover at the range's end.
    pub unread: i64,
}

fn week_bucket_count(zone: &Zone, a: i64, e: i64, w: i64) -> Option<i64> {
    if e <= a {
        return Some(0);
    }
    let lo = analytics_time::bucket_week(zone, a, w)?;
    Some(((analytics_time::week_index(zone, e - 1)? - lo) as f64 / w as f64).floor() as i64 + 1)
}

/// `pageRange`.
pub fn page_range(state: &PageState, data: &ActivityData, now: i64, zone: &Zone) -> R<PageRange> {
    let range = if state.range.is_empty() {
        "7d"
    } else {
        state.range.as_str()
    };
    let mut b = now;
    let mut a = match range {
        "24h" => now - D,
        "7d" => now - 7 * D,
        "30d" => now - 30 * D,
        "90d" => now - 90 * D,
        "month" => analytics_time::month_start(zone, now).ok_or(crate::js::Decline("zone"))?,
        "custom" => match (state.from, state.to) {
            (Some(from), Some(to)) => {
                b = now.min(to);
                from
            }
            _ => data.win0,
        },
        _ => data.win0,
    };
    if !matches!(range, "custom") {
        b = now;
        a = match range {
            "24h" => now - D,
            "7d" => now - 7 * D,
            "30d" => now - 30 * D,
            "90d" => now - 90 * D,
            "month" => analytics_time::month_start(zone, now).ok_or(crate::js::Decline("zone"))?,
            _ => data.win0,
        };
    }
    let a2 = a.max(data.win0);
    let span = b - a2;
    let mut step = match range {
        "24h" => H,
        "7d" => 4 * H,
        "30d" | "90d" => D,
        _ => {
            if span <= 2 * D + H {
                H
            } else if span <= 10 * D {
                4 * H
            } else if span <= 120 * D {
                D
            } else {
                WEEK
            }
        }
    };
    if data.resolution == "day" && step < D {
        step = D;
    }
    let end = b.min(data.win1);
    while step >= WEEK && week_bucket_count(zone, a2, end, step / WEEK).unwrap_or(0) > 800 {
        step *= 2;
    }
    Ok(PageRange {
        range: range.to_owned(),
        a,
        b,
        a2,
        end,
        step,
        now,
        clipped: a < data.win0 - H,
        unread: if data.win1 < b { b - data.win1 } else { 0 },
    })
}

/// `stepWord`.
pub fn step_word(step: i64) -> String {
    if step > WEEK {
        format!("{}-week", (step as f64 / WEEK as f64).round() as i64)
    } else if step >= WEEK {
        "Weekly".to_owned()
    } else if step >= D {
        "Daily".to_owned()
    } else if step == H {
        "Hourly".to_owned()
    } else {
        format!("{}-hour", (step as f64 / H as f64).round() as i64)
    }
}

/// `apiRangeFor`: the answer key a page range is drawn from.
pub fn api_range_for(state: &PageState, now: i64, zone: &Zone) -> R<String> {
    let range = state.range.as_str();
    for preset in ["24h", "7d", "30d", "90d", "all"] {
        if range == preset {
            return Ok(preset.to_owned());
        }
    }
    if range == "month" {
        let start = analytics_time::month_start(zone, now).ok_or(crate::js::Decline("zone"))?;
        if start >= now - D {
            return Ok("24h".into());
        }
        if start >= now - 7 * D {
            return Ok("7d".into());
        }
        if start >= now - 30 * D {
            return Ok("30d".into());
        }
        return Ok("month".into());
    }
    if range == "custom"
        && let Some(from) = state.from
    {
        if from >= now - 30 * D + H {
            return Ok(if from >= now - D {
                "24h"
            } else if from >= now - 7 * D {
                "7d"
            } else {
                "30d"
            }
            .into());
        }
        let to = state.to.unwrap_or(now).max(from) - 1;
        #[allow(clippy::cast_precision_loss)]
        return Ok(format!(
            "custom:{}:{}",
            analytics_time::iso_day(zone, from).ok_or(crate::js::Decline("zone"))?,
            analytics_time::iso_day(zone, to).ok_or(crate::js::Decline("zone"))?
        ));
    }
    Ok("30d".into())
}

/// `apiQueryFor`: the query a key asks for.
pub fn api_query_for(key: &str) -> Vec<(String, String)> {
    if let Some(rest) = key.strip_prefix("custom:")
        && let Some((from, to)) = rest.split_once(':')
        && is_iso_day(from)
        && is_iso_day(to)
    {
        return vec![
            ("range".into(), "custom".into()),
            ("from".into(), from.into()),
            ("to".into(), to.into()),
        ];
    }
    vec![("range".into(), key.into())]
}

fn is_iso_day(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && [0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|i| bytes[*i].is_ascii_digit())
}

/// A map of provider ids to values, for callers that index a provider's facts (`HashMap` loses no order they read).
pub type ByProvider<T> = HashMap<String, T>;

#[cfg(test)]
mod tests {
    fn priced() -> Rate {
        Rate {
            input: 4.0,
            output: 20.0,
            cache_write: 0.0,
            cache_read: 0.2,
            source: "builtin".to_owned(),
            changed: vec![Change {
                at: 1_798_790_400_000,
                first: 1_798_780_800_000,
                last: 1_798_800_000_000,
            }],
            other_prices: false,
            first: 1_798_780_800_000,
            used: 1_798_800_000_000,
            unlisted: false,
            unlogged: false,
        }
    }

    fn part(rate: Rate) -> Part {
        Part {
            price: Some(rate),
            logged: false,
            unlogged: false,
        }
    }

    fn without_a_price(logged: bool, unlogged: bool) -> Part {
        Part {
            price: None,
            logged,
            unlogged,
        }
    }

    #[test]
    fn a_part_without_a_listed_price_keeps_the_others_price_and_sets_the_flag() {
        let logged = join([part(priced())]).expect("the listed price");
        assert_eq!(
            (logged.input, logged.output, logged.cache_read),
            (4.0, 20.0, 0.2)
        );
        assert!(
            !logged.unlisted && !logged.unlogged,
            "every part was priced"
        );
        for parts in [
            vec![part(priced()), without_a_price(true, false)],
            vec![without_a_price(true, false), part(priced())],
        ] {
            let unlisted = join(parts).expect("the listed price");
            assert_eq!(
                (unlisted.input, unlisted.output, unlisted.cache_read),
                (4.0, 20.0, 0.2)
            );
            assert!(unlisted.unlisted, "the part without a price was logged");
            assert!(!unlisted.unlogged);
            assert!(!unlisted.other_prices);
            assert_eq!(
                unlisted.changed,
                vec![Change {
                    at: 1_798_790_400_000,
                    first: 1_798_780_800_000,
                    last: 1_798_800_000_000,
                }]
            );
        }
        for parts in [
            vec![part(priced()), without_a_price(false, true)],
            vec![without_a_price(false, true), part(priced())],
        ] {
            let unlogged = join(parts).expect("the listed price");
            assert!(!unlogged.unlisted, "no logged cost to speak of");
            assert!(unlogged.unlogged);
        }
        let both =
            join(vec![part(priced()), without_a_price(true, true)]).expect("the listed price");
        assert!(both.unlisted && both.unlogged, "each fact of the part");
        assert_eq!(
            join([without_a_price(true, true)]),
            None::<Rate>,
            "one part with no price has no price"
        );
    }

    #[test]
    fn the_join_keeps_the_later_hour_and_the_dearest_at_one_hour_in_either_order() {
        let mut earlier = priced();
        earlier.used = 1_798_000_000_000;
        earlier.input = 6.0;
        let later = priced();
        let one = join([part(earlier.clone()), part(later.clone())]).expect("a price");
        let other = join([part(later.clone()), part(earlier)]).expect("a price");
        assert_eq!(one, other);
        assert_eq!(one.input, 4.0, "the later hour holds the shown price");
        assert!(one.other_prices, "the two prices differ");
        let mut same = later.clone();
        same.input = 6.0;
        let tie = join([part(same), part(later)]).expect("a price");
        assert_eq!(tie.input, 6.0, "at one hour the larger input wins");
    }

    use super::*;

    #[test]
    fn chart_bucket_names_the_unread_tool_when_another_tool_has_coverage() {
        let now = parse(Some(&json!("2026-12-03T00:00:00Z"))).expect("fixture instant");
        let from = now - H;
        let payload = json!({"activity": {"history": {"computers": [{
            "host": "fixture",
            "oldestAt": "2026-12-02T00:00:00Z",
            "gaps": [],
            "toolGaps": [{"tool": "codex", "gaps": [[
                "2026-12-02T23:00:00Z", "2026-12-03T00:00:00Z"
            ]]}]
        }]}}});
        let data = activity_data(&payload, now).expect("fixture");
        let zone =
            intl::Zone::proven(from - D, now + D, &[[from - D, 0]]).expect("fixture UTC zone");
        let range = crate::analytics_stats::BlockRange {
            a2: from,
            b: now,
            end: now,
            step: H,
        };
        let buckets = crate::analytics_stats::buckets(
            &zone,
            &data.activity(),
            range,
            crate::analytics_stats::Provider::All,
        )
        .expect("range covered");
        assert_eq!(buckets.len(), 1);
        assert!(!buckets[0].gap);
        assert_eq!(buckets[0].missing, ["fixture (Codex)"]);
    }

    #[test]
    fn an_unknown_provider_id_is_not_a_provider() {
        assert!(valid_provider("kimi-code"));
        assert!(!valid_provider("Other"));
        assert!(!valid_provider(""));
        assert!(!valid_provider("a".repeat(41).as_str()));
    }

    #[test]
    fn an_iso_hour_is_the_answer_shape_the_page_accepts() {
        assert!(is_iso_hour("2026-11-30T12:00:00Z"));
        assert!(is_iso_hour("2026-11-30T12:00Z"));
        assert!(!is_iso_hour("2026-11-30T12:01:00Z"));
        assert!(!is_iso_hour("2026-11-30 12:00:00Z"));
    }

    #[test]
    fn the_step_words_are_the_scripts_own() {
        assert_eq!(step_word(H), "Hourly");
        assert_eq!(step_word(4 * H), "4-hour");
        assert_eq!(step_word(D), "Daily");
        assert_eq!(step_word(WEEK), "Weekly");
        assert_eq!(step_word(3 * WEEK), "3-week");
    }
}
