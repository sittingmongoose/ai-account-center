//! The Analytics token breakdown and cache-efficiency boxes: `analytics-usage.mjs`'s `tokensView` and `cacheView`,
//! with the block subtitles `usageView` gives them.
//!
//! The token box divides the range's four token types by the logged cost shares; the cache box is the read/write mix,
//! the hit rate and the savings at each provider's listed models' blended rates. Two rules hold: with none of the cost
//! logged the box says "Not logged", never `$0.00`; and a share the composer computed is written by the same
//! shortest-decimal rounding `Intl` uses, not by the readings' proven domain.

use crate::analytics_stats::{TINY, Totals, TypeCosts, date_label, sum_rows, type_costs};
use crate::analytics_usage::{ActivityData, PageRange, PageState, TYPES};
use crate::analytics_usage_head::rows_in;
use crate::analytics_usage_head::{money_text, not_logged, share1, share2, tokc, tokx};
use crate::js::{R, Zone};
use aac_num::intl;
use serde_json::{Value, json};

/// `provName`: the block subtitle's provider, or "all providers".
pub fn prov_name(state: &PageState, data: &ActivityData) -> String {
    if state.prov.is_empty() || state.prov == "all" {
        "all providers".to_owned()
    } else {
        data.label(&state.prov)
    }
}

/// `tokensView`: the four token types' counts, shares and costs.
pub fn tokens_view(
    totals: &Totals,
    costs: &TypeCosts,
    cost_ok: bool,
    available: bool,
) -> Vec<Value> {
    if !available {
        return TYPES
            .iter()
            .map(|(key, _, label, _)| {
                json!({
                    "key": key, "label": label, "wt": 0, "wc": 0,
                    "tok": "Unavailable", "tokTip": "", "tokShare": "",
                    "cost": "Unavailable", "costShare": "",
                })
            })
            .collect();
    }
    let none = totals.partial && totals.cost <= TINY;
    TYPES
        .iter()
        .map(|(key, _, label, _)| {
            let token = value_of(totals, key);
            let cost = value_of_cost(costs, key);
            let ts = if totals.tok != 0.0 {
                token / totals.tok * 100.0
            } else {
                0.0
            };
            let cs = if cost_ok && totals.cost != 0.0 {
                cost / totals.cost * 100.0
            } else {
                0.0
            };
            json!({
                "key": key,
                "label": label,
                "wt": if ts > 0.0 { ts.max(0.6) } else { 0.0 },
                "wc": if cs > 0.0 { cs.max(0.6) } else { 0.0 },
                "tok": tokc(token),
                "tokTip": tokx(token),
                "tokShare": share1(ts),
                "cost": if !cost_ok {
                    "Unavailable".to_owned()
                } else if none {
                    not_logged()
                } else {
                    money_text(cost)
                },
                "costShare": if cost_ok && !none { share1(cs) } else { String::new() },
            })
        })
        .collect()
}

fn value_of(totals: &Totals, key: &str) -> f64 {
    match key {
        "in" => totals.input,
        "out" => totals.output,
        "cw" => totals.cache_write,
        _ => totals.cache_read,
    }
}

fn value_of_cost(costs: &TypeCosts, key: &str) -> f64 {
    match key {
        "in" => costs.input,
        "out" => costs.output,
        "cw" => costs.cache_write,
        _ => costs.cache_read,
    }
}

fn cache_side(token: f64, cost: f64, available: bool, share: String, note: &str) -> Value {
    json!({
        "tok": if available { tokc(token) } else { "Unavailable".to_owned() },
        "tip": if available { tokx(token) } else { "CLI usage logs unavailable".to_owned() },
        "share": if available { share } else { "Unavailable".to_owned() },
        "cost": cost,
        "w": token,
        "note": note,
    })
}

pub(crate) fn cache_savings(
    data: &ActivityData,
    rows: &[crate::analytics_stats::HourRow],
) -> (Option<f64>, bool) {
    let mut seen: Vec<&str> = Vec::new();
    for row in rows {
        if !seen.contains(&row.p.as_str()) {
            seen.push(&row.p);
        }
    }
    let mut save = 0.0;
    let mut priced = false;
    let mut missing = false;
    for provider in seen {
        let cr_tok: f64 = rows
            .iter()
            .filter(|r| r.p == provider)
            .map(|r| r.cache_read)
            .sum();
        if cr_tok <= 0.0 {
            continue;
        }
        let list: Vec<&crate::analytics_usage::Model> = data
            .models
            .iter()
            .filter(|m| m.provider == provider && m.rate.is_some() && m.tok.cache_read > 0.0)
            .collect();
        let cr_all: f64 = list.iter().map(|m| m.tok.cache_read).sum();
        missing |= cr_all == 0.0
            || data
                .models
                .iter()
                .any(|m| m.provider == provider && m.tok.cache_read > 0.0 && m.rate.is_none());
        if cr_all == 0.0 {
            continue;
        }
        priced = true;
        let per_tok = list
            .iter()
            .map(|m| {
                let rate = m.rate.as_ref().expect("a listed rate");
                m.tok.cache_read * (rate.input - rate.cache_read).max(0.0) / 1e6
            })
            .sum::<f64>()
            / cr_all;
        save += cr_tok * per_tok;
    }
    ((priced || !missing).then_some(save), missing && priced)
}

/// The cache box's JSON (`cacheView`), with the block's subtitle.
pub fn cache_view(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let rows = rows_in(data, range, &state.prov);
    let totals = sum_rows(&rows);
    let activity = data.activity();
    let costs = type_costs(&activity, &rows);
    let cost_ok = !data.cost_missing;
    let available = data.available;
    let hit = if totals.cache_read + totals.cache_write > 0.0 {
        Some(totals.cache_read / (totals.cache_read + totals.cache_write) * 100.0)
    } else {
        None
    };
    let (saving, partial) = cache_savings(data, &rows);
    let save = saving.unwrap_or_default();
    let cache_cost = costs.cache_write + costs.cache_read;
    let tot = totals.cache_read + totals.cache_write;
    let sh = |v: f64| {
        if tot > 0.0 {
            share2(v / tot * 100.0)
        } else {
            "Unavailable".to_owned()
        }
    };
    let none = cost_ok && totals.partial && totals.cost <= TINY;
    let c = |v: f64| -> String {
        if !cost_ok {
            "Unavailable".to_owned()
        } else if none {
            not_logged()
        } else {
            money_text(v)
        }
    };
    let sub = format!(
        "{} · {}{}",
        date_label(zone, style, range.a2, range.b, range.now)
            .ok_or(crate::js::Decline("locale"))?,
        prov_name(state, data),
        if cost_ok && totals.partial {
            " · cost partial"
        } else {
            ""
        }
    );
    let read_share = sh(totals.cache_read);
    let write_share = sh(totals.cache_write);
    let reads = cache_side(
        totals.cache_read,
        if cost_ok && !none {
            totals.cache_read
        } else {
            0.0
        },
        available,
        read_share,
        "",
    );
    let writes = cache_side(
        totals.cache_write,
        if cost_ok && !none {
            totals.cache_write
        } else {
            0.0
        },
        available,
        write_share,
        if tot != 0.0 && totals.cache_write == 0.0 {
            "none logged"
        } else {
            ""
        },
    );
    Ok(json!({
        "hit": hit.unwrap_or(0.0),
        "hasHit": available && hit.is_some(),
        "hitText": if available && hit.is_some() { share2(hit.unwrap_or(0.0)) } else { "Unavailable".to_owned() },
        "save": if cost_ok && !none { save } else { 0.0 },
        "hasSave": cost_ok && !none && saving.is_some(),
        "savePartial": cost_ok && !none && partial,
        "saveText": if saving.is_some() { c(save) } else { "Unavailable".into() },
        "ccost": if cost_ok && !none { cache_cost } else { 0.0 },
        "hasCcost": cost_ok && !none,
        "ccostText": c(cache_cost),
        "ccostShare": if cost_ok && !none { share1(if totals.cost != 0.0 { cache_cost / totals.cost * 100.0 } else { 0.0 }) } else { String::new() },
        "reads": { "tok": reads["tok"], "tip": reads["tip"], "share": reads["share"], "cost": c(value_of_cost(&costs, "cr")), "w": totals.cache_read },
        "writes": { "tok": writes["tok"], "tip": writes["tip"], "share": writes["share"], "cost": c(value_of_cost(&costs, "cw")), "w": totals.cache_write, "note": if tot != 0.0 && totals.cache_write == 0.0 { "none logged" } else { "" } },
        "readFrac": if tot > 0.0 { totals.cache_read / tot } else { 0.0 },
        "note": "Hit rate is cache reads divided by cache reads plus cache writes. Savings and costs are API-equivalent estimates, not a bill.",
        "sub": sub,
    }))
}

/// The token box's JSON (`{sub, rows}`).
pub fn tokens_json(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let rows = rows_in(data, range, &state.prov);
    let totals = sum_rows(&rows);
    let activity = data.activity();
    let costs = type_costs(&activity, &rows);
    let cost_ok = !data.cost_missing;
    let sub = format!(
        "{} · {}{}",
        date_label(zone, style, range.a2, range.b, range.now)
            .ok_or(crate::js::Decline("locale"))?,
        prov_name(state, data),
        if cost_ok && totals.partial {
            " · cost partial"
        } else {
            ""
        }
    );
    Ok(json!({
        "sub": sub,
        "rows": tokens_view(&totals, &costs, cost_ok, data.available),
    }))
}
