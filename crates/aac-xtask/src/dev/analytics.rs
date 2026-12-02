//! The empty account Analytics response used by the fixture dashboard.

use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use chrono_tz::{TZ_VARIANTS, Tz};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use url::form_urlencoded;

use super::{DAY_MS, iso, json_response};

// Recorded from the fixture server's Intl resolver (Node 26.14.0, ICU 78.3)
// for the chrono-tz 0.10.4 named zones and Intl's legacy short aliases.
static ALIASES: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("zone-aliases.json")).expect("zone aliases")
});

pub(super) fn empty(query: &str, now: DateTime<Utc>) -> Response {
    let params = form_urlencoded::parse(query.as_bytes()).collect::<Vec<_>>();
    // URLSearchParams.get returns the first occurrence of a parameter, including an empty value.
    let get = |key| {
        params
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_ref())
    };
    let preset = get("range").unwrap_or("30d");
    let duration = match preset {
        "24h" => DAY_MS,
        "7d" => 7 * DAY_MS,
        "30d" | "month" => 30 * DAY_MS,
        "90d" => 90 * DAY_MS,
        "all" | "custom" => 0,
        _ => return invalid_range(),
    };

    let (zone, zone_name) = match get("tz") {
        None => (chrono_tz::America::New_York, "America/New_York"),
        Some(raw) => {
            let Some(zone) = time_zone(raw) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({"error": "Select a valid IANA time zone.", "code": "invalid_tz"}),
                );
            };
            zone
        }
    };

    let now_ms = now.timestamp_millis();
    let (from, to) = (get("from"), get("to"));
    let (start, end, days) = if preset == "custom" {
        let Some((start, end)) = custom_bounds(from, to, zone) else {
            return invalid_range();
        };
        (start, end, Some(json!({"from": from, "to": to})))
    } else if from.is_none() && to.is_none() {
        (now_ms - duration, now_ms, None)
    } else {
        return invalid_range();
    };

    let mut range = json!({
        "preset": preset, "from": iso(start), "to": iso(end), "bucketMinutes": 60,
        "tz": zone_name, "dayBucketTz": zone_name, "availableFrom": iso(start), "resolution": "hour",
    });
    if let Some(days) = days {
        range["days"] = days;
    }
    let filter = |key| get(key).filter(|value| !value.is_empty()).unwrap_or("all");
    json_response(
        StatusCode::OK,
        json!({
            "schemaVersion": 1, "updatedAt": iso(now_ms), "range": range,
            "filters": {"platform": filter("platform"), "provider": filter("provider"), "account": filter("account")},
            "history": {
                "status": "ok", "retentionDays": 30, "collectedSince": null,
                "oldestSampleAt": null, "newestSampleAt": null, "sampleCount": 0,
                "message": "No measured quota history is available for this selection yet.",
            },
            "summary": {
                "accountCount": 0, "availableAccounts": 0, "activeCodexAccountId": null,
                "activeAccountIds": {"codex": null, "antigravity": null}, "sampleCount": 0,
            },
            "providers": [], "accounts": [],
            "activity": {
                "status": "unavailable", "scope": "multi-host-cli", "timezone": zone_name,
                "accountAttribution": "unavailable", "costBasis": "estimated-api-equivalent",
                "fetchedAt": null, "message": "Fixture server: no local CLI activity.", "totals": null,
                "providers": [], "byDay": [], "byHour": [], "models": [], "byDayModel": [],
                "sessions": null, "anomalies": null, "sources": [],
            },
        }),
    )
}

fn invalid_range() -> Response {
    json_response(
        StatusCode::BAD_REQUEST,
        json!({
            "error": "Select whole days from the oldest stored day through today, with the start date on or before the end date.",
            "code": "invalid_range",
        }),
    )
}

fn time_zone(value: &str) -> Option<(Tz, &'static str)> {
    if let Some((_, name)) = ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(value))
    {
        return Some((name.parse().ok()?, name));
    }
    let zone: Tz = value.parse().ok().or_else(|| {
        TZ_VARIANTS
            .iter()
            .copied()
            .find(|zone| zone.name().eq_ignore_ascii_case(value))
    })?;
    Some((zone, zone.name()))
}

fn calendar_date(value: &str) -> Option<NaiveDate> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    (date.year() >= 1970 && date.format("%Y-%m-%d").to_string() == value).then_some(date)
}

fn custom_bounds(from: Option<&str>, to: Option<&str>, zone: Tz) -> Option<(i64, i64)> {
    let first = calendar_date(from?)?;
    let last = calendar_date(to?)?;
    if !(0..31).contains(&(last - first).num_days()) {
        return None;
    }
    let next = last.succ_opt().filter(|next| next.year() <= 9999)?;
    Some((
        local_midnight(first, zone)?,
        local_midnight(next, zone)? - 1000,
    ))
}

fn local_midnight(date: NaiveDate, zone: Tz) -> Option<i64> {
    // The old Intl server applied the offset twice so a DST change between the
    // UTC guess and local midnight used the offset at the local boundary.
    let guess = date.and_hms_opt(0, 0, 0)?.and_utc();
    let offset = |at: DateTime<Utc>| at.with_timezone(&zone).naive_local() - at.naive_utc();
    let first = guess - offset(guess);
    Some((guess - offset(first)).timestamp_millis())
}
