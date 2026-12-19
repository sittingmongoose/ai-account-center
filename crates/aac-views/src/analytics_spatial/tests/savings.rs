use super::*;
use crate::analytics_activity::{LiveState, Pricing, store_activity_answer};
use aac_num::ecma::{parse_instant, to_iso_string};

fn instant(s: &str) -> i64 {
    parse_instant(s).expect("fixture instant")
}

fn fixed(now: i64, minutes: i64) -> Zone {
    Zone::proven(now - 1000 * D, now + 100 * D, &[[now - 1000 * D, minutes]]).expect("fixture zone")
}

fn selection(from: i64) -> PageState {
    PageState {
        range: "custom".into(),
        from: Some(from),
        to: Some(from + D),
        prov: "claude".into(),
        ..Default::default()
    }
}

struct Read {
    t: i64,
    model: String,
    delta: Option<i64>,
    tool: usize,
    quality: i64,
}

fn read(t: i64, model: &str, delta: i64) -> Read {
    Read {
        t,
        model: model.into(),
        delta: Some(delta),
        tool: 0,
        quality: 0,
    }
}

fn projected(now: i64, tz: &str, zone: &Zone, reads: &[Read]) -> Value {
    let mut prices = json!({});
    let mut rows = Vec::new();
    let mut models = Vec::new();
    for (i, r) in reads.iter().enumerate() {
        models.push(&r.model);
        let price = r.delta.unwrap_or(0) + 1;
        prices[format!("{}\0", r.model)] = json!({
            "source": if r.delta.is_some() { "static" } else { "fallback" },
            "inputPerMillion":price, "outputPerMillion":12,
            "cacheCreationPerMillion":11, "cacheReadPerMillion":1
        });
        rows.push(json!([
            r.t,
            0,
            r.tool,
            null,
            i,
            0,
            0,
            0,
            100_000,
            null,
            price * 100_000_000,
            0,
            1,
            r.quality
        ]));
    }
    let range = json!({
        "tools":["claude","codex"], "routes":[], "models":models, "rows":rows,
        "sessions":{"sample":[],"signatures":[],"total":0,"truncated":false}, "quality":[]
    });
    let from = now - 7 * D;
    let live = LiveState {
        tz: tz.into(),
        sources: json!([]),
        refreshing: false,
        refreshing_remote: json!([]),
    };
    let answer = store_activity_answer(
        range,
        &json!({"computers":[], "sources":[]}),
        json!({"provider":"all","account":"all"})
            .as_object()
            .expect("query"),
        from as f64,
        now as f64,
        &live,
        Some(zone),
        &Pricing::decode(Some(&prices)).expect("pricing"),
        Some(now as f64),
    )
    .expect("activity");
    json!({"range":{"from":to_iso_string(from),"preset":"7d","tz":tz}, "activity":answer.activity})
}

fn legacy(payload: &Value) -> Value {
    let mut older = payload.clone();
    for row in older["activity"]["byHour"].as_array_mut().expect("hours") {
        let summary = row
            .as_object_mut()
            .expect("hour")
            .remove("cacheSavings")
            .expect("priced hour");
        assert_eq!(summary.as_array().expect("compact summary").len(), 2);
        assert!(summary[0].is_number() && summary[1].is_number());
    }
    older
}

fn check(
    payload: &Value,
    page: &PageState,
    now: i64,
    label: &str,
    zone: &Zone,
    usd: Option<f64>,
    partial: bool,
) {
    let empty = HashSet::new();
    let (view, frame, _) = views_at(payload, page, &empty, &empty, now, label, zone);
    let cache = &view["cache"];
    let item = &items(&frame, "cache-cost")[1];
    let text = usd.map_or_else(|| "Unavailable".to_owned(), |n| format!("${n:.2}"));
    assert_eq!(cache["hasSave"], usd.is_some());
    assert_eq!(cache["savePartial"], partial);
    assert_eq!(cache["saveText"], text);
    assert_eq!(cache["save"], usd.unwrap_or_default());
    assert_eq!(item["value"].as_f64(), usd);
    assert_eq!(item["text"], text);
    if partial {
        assert_eq!(item["state"], "partial");
    }
}

#[test]
fn partial_kolkata_day_prices_only_the_overlapping_utc_hour() {
    let start = instant("2026-11-28T18:30:00Z");
    let now = start + 2 * D;
    let zone = fixed(now, 330);
    let hour = start - H / 2;
    let page = selection(start);
    let mut reads = [
        read(hour - H, "a", 10),
        read(hour, "a", 10),
        read(hour + D + H, "b", 0),
    ];
    let payload = projected(now, "Asia/Kolkata", &zone, &reads);
    for p in [&payload, &legacy(&payload)] {
        check(p, &page, now, "IST", &zone, Some(1.0), false);
    }
    reads[0] = read(hour - H, "outside", 40);
    let mixed = projected(now, "Asia/Kolkata", &zone, &reads);
    check(&mixed, &page, now, "IST", &zone, Some(1.0), false);
    check(&legacy(&mixed), &page, now, "IST", &zone, None, false);
}

#[test]
fn folding_the_thirteenth_model_preserves_its_own_savings() {
    let start = instant("2026-11-29T00:00:00Z");
    let now = start + D;
    let zone = fixed(now, 0);
    let mut reads: Vec<_> = (0..12)
        .map(|i| read(start - H, &format!("expensive-{i}"), 20))
        .collect();
    reads.push(read(start + H, "thirteenth", 10));
    let payload = projected(now, "UTC", &zone, &reads);
    assert_eq!(
        payload["activity"]["byDayModel"][12]["model"],
        "Other models"
    );
    for p in [&payload, &legacy(&payload)] {
        check(p, &selection(start), now, "UTC", &zone, Some(1.0), false);
    }
}

#[test]
fn casey_rollback_and_tokyo_swap_dates_with_equal_counts() {
    let start = instant("2010-03-04T15:00:00Z");
    let now = start + D;
    let first = now - 1000 * D;
    let casey = Zone::proven(first, now + 100 * D, &[[first, 660], [start, 480]]).expect("Casey");
    let tokyo = fixed(now, 540);
    let payload = projected(
        now,
        "Antarctica/Casey",
        &casey,
        &[read(start - H, "a", 10), read(start, "b", 0)],
    );
    assert_eq!(payload["activity"]["byDayModel"][0]["model"], "b");
    let page = selection(start);
    let mut older = legacy(&payload);
    for p in [&payload, &older] {
        check(p, &page, now, "JST", &tokyo, Some(0.0), false);
    }
    for bad in [Value::Null, json!("Unknown/Zone")] {
        older["activity"]["timezone"] = bad;
        check(&older, &page, now, "JST", &tokyo, None, false);
    }
}

#[test]
fn new_york_activity_with_an_est_label_keeps_provider_and_price_coverage() {
    let start = instant("2026-11-29T05:00:00Z");
    let now = start + D;
    let zone = fixed(now, -300);
    let mut page = selection(start);
    let reads = [
        read(start - H, "outside", 50),
        read(start, "listed", 10),
        Read {
            delta: None,
            ..read(start, "fallback", 0)
        },
        Read {
            quality: 1,
            ..read(start, "flagged", 90)
        },
        Read {
            tool: 1,
            ..read(start, "other-provider", 20)
        },
    ];
    let payload = projected(now, "America/New_York", &zone, &reads);
    for p in [&payload, &legacy(&payload)] {
        page.prov = "claude".into();
        check(p, &page, now, "EST", &zone, Some(1.0), true);
        page.prov = "codex".into();
        check(p, &page, now, "EST", &zone, Some(2.0), false);
        page.prov = "all".into();
        check(p, &page, now, "EST", &zone, Some(3.0), true);
    }
}

#[test]
fn invalid_summaries_never_price_ambiguous_hours_or_override_valid_neighbors() {
    let start = instant("2026-11-29T12:00:00Z");
    let now = start + D;
    let zone = fixed(now, 0);
    let page = selection(start);
    let mut payload = projected(
        now,
        "UTC",
        &zone,
        &[
            read(start - H, "before", 20),
            read(start, "first", 10),
            read(start + H, "second", 30),
        ],
    );
    for bad in [
        Value::Null,
        json!([100_001, 99]),
        json!([0, 99]),
        json!([-1, 99]),
        json!([1.5, 99]),
        json!([1, -1]),
        json!([1, "99"]),
        json!([1, 99, 0]),
    ] {
        payload["activity"]["byHour"][1]["cacheSavings"] = bad;
        check(&payload, &page, now, "UTC", &zone, Some(3.0), true);
    }
}

#[test]
fn an_exact_hour_and_a_reconciled_legacy_day_combine_without_overlap() {
    let start = instant("2026-11-29T12:00:00Z");
    let now = start + D;
    let zone = fixed(now, 0);
    let page = selection(start);
    let mut payload = projected(
        now,
        "UTC",
        &zone,
        &[
            read(start - H, "before", 20),
            read(start, "first", 10),
            read(start + 13 * H, "second", 30),
        ],
    );
    payload["activity"]["byHour"][2]["cacheSavings"] = Value::Null;
    check(&payload, &page, now, "UTC", &zone, Some(4.0), false);
}

#[test]
fn a_full_selection_combines_exact_and_legacy_days_with_different_coverage() {
    let start = instant("2026-11-29T12:00:00Z");
    let now = start + D;
    let zone = fixed(now, 0);
    let mut payload = projected(
        now,
        "UTC",
        &zone,
        &[read(start, "first", 10), read(start + 13 * H, "second", 30)],
    );
    let activity = &mut payload["activity"];
    activity["byHour"][1]["cacheSavings"] = Value::Null;
    for model in activity["models"].as_array_mut().expect("models") {
        if model["model"] == "first" {
            model["rates"] = Value::Null;
        }
    }
    check(
        &payload,
        &selection(start),
        now,
        "UTC",
        &zone,
        Some(4.0),
        false,
    );
}

#[test]
fn free_priced_reads_retain_their_savings_when_spending_is_unlogged() {
    let start = instant("2026-11-29T00:00:00Z");
    let now = start + D;
    let zone = fixed(now, 0);
    let mut unknown = read(start, "fallback", 0);
    unknown.delta = None;
    let mut payload = projected(now, "UTC", &zone, &[read(start, "free", 10), unknown]);
    let hour = &mut payload["activity"]["byHour"][0];
    hour["estimatedCostUsd"] = json!(0.1);
    hour["fallbackCostUsd"] = json!(0.1);
    hour["cacheSavings"] = json!([100_000, 1]);
    check(
        &payload,
        &selection(start),
        now,
        "UTC",
        &zone,
        Some(1.0),
        true,
    );
    let empty = HashSet::new();
    let (v, _, _) = views_at(
        &payload,
        &selection(start),
        &empty,
        &empty,
        now,
        "UTC",
        &zone,
    );
    assert_eq!(v["cache"]["hasCcost"], false);
}

#[test]
fn the_model_publication_limit_does_not_limit_priced_hours() {
    let start = instant("2026-11-29T00:00:00Z");
    let now = start + D;
    let zone = fixed(now, 0);
    let mut reads: Vec<_> = (0..500)
        .map(|i| read(start - H, &format!("published-{i}"), 20))
        .collect();
    reads.push(read(start, "not-published", 10));
    let payload = projected(now, "UTC", &zone, &reads);
    let models = payload["activity"]["models"]
        .as_array()
        .expect("published models");
    assert_eq!(models.len(), 500);
    assert!(models.iter().all(|m| m["model"] != "not-published"));
    assert_eq!(
        payload["activity"]["byHour"][1]["cacheSavings"],
        json!([100_000, 1])
    );
    check(
        &payload,
        &selection(start),
        now,
        "UTC",
        &zone,
        Some(1.0),
        false,
    );
}
