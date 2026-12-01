//! The Analytics header and KPI row: `analytics-usage.mjs`'s `usageHead` (`headOf`) and `kpis`, plus the per-host
//! scan progress both read (`hostProgress`).
//!
//! The header is the 15-second line above the page: the scope (the logs, the display zone's own name, whether older
//! usage is still incomplete), how long ago the logs were read, and one calm "Updating" line for a scan running now
//! or cells still converging between scans. The KPI row is the five totals over the page range: never a zero for a
//! missing reading (a cost that is not logged says "Not logged"), and a partial cost says so on the card.

use crate::analytics_stats::{TINY, Totals, TypeCosts, date_label, sum_rows, type_costs};
use crate::analytics_time::D;
use crate::analytics_usage::{
    ActivityData, PageRange, PageState, activity_data, page_range, provider_order, valid_provider,
};
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::intl;
use serde_json::{Value, json};

/// `NOT_LOGGED`: a cost the logs do not carry and no listed rate prices.
pub const NOT_LOGGED: &str = "Not logged";

/// The tools every computer is scanned for (`PROGRESS_TOOLS`): the Analytics tools.
fn progress_tools() -> &'static [&'static str] {
    static TOOLS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    TOOLS
        .get_or_init(|| {
            aac_providers::ANALYTICS_TOOLS
                .iter()
                .map(|tool| tool.id)
                .collect()
        })
        .as_slice()
}

/// One host's scan progress (`hostProgress`'s row).
#[derive(Clone, Debug, PartialEq)]
pub struct HostProgress {
    /// `key`: the host id.
    pub key: String,
    /// `name`: its display name.
    pub name: String,
    /// `done`: tools settled.
    pub done: i64,
    /// `total`: tools scanned for.
    pub total: i64,
    /// `scanning`: tools still scanning.
    pub scanning: i64,
    /// `detail`: the loading screen's words.
    pub detail: String,
}

impl HostProgress {
    /// The row's JSON.
    pub fn to_json(&self) -> Value {
        json!({
            "key": self.key, "name": self.name, "done": self.done, "total": self.total,
            "scanning": self.scanning, "detail": self.detail,
        })
    }
}

/// `andList`: "a", "a and b", "a, b and c".
pub fn and_list(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        n => format!("{} and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

/// `run`: one weighted piece of a card's sub-line.
pub fn run(text: impl Into<String>, strong: bool, tone: &str) -> Value {
    json!({ "text": text.into(), "strong": strong, "tone": tone })
}

/// `noLocalLog`: an unavailable source that keeps no local usage log (or was not measured).
fn no_local_log(r: &Value) -> bool {
    let state = r.get("state").and_then(Value::as_str).unwrap_or("");
    let detail = r
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    state == "unavailable"
        && (detail.contains("no local usage log")
            || detail.contains("not measured on this computer"))
}

/// `hostProgress`: how many of the seven tools settled on each computer, and whether a scan is still on it.
pub fn host_progress(payload: &Value) -> Vec<HostProgress> {
    let act = payload.get("activity").cloned().unwrap_or(Value::Null);
    let sources: Vec<&Value> = act
        .get("sources")
        .and_then(Value::as_array)
        .map(|list| list.iter().collect())
        .unwrap_or_default();
    let pending: Vec<&str> = act
        .get("refreshingRemote")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let running = act.get("status").and_then(Value::as_str) == Some("loading")
        || act.get("refreshing").and_then(Value::as_bool) == Some(true);
    let hosts = crate::analytics_usage::host_pairs();
    hosts
        .into_iter()
        .map(|(host, name)| {
            let cells: Vec<&Value> = sources
                .iter()
                .copied()
                .filter(|r| {
                    r.get("host").and_then(Value::as_str) == Some(host.as_str())
                        && r.get("tool")
                            .and_then(Value::as_str)
                            .is_some_and(|t| progress_tools().contains(&t))
                })
                .collect();
            let total = progress_tools().len() as i64;
            let scanning = if cells.is_empty() {
                if running { total } else { 0 }
            } else {
                cells
                    .iter()
                    .filter(|r| r.get("state").and_then(Value::as_str) == Some("scanning"))
                    .count() as i64
            };
            let done = total - scanning;
            let live = if host == "ubuntu" {
                act.get("refreshing").and_then(Value::as_bool) == Some(true)
            } else {
                pending.contains(&host.as_str()) || (running && cells.is_empty())
            };
            let failed = !cells.is_empty()
                && cells.iter().all(|r| {
                    (r.get("state").and_then(Value::as_str) == Some("unavailable")
                        && !no_local_log(r))
                        || r.get("state").and_then(Value::as_str) == Some("scan_failed")
                });
            let detail = if scanning == 0 {
                if failed {
                    "unavailable".to_owned()
                } else if !cells.is_empty() || !running {
                    "read".to_owned()
                } else {
                    "queued".to_owned()
                }
            } else if live {
                format!("{done} of {total} tools · scanning now")
            } else {
                format!("{done} of {total} tools · continues shortly")
            };
            HostProgress {
                key: host,
                name,
                done,
                total,
                scanning,
                detail,
            }
        })
        .collect()
}

/// `usageHead`: the header line the 15-second tick rewrites.
pub fn usage_head(
    payload: &Value,
    state: &PageState,
    now: i64,
    zone_name: &str,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    usage_head_with_data(payload, state, now, zone_name, zone, style).map(|(head, _)| head)
}

/// `usageHead` and the activity it validated, so a caller that needs the frame's facts does not walk the answer
/// twice.
pub fn usage_head_with_data(
    payload: &Value,
    state: &PageState,
    now: i64,
    zone_name: &str,
    zone: &Zone,
    style: intl::Style,
) -> R<(Value, ActivityData)> {
    let data = activity_data(payload, now)?;
    let range = page_range(state, &data, now, zone)?;
    let progress = host_progress(payload);
    let hosts = crate::analytics_usage::host_pairs();
    let remote: Vec<String> = hosts
        .iter()
        .filter(|(id, _)| id != "ubuntu")
        .filter(|(id, _)| data.refreshing_remote.iter().any(|r| r == id))
        .map(|(_, name)| name.clone())
        .collect();
    let counts = progress
        .iter()
        .filter(|p| p.scanning > 0)
        .map(|p| format!("{} {} of {} tools", p.name, p.done, p.total))
        .collect::<Vec<_>>()
        .join(", ");
    let updating = data.refreshing || !counts.is_empty();
    let update_note = if !updating {
        String::new()
    } else if data.refreshing {
        if remote.is_empty() {
            "Updating…".to_owned()
        } else {
            format!("Updating · refreshing {}…", and_list(&remote))
        }
    } else {
        format!("Updating · {counts} · continues shortly")
    };
    let incomplete = data
        .history
        .as_ref()
        .is_some_and(|h| !h.incomplete.is_empty());
    let history_note = if state.range == "all" && incomplete {
        " · older usage incomplete"
    } else {
        ""
    };
    let zone_part = if zone_name.is_empty() {
        String::new()
    } else {
        format!(" ({zone_name})")
    };
    let read = match data.fetched {
        Some(at) => analytics_view::rel_txt(at as f64, now as f64),
        None => "not read yet".to_owned(),
    };
    let read_tip = format!(
        "{}{}",
        match data.fetched {
            Some(at) => format!(
                "Logs last read {}.",
                analytics_view::time_txt(zone, style, at).ok_or(js::Decline("locale"))?
            ),
            None => "Logs not read yet.".to_owned(),
        },
        if data.status == "cached" {
            " Records read so far are shown; a bounded scan continues in the background."
        } else {
            ""
        }
    );
    Ok((
        json!({
            "scope": format!("CLI usage logs · local time{zone_part}{history_note} · read "),
            "read": read,
            "updating": updating,
            "updateNote": update_note,
            "readTip": read_tip,
            "date": date_label(zone, style, range.a2, range.end, now).ok_or(js::Decline("locale"))?,
            "custom": state.range == "custom",
            "range": if state.range.is_empty() { "7d" } else { state.range.as_str() },
            "prov": if state.prov.is_empty() { "all" } else { state.prov.as_str() },
        }),
        data,
    ))
}

/// `rowsIn`: the hourly rows the page range and the provider filter keep.
pub fn rows_in(
    data: &ActivityData,
    range: &PageRange,
    provider: &str,
) -> Vec<crate::analytics_stats::HourRow> {
    data.hours
        .iter()
        .filter(|r| {
            (provider.is_empty() || provider == "all" || provider == r.p)
                && r.t + crate::analytics_time::H > range.a2
                && r.t < range.b
        })
        .cloned()
        .collect()
}

/// `money`/`tokC`/`tokX` with the script's "Unavailable" for a value outside the proven layer.
pub(crate) fn money_text(value: f64) -> String {
    analytics_view::money_any(value).unwrap_or_else(|| "Unavailable".to_owned())
}

pub(crate) fn tokc(value: f64) -> String {
    analytics_view::tok_compact(value).unwrap_or_else(|| "Unavailable".to_owned())
}

pub(crate) fn tokx(value: f64) -> String {
    analytics_view::tok_text(value).unwrap_or_else(|| "Unavailable".to_owned())
}

pub(crate) fn share1(value: f64) -> String {
    analytics_view::share1_any(value).unwrap_or_else(|| "Unavailable".to_owned())
}

/// `notLogged`: the word a cost that is entirely unlogged says.
pub(crate) fn not_logged() -> String {
    NOT_LOGGED.to_owned()
}

/// `share2` over the composer's own computed share.
/// `intText` over the composer's own count (a file or event count).
pub(crate) fn int_text_any(value: f64) -> Option<String> {
    aac_num::intl::decimal0_any(aac_num::ecma::math_round(value))
}

pub(crate) fn share2(value: f64) -> String {
    analytics_view::share2_any(value).unwrap_or_else(|| "Unavailable".to_owned())
}

/// One card of the KPI row.
#[allow(clippy::too_many_arguments)]
fn card(
    key: &str,
    label: &str,
    swatch: &str,
    num: Option<f64>,
    fmt: &str,
    tip: &str,
    sub: Vec<Value>,
    na: &str,
    apport: bool,
) -> Value {
    let finite = num.filter(|v| v.is_finite());
    let text = match finite {
        Some(v) if fmt == "money" => money_text(v),
        Some(v) => tokc(v),
        None => na.to_owned(),
    };
    json!({
        "key": key,
        "label": label,
        "swatch": swatch,
        "num": finite.unwrap_or(0.0),
        "has": finite.is_some(),
        "fmt": fmt,
        "text": text,
        "tip": tip,
        "sub": sub,
        "apport": apport && (key == "in" || key == "out"),
    })
}

/// `kpis`: the five totals over the page range.
pub fn kpis(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    _zone: &Zone,
    _style: intl::Style,
) -> R<Vec<Value>> {
    if !data.available {
        return Ok([
            ("tok", "Total tokens", ""),
            ("cost", "Total cost", "cost"),
            ("cache", "Cache tokens", "cache"),
            ("in", "Input cost", "in"),
            ("out", "Output cost", "out"),
        ]
        .into_iter()
        .map(|(key, label, swatch)| {
            card(
                key,
                label,
                swatch,
                None,
                if key == "tok" || key == "cache" {
                    "tok"
                } else {
                    "money"
                },
                "",
                vec![run("CLI usage logs unavailable", false, "")],
                "Unavailable",
                false,
            )
        })
        .collect());
    }
    let rows = rows_in(data, range, &state.prov);
    let totals: Totals = sum_rows(&rows);
    let activity = data.activity();
    let costs: TypeCosts = type_costs(&activity, &rows);
    let days = (range.end - range.a2) as f64 / D as f64;
    let cache_cost = costs.cache_write + costs.cache_read;
    let cost_ok = !data.cost_missing;
    let partial = cost_ok && totals.partial;
    let per_day: Vec<Value> = if !cost_ok || partial {
        Vec::new()
    } else if days >= 0.75 {
        vec![
            run(money_text(totals.cost / days.max(1.0)), true, ""),
            run(" a day · ", false, ""),
        ]
    } else if days > 0.0 {
        vec![
            run(money_text(totals.cost / (days * 24.0)), true, ""),
            run(" an hour · ", false, ""),
        ]
    } else {
        Vec::new()
    };
    let apport = !costs.exact;
    // a cost that is all not logged reads "Not logged", never $0.00
    let cost_card = |num: Option<f64>, sub: Vec<Value>| -> (Option<f64>, Vec<Value>) {
        if partial && totals.cost <= TINY {
            (None, sub)
        } else {
            (num, sub)
        }
    };
    let total = cost_card(
        cost_ok.then_some(totals.cost),
        if partial {
            vec![
                run("Partial", true, ""),
                run(" · some cost is not logged", false, ""),
            ]
        } else {
            let mut sub = per_day;
            sub.push(run("API-equivalent estimate", false, ""));
            sub
        },
    );
    let input = cost_card(
        cost_ok.then_some(costs.input),
        if partial {
            vec![
                run("Partial", true, ""),
                run(
                    format!(" · {} uncached input tokens", tokc(totals.input)),
                    false,
                    "",
                ),
            ]
        } else {
            vec![run(
                format!("{} uncached input tokens", tokc(totals.input)),
                false,
                "",
            )]
        },
    );
    let output = cost_card(
        cost_ok.then_some(costs.output),
        if partial {
            vec![
                run("Partial", true, ""),
                run(
                    format!(" · {} output tokens", tokc(totals.output)),
                    false,
                    "",
                ),
            ]
        } else {
            vec![run(
                format!("{} output tokens, with reasoning", tokc(totals.output)),
                false,
                "",
            )]
        },
    );
    let total_na = if partial && totals.cost <= TINY {
        NOT_LOGGED
    } else {
        "Unavailable"
    };
    Ok(vec![
        card(
            "tok",
            "Total tokens",
            "",
            Some(totals.tok),
            "tok",
            &tokx(totals.tok),
            vec![run(
                format!(
                    "{} in · {} out · {} cache",
                    tokc(totals.input),
                    tokc(totals.output),
                    tokc(totals.cache_write + totals.cache_read)
                ),
                false,
                "",
            )],
            "Unavailable",
            apport,
        ),
        card(
            "cost",
            "Total cost",
            "cost",
            total.0,
            "money",
            if partial {
                "An estimate at API prices, not a bill. Partial: it leaves out the cost that is not logged (no logged cost and no listed rate)."
            } else {
                "An estimate at API prices, not a bill"
            },
            total.1,
            total_na,
            apport,
        ),
        card(
            "cache",
            "Cache tokens",
            "cache",
            Some(totals.cache_write + totals.cache_read),
            "tok",
            &tokx(totals.cache_write + totals.cache_read),
            if !cost_ok {
                vec![run("Cache cost unavailable", false, "")]
            } else if partial {
                vec![
                    run(
                        if totals.cost > TINY {
                            money_text(cache_cost)
                        } else {
                            NOT_LOGGED.to_owned()
                        },
                        true,
                        "",
                    ),
                    run(" cache cost · partial", false, ""),
                ]
            } else {
                vec![
                    run(money_text(cache_cost), true, ""),
                    run(
                        format!(
                            " cache cost · {}% of cost",
                            share1(if totals.cost != 0.0 {
                                cache_cost / totals.cost * 100.0
                            } else {
                                0.0
                            })
                        ),
                        false,
                        "",
                    ),
                ]
            },
            "Unavailable",
            apport,
        ),
        card(
            "in",
            "Input cost",
            "in",
            input.0,
            "money",
            "",
            input.1,
            "Unavailable",
            apport,
        ),
        card(
            "out",
            "Output cost",
            "out",
            output.0,
            "money",
            "",
            output.1,
            "Unavailable",
            apport,
        ),
    ])
}

/// The provider list the header's state words and the cards may name, for a caller that only has a provider id.
pub fn known_provider(provider: &str) -> bool {
    valid_provider(provider) || provider_order().contains(&provider)
}
