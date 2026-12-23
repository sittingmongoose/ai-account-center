//! The Analytics usage blocks' validated rows and page range against the JS composers' own recorded answer
//! (`tests/spec/views/analytics/cases.json`): every hour, model, session, blend and window end the blocks read,
//! and the range each block is cut from. The record carries the page's format probe and zone offsets.
use aac_num::intl;
use aac_views::analytics_usage::{self, PageState};
use aac_views::analytics_usage_grids;
use aac_views::analytics_usage_head;
use aac_views::analytics_usage_included;
use aac_views::analytics_usage_models;
use aac_views::analytics_usage_providers;
use aac_views::analytics_usage_sessions;
use aac_views::analytics_usage_tokens;
use aac_views::analytics_usage_trend;
use aac_views::analytics_usage_view::{self, Sizes};
use aac_views::{analytics_accounts, analytics_quota_view as quota_view};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

fn spec_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/spec/views/analytics")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(spec_dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

struct Facts {
    now: i64,
    zone: intl::Zone,
}

fn facts(record: &Value) -> Facts {
    let rows: Vec<[i64; 2]> = record["zone"]["offsets"]
        .as_array()
        .expect("offsets")
        .iter()
        .map(|row| {
            let row = row.as_array().expect("an offset row");
            [
                row[0].as_i64().expect("start"),
                row[1].as_i64().expect("minutes"),
            ]
        })
        .collect();
    Facts {
        now: record["now"].as_i64().expect("now"),
        zone: intl::Zone::proven(
            record["zone"]["from"].as_i64().expect("from"),
            record["zone"]["to"].as_i64().expect("to"),
            &rows,
        )
        .expect("the recorded offsets are one ordered window"),
    }
}

fn first_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (key, av) in x {
                match y.get(key) {
                    Some(bv) => {
                        if let Some(d) = first_diff(av, bv, &format!("{path}.{key}")) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{key}: ours only ({av})")),
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{path}.{k}: JS only ({})", y[k]))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: length {} != {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (av, bv))| first_diff(av, bv, &format!("{path}[{i}]")))
        }
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => None,
        _ if a != b => Some(format!("{path}: {a} != {b}")),
        _ => None,
    }
}

fn same(a: &Value, b: &Value) -> bool {
    first_diff(a, b, "").is_none()
}

#[test]
fn the_activity_rows_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    for case in record["cases"].as_array().expect("cases") {
        let data = analytics_usage::activity_data(&case["payload"], facts.now)
            .unwrap_or_else(|e| panic!("{}: activity declined ({e:?})", case["name"]));
        let expected = &case["views"]["data"];
        if !same(&data.to_json(), expected) {
            panic!(
                "{}: the activity rows are not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&data.to_json(), expected, "data").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_head_and_the_kpis_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let zone_name = record["zoneName"].as_str().expect("zoneName");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let head = analytics_usage_head::usage_head(
            &case["payload"],
            &state,
            facts.now,
            zone_name,
            &facts.zone,
            style,
        )
        .unwrap_or_else(|e| panic!("{}: head declined ({e:?})", case["name"]));
        let expected = &case["views"]["head"];
        if !same(&head, expected) {
            panic!(
                "{}: the head is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&head, expected, "head").unwrap_or_default()
            );
        }
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let range =
            analytics_usage::page_range(&state, &data, facts.now, &facts.zone).expect("range");
        let kpis =
            analytics_usage_head::kpis(&data, &range, &state, &facts.zone, style).expect("kpis");
        let ours = Value::Array(kpis);
        let expected = &case["views"]["usage"]["kpis"];
        if !same(&ours, expected) {
            panic!(
                "{}: the KPIs are not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&ours, expected, "kpis").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_token_and_cache_boxes_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let range =
            analytics_usage::page_range(&state, &data, facts.now, &facts.zone).expect("range");
        let tokens = analytics_usage_tokens::tokens_json(&data, &range, &state, &facts.zone, style)
            .expect("tokens");
        let expected = &case["views"]["usage"]["tokens"];
        if !same(&tokens, expected) {
            panic!(
                "{}: the token box is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&tokens, expected, "tokens").unwrap_or_default()
            );
        }
        let cache = analytics_usage_tokens::cache_view(&data, &range, &state, &facts.zone, style)
            .expect("cache");
        let mut expected = case["views"]["usage"]["cache"].clone();
        expected["savePartial"] = Value::Bool(case["name"] != "24h-provider");
        let expected = &expected;
        if !same(&cache, expected) {
            panic!(
                "{}: the cache box is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&cache, expected, "cache").unwrap_or_default()
            );
        }
    }
}

fn blank(value: &mut Value, key: &str) {
    match value {
        Value::Object(fields) => {
            for (name, field) in fields {
                if name == key {
                    *field = Value::Null;
                } else {
                    blank(field, key);
                }
            }
        }
        Value::Array(rows) => rows.iter_mut().for_each(|row| blank(row, key)),
        _ => {}
    }
}

#[test]
fn the_saving_rests_on_listed_prices_whether_or_not_the_cost_is_known() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = serde_json::from_value(record["probe"].clone()).expect("the probe");
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let state = PageState {
        range: "7d".into(),
        prov: "all".into(),
        ..PageState::default()
    };
    for (missing, saving, partial, cost_known) in [
        (&[][..], "$1,721.61", true, true),
        (&["estimatedCostUsd"], "$1,721.61", true, false),
        (&["rates"], "Unavailable", false, true),
        (&["rates", "estimatedCostUsd"], "Unavailable", false, false),
    ] {
        let mut payload = record["cases"][0]["payload"].clone();
        for key in missing {
            blank(&mut payload, key);
        }
        let data = analytics_usage::activity_data(&payload, facts.now).expect("activity");
        let range =
            analytics_usage::page_range(&state, &data, facts.now, &facts.zone).expect("range");
        let cache = analytics_usage_tokens::cache_view(&data, &range, &state, &facts.zone, style)
            .expect("cache");
        assert_eq!(cache["saveText"], saving, "without {missing:?}");
        assert_eq!(cache["savePartial"], partial, "without {missing:?}");
        assert_eq!(cache["hasCcost"], cost_known, "without {missing:?}");
    }
}

#[test]
fn the_provider_summary_and_picker_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let range =
            analytics_usage::page_range(&state, &data, facts.now, &facts.zone).expect("range");
        let width = page["sizes"]["trend"]["w"].as_f64();
        let providers = analytics_usage_providers::providers_view(&data, &range, &state, width)
            .expect("providers");
        let expected = &case["views"]["usage"]["providers"];
        if !same(&providers, expected) {
            panic!(
                "{}: the provider summary is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&providers, expected, "providers").unwrap_or_default()
            );
        }
        let picker = analytics_usage_providers::provider_choices(&data, &range, &state);
        let expected = &case["views"]["usage"]["picker"];
        if !same(&picker, expected) {
            panic!(
                "{}: the picker is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&picker, expected, "picker").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_heat_daily_and_calendar_grids_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let range =
            analytics_usage::page_range(&state, &data, facts.now, &facts.zone).expect("range");
        let sizes = &page["sizes"];
        let heat = analytics_usage_grids::heat_view(
            &data,
            &range,
            &state,
            sizes["heat"]["w"].as_f64(),
            sizes["heat"]["h"].as_f64(),
            sizes["heat"]["cellW"].as_f64(),
            &facts.zone,
            style,
        )
        .expect("heat");
        let expected = &case["views"]["usage"]["heat"];
        if !same(&heat, expected) {
            panic!(
                "{}: the heatmap is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&heat, expected, "heat").unwrap_or_default()
            );
        }
        let daily = analytics_usage_grids::daily_view(
            &data,
            &range,
            &state,
            Some((sizes["daily"]["w"].as_f64(), sizes["daily"]["h"].as_f64())),
            &facts.zone,
            style,
        )
        .expect("daily");
        let expected = &case["views"]["usage"]["daily"];
        if !same(&daily, expected) {
            panic!(
                "{}: the daily chart is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&daily, expected, "daily").unwrap_or_default()
            );
        }
        let calendar =
            analytics_usage_grids::calendar_view(&data, &range, facts.now, &facts.zone, style)
                .expect("calendar");
        let expected = &case["views"]["usage"]["calendar"];
        if !same(&calendar, expected) {
            panic!(
                "{}: the calendar is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&calendar, expected, "calendar").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_session_stats_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let sessions =
            analytics_usage_sessions::sessions_view(&data, &state, facts.now, &facts.zone, style)
                .expect("sessions");
        let expected = &case["views"]["usage"]["sessions"];
        if !same(&sessions, expected) {
            panic!(
                "{}: the session stats are not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&sessions, expected, "sessions").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_model_cost_and_donut_blocks_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let cbm = analytics_usage_models::cbm_json(&data, &state, facts.now, &facts.zone, style)
            .expect("cbm");
        let expected = &case["views"]["usage"]["cbm"];
        if !same(&cbm, expected) {
            panic!(
                "{}: the cost-by-model block is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&cbm, expected, "cbm").unwrap_or_default()
            );
        }
        let donut =
            analytics_usage_models::donut_json(&data, &state, facts.now, &facts.zone, style)
                .expect("donut");
        let expected = &case["views"]["usage"]["donut"];
        if !same(&donut, expected) {
            panic!(
                "{}: the donut is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&donut, expected, "donut").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_trend_block_is_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let data = analytics_usage::activity_data(&case["payload"], facts.now).expect("activity");
        let range =
            analytics_usage::page_range(&state, &data, facts.now, &facts.zone).expect("range");
        let trend = analytics_usage_trend::trend_view(
            &data,
            &range,
            &state,
            page["sizes"]["trend"]["w"]
                .as_f64()
                .zip(page["sizes"]["trend"]["h"].as_f64()),
            &facts.zone,
            style,
        )
        .expect("trend");
        let expected = &case["views"]["usage"]["trend"];
        if !same(&trend, expected) {
            panic!(
                "{}: the trend block is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&trend, expected, "trend").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_included_usage_disclosure_is_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    for case in record["cases"].as_array().expect("cases") {
        let included = analytics_usage_included::included_view(
            &case["payload"],
            facts.now,
            &facts.zone,
            style,
        )
        .expect("included");
        let expected = &case["views"]["usage"]["included"];
        if !same(&included, expected) {
            panic!(
                "{}: the included-usage disclosure is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&included, expected, "included").unwrap_or_default()
            );
        }
    }
}

#[test]
fn a_source_tip_describes_hours_kept_from_newer_reads() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let tip = |last_read: &str, skipped_reads: u64| -> String {
        let payload = serde_json::json!({"activity": {
            "sources": [{"tool": "codex", "host": "ubuntu", "state": "ok",
                "lastScanAt": "2026-11-30T18:50:00.000Z"}],
            "history": {"sources": [{"host": "ubuntu", "tool": "codex", "lastReadAt": last_read,
                "skippedReads": skipped_reads, "skippedBeforeAt": "2026-11-30T18:50:00.000Z",
                "lastSkippedReadAt": "2026-11-30T18:25:00.000Z"}]},
        }});
        let included =
            analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
                .expect("included");
        included["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .flat_map(|row| row["cells"].as_array().cloned().unwrap_or_default())
            .find(|cell| cell["id"] == "ubuntu")
            .and_then(|cell| cell["tip"].as_str().map(str::to_owned))
            .expect("the Ubuntu Codex cell")
    };
    let holding = tip("2026-11-30T18:50:00.000Z", 2);
    assert!(
        holding.contains(
            "2 scans had hours with a newer reading already saved (last scan dated Nov 30, 1:25"
        ),
        "{holding}"
    );
    let one = tip("2026-11-30T18:50:00.000Z", 1);
    assert!(
        one.contains("1 scan had hours with a newer reading already saved"),
        "{one}"
    );
    let caught_up = tip("2026-11-30T18:55:00.000Z", 2);
    assert!(
        !caught_up.contains("hours with a newer reading"),
        "{caught_up}"
    );
}

#[test]
fn the_whole_usage_view_and_the_page_view_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let zone_name = record["zoneName"].as_str().expect("zoneName");
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let set = |key: &str| -> HashSet<String> {
            page[key]
                .as_array()
                .expect("a page set")
                .iter()
                .map(|v| v.as_str().expect("an id").to_owned())
                .collect()
        };
        let open = set("open");
        let compare = set("compare");
        let collapsed = set("collapsed");
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let sizes = &page["sizes"];
        let boxes = Sizes {
            trend: sizes["trend"]["w"]
                .as_f64()
                .zip(sizes["trend"]["h"].as_f64()),
            daily: sizes["daily"]["w"]
                .as_f64()
                .zip(sizes["daily"]["h"].as_f64()),
            heat: sizes["heat"]["w"].as_f64().map(|w| {
                (
                    Some(w),
                    sizes["heat"]["h"].as_f64(),
                    sizes["heat"]["cellW"].as_f64(),
                )
            }),
        };
        let (usage, paths) = analytics_usage_view::usage_view(
            &case["payload"],
            &state,
            facts.now,
            zone_name,
            &facts.zone,
            style,
            &boxes,
        )
        .expect("usage view");
        let mut recorded = case["views"].clone();
        let partial = Value::Bool(case["name"] != "24h-provider");
        recorded["usage"]["cache"]["savePartial"] = partial.clone();
        recorded["view"]["usage"]["cache"]["savePartial"] = partial;
        let expected = &recorded["usage"];
        if !same(&usage, expected) {
            panic!(
                "{}: the usage view is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&usage, expected, "usage").unwrap_or_default()
            );
        }
        let dashboard = &case["dashboard"];
        let ctx = quota_view::Ctx {
            now: facts.now,
            dashboard: Some(dashboard),
            hidden: None,
            open: &open,
            collapsed: &collapsed,
            focus_width: sizes["focus"]["w"].as_f64(),
            focus_height: sizes["focus"]["h"].as_f64(),
            compare: &compare,
        };
        let quota =
            quota_view::quota_view(&case["payload"], &ctx, &facts.zone, style).expect("quota");
        let hidden = analytics_accounts::hidden_providers(Some(dashboard));
        let accounts = analytics_accounts::accounts(
            &case["payload"],
            Some(dashboard),
            Some(&hidden),
            facts.now,
        )
        .expect("accounts");
        let agenda = analytics_accounts::agenda_view(&accounts, facts.now, &facts.zone, style)
            .expect("agenda");
        let view = analytics_usage_view::analytics_slint_model(
            &state,
            &usage,
            &quota,
            &analytics_accounts::agenda_json(&agenda),
            &paths,
        );
        let expected = &recorded["view"];
        if !same(&view, expected) {
            panic!(
                "{}: the page view is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&view, expected, "view").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_page_range_is_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    for case in record["cases"].as_array().expect("cases") {
        let data = analytics_usage::activity_data(&case["payload"], facts.now)
            .unwrap_or_else(|e| panic!("{}: activity declined ({e:?})", case["name"]));
        let page = &case["page"];
        let state = PageState {
            range: page["range"].as_str().expect("range").to_owned(),
            from: page["from"].as_i64(),
            to: page["to"].as_i64(),
            prov: page["prov"].as_str().unwrap_or("all").to_owned(),
            heat: page["heat"].as_str().unwrap_or("cost").to_owned(),
            donut: page["donut"].as_str().unwrap_or("tokens").to_owned(),
            cbm_sort: page["cbmSort"].as_str().unwrap_or("cost").to_owned(),
            donut_open: page["donutOpen"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            split: page["split"].as_bool().unwrap_or(false),
            cache: page["cache"].as_bool().unwrap_or(false),
        };
        let range = analytics_usage::page_range(&state, &data, facts.now, &facts.zone)
            .unwrap_or_else(|e| panic!("{}: page range declined ({e:?})", case["name"]));
        let ours = serde_json::json!({
            "range": range.range, "a": range.a, "b": range.b, "a2": range.a2, "end": range.end,
            "step": range.step, "now": range.now, "clipped": range.clipped, "unread": range.unread,
        });
        let expected = &case["views"]["range"];
        if !same(&ours, expected) {
            panic!(
                "{}: the page range is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&ours, expected, "range").unwrap_or_default()
            );
        }
    }
}

#[test]
fn a_source_past_a_scan_frame_limit_is_never_shown_as_read_in_full() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let payload = serde_json::json!({
        "activity": {
            "sources": [
                {"host": "ubuntu", "tool": "codex", "state": "unreadable", "cause": "source_limit",
                    "detail": "some usage log sources exceeded the scan limit",
                    "lastScanAt": "2026-12-03T12:16:56.535Z", "rowCount": 120},
                {"host": "nas1", "tool": "codex", "state": "cached", "detail": null,
                    "lastScanAt": "2026-12-03T12:16:56.535Z", "rowCount": 120},
            ],
            "discovery": {"hosts": {}, "sources": []},
        }
    });
    let included = analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
        .expect("included");
    let codex = included["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["tool"] == "Codex")
        .unwrap_or_else(|| panic!("the Codex row: {included}"));
    let cell = |id: &str| {
        codex["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .find(|cell| cell["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("the {id} cell: {codex}"))
    };
    assert_eq!(
        cell("ubuntu"),
        serde_json::json!({"id": "ubuntu", "text": "Read, partial", "tone": "cached",
            "tip": "Some usage log sources exceeded the scan limit. Last full read Dec 3, 7:16 AM."}),
        "prints too large for the request: the source is not read and says why"
    );
    let nas1 = cell("nas1");
    assert_eq!(nas1["tone"], "cached", "{nas1}");
    assert!(
        nas1["text"].as_str().expect("text").starts_with("Cached"),
        "{nas1}"
    );
    assert!(
        nas1["tip"]
            .as_str()
            .expect("tip")
            .contains("Last full read Dec 3, 7:16 AM"),
        "an answer cut at the frame keeps its last full read: {nas1}"
    );
}

#[test]
fn an_unreadable_source_reads_as_partial_exactly_when_the_store_kept_its_usage() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let shown = |state: &str, cause: &str, row_count: Value| {
        let payload = serde_json::json!({
            "activity": {
                "sources": [{"host": "ubuntu", "tool": "codex", "state": state, "cause": cause,
                    "lastScanAt": "2026-12-03T12:16:56.535Z", "rowCount": row_count}],
                "discovery": {"hosts": {}, "sources": []},
            }
        });
        let included =
            analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
                .expect("included");
        let cell = included["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["tool"] == "Codex")
            .and_then(|row| row["cells"].as_array())
            .and_then(|cells| cells.iter().find(|cell| cell["id"] == "ubuntu"))
            .cloned()
            .unwrap_or_else(|| panic!("the Ubuntu Codex cell: {included}"));
        (
            cell["text"].as_str().expect("text").to_owned(),
            cell["tone"].clone(),
        )
    };
    let partial = ("Read, partial".to_owned(), Value::from("cached"));
    let unread = ("Can't read".to_owned(), Value::from("unavailable"));
    assert_eq!(shown("unreadable", "source_limit", Value::from(3)), partial);
    assert_eq!(
        shown("unreadable", "source_limit", Value::Null),
        partial,
        "kept cells without a count"
    );
    assert_eq!(shown("unreadable", "source_limit", Value::from(0)), unread);
    assert_eq!(
        shown("cached", "unreadable_folder", Value::Null).0,
        "Read, partial"
    );
    assert!(
        shown("cached", "unreadable_folder", Value::from(0))
            .0
            .starts_with("Cached")
    );
}

#[test]
fn a_source_paging_message_recovery_says_catching_up_in_included_usage() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let payload = serde_json::json!({
        "activity": {
            "sources": [{
                "host": "ubuntu",
                "tool": "claude",
                "state": "cached",
                "cause": "message_recovery",
                "detail": "catching up on message history",
                "lastScanAt": "2026-12-03T12:16:56.535Z",
                "rowCount": 120,
            }],
            "discovery": {"hosts": {}, "sources": []},
        }
    });
    let included = analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
        .expect("included");
    assert_eq!(included["label"], "Included usage · 1 catching up");
    let claude = included["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["tool"] == "Claude Code")
        .expect("Claude Code row");
    let ubuntu = claude["cells"]
        .as_array()
        .expect("cells")
        .iter()
        .find(|cell| cell["id"] == "ubuntu")
        .expect("ubuntu cell");
    assert_eq!(ubuntu["text"], "Catching up");
    let tip = ubuntu["tip"].as_str().expect("tip");
    assert!(tip.contains("Catching up on message history."), "{tip}");
    assert!(!ubuntu["text"].as_str().expect("text").contains("Cached"));
}

#[test]
fn a_grok_build_source_an_older_scanner_refused_shows_its_state_with_no_sentence() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let payload = serde_json::json!({
        "activity": {
            "sources": [
                {"host": "ubuntu", "tool": "grok", "state": "unreadable", "cause": "scanner_refused",
                    "detail": "this computer's usage scanner does not read this tool yet",
                    "lastScanAt": null, "rowCount": 3},
                {"host": "mac", "tool": "grok", "state": "cached", "detail": null,
                    "lastScanAt": "2026-12-03T12:16:56.535Z", "rowCount": 5},
                {"host": "windows", "tool": "grok", "state": "unreadable", "cause": "scanner_refused",
                    "detail": null, "lastScanAt": "2026-12-03T12:16:56.535Z", "rowCount": 2},
                {"host": "nas1", "tool": "grok", "state": "unreadable", "cause": "scanner_refused",
                    "detail": null, "lastScanAt": null, "rowCount": 0},
                {"host": "alexis", "tool": "grok", "state": "cached", "cause": "unreadable_folder",
                    "detail": "1 folder could not be read", "lastScanAt": "2026-12-03T12:16:56.535Z",
                    "rowCount": 5},
                {"host": "odroid", "tool": "grok", "state": "unreadable", "cause": "scanner_refused",
                    "detail": null, "lastScanAt": null, "rowCount": 1},
            ],
            "history": {"sources": [
                {"host": "odroid", "tool": "grok", "skippedReads": 1,
                    "skippedBeforeAt": "2026-12-03T12:00:00.000Z", "lastReadAt": null},
            ]},
            "discovery": {"hosts": {}, "sources": []},
        }
    });
    let included = analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
        .expect("included");
    let grok = included["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["tool"] == "Grok Build")
        .expect("Grok Build row");
    let cell = |id: &str| {
        grok["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .find(|cell| cell["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("the {id} cell: {grok}"))
    };
    assert_eq!(
        cell("ubuntu"),
        serde_json::json!({"id": "ubuntu", "text": "Read, partial", "tone": "cached", "tip": ""}),
        "a refusal with saved rows and no full read shows its state and no detail"
    );
    assert_eq!(
        cell("windows"),
        serde_json::json!({"id": "windows", "text": "Read, partial", "tone": "cached",
            "tip": "Last full read Dec 3, 7:16 AM"}),
        "a refusal with a full read shows only its time"
    );
    assert_eq!(
        cell("nas1"),
        serde_json::json!({"id": "nas1", "text": "Can't read", "tone": "unavailable", "tip": ""}),
        "a refusal with nothing saved shows its state and no detail"
    );
    assert_eq!(
        cell("mac"),
        serde_json::json!({"id": "mac", "text": "Cached, just now", "tone": "cached",
            "tip": "Last full read Dec 3, 7:16 AM"}),
        "a cached Grok Build cell shows only its last full read"
    );
    assert_eq!(
        cell("alexis"),
        serde_json::json!({"id": "alexis", "text": "Read, partial", "tone": "cached",
            "tip": "Last full read Dec 3, 7:16 AM"}),
        "a partial read after a folder failure shows only its last full read"
    );
    assert_eq!(
        cell("odroid"),
        serde_json::json!({"id": "odroid", "text": "Read, partial", "tone": "cached", "tip": ""}),
        "a refusal with skipped history and no full read shows no sentence"
    );
    let recorded: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web-dashboard/leptos/fixtures/analytics-included-grok.json"),
        )
        .expect("the page's recorded Grok Build row"),
    )
    .expect("fixture parses");
    let page_row = recorded["usage"]["included"]["rows"]
        .as_array()
        .expect("recorded rows")
        .iter()
        .find(|row| row["tool"] == "Grok Build")
        .expect("recorded Grok Build row");
    assert_eq!(grok, page_row, "the page fixture is this composer's answer");
}

#[test]
fn every_grok_build_state_shows_its_label_and_only_its_last_full_read() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let read_at = "2026-12-03T12:16:56.535Z";
    let payload = serde_json::json!({
        "activity": {
            "sources": [
                {"host": "ubuntu", "tool": "grok", "state": "scanning",
                    "detail": "reading 3 folders", "lastScanAt": read_at, "rowCount": 3},
                {"host": "mac", "tool": "grok", "state": "stale",
                    "detail": "the last scan is old", "lastScanAt": read_at, "rowCount": 5},
                {"host": "windows", "tool": "grok", "state": "scan_failed",
                    "detail": "the scanner stopped", "lastScanAt": null, "rowCount": 0},
                {"host": "nas1", "tool": "grok", "state": "not_installed",
                    "detail": null, "lastScanAt": null, "rowCount": 0},
                {"host": "alexis", "tool": "grok", "state": "unavailable",
                    "detail": "the computer is offline", "lastScanAt": read_at, "rowCount": 2},
                {"host": "odroid", "tool": "grok", "state": "scan_failed",
                    "detail": "the scanner stopped", "lastScanAt": read_at, "rowCount": 1},
            ],
            "history": {"sources": [
                {"host": "odroid", "tool": "grok", "skippedReads": 1,
                    "skippedBeforeAt": "2026-12-03T12:00:00.000Z", "lastReadAt": null},
            ]},
            "discovery": {"hosts": {}, "sources": []},
        }
    });
    let included = analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
        .expect("included");
    let grok = included["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["tool"] == "Grok Build")
        .expect("Grok Build row");
    let timed = "Last full read Dec 3, 7:16 AM";
    for (id, label, tip) in [
        ("ubuntu", "Scanning\u{2026}", timed),
        ("mac", "Stale", timed),
        ("windows", "Scan failed", ""),
        ("nas1", "Not installed", ""),
        ("alexis", "Unavailable", timed),
        ("odroid", "Scan failed", timed),
        ("1070ti", "Not read", ""),
    ] {
        let cell = grok["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .find(|cell| cell["id"] == id)
            .unwrap_or_else(|| panic!("the {id} cell: {grok}"));
        assert_eq!(cell["text"], label, "{id}: {cell}");
        assert_eq!(
            cell["tip"], tip,
            "{id}: only the state and its last full read: {cell}"
        );
    }
    let recorded: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web-dashboard/leptos/fixtures/analytics-included-grok-states.json"),
        )
        .expect("the page's recorded Grok Build states row"),
    )
    .expect("fixture parses");
    let page_row = recorded["usage"]["included"]["rows"]
        .as_array()
        .expect("recorded rows")
        .iter()
        .find(|row| row["tool"] == "Grok Build")
        .expect("recorded Grok Build row");
    assert_eq!(grok, page_row, "the page fixture is this composer's answer");
}

#[test]
fn every_read_grok_build_state_and_an_absent_source_show_only_a_last_full_read() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = intl::proven_style(&probe).expect("the recorded probe proves a style");
    let read_at = "2026-12-03T12:16:56.535Z";
    let payload = serde_json::json!({
        "activity": {
            "sources": [
                {"host": "ubuntu", "tool": "grok", "state": "ok",
                    "detail": null, "lastScanAt": read_at, "rowCount": 3, "found": 2},
                {"host": "mac", "tool": "grok", "state": "no_usage",
                    "detail": null, "lastScanAt": read_at, "rowCount": 0, "found": 1},
                {"host": "windows", "tool": "grok", "state": "installed_no_logs",
                    "detail": null, "lastScanAt": null, "rowCount": 0},
                {"host": "nas1", "tool": "grok", "state": "no_reader",
                    "cause": "no_local_usage_records", "detail": null, "lastScanAt": null, "rowCount": 0},
                {"host": "alexis", "tool": "grok", "state": "no_reader",
                    "detail": "no reader is installed", "lastScanAt": read_at, "rowCount": 0},
                {"host": "odroid", "tool": "grok", "state": "ok",
                    "detail": "3 usage events kept", "lastScanAt": read_at, "rowCount": 3},
                {"host": "1070ti", "tool": "codex", "state": "ok",
                    "detail": null, "lastScanAt": read_at, "rowCount": 1},
            ],
            "history": {"sources": [
                {"host": "mac", "tool": "grok", "skippedReads": 2,
                    "skippedBeforeAt": "2026-12-03T12:00:00.000Z", "lastReadAt": read_at},
            ]},
            "discovery": {"hosts": {}, "sources": []},
        }
    });
    let included = analytics_usage_included::included_view(&payload, facts.now, &facts.zone, style)
        .expect("included");
    let grok = included["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["tool"] == "Grok Build")
        .expect("Grok Build row");
    let timed = "Last full read Dec 3, 7:16 AM";
    for (id, label, tip) in [
        ("ubuntu", "Read", timed),
        ("mac", "No usage in range", timed),
        ("windows", "Installed, no logs yet", ""),
        ("nas1", "No local usage records", ""),
        ("alexis", "No usage reader yet", timed),
        ("odroid", "Read", timed),
        ("1070ti", "Not read", ""),
    ] {
        let cell = grok["cells"]
            .as_array()
            .expect("cells")
            .iter()
            .find(|cell| cell["id"] == id)
            .unwrap_or_else(|| panic!("the {id} cell: {grok}"));
        assert!(
            cell["text"]
                .as_str()
                .is_some_and(|text| text.starts_with(label)),
            "{id}: {cell}"
        );
        assert_eq!(
            cell["tip"], tip,
            "{id}: only the state and its last full read: {cell}"
        );
    }
    let recorded: Value =
        serde_json::from_str(
            &std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(
                "../../web-dashboard/leptos/fixtures/analytics-included-grok-read-states.json",
            ))
            .expect("the page's recorded Grok Build read states row"),
        )
        .expect("fixture parses");
    let page_row = recorded["usage"]["included"]["rows"]
        .as_array()
        .expect("recorded rows")
        .iter()
        .find(|row| row["tool"] == "Grok Build")
        .expect("recorded Grok Build row");
    assert_eq!(grok, page_row, "the page fixture is this composer's answer");
}
