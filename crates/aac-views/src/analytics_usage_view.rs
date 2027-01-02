//! The Analytics usage view assembly: `analytics-usage.mjs`'s `usageView` (its head, scope, KPI row and every block
//! in one object) and `analytics-data.mjs`'s `analyticsSlintModel` view for a page state (version 7), which is what
//! the page draws.
//!
//! Every block is composed from the validated answer and the page's own facts (its proven zone and style, its
//! reported chart boxes); nothing here re-reads the clock or a formatter. The view keeps the page's state echo, the
//! geometry-free trend (the eleven path strings are the renderer's morph contract) and the quota rows and agenda.

use crate::analytics_trend::TrendPaths;
use crate::analytics_usage::{ActivityData, PageState, activity_data_with_hours, page_range};
use crate::analytics_usage_grids::{calendar_view, daily_view, heat_view};
use crate::analytics_usage_head::{and_list, host_progress, usage_head};
use crate::analytics_usage_included::included_view;
use crate::analytics_usage_models::{cbm_json, donut_json, double_reasoning_note, models_shown};
use crate::analytics_usage_providers::{provider_choices, providers_view};
use crate::analytics_usage_sessions::sessions_view;
use crate::analytics_usage_tokens::{CachePricing, cache_view_with_pricing, tokens_json};
use crate::analytics_usage_trend::{trend_paths_for, trend_view};
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::intl;
use serde_json::{Map, Value, json};

/// The chart boxes the page reported (its `analytics-layout` actions), when it has them.
#[derive(Clone, Debug, Default)]
pub struct Sizes {
    /// `sizes.trend`.
    pub trend: Option<(f64, f64)>,
    /// `sizes.daily`.
    pub daily: Option<(f64, f64)>,
    /// `sizes.heat`: width, height and the cell width.
    pub heat: Option<(Option<f64>, Option<f64>, Option<f64>)>,
}

/// `historyLines`: what the history store holds, per computer, and whether older usage is still being imported.
pub fn history_lines(
    data: &ActivityData,
    all: bool,
    zone: &Zone,
    style: intl::Style,
) -> R<Vec<Value>> {
    let Some(history) = &data.history else {
        return Ok(Vec::new());
    };
    let mut lines: Vec<Value> = Vec::new();
    let numbers = |v: f64| aac_num::intl::decimal0(v).unwrap_or_else(|| "Unavailable".to_owned());
    let known: Vec<&Value> = history
        .computers
        .iter()
        .filter(|c| c.get("oldest").and_then(Value::as_f64).is_some())
        .collect();
    if !known.is_empty() {
        let oldest = |c: &Value| c.get("oldest").and_then(Value::as_f64).unwrap_or(0.0);
        let mut days: Vec<String> = Vec::new();
        for c in &known {
            let day = analytics_time_iso_day(zone, oldest(c) as i64)?;
            if !days.contains(&day) {
                days.push(day);
            }
        }
        let since = if days.len() == 1 {
            format!(
                "Usage is kept in AAC's history since {}.",
                analytics_view::mdy_txt(zone, oldest(known[0]) as i64)
                    .ok_or(js::Decline("locale"))?
            )
        } else {
            let mut sorted = known.clone();
            sorted.sort_by(|a, b| oldest(a).total_cmp(&oldest(b)));
            let words: Vec<String> = sorted
                .iter()
                .map(|c| {
                    Ok(format!(
                        "{} ({})",
                        analytics_view::mdy_txt(zone, oldest(c) as i64)
                            .ok_or(js::Decline("locale"))?,
                        c.get("label").and_then(Value::as_str).unwrap_or("")
                    ))
                })
                .collect::<R<Vec<_>>>()?;
            format!("Usage is kept in AAC's history since {}.", and_list(&words))
        };
        lines.push(json!({
            "icon": "database",
            "text": format!("{since} Hours a computer could not be read show as gaps, never as zero."),
        }));
    }
    if !history.backfill.is_empty() {
        let words: Vec<String> = history
            .backfill
            .iter()
            .map(|b| {
                format!(
                    "{} {}{}",
                    b.get("host").and_then(Value::as_str).unwrap_or(""),
                    b.get("tool").and_then(Value::as_str).unwrap_or(""),
                    match b.get("pct").and_then(Value::as_i64) {
                        Some(pct) => format!(" {pct}%"),
                        None => String::new(),
                    }
                )
            })
            .collect();
        lines.push(json!({
            "icon": "download",
            "text": format!(
                "Importing older usage from the logs: {}. The oldest days fill in as it goes.",
                and_list(&words)
            ),
        }));
    }
    if all && !history.incomplete.is_empty() {
        let names: Vec<String> = history
            .incomplete
            .iter()
            .map(|i| {
                let n = i.get("n").and_then(Value::as_i64).unwrap_or(0);
                format!(
                    "{} on {}{}",
                    i.get("tool").and_then(Value::as_str).unwrap_or(""),
                    i.get("host").and_then(Value::as_str).unwrap_or(""),
                    if n > 0 {
                        format!(
                            " ({} record{} unreadable)",
                            numbers(n as f64),
                            if n == 1 { "" } else { "s" }
                        )
                    } else {
                        String::new()
                    }
                )
            })
            .collect();
        lines.push(json!({
            "icon": "info",
            "text": format!("Older usage is incomplete for {}.", and_list(&names)),
        }));
    }
    if let Some(twice) = double_reasoning_note(data, zone, style)? {
        lines.push(json!({
            "icon": "info",
            "text": format!("{twice} Input and cached input are exact; those hours are left out of Cost by model."),
        }));
    }
    lines.extend(dated_ahead_line(&history.future));
    Ok(lines)
}

fn dated_ahead_line(future: &[Value]) -> Option<Value> {
    let ahead = |source: &Value| source.get("n").and_then(Value::as_i64).unwrap_or(0);
    let text = |source: &Value, name: &str| {
        source
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let numbers =
        |v: i64| aac_num::intl::decimal0(v as f64).unwrap_or_else(|| "Unavailable".to_owned());
    if future.is_empty() {
        return None;
    }
    let n: i64 = future.iter().map(ahead).sum();
    let words: Vec<String> = future
        .iter()
        .map(|f| {
            format!(
                "{} {} {}",
                text(f, "host"),
                text(f, "tool"),
                numbers(ahead(f))
            )
        })
        .collect();
    Some(json!({
        "icon": "info",
        "text": format!(
            "{} usage record{} dated after {} read: {}. A clock running ahead writes these. {} counts once {} time comes; the single record of one dated more than a day ahead stays missing.",
            numbers(n),
            if n == 1 { " is" } else { "s are" },
            if n == 1 { "it was" } else { "they were" },
            and_list(&words),
            if n == 1 { "Its usage" } else { "Their usage" },
            if n == 1 { "its" } else { "their" },
        ),
    }))
}

fn analytics_time_iso_day(zone: &Zone, ms: i64) -> R<String> {
    crate::analytics_time::iso_day(zone, ms).ok_or(js::Decline("zone"))
}

/// `usageView`: the whole Usage part of the page, plus the trend's paths for the view.
#[allow(clippy::too_many_arguments)]
pub fn usage_view(
    payload: &Value,
    state: &PageState,
    now: i64,
    zone_name: &str,
    zone: &Zone,
    style: intl::Style,
    sizes: &Sizes,
) -> R<(Value, TrendPaths)> {
    usage_view_with_data(payload, state, now, zone_name, zone, style, sizes)
        .map(|(view, paths, _)| (view, paths))
}

/// `usageView` and the activity it validated, so a caller that needs the frame's facts does not walk the answer
/// twice.
#[allow(clippy::too_many_arguments)]
pub fn usage_view_with_data(
    payload: &Value,
    state: &PageState,
    now: i64,
    zone_name: &str,
    zone: &Zone,
    style: intl::Style,
    sizes: &Sizes,
) -> R<(Value, TrendPaths, ActivityData)> {
    let mut pricing = CachePricing::new(&payload["activity"]);
    let data = activity_data_with_hours(payload, now, |provider, t, row| {
        pricing.record(provider, t, row)
    })?;
    let range = page_range(state, &data, now, zone)?;
    let shown = models_shown(&data, state);
    let unreconciled: Vec<&crate::analytics_usage_models::PageModel> =
        shown.iter().filter(|m| m.unreconciled).collect();
    let no_rate = shown
        .iter()
        .filter(|m| m.mode == "shares" && !m.unreconciled && !m.none)
        .count();
    let cached = data.status == "cached";
    let status_note = if data.available {
        String::new()
    } else if data.message.is_empty() {
        "CLI usage logs are unavailable.".to_owned()
    } else {
        data.message.clone()
    };
    let progress = host_progress(payload);
    let converging = progress.iter().any(|p| p.scanning > 0);
    let ready = data.available || !(data.status == "loading" || data.refreshing || converging);
    let head = usage_head(payload, state, now, zone_name, zone, style)?;
    let scope = {
        let layers = if !unreconciled.is_empty() || no_rate > 0 {
            [
                if !unreconciled.is_empty() {
                    format!(
                        "{} model{} do not reconcile with these rates; their split uses token shares.",
                        unreconciled.len(),
                        if unreconciled.len() == 1 { "" } else { "s" }
                    )
                } else {
                    String::new()
                },
                if no_rate > 0 {
                    format!(
                        "{no_rate} model{} no listed rate; {} split uses token shares of the logged cost.",
                        if no_rate == 1 { " has" } else { "s have" },
                        if no_rate == 1 { "its" } else { "their" }
                    )
                } else {
                    String::new()
                },
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
        } else {
            "Per-type costs use each model's rate as CCS prices it and match every model's logged estimate to the cent.".to_owned()
        };
        let mut lines = vec![
            json!({ "icon": "terminal", "text": "Usage from the CLI logs listed under Included usage, grouped by the provider that served it: Claude Code, Codex, Muse Code, Antigravity and Vibe are their own provider, OMP and zcode record the route of every call, and generic JSONL logs count under the provider their model names, else Other. A route no provider claims is under Other. Tokens by provider, under the totals, says how much each served; pick one to see its usage by model." }),
            json!({ "icon": "wallet", "text": "Cost is an estimated API equivalent at the rates CCS prices each model at, or the cost the log recorded; it is not a bill. Cost with neither shows as not logged, and totals without it say partial." }),
            json!({ "icon": "users", "text": "Activity covers all accounts together; it cannot be attributed to one account." }),
            json!({ "icon": "layers", "text": layers }),
            json!({ "icon": "clock", "text": format!(
                "{}{}{}",
                match data.fetched {
                    Some(at) => format!(
                        "Logs read {}. ",
                        analytics_view::time_txt(zone, style, at).ok_or(js::Decline("locale"))?
                    ),
                    None => "Logs not read yet. ".to_owned(),
                },
                format!(
                    "Hours are shown in local time{}.{}",
                    if zone_name.is_empty() { String::new() } else { format!(" ({zone_name})") },
                    if cached { " Records read so far are shown; a bounded scan continues in the background." } else { "" }
                ),
                ""
            )}),
        ];
        lines.extend(history_lines(&data, range.range == "all", zone, style)?);
        lines
    };
    let tokens = tokens_json(&data, &range, state, zone, style)?;
    let cache = cache_view_with_pricing(&data, &range, state, zone, style, &pricing)?;
    let providers = providers_view(&data, &range, state, sizes.trend.map(|s| s.0))?;
    let picker = provider_choices(&data, &range, state);
    let trend = trend_view(&data, &range, state, sizes.trend, zone, style)?;
    let paths = trend_paths_for(&data, &range, state, sizes.trend, zone)?;
    let cbm = cbm_json(&data, state, now, zone, style)?;
    let donut = donut_json(&data, state, now, zone, style)?;
    let sessions = sessions_view(&data, state, now, zone, style)?;
    let included = included_view(payload, now, zone, style)?;
    let (heat_w, heat_h, heat_cell) = sizes.heat.unwrap_or((None, None, None));
    let heat = heat_view(&data, &range, state, heat_w, heat_h, heat_cell, zone, style)?;
    let daily = daily_view(
        &data,
        &range,
        state,
        sizes.daily.map(|(w, h)| (Some(w), Some(h))),
        zone,
        style,
    )?;
    let calendar = calendar_view(&data, &range, now, zone, style)?;
    let kpis = crate::analytics_usage_head::kpis(&data, &range, state, zone, style)?;
    let range_json = json!({
        "range": range.range,
        "a": range.a,
        "b": range.b,
        "a2": range.a2,
        "end": range.end,
        "step": range.step,
        "now": range.now,
        "clipped": range.clipped,
        "unread": range.unread,
    });
    let view = json!({
        "available": data.available,
        "statusNote": status_note,
        "cached": cached,
        "ready": ready,
        "head": head,
        "scope": scope,
        "kpis": kpis,
        "providers": providers,
        "picker": picker,
        "apportTip": "Model detail is logged only for the whole log window. For a shorter range, each log's cost is split by its token mix at its models' rates, so the parts still add up to the logged total. Cost that is not logged is left out.",
        "trend": trend,
        "cbm": cbm,
        "donut": donut,
        "sessions": sessions,
        "tokens": tokens,
        "cache": cache,
        "included": included,
        "heat": heat,
        "daily": daily,
        "calendar": calendar,
        "range": range_json,
    });
    Ok((view, paths, data))
}

/// `analyticsSlintModel`: the version-7 view the page draws, from the usage view, the quota block, the agenda and the
/// page state. The trend's geometry is dropped and its eleven path strings added (the renderer's morph contract).
pub fn analytics_slint_model(
    state: &PageState,
    usage: &Value,
    quota: &Value,
    agenda: &Value,
    paths: &TrendPaths,
) -> Value {
    let mut usage = usage.as_object().cloned().unwrap_or_default();
    usage.remove("range");
    if let Some(trend) = usage.get_mut("trend").and_then(Value::as_object_mut) {
        trend.remove("geo");
        trend.insert(
            "paths".to_owned(),
            json!({
                "total": paths.total,
                "totalLine": paths.total_line,
                "cost": paths.cost,
                "band0": paths.bands[0],
                "band1": paths.bands[1],
                "band2": paths.bands[2],
                "band3": paths.bands[3],
                "line0": paths.lines[0],
                "line1": paths.lines[1],
                "line2": paths.lines[2],
                "line3": paths.lines[3],
            }),
        );
    }
    let mut out = Map::new();
    out.insert("version".to_owned(), json!(7));
    out.insert(
        "head".to_owned(),
        json!({ "updated": "", "range": "7d", "provider": "", "note": "", "hasActivity": false }),
    );
    out.insert("kpis".to_owned(), json!([]));
    out.insert("quotaGroups".to_owned(), json!([]));
    out.insert(
        "state".to_owned(),
        json!({
            "range": state.range,
            "prov": state.prov,
            "split": state.split,
            "cache": state.cache,
            "donut": state.donut,
            "heat": state.heat,
            "cbmSort": if state.cbm_sort == "tokens" { "tokens" } else { "cost" },
        }),
    );
    out.insert("usage".to_owned(), Value::Object(usage));
    out.insert("quota".to_owned(), quota.clone());
    out.insert("agenda".to_owned(), agenda.clone());
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_dated_ahead_are_told_apart_from_the_usage_of_their_hours() {
        let source = |n: i64| json!({"host": "Mac", "tool": "Codex", "n": n});
        let line = |future: &[Value]| dated_ahead_line(future).map(|line| line["text"].clone());
        assert_eq!(line(&[]), None);
        assert_eq!(
            line(&[source(1)]),
            Some(json!(
                "1 usage record is dated after it was read: Mac Codex 1. A clock running ahead writes these. Its usage counts once its time comes; the single record of one dated more than a day ahead stays missing."
            ))
        );
        assert_eq!(
            line(&[source(2), source(5)]),
            Some(json!(
                "7 usage records are dated after they were read: Mac Codex 2 and Mac Codex 5. A clock running ahead writes these. Their usage counts once their time comes; the single record of one dated more than a day ahead stays missing."
            ))
        );
    }
}
