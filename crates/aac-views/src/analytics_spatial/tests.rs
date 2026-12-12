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
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/spec/views/analytics/cases.json");
    let record: Value =
        serde_json::from_slice(&std::fs::read(file).expect("record")).expect("JSON");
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
    let now = aac_num::ecma::parse_instant("2026-11-30T00:00:00Z").expect("clock");
    let zone = Zone::proven(now - 6000 * D, now + 100 * D, &[[now - 6000 * D, 0]]).expect("zone");
    let style = intl::STYLES[0];
    let (view, _, data) =
        usage_view_with_data(payload, page, now, "UTC", &zone, style, &Sizes::default())
            .expect("usage");
    let empty = HashSet::new();
    let ctx = Ctx {
        now,
        dashboard: None,
        hidden: None,
        open: &empty,
        collapsed: &empty,
        compare: &empty,
        focus_width: None,
        focus_height: None,
    };
    let accounts = accounts(payload, None, None, now).expect("accounts");
    spatial(&view, payload, &data, page, &accounts, &ctx, (&zone, style)).expect("spatial")
}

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
