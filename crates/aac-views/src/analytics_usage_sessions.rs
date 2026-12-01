//! The Analytics session stats and the recent-sessions table: `analytics-usage.mjs`'s `sessionsView` and the block
//! subtitle/notes `usageView` gives it.
//!
//! The stats are the columns' sums and means, so they line up with their columns: a session several providers served
//! counts under each provider and once in the total; the average cost comes from the rows that carry a cost and says
//! partial when some do not; only with no priced row is it "Not logged", never `$0.00`. The table lists the sample
//! most recent first, twenty-five at most, continued from one box into the next.

use crate::analytics_stats::TINY;
use crate::analytics_usage::{
    ActivityData, PageState, TYPES, by_provider_order, not_logged_part, valid_provider,
};
use crate::analytics_usage_head::{money_text, not_logged, tokc, tokx};
use crate::analytics_usage_providers::mark_of;
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::ecma;
use aac_num::intl;
use serde_json::{Value, json};

/// The compact table at the bottom of Session stats (`SESS_TOP`).
const SESS_TOP: usize = 5;
/// The table's total across both boxes (`SESS_SHOWN`).
const SESS_SHOWN: usize = 25;

/// `provOK`: a picked provider narrows the rows.
fn picked(state: &PageState, provider: &str) -> bool {
    state.prov.is_empty() || state.prov == "all" || state.prov == provider
}

/// `sum(k)`: the column's total, when every row carries it.
fn column(rows: &[&crate::analytics_usage::SessionRow], key: &str) -> Option<f64> {
    if rows.is_empty() {
        return None;
    }
    let mut total = 0.0;
    for row in rows {
        let value = match key {
            "sessions" => row.sessions,
            _ => row.events,
        }?;
        if !value.is_finite() {
            return None;
        }
        total += value;
    }
    Some(total)
}

/// `provName`/`wholeNote`'s range words for the block's note.
fn whole_note(state: &PageState, data: &ActivityData, zone: &Zone, now: i64) -> R<String> {
    let api_matches = if ["24h", "7d", "30d", "90d", "all"].contains(&state.range.as_str()) {
        data.api_preset == state.range
    } else if state.range == "custom" {
        data.api_key.starts_with("custom:")
            && data.api_key == crate::analytics_usage::api_range_for(state, now, zone)?
    } else {
        false
    };
    if api_matches || !data.available {
        return Ok(String::new());
    }
    let range_name = if state.range == "custom" {
        "custom".to_owned()
    } else {
        [
            ("24h", "24H"),
            ("7d", "7D"),
            ("30d", "30D"),
            ("90d", "90D"),
            ("month", "Month"),
            ("all", "All"),
        ]
        .iter()
        .find(|(id, _)| *id == state.range)
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_default()
    };
    Ok(format!(
        "Session counts cover the logs read for {}, not the {range_name} range.",
        analytics_view::day_pair(zone, data.win0, data.win1.min(now), now)
            .ok_or(js::Decline("locale"))?
    ))
}

/// `sessionsView`: the summary stats, one row per provider, and the sample table.
pub fn sessions_view(
    data: &ActivityData,
    state: &PageState,
    now: i64,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let all: Vec<&crate::analytics_usage::SessionRow> = data
        .sessions
        .iter()
        .filter(|s| picked(state, &s.provider))
        .collect();
    let sessions = column(&all, "sessions");
    let events = column(&all, "events");
    let with_sessions: Vec<&crate::analytics_usage::SessionRow> = all
        .iter()
        .copied()
        .filter(|s| s.sessions.is_some_and(|v| v.is_finite() && v > 0.0))
        .collect();
    let priced: Vec<&crate::analytics_usage::SessionRow> = with_sessions
        .iter()
        .copied()
        .filter(|s| !s.unk && s.cost.is_some())
        .collect();
    let priced_sessions: f64 = priced.iter().map(|s| s.sessions.unwrap_or(0.0)).sum();
    let priced_cost: f64 = priced.iter().map(|s| s.cost.unwrap_or(0.0)).sum();
    let avg = if priced_sessions > 0.0 {
        Some(priced_cost / priced_sessions)
    } else {
        None
    };
    let avg_partial = avg.is_some() && priced.len() < with_sessions.len();
    let evs = match (sessions, events) {
        (Some(sessions), Some(events)) if sessions > 0.0 => Some(events / sessions),
        _ => None,
    };
    let sessionless = all
        .iter()
        .any(|s| data.tools(&s.provider).iter().any(|t| t == "jsonl"));
    // the sample covers the providers in the filter; without one, show every session
    let mut sample: Vec<(&Value, i64)> = Vec::new();
    for s in &data.session_sample {
        let provider = s.get("provider").and_then(Value::as_str).unwrap_or("");
        if !valid_provider(provider) || !picked(state, provider) {
            continue;
        }
        let Some(last) = s
            .get("lastActivity")
            .and_then(Value::as_str)
            .and_then(ecma::parse_instant)
        else {
            continue;
        };
        sample.push((s, last));
    }
    sample.sort_by_key(|a| std::cmp::Reverse(a.1));
    let mut listed: Vec<Value> = Vec::new();
    for (s, last) in sample.iter().take(SESS_SHOWN) {
        let names: Vec<String> = s
            .get("models")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|m| m.as_str().filter(|m| !m.is_empty()).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let tok = if TYPES.iter().all(|(_, field, _, _)| {
            s.get(*field)
                .and_then(Value::as_f64)
                .is_some_and(|v| v.is_finite() && v >= 0.0)
        }) {
            Some(
                TYPES
                    .iter()
                    .map(|(_, field, _, _)| s.get(*field).and_then(Value::as_f64).unwrap_or(0.0))
                    .sum::<f64>(),
            )
        } else {
            None
        };
        let est = s
            .get("estimatedCostUsd")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0);
        let nl = not_logged_part(Some(*s), est);
        let cost = est.map(|est| (est - nl).max(0.0));
        let unk = nl > TINY;
        let recent = if names.len() > 2 {
            format!("{} +{} more", names[..2].join(", "), names.len() - 2)
        } else {
            names.join(", ")
        };
        let recent = if recent.is_empty() {
            "—".to_owned()
        } else {
            recent
        };
        let cost_text = match cost {
            Some(cost) if unk && cost <= TINY => not_logged(),
            Some(cost) => money_text(cost),
            None => "Unavailable".to_owned(),
        };
        listed.push(json!({
            "tool": mark_of(s.get("provider").and_then(Value::as_str).unwrap_or("")),
            "models": recent,
            "tokens": tok.map_or_else(|| "Unavailable".to_owned(), tokc),
            "cost": cost_text,
            "when": analytics_view::rel_txt(*last as f64, now as f64),
            "tip": format!(
                "{} · {} · last activity {}",
                if names.is_empty() { "no models logged".to_owned() } else { names.join(", ") },
                tok.map_or_else(|| "Unavailable".to_owned(), tokx),
                analytics_view::clock_txt(zone, style, *last).ok_or(js::Decline("locale"))?
            ),
        }));
    }
    let more_sub = if listed.is_empty() {
        String::new()
    } else if listed.len() == SESS_TOP + 1 {
        format!("Session {}, continued from Session stats", SESS_TOP + 1)
    } else if listed.len() > SESS_TOP {
        format!(
            "Sessions {} to {}, continued from Session stats",
            SESS_TOP + 1,
            listed.len()
        )
    } else {
        "Continued from Session stats".to_owned()
    };
    let recent_foot = if sample.len() > listed.len() {
        if data.sessions_truncated
            && data
                .session_total
                .is_some_and(|total| total > sample.len() as f64)
        {
            format!(
                "Most recent {} of {} sessions in this range",
                listed.len(),
                analytics_view::int_text(data.session_total.unwrap_or(0.0))
                    .unwrap_or_else(|| "Unavailable".to_owned())
            )
        } else {
            format!(
                "Most recent {} of {} sessions in this range",
                listed.len(),
                sample.len()
            )
        }
    } else {
        String::new()
    };
    let stats = vec![
        json!({
            "key": "sess", "label": "Sessions",
            "num": sessions.unwrap_or(0.0),
            "has": sessions.is_some(),
            "fmt": "int",
            "text": sessions.map_or_else(|| "Unavailable".to_owned(), |v| analytics_view::int_text(v).unwrap_or_else(|| "Unavailable".to_owned())),
        }),
        json!({
            "key": "avg",
            "label": format!(
                "Average estimated cost per session{}",
                if avg_partial { " · partial" } else { "" }
            ),
            "num": avg.unwrap_or(0.0),
            "has": avg.is_some(),
            "fmt": "money",
            "text": match avg {
                Some(avg) => money_text(avg),
                None if sessions.is_some_and(|s| s > 0.0) => not_logged(),
                None => "Unavailable".to_owned(),
            },
        }),
        json!({
            "key": "evs", "label": "Usage events per session",
            "num": evs.unwrap_or(0.0),
            "has": evs.is_some(),
            "fmt": "int",
            "text": evs.map_or_else(|| "Unavailable".to_owned(), |v| analytics_view::int_text(v).unwrap_or_else(|| "Unavailable".to_owned())),
        }),
    ];
    let mut rows: Vec<Value> = Vec::new();
    let mut ordered: Vec<&crate::analytics_usage::SessionRow> = all.clone();
    ordered.sort_by(|a, b| by_provider_order(&a.provider, &b.provider));
    for row in ordered
        .into_iter()
        .filter(|r| r.sessions.is_none_or(|v| v > 0.0))
    {
        let count = row.sessions;
        let per = if count.is_some_and(|v| v > 0.0) && row.unk {
            not_logged()
        } else if let (Some(count), Some(cost)) = (count.filter(|v| *v > 0.0), row.cost) {
            money_text(cost / count)
        } else {
            "Unavailable".to_owned()
        };
        let events_text = match (count, row.events) {
            (Some(count), Some(events)) if count > 0.0 => {
                analytics_view::int_text(ecma::math_round(events / count))
                    .unwrap_or_else(|| "Unavailable".to_owned())
            }
            _ => "Unavailable".to_owned(),
        };
        rows.push(json!({
            "provider": mark_of(&row.provider),
            "label": row.label,
            "sessions": count.map_or_else(|| "Unavailable".to_owned(), |v| analytics_view::int_text(v).unwrap_or_else(|| "Unavailable".to_owned())),
            "per": per,
            "events": events_text,
            "eventsTip": row.events.map_or_else(String::new, |v| format!("{} usage events", analytics_view::int_text(v).unwrap_or_else(|| "Unavailable".to_owned()))),
        }));
    }
    let recent: Vec<Value> = listed.iter().take(SESS_TOP).cloned().collect();
    let recent_more: Vec<Value> = listed.iter().skip(SESS_TOP).cloned().collect();
    // the block's subtitle and note, as `usageView` composes them
    let window_text = analytics_view::day_pair(zone, data.win0, data.win1.min(now), now)
        .ok_or(js::Decline("locale"))?;
    let note = if sessionless {
        "A generic JSONL usage log records no session, so its tokens are counted but it adds no sessions."
    } else {
        ""
    };
    let whole = whole_note(state, data, zone, now)?;
    let note = [whole, note.to_owned()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(json!({
        "sub": format!("Logs read for {window_text}"),
        "note": note,
        "foot": recent_foot,
        "moreSub": more_sub,
        "stats": stats,
        "rows": rows,
        "recent": recent,
        "recentMore": recent_more,
    }))
}
