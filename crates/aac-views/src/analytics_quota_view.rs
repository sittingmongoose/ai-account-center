//! The Analytics quota history block: `analytics-quota.mjs`'s `quotaView` over the account rows
//! ([`crate::analytics_accounts`]): one row per account grouped by provider, each row's main window, its
//! sparkline and shared axis, and the open rows' focus charts (the focus chart itself is
//! [`crate::analytics_focus`]).
//!
//! A row is a summary of one window, never a sum across accounts or windows: a missing reading is `None`, a
//! percentage over 100 keeps its own severity, and the "not read" words are the script's own. The axis and every
//! clock word are the display zone's (`Zone`) and the page's proven style (`Style`).

use crate::analytics_accounts::{self, Account, QuotaWindow};
use crate::analytics_focus;
use crate::analytics_quota::{self, Window};
use crate::analytics_spark;
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::intl;
use serde_json::{Value, json};
use std::collections::HashSet;

/// What one quota-block request carries beside the answer: the clock, the dashboard (if it was read), the
/// hidden-provider set, and the page's purely visual state (which rows are open and which groups collapsed).
pub struct Ctx<'a> {
    /// The controller's minute clock (`Math.floor(t / 60000) * 60000`).
    pub now: i64,
    /// The dashboard answer, when the frame read it.
    pub dashboard: Option<&'a Value>,
    /// `hiddenProviders(dashboard)`: the providers the dashboard hides.
    pub hidden: Option<&'a HashSet<String>>,
    /// The page's open rows (their focus charts are drawn).
    pub open: &'a HashSet<String>,
    /// The page's collapsed groups.
    pub collapsed: &'a HashSet<String>,
    /// The focus chart's reported box (the page's layout), when it has one.
    pub focus_width: Option<f64>,
    /// The focus chart's reported height, when it has one.
    pub focus_height: Option<f64>,
    /// The page's Compare set (overlay another account's same window).
    pub compare: &'a HashSet<String>,
}

/// The rule input of one row's main window (`Window`), for the sparkline and the focus chart.
pub fn window_shape(w: &QuotaWindow) -> Window {
    Window {
        key: w.key.clone(),
        period: w.period,
        used: w.used,
        scoped: w.scoped,
        kind: w.kind.clone(),
        unlimited: false,
        reset_at: w.reset_at,
    }
}

pub(crate) fn current(
    account: &Account,
    window: &QuotaWindow,
    ctx: &Ctx,
) -> (Option<f64>, bool, Option<i64>) {
    let source = ctx
        .dashboard
        .and_then(|d| d["accounts"].as_array())
        .and_then(|rows| rows.iter().find(|a| a["id"] == account.id))
        .or(account.analytics.as_ref());
    let status = source
        .and_then(|a| a["status"].as_str())
        .unwrap_or_default();
    let window_status = window.raw["status"].as_str().unwrap_or_default();
    let valid = !account.no_quota
        && matches!(window_status, "" | "ok" | "cached")
        && !matches!(status, "unavailable" | "error" | "needs_sign_in");
    (
        window.used.filter(|_| valid),
        status == "cached" || window_status == "cached",
        window.raw["sampledAt"]
            .as_str()
            .or_else(|| source.and_then(|s| s["sampledAt"].as_str()))
            .and_then(|at| js::parse_date(at).ok().flatten()),
    )
}

fn common_short(rows: &[Option<&QuotaWindow>]) -> String {
    let wins: Vec<&str> = rows
        .iter()
        .filter_map(|w| w.map(|w| w.short.as_str()))
        .collect();
    let mut best = "";
    let mut best_count = 0;
    for short in &wins {
        let count = wins.iter().filter(|w| *w == short).count();
        if count > best_count {
            best = short;
            best_count = count;
        }
    }
    best.to_owned()
}

#[allow(clippy::too_many_arguments)]
fn row_json(
    account: &Account,
    provider: &str,
    common: &str,
    ctx: &Ctx,
    axis_t0: i64,
    range: (Option<i64>, Option<i64>),
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let now = ctx.now;
    let w = account.main();
    let (used, cached, _) = w
        .map(|window| current(account, window, ctx))
        .unwrap_or_default();
    let next = account
        .meters()
        .filter(|w| w.reset_at.is_some_and(|at| at > now))
        .min_by_key(|w| w.reset_at);
    let series = analytics_accounts::series(account.analytics.as_ref());
    let spark = analytics_spark::spark_runs(
        provider,
        w.map(|window| Window {
            used,
            ..window_shape(window)
        })
        .as_ref(),
        &series,
        axis_t0,
        now,
        range,
    );
    let (next_text, next_tip) = match next.and_then(|w| w.reset_at) {
        Some(at) => (
            analytics_view::until_txt(at as f64, now as f64),
            format!(
                "{} resets {}",
                next.expect("a future reset").short,
                analytics_view::time_txt(zone, style, at).ok_or(js::Decline("locale"))?
            ),
        ),
        None => (String::new(), String::new()),
    };
    let mut row = json!({
        "id": account.id,
        "provider": provider,
        "label": account.email,
        "plan": crate::home::plan_label(&account.plan, Some(provider))?,
        "win": match w {
            Some(w) if w.short != common => w.short.clone(),
            _ => String::new(),
        },
        "hasValue": used.is_some(),
        "value": used.unwrap_or(0.0),
        "valueText": match used {
            Some(v) => js::nf2(v)?,
            None => String::new(),
        },
        "sev": analytics_quota::sev_rank(analytics_quota::sev(used)),
        "next": next_text,
        "nextTip": next_tip,
        "open": ctx.open.contains(&account.id),
        "calmLine": spark.calm_line,
        "warnLine": spark.warn_line,
        "critLine": spark.crit_line,
        "overLine": spark.over_line,
        "calmFill": spark.calm_fill,
        "warnFill": spark.warn_fill,
        "critFill": spark.crit_fill,
        "overFill": spark.over_fill,
        "limit": spark.limit,
        "points": spark.points,
        "na": if account.no_quota {
            String::new()
        } else {
            spark.na
        },
    });
    if cached && used.is_some() {
        row["cached"] = Value::Bool(true);
    }
    Ok(row)
}

/// `quotaView`: the quota history block (its subtitle, the shared axis' ticks, one group per provider with rows,
/// and the open rows' focus charts).
pub fn quota_view(payload: &Value, ctx: &Ctx, zone: &Zone, style: intl::Style) -> R<Value> {
    let now = ctx.now;
    let accounts = analytics_accounts::accounts(payload, ctx.dashboard, ctx.hidden, now)?;
    let hist_start = analytics_accounts::history_start(payload, now)?;
    let axis = analytics_spark::quota_axis(Some(hist_start), now, zone, style)
        .ok_or(js::Decline("zone"))?;
    let range = analytics_accounts::range_bounds(payload, now)?;
    let mut groups = Vec::new();
    let mut focus = Vec::new();
    for (provider, label) in analytics_quota::quota_providers() {
        let mut list: Vec<&Account> = accounts.iter().filter(|a| a.provider == provider).collect();
        if list.is_empty() {
            continue;
        }
        list.sort_by(|a, b| {
            intl::collate(&a.email, &b.email).then_with(|| intl::collate(&a.id, &b.id))
        });
        let mut chosen: Vec<Option<&QuotaWindow>> = Vec::with_capacity(list.len());
        for account in &list {
            chosen.push(account.main());
        }
        let common = common_short(&chosen);
        let mut rows = Vec::with_capacity(list.len());
        for account in &list {
            if ctx.open.contains(&account.id) {
                focus.push(analytics_focus::focus_chart(
                    payload, &accounts, account, ctx, zone, style,
                )?);
            }
            rows.push(row_json(
                account, provider, &common, ctx, axis.t0, range, zone, style,
            )?);
        }
        let n = rows.len();
        groups.push(json!({
            "provider": provider,
            "label": label,
            "count": n,
            "meta": format!(
                "{n} account{}{}",
                if n == 1 { "" } else { "s" },
                if common.is_empty() {
                    String::new()
                } else {
                    format!(" · {} window", common.to_lowercase())
                }
            ),
            "collapsed": ctx.collapsed.contains(provider),
            "rows": rows,
        }));
    }
    let sub = format!(
        "Each account's main window, observed since {} · kept up to 30 days · select a row for its focus chart",
        analytics_view::time_txt(zone, style, hist_start).ok_or(js::Decline("locale"))?
    );
    Ok(json!({
        "sub": sub,
        "ticks": axis.ticks.iter().map(|t| json!({ "pos": t.pos, "label": t.label })).collect::<Vec<_>>(),
        "groups": groups,
        "focus": focus,
    }))
}

/// The quota block with no open rows: the rows, axis and groups only (the shape a test can pin before the focus
/// chart is built). An open row still asks for its chart.
pub fn quota_view_rows(payload: &Value, ctx: &Ctx, zone: &Zone, style: intl::Style) -> R<Value> {
    quota_view(payload, ctx, zone, style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_label_is_the_first_most_frequent_one() {
        let windows = [
            QuotaWindow {
                key: "a".into(),
                label: String::new(),
                short: "Weekly".into(),
                period: "week",
                fable: false,
                scoped: false,
                used: None,
                meter: true,
                reset_at: None,
                expires_at: None,
                plan_expiry: false,
                kind: "rate_limit".into(),
                unit: None,
                remaining: None,
                raw: Value::Null,
            },
            QuotaWindow {
                key: "b".into(),
                label: String::new(),
                short: "5-hour".into(),
                period: "5h",
                fable: false,
                scoped: false,
                used: None,
                meter: true,
                reset_at: None,
                expires_at: None,
                plan_expiry: false,
                kind: "rate_limit".into(),
                unit: None,
                remaining: None,
                raw: Value::Null,
            },
            QuotaWindow {
                key: "c".into(),
                label: String::new(),
                short: "Weekly".into(),
                period: "week",
                fable: false,
                scoped: false,
                used: None,
                meter: true,
                reset_at: None,
                expires_at: None,
                plan_expiry: false,
                kind: "rate_limit".into(),
                unit: None,
                remaining: None,
                raw: Value::Null,
            },
        ];
        let refs: Vec<Option<&QuotaWindow>> =
            vec![Some(&windows[0]), Some(&windows[1]), Some(&windows[2])];
        assert_eq!(common_short(&refs), "Weekly");
    }
}
