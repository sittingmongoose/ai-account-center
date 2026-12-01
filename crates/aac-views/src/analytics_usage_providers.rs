//! The Analytics "Tokens by provider" summary and the provider picker: `analytics-usage.mjs`'s `providersView` and
//! `providerChoices` (`markOf`, the packing widths, `bump`).
//!
//! The summary divides the same hourly rows the KPI row sums, so its parts add up to the range's total; the picker
//! offers All, then every provider that served usage in the range, in the dashboard's order and Other last. A
//! provider with no usage is not offered, except the one already picked (its empty state can say so).

use crate::analytics_stats::TINY;
use crate::analytics_usage::{ActivityData, PageRange, PageState, by_provider_order};
use crate::analytics_usage_head::{and_list, money_text, rows_in, share1, tokc, tokx};
use crate::js::{self, R};
use serde_json::{Value, json};

/// The summary line's packing widths, px (`LINE`): the caption, the gap, a mark, a character and a digit.
pub const LINE_LABEL: f64 = 160.0;
/// The gap between two items.
pub const LINE_GAP: f64 = 26.0;
/// A provider mark's width.
pub const LINE_MARK: f64 = 21.0;
/// A label character's width.
pub const LINE_CHAR: f64 = 7.1;
/// A value digit's width.
pub const LINE_DIGIT: f64 = 7.7;
/// The trailing note's width.
pub const LINE_NOTE: f64 = 92.0;

/// `markOf`: a provider's mark id, none for "other".
pub fn mark_of(provider: &str) -> &str {
    if provider == "other" { "" } else { provider }
}

/// `itemWidth`: one item's rough text width.
fn item_width(item: &Value) -> f64 {
    let mark = item["mark"].as_str().unwrap_or("");
    let label = item["label"].as_str().unwrap_or("");
    let value = item["value"].as_str().unwrap_or("");
    (if mark.is_empty() { 0.0 } else { LINE_MARK })
        + js::utf16_len(label) as f64 * LINE_CHAR
        + 5.0
        + js::utf16_len(value) as f64 * LINE_DIGIT
}

/// The empty summary (`providersView`'s `none`).
fn none() -> Value {
    json!({ "shown": false, "label": "", "note": "", "items": [], "lines": [] })
}

/// `providersView`: the tokens each provider served in the range, packed into lines that fit `width`.
pub fn providers_view(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    width: Option<f64>,
) -> R<Value> {
    if !data.available {
        return Ok(none());
    }
    let rows = rows_in(data, range, &state.prov);
    // `by`: provider → {in, out, cache, cost, unk}, first-seen order.
    let mut by: Vec<(String, [f64; 4], bool)> = Vec::new();
    for row in &rows {
        let slot = match by.iter_mut().find(|(p, _, _)| *p == row.p) {
            Some(slot) => slot,
            None => {
                by.push((row.p.clone(), [0.0; 4], false));
                by.last_mut().expect("just pushed")
            }
        };
        slot.1[0] += row.input;
        slot.1[1] += row.output;
        slot.1[2] += row.cache_write + row.cache_read;
        slot.1[3] += row.cost;
        slot.2 = slot.2 || row.unk;
    }
    let tok_of = |entry: &(String, [f64; 4], bool)| entry.1[0] + entry.1[1] + entry.1[2];
    let all: f64 = by.iter().map(tok_of).sum();
    let mut list: Vec<&(String, [f64; 4], bool)> =
        by.iter().filter(|entry| tok_of(entry) > 0.0).collect();
    list.sort_by(|a, b| {
        (a.0 == "other")
            .cmp(&(b.0 == "other"))
            .then_with(|| tok_of(b).total_cmp(&tok_of(a)))
            .then_with(|| by_provider_order(&a.0, &b.0))
    });
    let mut items: Vec<Value> = Vec::new();
    for entry in &list {
        let provider = &entry.0;
        let tok = tok_of(entry);
        let label = data.label(provider);
        let cost = if data.cost_missing {
            "estimated cost unavailable".to_owned()
        } else if entry.2 {
            if entry.1[3] > TINY {
                format!(
                    "{} estimated cost, partial: some is not logged",
                    money_text(entry.1[3])
                )
            } else {
                "estimated cost not logged".to_owned()
            }
        } else {
            format!("{} estimated cost", money_text(entry.1[3]))
        };
        let tools = data.tools(provider);
        let from = if tools.is_empty() {
            String::new()
        } else {
            let labels: Vec<String> = tools
                .iter()
                .map(|t| {
                    crate::analytics_usage::tools()
                        .iter()
                        .find(|(id, _)| id == t)
                        .map(|(_, label)| (*label).to_owned())
                        .unwrap_or_else(|| t.clone())
                })
                .collect();
            format!(" From {} logs.", and_list(&labels))
        };
        let what = if provider == "other" {
            " Routes no dashboard provider claims."
        } else {
            ""
        };
        items.push(json!({
            "key": provider,
            "label": label,
            "mark": mark_of(provider),
            "value": tokc(tok),
            "quiet": false,
            "tip": format!(
                "{label}: {}, {}% of the tokens in this range · {} in, {} out, {} cache · {cost}.{from}{what}",
                tokx(tok),
                share1(if all != 0.0 { tok / all * 100.0 } else { 0.0 }),
                tokc(entry.1[0]),
                tokc(entry.1[1]),
                tokc(entry.1[2]),
            ),
        }));
    }
    if items.is_empty() {
        return Ok(none());
    }
    // pack into lines: the first after the caption, the rest under it; the note ends the last line
    let room = (width.unwrap_or(1320.0) - LINE_LABEL - 8.0).max(120.0);
    let mut lines: Vec<Vec<Value>> = Vec::new();
    let mut line: Vec<Value> = Vec::new();
    let mut used = 0.0;
    for item in &items {
        let w = item_width(item) + if line.is_empty() { 0.0 } else { LINE_GAP };
        if !line.is_empty() && used + w > room {
            lines.push(line);
            line = Vec::new();
            used = 0.0;
        }
        used += if line.is_empty() { item_width(item) } else { w };
        line.push(item.clone());
    }
    lines.push(line);
    let count = lines.len();
    let packed: Vec<Value> = lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| json!({ "items": l, "first": i == 0, "last": i + 1 == count }))
        .collect();
    Ok(json!({
        "shown": true,
        "label": "TOKENS BY PROVIDER",
        "note": "in this range",
        "items": items,
        "lines": packed,
    }))
}

/// `providerChoices`: the picker's items and its current label/mark.
pub fn provider_choices(data: &ActivityData, range: &PageRange, state: &PageState) -> Value {
    let mut tok: Vec<(String, f64)> = Vec::new();
    let mut total = 0.0;
    if data.available {
        for row in rows_in(data, range, "all") {
            let n = row.input + row.output + row.cache_write + row.cache_read;
            match tok.iter_mut().find(|(p, _)| *p == row.p) {
                Some((_, v)) => *v += n,
                None => tok.push((row.p.clone(), n)),
            }
            total += n;
        }
    }
    let mut list: Vec<(String, f64)> = tok.iter().filter(|(_, n)| *n > 0.0).cloned().collect();
    if !(state.prov.is_empty() || state.prov == "all")
        && !list.iter().any(|(p, _)| *p == state.prov)
    {
        list.push((state.prov.clone(), 0.0));
    }
    list.sort_by(|a, b| by_provider_order(&a.0, &b.0));
    let mut items: Vec<Value> = vec![json!({
        "value": "all", "label": "All providers", "mark": "",
        "tokens": if data.available { tokc(total) } else { String::new() }, "off": false,
    })];
    for (provider, n) in list {
        items.push(json!({
            "value": provider,
            "label": data.label(provider.as_str()),
            "mark": mark_of(provider.as_str()),
            "tokens": if !data.available {
                "Unavailable".to_owned()
            } else if n > 0.0 {
                tokc(n)
            } else {
                "0".to_owned()
            },
            "off": n <= 0.0,
        }));
    }
    let all_picked = state.prov.is_empty() || state.prov == "all";
    let cur = if all_picked {
        items[0].clone()
    } else {
        items
            .iter()
            .find(|it| it["value"].as_str() == Some(state.prov.as_str()))
            .cloned()
            .unwrap_or_else(|| items[0].clone())
    };
    json!({
        "items": items,
        "label": cur["label"].clone(),
        "mark": cur["mark"].clone(),
    })
}
