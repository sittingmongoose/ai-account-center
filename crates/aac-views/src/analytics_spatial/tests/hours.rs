use super::*;

fn clock() -> i64 {
    aac_num::ecma::parse_instant("2026-11-30T00:00:00Z").expect("clock")
}

fn instant(s: &str) -> i64 {
    aac_num::ecma::parse_instant(s).expect("fixture instant")
}

fn shifted(rows: &[(i64, i64)]) -> Zone {
    let from = clock() - 6000 * D;
    let mut offsets = vec![[from, rows[0].1]];
    offsets.extend(rows[1..].iter().map(|(at, minutes)| [*at, *minutes]));
    Zone::proven(from, clock() + 100 * D, &offsets).expect("fixture zone")
}

fn fixed(minutes: i64) -> Zone {
    shifted(&[(0, minutes)])
}

fn day() -> PageState {
    PageState {
        range: "24h".into(),
        ..Default::default()
    }
}

fn hours_in(payload: &Value, page: &PageState, zone: &Zone) -> (Value, Value) {
    let empty = HashSet::new();
    let (view, frame, _) = views_at(payload, page, &empty, &empty, clock(), "Fixture", zone);
    (view, frame)
}

fn cell(frame: &Value, row: usize, col: usize) -> &Value {
    &items(frame, "heat")[row * 24 + col]
}

fn tip(view: &Value, row: usize, col: usize) -> &str {
    word(&view["heat"]["cells"][row * 24 + col]["tip"])
}

#[test]
fn half_and_quarter_hour_zones_name_the_hours_the_rows_cover() {
    let payload = usage();
    let (view, frame) = hours_in(&payload, &day(), &fixed(330));
    let first = cell(&frame, 0, 1);
    assert_eq!(first["label"], "Mon 1:30 AM to 2:30 AM");
    assert_eq!(first["spans"], json!([[90, 150]]));
    assert!(first["value"].as_f64().is_some());
    assert!(tip(&view, 0, 1).starts_with("Mon 1:30 AM to 2:30 AM · "));
    assert_eq!(view["heat"]["hours"][0], "12:30 AM");
    assert_eq!(view["heat"]["hours"][3], "3:30 AM");
    assert!(word(&view["heat"]["sub"]).contains(" per hour starting at :30, local time · "));
    let unread = cell(&frame, 0, 2);
    assert_eq!(unread["label"], "Mon 2:30 AM to 3:30 AM");
    assert_eq!(unread["text"], "Not read");
    assert_eq!(
        tip(&view, 0, 2),
        "Mon 2:30 AM to 3:30 AM · not read: no logs cover this time"
    );
    assert_eq!(view["heat"]["cells"][2]["state"], 0);
    assert_eq!(cell(&frame, 3, 17)["label"], "Thu 5:30 PM to 6:30 PM");

    let (view, frame) = hours_in(&payload, &day(), &fixed(345));
    assert_eq!(cell(&frame, 0, 1)["label"], "Mon 1:45 AM to 2:45 AM");
    assert_eq!(cell(&frame, 0, 1)["spans"], json!([[105, 165]]));
    assert_eq!(view["heat"]["hours"][0], "12:45 AM");
    assert_eq!(cell(&frame, 3, 17)["label"], "Thu 5:45 PM to 6:45 PM");

    let (view, frame) = hours_in(&payload, &day(), &fixed(0));
    let standard = cell(&frame, 6, 20);
    assert_eq!(standard["label"], "Sun 8 PM");
    assert!(standard.get("spans").is_none());
    assert!(
        items(&frame, "heat")
            .iter()
            .all(|i| i.get("spans").is_none())
    );
    assert_eq!(view["heat"]["hours"][0], "12 AM");
    assert!(word(&view["heat"]["sub"]).contains(" per hour, local time · "));
    assert!(tip(&view, 6, 20).starts_with("Sun 8 PM · "));
    assert_eq!(
        tip(&view, 6, 21),
        "Sun 9 PM · not read: no logs cover this time"
    );
}

#[test]
fn an_hour_that_crosses_local_midnight_names_both_days() {
    let mut payload = usage();
    payload["range"]["from"] = json!("2026-11-29T18:00:00Z");
    let mut early = payload["activity"]["byHour"][0].clone();
    early["hour"] = json!("2026-11-29T18:00:00Z");
    payload["activity"]["byHour"]
        .as_array_mut()
        .expect("hours")
        .push(early);
    let (view, frame) = hours_in(&payload, &day(), &fixed(330));
    let late = cell(&frame, 6, 23);
    assert_eq!(late["label"], "Sun 11:30 PM to Mon 12:30 AM");
    assert_eq!(late["spans"], json!([[1410, 1470]]));
    assert!(late["value"].as_f64().is_some_and(|v| v > 0.0));
    assert!(tip(&view, 6, 23).starts_with("Sun 11:30 PM to Mon 12:30 AM · "));
}

#[test]
fn a_changing_offset_keeps_both_starts_in_one_hour_honestly() {
    let payload = usage();
    let zone = shifted(&[(0, 360), (instant("2026-11-29T21:00:00Z"), 330)]);
    let (view, frame) = hours_in(&payload, &day(), &zone);
    let mixed = cell(&frame, 0, 2);
    assert_eq!(mixed["label"], "Mon 2 AM to 3 AM and 2:30 AM to 3:30 AM");
    assert_eq!(mixed["spans"], json!([[120, 180], [150, 210]]));
    assert!(mixed["value"].as_f64().is_some_and(|v| v > 0.0));
    assert_eq!(mixed["state"], "partial");
    assert!(tip(&view, 0, 2).contains(" · 2 hours in range"));
    assert_eq!(cell(&frame, 0, 3)["label"], "Mon 3:30 AM to 4:30 AM");
    assert_eq!(view["heat"]["hours"][0], "12 AM\n12:30 AM");
    assert_eq!(view["heat"]["hours"][3], "3:30 AM");
    let zone = shifted(&[(0, 360), (instant("2026-11-29T22:00:00Z"), 330)]);
    let (changed, _) = hours_in(&payload, &day(), &zone);
    assert_eq!(changed["heat"]["hours"][3], "3 AM\n3:30 AM");
    assert!(word(&view["heat"]["sub"]).contains(" per hour starting at :00 or :30, local time · "));
}

fn codex_gap(hosts: Value) -> Value {
    let row = |p: &str, hour: &str, cost: f64| {
        json!({"provider":p, "hour":hour, "inputTokens":10, "outputTokens":4,
            "cacheCreationTokens":0, "cacheReadTokens":0, "estimatedCostUsd":cost, "fallbackCostUsd":0.0})
    };
    let codex = row("codex", "2026-11-29T20:00:00Z", 1.0);
    let claude = row("claude", "2026-11-29T21:00:00Z", 2.0);
    let mut model = codex.clone();
    model["model"] = json!("test");
    json!({
        "range":{"from":"2026-11-29T20:00:00Z", "preset":"24h"},
        "activity": {"totals":codex, "byHour":[codex, claude], "models":[model],
            "status":"ok", "fetchedAt":"2026-11-30T00:00:00Z",
            "providers":[{"provider":"codex", "label":"Codex", "tools":["codex"]},
                {"provider":"claude", "label":"Claude", "tools":["claude"]}],
            "history":{"computers":hosts}
        }
    })
}

fn host(name: &str, codex_until: Option<&str>) -> Value {
    let mut host = json!({"host":name, "oldestAt":"2026-11-29T18:00:00Z", "gaps":[]});
    if let Some(until) = codex_until {
        host["toolGaps"] = json!([{"tool":"codex", "gaps":[["2026-11-29T21:00:00Z", until]]}]);
    }
    host
}

fn picked(prov: &str) -> PageState {
    PageState {
        range: "24h".into(),
        prov: prov.into(),
        ..Default::default()
    }
}

#[test]
fn a_selected_provider_unread_for_a_whole_hour_on_the_only_computer_is_not_read() {
    let payload = codex_gap(json!([host("solo", Some("2026-11-29T22:00:00Z"))]));
    let (view, frame) = hours_in(&payload, &picked("codex"), &fixed(0));
    let unread = cell(&frame, 6, 21);
    assert_eq!(unread["text"], "Not read");
    assert!(unread["value"].is_null());
    assert_eq!(unread["state"], "unavailable");
    assert_eq!(unread["note"], "No logs cover this time");
    assert_eq!(
        tip(&view, 6, 21),
        "Sun 9 PM · not read: no logs cover this time"
    );
    assert_eq!(view["heat"]["cells"][6 * 24 + 21]["state"], 0);
    assert_eq!(cell(&frame, 6, 20)["value"], 1.0);
    let zero = cell(&frame, 6, 22);
    assert_eq!(zero["value"], 0.0);
    assert_eq!(zero["text"], "$0.00");
    assert_eq!(zero["state"], "measured");
    assert_eq!(tip(&view, 6, 22), "Sun 10 PM · nothing logged");

    for prov in ["claude", "all"] {
        let (view, frame) = hours_in(&payload, &picked(prov), &fixed(0));
        let read = cell(&frame, 6, 21);
        assert_eq!(read["value"], 2.0, "{prov}");
        assert_eq!(read["state"], "partial", "{prov}");
        assert!(tip(&view, 6, 21).starts_with("Sun 9 PM · $2.00"), "{prov}");
    }
}

#[test]
fn a_selected_provider_gap_stays_a_measured_partial_zero_when_anything_was_read() {
    for hosts in [
        json!([host("solo", Some("2026-11-29T21:30:00Z"))]),
        json!([
            host("first", Some("2026-11-29T22:00:00Z")),
            host("second", None)
        ]),
    ] {
        let payload = codex_gap(hosts);
        let (view, frame) = hours_in(&payload, &picked("codex"), &fixed(0));
        let partial = cell(&frame, 6, 21);
        assert_eq!(partial["value"], 0.0);
        assert_eq!(partial["text"], "$0.00");
        assert_eq!(partial["state"], "partial");
        assert_eq!(tip(&view, 6, 21), "Sun 9 PM · nothing logged");
    }
}

fn at_col(rows: &[Value], col: usize) -> &Value {
    rows.iter()
        .find(|item| item["col"] == col)
        .expect("daily column")
}

#[test]
fn a_selected_provider_unread_for_a_whole_bucket_is_not_read_in_the_trend_and_daily_bars() {
    let payload = codex_gap(json!([host("solo", Some("2026-11-29T22:00:00Z"))]));
    let (view, frame) = hours_in(&payload, &picked("codex"), &fixed(0));
    let trend = items(&frame, "trend");
    assert_eq!(trend.len(), 4);
    assert_eq!(trend[0]["value"], 14.0);
    assert!(trend[1]["value"].is_null());
    assert_eq!(trend[1]["text"], "Not read");
    assert_eq!(trend[1]["note"], "No logs cover this time");
    assert_eq!(trend[2]["value"], 0.0);
    assert_eq!(trend[2]["state"], "measured");
    let cost = items(&frame, "trend-cost");
    assert_eq!(cost[0]["value"], 1.0);
    assert!(cost[1]["value"].is_null());
    assert_eq!(cost[1]["text"], "Not read");
    assert_eq!(cost[2]["value"], 0.0);
    assert_eq!(cost[2]["text"], "$0.00");
    assert_eq!(cost[2]["state"], "measured");
    let daily = items(&frame, "daily");
    let unread = at_col(daily, 1);
    assert!(unread["value"].is_null());
    assert_eq!(unread["text"], "Not read");
    assert!(unread.get("stackTotal").is_none());
    let zero = at_col(daily, 2);
    assert_eq!(zero["value"], 0.0);
    assert_eq!(zero["text"], "$0.00");
    let bucket = &view["trend"]["buckets"][1];
    assert_eq!(bucket["gap"], true);
    assert_eq!(bucket["cost"], "Not read");
    assert_eq!(bucket["all"], "Not read");
    assert_eq!(
        bucket["foot"],
        "Not read: no computer's logs cover this time"
    );
    assert_eq!(view["trend"]["buckets"][2]["gap"], false);
    assert_eq!(view["trend"]["buckets"][2]["cost"], "$0.00");
    let bar = &view["daily"]["bars"][1];
    assert_eq!(bar["gap"], true);
    assert_eq!(bar["total"], "Not read");
    assert_eq!(view["daily"]["bars"][2]["gap"], false);

    for prov in ["claude", "all"] {
        let (view, frame) = hours_in(&payload, &picked(prov), &fixed(0));
        let read = &items(&frame, "trend-cost")[1];
        assert_eq!(read["value"], 2.0, "{prov}");
        assert_eq!(read["state"], "partial", "{prov}");
        assert_eq!(at_col(items(&frame, "daily"), 1)["value"], 2.0, "{prov}");
        assert_eq!(view["trend"]["buckets"][1]["gap"], false, "{prov}");
        assert_eq!(view["daily"]["bars"][1]["gap"], false, "{prov}");
        let bucket = &view["trend"]["buckets"][1];
        let coverage = if prov == "all" {
            assert_eq!(bucket["foot"], "Claude $2.00 · Codex $0.00");
            &bucket["foot2"]
        } else {
            &bucket["foot"]
        };
        assert_eq!(coverage, "Not fully read: solo (Codex)", "{prov}");
    }
}

#[test]
fn a_selected_provider_gap_is_a_partial_zero_in_the_trend_and_daily_bars_when_any_was_read() {
    for hosts in [
        json!([host("solo", Some("2026-11-29T21:30:00Z"))]),
        json!([
            host("first", Some("2026-11-29T22:00:00Z")),
            host("second", None)
        ]),
    ] {
        let payload = codex_gap(hosts);
        let (view, frame) = hours_in(&payload, &picked("codex"), &fixed(0));
        let trend = &items(&frame, "trend")[1];
        assert_eq!(trend["value"], 0.0);
        assert_eq!(trend["state"], "partial");
        let cost = &items(&frame, "trend-cost")[1];
        assert_eq!(cost["value"], 0.0);
        assert_eq!(cost["text"], "$0.00");
        assert_eq!(cost["state"], "partial");
        let daily = at_col(items(&frame, "daily"), 1);
        assert_eq!(daily["value"], 0.0);
        assert_eq!(daily["state"], "partial");
        assert_eq!(view["trend"]["buckets"][1]["gap"], false);
        assert_eq!(view["trend"]["buckets"][1]["cost"], "$0.00");
        assert!(word(&view["trend"]["buckets"][1]["foot"]).starts_with("Not fully read: "));
        assert_eq!(view["daily"]["bars"][1]["gap"], false);
    }
}

fn logged(now: &str, from: &str, hours: &[&str]) -> Value {
    let rows: Vec<Value> = hours
        .iter()
        .map(|hour| {
            json!({"provider":"claude", "hour":hour, "inputTokens":10, "outputTokens":4,
                "cacheCreationTokens":0, "cacheReadTokens":0, "estimatedCostUsd":1.0, "fallbackCostUsd":0.0})
        })
        .collect();
    let mut model = rows[0].clone();
    model["model"] = json!("test");
    json!({
        "range":{"from":from, "preset":"24h"},
        "activity": {"totals":rows[0], "byHour":rows, "models":[model],
            "status":"ok", "fetchedAt":now,
            "history":{"computers":[{"host":"test", "oldestAt":from, "gaps":[]}]}
        }
    })
}

fn around(now: &str, before: i64, change: &str, after: i64) -> Zone {
    let now = instant(now);
    Zone::proven(
        now - 400 * D,
        now + 100 * D,
        &[[now - 400 * D, before], [instant(change), after]],
    )
    .expect("fixture zone")
}

fn hours_around(payload: &Value, range: &str, now: &str, zone: &Zone) -> (Value, Value) {
    let page = PageState {
        range: range.into(),
        ..Default::default()
    };
    let empty = HashSet::new();
    let (view, frame, _) = views_at(
        payload,
        &page,
        &empty,
        &empty,
        instant(now),
        "Fixture",
        zone,
    );
    (view, frame)
}

#[test]
fn an_hour_across_a_forward_clock_change_names_its_real_local_end() {
    let now = "2026-10-04T00:00:00Z";
    let zone = around(now, 570, "2026-10-03T16:30:00Z", 630);
    let payload = logged(now, "2026-10-03T00:00:00Z", &["2026-10-03T16:00:00Z"]);
    let (view, frame) = hours_around(&payload, "24h", now, &zone);
    let jump = cell(&frame, 6, 1);
    assert_eq!(
        jump["label"],
        "Sun 1:30 AM to 3:30 AM (clocks went forward 1 hour)"
    );
    assert_eq!(jump["spans"], json!([[90, 210]]));
    assert_eq!(jump["value"], 1.0);
    assert!(
        tip(&view, 6, 1).starts_with("Sun 1:30 AM to 3:30 AM (clocks went forward 1 hour) · $1.00")
    );
    let after = cell(&frame, 6, 3);
    assert_eq!(after["label"], "Sun 3:30 AM to 4:30 AM");
    assert_eq!(after["spans"], json!([[210, 270]]));
    assert_eq!(cell(&frame, 6, 0)["spans"], json!([[30, 90]]));
    assert_eq!(view["heat"]["hours"][0], "12:30 AM");

    let zone = around(now, 630, "2026-10-03T15:30:00Z", 660);
    let payload = logged(now, "2026-10-03T00:00:00Z", &["2026-10-03T15:00:00Z"]);
    let (_, frame) = hours_around(&payload, "24h", now, &zone);
    let half = cell(&frame, 6, 1);
    assert_eq!(
        half["label"],
        "Sun 1:30 AM to 3 AM (clocks went forward 30 minutes)"
    );
    assert_eq!(half["spans"], json!([[90, 180]]));
}

#[test]
fn an_hour_across_a_backward_clock_change_says_the_clock_repeated() {
    let now = "2026-04-05T00:00:00Z";
    let zone = around(now, 630, "2026-04-04T16:30:00Z", 570);
    let payload = logged(
        now,
        "2026-04-04T00:00:00Z",
        &[
            "2026-04-04T15:00:00Z",
            "2026-04-04T16:00:00Z",
            "2026-04-04T17:00:00Z",
        ],
    );
    let (view, frame) = hours_around(&payload, "24h", now, &zone);
    let repeated = cell(&frame, 6, 2);
    assert_eq!(
        repeated["label"],
        "Sun 2:30 AM to 2:30 AM (clocks went back 1 hour) and 2:30 AM to 3:30 AM"
    );
    assert_eq!(repeated["spans"], json!([[150, 150], [150, 210]]));
    assert_eq!(repeated["value"], 2.0);
    assert!(tip(&view, 6, 2).contains(" · 2 hours in range"));
    assert_eq!(cell(&frame, 6, 1)["label"], "Sun 1:30 AM to 2:30 AM");
    assert_eq!(cell(&frame, 6, 1)["spans"], json!([[90, 150]]));
}

#[test]
fn mixed_sundays_keep_the_same_start_with_each_real_end() {
    let now = "2026-10-05T00:00:00Z";
    let zone = around(now, 570, "2026-10-03T16:30:00Z", 630);
    let mut payload = logged(
        now,
        "2026-09-05T00:00:00Z",
        &["2026-09-26T16:00:00Z", "2026-10-03T16:00:00Z"],
    );
    payload["range"]["preset"] = json!("30d");
    let (view, frame) = hours_around(&payload, "30d", now, &zone);
    let mixed = cell(&frame, 6, 1);
    assert_eq!(
        mixed["label"],
        "Sun 1:30 AM to 2:30 AM and 1:30 AM to 3:30 AM (clocks went forward 1 hour)"
    );
    assert_eq!(mixed["spans"], json!([[90, 150], [90, 210]]));
    assert_eq!(mixed["value"], 2.0);
    assert!(tip(&view, 6, 1).contains(" · 5 hours in range"));
    assert_eq!(cell(&frame, 5, 1)["spans"], json!([[90, 150]]));
    assert!(word(&view["heat"]["sub"]).contains(" per hour starting at :30, local time · "));
}

#[test]
fn whole_hour_zones_change_clocks_on_the_hour_and_keep_whole_hours() {
    let now = "2026-03-09T00:00:00Z";
    let zone = around(now, -300, "2026-03-08T07:00:00Z", -240);
    let payload = logged(now, "2026-03-08T00:00:00Z", &["2026-03-08T06:00:00Z"]);
    let (view, frame) = hours_around(&payload, "24h", now, &zone);
    let before = cell(&frame, 6, 1);
    assert_eq!(before["label"], "Sun 1 AM");
    assert!(before.get("spans").is_none());
    assert_eq!(before["value"], 1.0);
    assert!(
        items(&frame, "heat")
            .iter()
            .all(|i| i.get("spans").is_none())
    );
    assert!(word(&view["heat"]["sub"]).contains(" per hour, local time · "));

    let now = "2026-11-02T00:00:00Z";
    let zone = around(now, -240, "2026-11-01T06:00:00Z", -300);
    let payload = logged(
        now,
        "2026-11-01T00:00:00Z",
        &["2026-11-01T05:00:00Z", "2026-11-01T06:00:00Z"],
    );
    let (view, frame) = hours_around(&payload, "24h", now, &zone);
    let twice = cell(&frame, 6, 1);
    assert_eq!(twice["label"], "Sun 1 AM");
    assert!(twice.get("spans").is_none());
    assert_eq!(twice["value"], 2.0);
    assert!(tip(&view, 6, 1).contains(" · 2 hours in range"));
}
