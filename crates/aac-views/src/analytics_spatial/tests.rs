use super::*;
use crate::analytics_accounts::accounts;
use crate::analytics_time::{D, H};
use crate::analytics_usage::activity_data;
use crate::analytics_usage_view::{Sizes, usage_view_with_data};

fn exhibit<'a>(block: &'a Value, id: &str) -> &'a Value {
    block["exhibits"]
        .as_array()
        .expect("exhibits")
        .iter()
        .find(|e| e["id"] == id)
        .expect("chart")
}

fn items<'a>(block: &'a Value, id: &str) -> &'a [Value] {
    exhibit(block, id)["items"].as_array().expect("items")
}

fn set(rows: &Value) -> HashSet<String> {
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|v| word(v).to_owned())
        .collect()
}

#[test]
fn recorded_pages_preserve_domains_local_labels_and_comparisons() {
    let record: Value = serde_json::from_str(include_str!(
        "../../../../tests/spec/views/analytics/cases.json"
    ))
    .expect("JSON");
    let now = record["now"].as_i64().expect("clock");
    let offsets: Vec<[i64; 2]> =
        serde_json::from_value(record["zone"]["offsets"].clone()).expect("offsets");
    let zone = Zone::proven(
        record["zone"]["from"].as_i64().expect("from"),
        record["zone"]["to"].as_i64().expect("to"),
        &offsets,
    )
    .expect("zone");
    let probe: Vec<String> = serde_json::from_value(record["probe"].clone()).expect("probe");
    let style = intl::proven_style(&probe).expect("style");
    for case in record["cases"].as_array().expect("cases") {
        let p = &case["page"];
        let page = PageState {
            range: word(&p["range"]).into(),
            prov: word(&p["prov"]).into(),
            split: p["split"] == true,
            cache: p["cache"] == true,
            heat: word(&p["heat"]).into(),
            donut: word(&p["donut"]).into(),
            cbm_sort: word(&p["cbmSort"]).into(),
            ..PageState::default()
        };
        let ctx = Ctx {
            now,
            dashboard: Some(&case["dashboard"]),
            hidden: None,
            open: &set(&p["open"]),
            collapsed: &set(&p["collapsed"]),
            compare: &set(&p["compare"]),
            focus_width: None,
            focus_height: None,
        };
        let payload = &case["payload"];
        let data = activity_data(payload, now).expect("activity");
        let accounts = accounts(payload, ctx.dashboard, None, now).expect("accounts");
        let view = &case["views"]["usage"];
        let block =
            spatial(view, payload, &data, &page, &accounts, &ctx, (&zone, style)).expect("spatial");
        assert_eq!(block["version"], 1);
        assert_eq!(word(&block["snapshot"]).len(), 64);
        let sessions = &view["sessions"];
        let recent = sessions["recent"].as_array().expect("recent");
        let more = sessions["recentMore"].as_array().expect("more");
        assert_eq!(
            block["recentKeys"].as_array().expect("keys").len(),
            recent.len() + more.len()
        );
        assert!(
            recent
                .iter()
                .chain(more)
                .all(|row| row.get("key").is_none())
        );
        assert_eq!(items(&block, "heat").len(), 168);
        if case["name"] == "7d-default" {
            assert_eq!(items(&block, "cache-cost")[1]["state"], "partial");
            assert!(word(&items(&block, "cache-cost")[1]["note"]).contains("model rates"));
        }
        if case["name"] == "7d-default" {
            let hour = &items(&block, "heat")[18];
            assert_eq!(hour["state"], "partial");
            assert!(word(&hour["note"]).contains("6:58"));
        }
        assert_eq!(items(&block, "quota").len(), accounts.len());
        for (item, account) in items(&block, "quota").iter().zip(&accounts) {
            assert_eq!(item["accountId"], account.id);
        }
        assert!(exhibit(&block, "quota")["max"].as_f64().expect("max") >= 100.0);
        for id in ["cache", "donut"] {
            let total: f64 = items(&block, id)
                .iter()
                .filter_map(|item| item["value"].as_f64())
                .sum();
            assert_eq!(exhibit(&block, id)["max"], total);
        }
        let mut sums = std::collections::BTreeMap::new();
        for item in items(&block, "daily") {
            let at = item["at"].as_i64().expect("date");
            *sums.entry(at).or_insert(0.0) += item["value"].as_f64().unwrap_or_default();
            let bar = &view["daily"]["bars"][item["col"].as_u64().expect("column") as usize];
            if word(&bar["total"]).starts_with('$') {
                assert_eq!(item["stackTotal"], bar["total"]);
            }
            if page.prov == "claude" {
                assert_eq!(item["series"], view["daily"]["claudeLabel"]);
            }
        }
        assert_eq!(
            exhibit(&block, "daily")["max"],
            sums.into_values().fold(0.0, f64::max)
        );
        let trend = items(&block, "trend");
        assert_eq!(trend[0]["label"], view["trend"]["buckets"][0]["time"]);
        for e in block["exhibits"].as_array().expect("exhibits") {
            let mut points = HashSet::new();
            for item in e["items"].as_array().expect("items") {
                assert!(e["id"] == "daily" || item.get("stackTotal").is_none());
                assert_eq!(item.get("accountId").is_some(), e["id"] == "quota");
                assert_eq!(item["value"].is_null(), item["state"] == "unavailable");
                if let Some(at) = item["at"].as_i64() {
                    assert!(points.insert((word(&item["series"]), at)));
                    assert!(item["end"].as_i64().is_none_or(|end| end > at));
                }
            }
        }
        for id in ctx.open {
            let focus = items(&block, &format!("focus-{}-0", key(id)));
            assert!(!focus.is_empty());
            if ctx.compare.contains(id) {
                assert!(
                    focus
                        .iter()
                        .map(|i| word(&i["series"]))
                        .collect::<HashSet<_>>()
                        .len()
                        > 1
                );
                assert!(focus.iter().any(|i| i["state"] == "projected"));
            }
        }
    }
}

fn block(payload: &Value, page: &PageState) -> Value {
    composed(payload, page).1
}

fn composed(payload: &Value, page: &PageState) -> (Value, Value) {
    let (view, frame, _) = all_views(payload, page);
    (view, frame)
}

fn all_views(payload: &Value, page: &PageState) -> (Value, Value, Value) {
    views_open(payload, page, &HashSet::new(), &HashSet::new())
}

fn views_open(
    payload: &Value,
    page: &PageState,
    open: &HashSet<String>,
    compare: &HashSet<String>,
) -> (Value, Value, Value) {
    let now = aac_num::ecma::parse_instant("2026-11-30T00:00:00Z").expect("clock");
    let zone = Zone::proven(now - 6000 * D, now + 100 * D, &[[now - 6000 * D, 0]]).expect("zone");
    views_at(payload, page, open, compare, now, "UTC", &zone)
}

fn views_at(
    payload: &Value,
    page: &PageState,
    open: &HashSet<String>,
    compare: &HashSet<String>,
    now: i64,
    label: &str,
    zone: &Zone,
) -> (Value, Value, Value) {
    let style = intl::STYLES[0];
    let (view, _, data) =
        usage_view_with_data(payload, page, now, label, zone, style, &Sizes::default())
            .expect("usage");
    let empty = HashSet::new();
    let ctx = Ctx {
        now,
        dashboard: None,
        hidden: None,
        open,
        collapsed: &empty,
        compare,
        focus_width: None,
        focus_height: None,
    };
    let accounts = accounts(payload, None, None, now).expect("accounts");
    let frame =
        spatial(&view, payload, &data, page, &accounts, &ctx, (zone, style)).expect("spatial");
    let quota = crate::analytics_quota_view::quota_view(payload, &ctx, zone, style)
        .expect("ordinary quota");
    (view, frame, quota)
}

mod hours;
mod savings;

fn usage() -> Value {
    let mut row = json!({"provider":"claude", "hour":"2026-11-29T20:00:00Z",
        "inputTokens":10, "outputTokens":4, "cacheCreationTokens":2, "cacheReadTokens":7,
        "estimatedCostUsd":5.25, "fallbackCostUsd":1.0});
    let mut other = row.clone();
    other["provider"] = json!("codex");
    other["inputTokens"] = json!(500);
    let mut missing = row.clone();
    missing["hour"] = json!("2026-11-29T22:00:00Z");
    missing["fallbackCostUsd"] = json!(5.25);
    let hours = json!([row, other, missing]);
    row["model"] = json!("test");
    json!({
        "range":{"from":"2026-11-29T20:00:00Z", "preset":"24h"},
        "activity": {"totals":row, "byHour":hours, "models":[row],
            "status":"cached", "fetchedAt":"2026-11-30T00:00:00Z",
            "history":{"computers":[{"host":"test","oldestAt":"2026-11-29T18:00:00Z",
                "gaps":[["2026-11-29T21:00:00Z","2026-11-29T22:00:00Z"]]}]}
        }
    })
}

#[test]
fn cache_savings_cover_only_reads_with_a_listed_rate() {
    let mut page = PageState {
        range: "24h".into(),
        prov: "claude".into(),
        ..Default::default()
    };
    let mut payload = usage();
    let mut hour = json!({
        "provider":"claude", "hour":"2026-11-29T20:00:00Z", "inputTokens":0, "outputTokens":0,
        "cacheCreationTokens":0, "cacheReadTokens":1_000_000, "estimatedCostUsd":1.0, "fallbackCostUsd":0
    });
    let mut known = hour.clone();
    known["model"] = json!("listed");
    known["cacheReadTokens"] = json!(100_000);
    known["estimatedCostUsd"] = json!(0.1);
    known["rates"] = json!({"source":"static", "inputPerMillion":11, "outputPerMillion":12,
        "cacheCreationPerMillion":11, "cacheReadPerMillion":1});
    let mut unknown = hour.clone();
    unknown["model"] = json!("no-price");
    unknown["cacheReadTokens"] = json!(900_000);
    unknown["rates"] = Value::Null;
    payload["activity"]["totals"] = hour.clone();
    payload["activity"]["byHour"] = json!([hour]);
    for models in [json!([known, unknown]), json!([known])] {
        payload["activity"]["models"] = models;
        let (view, frame) = composed(&payload, &page);
        assert_eq!(view["cache"]["saveText"], "$1.00");
        assert_eq!(view["cache"]["savePartial"], true);
        assert_eq!(view["cache"]["hasSave"], true);
        let save = &items(&frame, "cache-cost")[1];
        assert_eq!(save["value"], 1.0);
        assert_eq!(save["text"], "$1.00");
        assert_eq!(save["state"], "partial");
    }
    let mut narrow = payload.clone();
    narrow["activity"]["models"] = json!([known, unknown]);
    narrow["activity"]["byHour"][0]["cacheReadTokens"] = json!(900_000);
    let mut earlier = hour.clone();
    earlier["cacheReadTokens"] = json!(100_000);
    earlier["hour"] = json!("2026-11-28T19:00:00Z");
    narrow["range"]["from"] = earlier["hour"].clone();
    narrow["activity"]["byHour"]
        .as_array_mut()
        .expect("hourly rows")
        .push(earlier);
    let (narrowed, _) = composed(&narrow, &page);
    assert_eq!(narrowed["cache"]["hasSave"], false);
    assert_eq!(narrowed["cache"]["saveText"], "Unavailable");
    payload["activity"]["models"] = json!([unknown]);
    let (view, _) = composed(&payload, &page);
    assert_eq!(view["cache"]["hasSave"], false);
    assert_eq!(view["cache"]["saveText"], "Unavailable");
    hour["cacheReadTokens"] = json!(100_000);
    payload["activity"]["byHour"] = json!([hour]);
    payload["activity"]["models"] = json!([known]);
    let (view, _) = composed(&payload, &page);
    assert_eq!(view["cache"]["saveText"], "$1.00");
    assert_eq!(view["cache"]["savePartial"], false);
    page.prov = "codex".into();
    let (view, _) = composed(&payload, &page);
    assert_eq!(view["cache"]["saveText"], "$0.00");
    assert_eq!(view["cache"]["hasSave"], true);
}

#[test]
fn selected_cache_savings_use_the_local_day_model_mix_and_require_reconciled_counts() {
    let from = aac_num::ecma::parse_instant("2026-11-29T00:00:00Z").expect("date");
    let page = PageState {
        range: "custom".into(),
        from: Some(from),
        to: Some(from + D),
        prov: "claude".into(),
        ..Default::default()
    };
    let priced = |date: &str, name: &str, input: i64| {
        json!({
            "provider":"claude", "date":date, "hour":format!("{date}T20:00:00Z"), "model":name,
            "inputTokens":0, "outputTokens":0, "cacheCreationTokens":0, "cacheReadTokens":100_000,
            "estimatedCostUsd":0.1, "fallbackCostUsd":0,
            "rates":{"source":"static","inputPerMillion":input,"outputPerMillion":12,
                "cacheCreationPerMillion":11,"cacheReadPerMillion":1}
        })
    };
    let a = priced("2026-11-28", "before", 11);
    let b = priced("2026-11-29", "included", 1);
    let mut payload = usage();
    payload["range"] = json!({"preset":"7d","from":"2026-11-23T00:00:00Z"});
    let act = &mut payload["activity"];
    act["timezone"] = json!("UTC");
    act["totals"] = a.clone();
    act["totals"]["cacheReadTokens"] = json!(200_000);
    act["models"] = json!([a, b]);
    act["byHour"] = json!([a, b]);
    act["byDayModel"] = json!([a, b]);
    let (view, frame) = composed(&payload, &page);
    assert_eq!(view["cache"]["saveText"], "$0.00");
    assert_eq!(view["cache"]["hasSave"], true);
    assert_eq!(items(&frame, "cache-cost")[1]["value"], 0.0);
    let earlier = PageState {
        from: Some(from - D),
        to: Some(from),
        ..page.clone()
    };
    let (view, frame) = composed(&payload, &earlier);
    assert_eq!(view["cache"]["saveText"], "$1.00");
    assert_eq!(items(&frame, "cache-cost")[1]["value"], 1.0);
    let mut local = payload.clone();
    local["activity"]["timezone"] = json!("America/New_York");
    local["activity"]["byHour"][0]["hour"] = json!("2026-11-29T01:00:00Z");
    let now = from + D;
    let ny =
        Zone::proven(now - 1000 * D, now + 100 * D, &[[now - 1000 * D, -300]]).expect("New York");
    let local_day = PageState {
        from: Some(from + 5 * H),
        to: Some(now + 5 * H),
        ..page.clone()
    };
    let report = |p: &Value| {
        usage_view_with_data(
            p,
            &local_day,
            now,
            "EST",
            &ny,
            intl::STYLES[0],
            &Sizes::default(),
        )
        .expect("local day")
        .0
    };
    assert_eq!(report(&local)["cache"]["saveText"], "$0.00");
    local["activity"]["byDayModel"][0]["date"] = json!("2026-11-29");
    assert_eq!(report(&local)["cache"]["hasSave"], false);
    for bad in [Value::Null, json!([a, a]), json!([a, b, b])] {
        payload["activity"]["byDayModel"] = bad;
        let (view, frame) = composed(&payload, &page);
        assert_eq!(view["cache"]["hasSave"], false);
        assert_eq!(items(&frame, "cache-cost")[1]["value"], Value::Null);
    }
}

#[test]
fn unavailable_cache_amounts_do_not_reappear_as_measured_zero_in_details() {
    let page = PageState {
        range: "24h".into(),
        ..Default::default()
    };
    let (view, frame) = composed(&json!({"activity":{"status":"unavailable"}}), &page);
    let cache = &view["cache"];
    for key in ["hasSave", "hasCcost", "savePartial", "hasHit"] {
        assert_eq!(cache[key], false, "{key}");
    }
    for key in ["saveText", "ccostText", "hitText"] {
        assert_eq!(cache[key], "Unavailable", "{key}");
    }
    for side in ["reads", "writes"] {
        assert_eq!(cache[side]["cost"], "Unavailable");
        assert_eq!(cache[side]["tok"], "Unavailable");
    }
    assert!(
        items(&frame, "cache-cost")
            .iter()
            .all(|i| i["value"].is_null() && i["text"] == "Unavailable")
    );
}

#[test]
fn session_keys_follow_only_the_visible_rows_and_never_publish_raw_ids() {
    let mut payload = usage();
    let page = PageState {
        range: "24h".into(),
        prov: "claude".into(),
        ..Default::default()
    };
    let mut sample: Vec<_> = (0..27)
        .map(|i| {
            json!({
                "provider":"claude", "models":["same"], "key":format!("{i:016x}"),
                "lastActivity":format!("2026-11-29T20:{i:02}:00Z"), "sessionId":"private"
            })
        })
        .collect();
    sample.push(json!({"provider":"codex", "lastActivity":"2026-11-29T21:00:00Z"}));
    sample.push(json!({"provider":"claude", "lastActivity":"bad"}));
    payload["activity"]["sessions"] = json!({"sample":sample});
    let frame = block(&payload, &page);
    let expected: Vec<_> = (2..27).rev().map(|i| format!("{i:016x}")).collect();
    assert_eq!(frame["recentKeys"], json!(expected));
    assert!(!frame.to_string().contains("private"));
    for key in [json!("private"), Value::Null, json!("0000000000000019")] {
        payload["activity"]["sessions"]["sample"][26]["key"] = key;
        let fallback = block(&payload, &page);
        assert!(fallback.get("recentKeys").is_none());
        assert_eq!(fallback["exhibits"], frame["exhibits"]);
    }
}

#[test]
fn filtered_cached_hours_keep_gaps_unknown_costs_and_zero_separate() {
    let payload = usage();
    let mut page = PageState {
        range: "24h".into(),
        prov: "claude".into(),
        ..Default::default()
    };
    let frame = block(&payload, &page);
    let trend = items(&frame, "trend");
    assert_eq!(trend.len(), 4);
    assert_eq!(trend[0]["value"], 16.0);
    assert_eq!(trend[0]["state"], "cached");
    assert!(trend[1]["value"].is_null());
    assert_eq!(trend[3]["value"], 0.0);
    assert_eq!(
        trend[0]["end"].as_i64().expect("end") - trend[0]["at"].as_i64().expect("start"),
        H
    );
    assert_eq!(items(&frame, "tokens")[0]["value"], 20.0);
    assert_eq!(exhibit(&frame, "cache")["max"], 18.0);
    assert!(items(&frame, "cache-cost")[1]["value"].is_null());
    assert_eq!(items(&frame, "cache-cost")[1]["state"], "unavailable");
    assert_eq!(items(&frame, "models")[0]["value"], 4.25);
    for id in ["trend-cost", "daily", "heat"] {
        let rows = items(&frame, id);
        let start = if id == "heat" { 6 * 24 + 20 } else { 0 };
        assert_eq!(rows[start]["value"], 4.25);
        assert_eq!(rows[start]["state"], "partial");
        assert_eq!(rows[start + 1]["text"], "Not read");
        assert_eq!(rows[start + 2]["text"], "Not logged");
        assert!(rows[start + 1]["value"].is_null() && rows[start + 2]["value"].is_null());
        assert_eq!(rows[start + 3]["value"], 0.0);
    }
    let daily = items(&frame, "daily");
    assert_eq!(daily[0]["stackTotal"], "$4.25");
    assert!(daily[1].get("stackTotal").is_none());
    assert!(daily[2].get("stackTotal").is_none());
    assert_eq!(daily[3]["stackTotal"], "$0.00");
    page.split = true;
    page.cache = true;
    let split = block(&payload, &page);
    assert_ne!(frame["snapshot"], split["snapshot"]);
    assert_eq!(items(&split, "trend").len(), 16);
    assert_eq!(items(&split, "trend")[3]["value"], 7.0);
    assert_eq!(items(&split, "trend")[3]["series"], "Cache read");
    assert_eq!(
        items(&split, "trend-cost")[0]["id"],
        items(&frame, "trend-cost")[0]["id"]
    );
}

#[test]
fn daily_cost_totals_are_shared_across_providers_and_omit_missing_readings() {
    let page = PageState {
        range: "24h".into(),
        ..Default::default()
    };
    let mut payload = usage();
    let frame = block(&payload, &page);
    let daily = items(&frame, "daily");
    assert_eq!(daily[0]["col"], daily[1]["col"]);
    for item in &daily[..2] {
        assert_eq!(item["stackTotal"], "$8.50");
        assert_eq!(item["state"], "partial");
        assert!(word(&item["note"]).contains("Partial"));
    }
    payload["activity"]["byHour"][0]["estimatedCostUsd"] = Value::Null;
    assert!(
        items(&block(&payload, &page), "daily")
            .iter()
            .all(|item| item.get("stackTotal").is_none())
    );
}

#[test]
fn unavailable_and_day_resolution_do_not_manufacture_hourly_data() {
    let page = PageState {
        range: "24h".into(),
        ..Default::default()
    };
    let frame = block(&json!({}), &page);
    for id in ["tokens", "token-cost", "cache", "cache-cost", "heat"] {
        assert!(
            items(&frame, id)
                .iter()
                .all(|item| item["value"].is_null() && item["state"] == "unavailable")
        );
    }
    let mut payload = usage();
    payload["activity"]["resolution"] = json!("day");
    let daily = block(&payload, &page);
    assert_eq!(exhibit(&daily, "daily")["label"], "Daily cost by provider");
    assert!(items(&daily, "daily").iter().all(|bar| bar["col"] == 0));
    assert!(
        items(&daily, "heat")
            .iter()
            .all(|item| item["value"].is_null())
    );
}

#[test]
fn focus_keeps_live_and_forecast_selection_as_time_and_projection_length_change() {
    let now = aac_num::ecma::parse_instant("2026-11-30T00:00:00Z").expect("clock");
    let zone = Zone::proven(now - 7 * D, now + 7 * D, &[[now - 7 * D, 0]]).expect("zone");
    let reset = "2026-11-30T05:00:00Z";
    let open = HashSet::from(["one".to_owned()]);
    let empty = HashSet::new();
    let frame = |clock: i64, used: i64| {
        let points: Vec<_> = (0..=3)
            .map(|i| {
                json!({
                    "sampledAt":aac_num::ecma::to_iso_string(now - (3 - i) * H),
                    "usedPercent":46 + 10 * i, "resetAt":reset, "status":"ok"
                })
            })
            .collect();
        let payload = json!({"accounts":[{"id":"one","provider":"claude","status":"ok",
            "windows":[{"key":"seven_day","windowMinutes":10080,"usedPercent":used,
                "resetAt":reset, "points":points}]}]});
        let ctx = Ctx {
            now: clock,
            dashboard: None,
            hidden: None,
            open: &open,
            collapsed: &empty,
            compare: &empty,
            focus_width: None,
            focus_height: None,
        };
        let accounts = accounts(&payload, None, None, clock).expect("accounts");
        let mut exhibits = Vec::new();
        quota::append(
            &mut exhibits,
            &payload,
            &accounts,
            &ctx,
            (&zone, intl::STYLES[0]),
        )
        .expect("quota");
        finish(exhibits, None).expect("unique IDs")
    };
    let id = format!("focus-{}-0", key("one"));
    let before = frame(now, 76);
    let after = frame(now + 60_000, 81);
    let a = items(&before, &id);
    let b = items(&after, &id);
    assert_eq!(&a[..3], &b[..3]);
    assert_eq!(a[3]["at"], now);
    assert_eq!(b[3]["at"], now);
    assert!(word(&b[3]["id"]).ends_with(&now.to_string()));
    assert_ne!(a[3]["id"], b[3]["id"]);
    assert_eq!(a[3]["id"], b[4]["id"]);
    assert_eq!(b[4]["at"], now + 60_000);
    assert_eq!(b[4]["value"], 81.0);
    assert_eq!(a.len() - 4, 3);
    assert_eq!(b.len() - 5, 2);
    assert_eq!(a[6]["state"], "projected");
    assert_eq!(a[6]["id"], b[6]["id"]);
    assert_ne!(a[6]["at"], b[6]["at"]);
    assert_eq!(b[6]["value"], 100.0);
}

#[test]
fn quota_details_preserve_availability_without_the_numeric_extension() {
    let page = PageState {
        range: "24h".into(),
        ..Default::default()
    };
    for (status, window, valid, cached) in [
        ("ok", "ok", true, false),
        ("cached", "ok", true, true),
        ("ok", "cached", true, true),
        ("unavailable", "ok", true, true),
        ("error", "ok", true, true),
        ("error", "cached", true, true),
        ("ok", "unavailable", false, false),
        ("error", "unavailable", false, false),
        ("needs_sign_in", "cached", false, false),
        ("no_quota", "ok", false, false),
    ] {
        let payload = json!({"accounts":[{"id":"one", "provider":"claude","status":status,
            "windows":[{"key":"seven_day","windowMinutes":10080,"usedPercent":75,"status":window}]}]});
        let (_, frame, quota) = all_views(&payload, &page);
        let row = &quota["groups"][0]["rows"][0];
        let meter = &items(&frame, "quota")[0];
        assert_eq!(row["hasValue"], valid);
        assert_eq!(row["cached"] == true, cached);
        assert_eq!(meter["value"].is_number(), valid);
        assert_eq!(meter["state"] == "cached", cached);
        assert_eq!(row["valueText"], if valid { "75" } else { "" });
    }
}

#[test]
fn focus_stops_use_each_accounts_current_status_even_in_comparisons() {
    let row = |name: &str, status: &str, used: i64| {
        json!({
            "id":name, "provider":"claude", "status":status, "label":name,
            "windows":[{"key":"seven_day","windowMinutes":10080,"usedPercent":used,
                "resetAt":"2026-12-02T00:00:00Z"}]
        })
    };
    let payload = json!({"accounts":[row("one","needs_sign_in",75),row("two","cached",40)]});
    let open = HashSet::from(["one".to_owned(), "two".to_owned()]);
    for compare in [HashSet::new(), HashSet::from(["one".to_owned()])] {
        let (_, _, q) = views_open(&payload, &PageState::default(), &open, &compare);
        let charts = q["focus"].as_array().expect("charts");
        assert_eq!(charts.len(), 2);
        for chart in charts {
            let stops = chart["stops"].as_array().expect("stops");
            assert!(!stops.is_empty());
            let observed = stops.iter().find(|s| s["proj"] == false).expect("observed");
            let rows = observed["rows"].as_array().expect("rows");
            let first = chart["id"] == "one";
            let peer = first && !compare.is_empty();
            assert_eq!(rows.len(), if peer { 2 } else { 1 });
            assert_eq!(rows.iter().any(|r| r["value"] == "no reading"), first);
            assert_eq!(
                rows.iter()
                    .any(|r| r["value"] == "40%" && r["cached"] == true),
                !first || peer
            );
            assert!(!stops.iter().any(|s| {
                s["rows"]
                    .as_array()
                    .expect("rows")
                    .iter()
                    .any(|r| r["value"] == "75%")
            }));
            if first && !peer {
                assert_eq!(observed["dotY"], -1.0);
                assert!(chart["dots"].as_array().expect("dots").is_empty());
            }
        }
    }
}

#[test]
fn a_failed_refresh_keeps_its_last_reading_in_the_history_chart_and_the_scene() {
    let open = HashSet::from(["one".to_owned()]);
    for (status, window, shown) in [
        ("error", "ok", true),
        ("unavailable", "ok", true),
        ("error", "error", false),
        ("needs_sign_in", "ok", false),
    ] {
        let payload = json!({"accounts":[{
            "id":"one", "provider":"claude", "status":status, "sampledAt":"2026-11-29T20:00:00Z",
            "windows":[{"key":"seven_day","windowMinutes":10080,"usedPercent":75,"status":window,
                "resetAt":"2026-12-02T00:00:00Z"}]
        }]});
        let (_, frame, quota) = views_open(&payload, &PageState::default(), &open, &HashSet::new());
        let stops = quota["focus"][0]["stops"].as_array().expect("stops");
        let stop = stops.iter().find(|s| s["proj"] == false).expect("observed");
        let reading = &stop["rows"][0];
        let now = items(&frame, &format!("focus-{}-0", key("one")))
            .iter()
            .find(|i| word(&i["id"]).ends_with("current"))
            .expect("the current stop");
        let meter = &items(&frame, "quota")[0];
        assert_eq!(reading["value"], if shown { "75%" } else { "no reading" });
        assert_eq!(reading["cached"] == true, shown);
        for item in [now, meter] {
            assert_eq!(
                item["value"].as_f64(),
                shown.then_some(75.0),
                "{status}/{window}"
            );
            assert_eq!(item["state"], if shown { "cached" } else { "unavailable" });
        }
        assert!(
            !shown || word(&meter["note"]).starts_with("Sampled "),
            "{meter}"
        );
    }
}

#[test]
fn quota_distinguishes_cached_over_limit_hidden_and_unavailable() {
    let mut payload = usage();
    let mut account = json!({"id":"one", "provider":"claude", "status":"cached",
        "windows":[{"key":"seven_day","windowMinutes":10080,"usedPercent":51.25}]});
    let mut list = vec![account.clone()];
    account["id"] = json!("two");
    account["windows"][0]["sampledAt"] = json!("2026-11-29T23:40:00Z");
    account["windows"][0]["usedPercent"] = json!(127.5);
    list.push(account.clone());
    account["id"] = json!("three");
    account["status"] = json!("needs_sign_in");
    list.push(account.clone());
    account["id"] = json!("four");
    account["hidden"] = json!(true);
    list.push(account);
    payload["accounts"] = json!(list);
    let frame = block(
        &payload,
        &PageState {
            range: "24h".into(),
            ..Default::default()
        },
    );
    let quota = items(&frame, "quota");
    assert_eq!(quota.len(), 3);
    assert_eq!(quota[0]["state"], "cached");
    assert_eq!(quota[1]["state"], "over");
    assert_eq!(quota[1]["cached"], true);
    assert!(word(&quota[1]["note"]).starts_with("Sampled "));
    assert_eq!(quota[1]["text"], "127.5%");
    assert_eq!(exhibit(&frame, "quota")["max"], 127.5);
    assert!(quota[2]["value"].is_null());
}

#[test]
fn oversized_or_ambiguous_extensions_fail_independently() {
    let mut chart = Exhibit::new("test", "Limit", "columns", "tokens");
    let long = "🌙".repeat(400);
    assert!(bounded(&long).encode_utf16().count() <= 256);
    for i in 0..MAX_ITEMS {
        chart
            .push(Item::new(&i.to_string(), &long, Some(0.0), "0", "measured").note(&long))
            .expect("in bounds");
    }
    assert!(
        chart
            .push(Item::new(
                "extra",
                "Overflow",
                None,
                "No reading",
                "unavailable"
            ))
            .is_none()
    );
    assert!(finish(vec![chart], None).is_none());
    let mut duplicate = Exhibit::new("test", "Duplicate", "columns", "tokens");
    for _ in 0..2 {
        duplicate
            .push(Item::new("one", "One", Some(1.0), "1", "measured"))
            .expect("row");
    }
    assert!(finish(vec![duplicate], None).is_none());
}

#[test]
fn eight_hundred_weeks_fit_without_sampling_or_losing_lanes() {
    let now = aac_num::ecma::parse_instant("2026-11-30T00:00:00Z").expect("clock");
    let mut payload = usage();
    payload["range"] =
        json!({"from": aac_num::ecma::to_iso_string(now - 800 * 7 * D), "preset":"all"});
    payload["activity"]["resolution"] = json!("day");
    let page = PageState {
        range: "all".into(),
        split: true,
        cache: true,
        ..Default::default()
    };
    let frame = block(&payload, &page);
    assert_eq!(items(&frame, "trend").len(), 3200);
    assert_eq!(items(&frame, "trend-cost").len(), 800);
    assert_eq!(items(&frame, "daily").len(), 1600);
    assert!(crate::js_json::write(&frame).len() <= MAX_BYTES);
}
