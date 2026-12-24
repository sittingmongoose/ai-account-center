//! A kept Home is the Home the server would answer from the same reading at that later time.

use aac_api::home::{HomeContext, HomeView};
use aac_views::home::fed::{Request, prepare_dashboard, respond};
use aac_views::home::kept::Reading;
use aac_views::js_json;
use serde_json::{Map, Value, json};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const UPDATED: &str = "2026-10-01T12:00:00.000Z";

struct Sample {
    name: String,
    context: HomeContext,
    dashboard: Value,
    profiles: Value,
    antigravity: Value,
}

fn samples() -> Vec<Sample> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/spec/views/home/cases.json");
    let table: Value =
        serde_json::from_slice(&std::fs::read(path).expect("cases.json")).expect("JSON");
    table["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .filter_map(|case| {
            Some(Sample {
                name: case["name"].as_str()?.to_owned(),
                context: serde_json::from_value(case["ctx"].clone()).ok()?,
                dashboard: unmarked(case["dashboard"].clone()),
                profiles: case["profiles"].clone(),
                antigravity: case["antigravity"].clone(),
            })
        })
        .collect()
}

fn unmarked(mut dashboard: Value) -> Value {
    for account in dashboard
        .get_mut("accounts")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for window in account
            .get_mut("windows")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(window) = window.as_object_mut() {
                window.remove("resetPassed");
            }
        }
    }
    dashboard
}

fn facts(dashboard: &Value) -> Vec<u8> {
    let rows = |list: &Value| list.as_array().cloned().unwrap_or_default();
    let accounts = rows(&dashboard["accounts"]);
    let mut words: Vec<String> = accounts
        .iter()
        .map(|row| &row["id"])
        .chain(
            rows(&dashboard["claudeSignIns"]["signIns"])
                .iter()
                .map(|row| &row["profile"]),
        )
        .filter_map(|word| word.as_str().map(str::to_owned))
        .collect();
    words.sort_by(|a, b| aac_num::intl::ascii_compare(a, b).unwrap_or(std::cmp::Ordering::Equal));
    words.dedup();
    let order: Map<String, Value> = words
        .into_iter()
        .enumerate()
        .map(|(rank, word)| (word, json!(rank)))
        .collect();
    let mut epochs = Map::new();
    for account in &accounts {
        let windows = rows(&account["windows"]);
        for stamp in std::iter::once(&account["sampledAt"]).chain(
            windows
                .iter()
                .flat_map(|window| [&window["sampledAt"], &window["resetAt"]]),
        ) {
            if let Some(words) = stamp.as_str() {
                let at = aac_views::js::parse_date(words).ok().flatten();
                epochs.insert(words.into(), json!(at));
            }
        }
    }
    js_json::write(&json!({"order": order, "epochs": epochs}))
}

fn answer(sample: &Sample, now: i64) -> Option<Value> {
    let mut dashboard = sample.dashboard.clone();
    dashboard
        .as_object_mut()?
        .insert("updatedAt".into(), json!(""));
    let prepared = prepare_dashboard(&js_json::write(&dashboard), &facts(&dashboard)).ok()?;
    let context = HomeContext {
        now,
        ..sample.context.clone()
    };
    let bytes = respond(Request {
        dashboard: &prepared,
        antigravity: &sample.antigravity,
        profiles: &sample.profiles,
        profiles_text: &js_json::write(&sample.profiles),
        context: Some(&context),
        now,
        updated_at: UPDATED,
    })
    .ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn view_of(answer: &Value) -> HomeView {
    serde_json::from_value(answer["view"].clone()).expect("a Home view")
}

fn kept(sample: &Sample, answered: &Value, now: i64) -> HomeView {
    Reading::new(sample.context.clone(), answered)
        .at(now)
        .unwrap_or_else(|why| panic!("{} is not built again: {why:?}", sample.name))
}

fn differences(kept: &Value, served: &Value, at: &str, found: &mut Vec<String>) {
    match (kept, served) {
        (Value::Object(kept), Value::Object(served)) if kept.len() == served.len() => {
            for (name, value) in kept {
                let other = served.get(name).unwrap_or(&Value::Null);
                differences(value, other, &format!("{at}/{name}"), found);
            }
        }
        (Value::Array(kept), Value::Array(served)) if kept.len() == served.len() => {
            for (index, (value, other)) in kept.iter().zip(served).enumerate() {
                differences(value, other, &format!("{at}/{index}"), found);
            }
        }
        _ if kept == served => {}
        _ => found.push(format!("{at}: kept {kept}, served {served}")),
    }
}

fn everything_ends(now: i64) -> (Value, HomeContext) {
    let at = |ms: i64| aac_num::ecma::to_iso_string(now + ms).expect("a time");
    let meter = |key: &str, label: &str, minutes: i64, used: f64, resets: i64| {
        json!({"key": key, "label": label, "kind": "rate_limit", "usedPercent": used,
            "windowMinutes": minutes, "resetAt": at(resets)})
    };
    let account = |id: &str, provider: &str, windows: Value| {
        json!({"id": id, "provider": provider, "label": id, "status": "ok", "plan": "pro",
            "source": "fixture", "sampledAt": at(-2 * MINUTE), "windows": windows})
    };
    let pack = |key: &str| {
        json!({"key": key, "label": "Reset pack", "kind": "balance", "unit": "resets",
            "remaining": 2, "expiresAt": at(5 * DAY)})
    };
    let dashboard = json!({"schemaVersion": 1, "updatedAt": "", "accounts": [
        account("claude:one", "claude", json!([
            meter("five_hour", "Five-hour usage", 300, 104.0, 3 * HOUR),
            meter("seven_day", "Weekly usage", 10_080, 58.0, 3 * DAY),
        ])),
        account("zai:one", "zai", json!([
            meter("five_hour", "Five-hour usage", 300, 27.0, 2 * HOUR),
            meter("weekly", "Weekly usage", 10_080, 41.0, 4 * DAY),
            pack("pack_one"), pack("pack_two"),
        ])),
        account("qwen:one", "qwen", json!([
            meter("monthly", "Monthly usage", 43_200, 41.0, 20 * DAY),
            {"key": "subscription", "label": "Subscription", "kind": "subscription",
                "expiresAt": at(6 * DAY)},
        ])),
    ]});
    let context = HomeContext {
        now,
        time_zone: "UTC".into(),
        platform: "mac".into(),
        interval_seconds: 60,
        format_probe: aac_num::intl::probe(aac_num::intl::STYLES[0]),
        zone: aac_api::home::HomeZone {
            from: 0,
            to: aac_num::ecma::MAX_TIME,
            offsets: vec![[0, 0]],
        },
        ..HomeContext::default()
    };
    (dashboard, context)
}

fn ending_sample() -> Sample {
    let (dashboard, context) = everything_ends(1_796_000_000_000);
    Sample {
        name: "everything ends".into(),
        context,
        dashboard,
        profiles: json!([]),
        antigravity: Value::Null,
    }
}

fn stamps(sample: &Sample, name: &str, wanted: impl Fn(&Value) -> bool) -> Vec<i64> {
    let mut found = Vec::new();
    for account in sample.dashboard["accounts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for window in account["windows"].as_array().into_iter().flatten() {
            if let Some(words) = window[name].as_str()
                && wanted(window)
                && let Ok(Some(at)) = aac_views::js::parse_date(words)
            {
                found.push(at);
            }
        }
    }
    found
}

#[test]
fn a_kept_home_is_the_home_the_server_answers_later() {
    let mut found = Vec::new();
    let mut compared = 0;
    let mut passed = [0; 4];
    for sample in samples().into_iter().chain([ending_sample()]) {
        let now = sample.context.now;
        let Some(first) = answer(&sample, now) else {
            continue;
        };
        for (span, later) in [
            ("at once", 0),
            ("10 minutes", 10 * MINUTE),
            ("8 hours", 8 * HOUR),
            ("8 days", 8 * DAY),
        ] {
            let served = answer(&sample, now + later)
                .unwrap_or_else(|| panic!("{} is not served {span} later", sample.name));
            let kept = kept(&sample, &first, now + later);
            differences(
                &json!(kept),
                &json!(view_of(&served)),
                &format!("{} {span}", sample.name),
                &mut found,
            );
            compared += 1;
        }
        let ends = [
            stamps(&sample, "resetAt", |w| w["windowMinutes"] == 300),
            stamps(&sample, "resetAt", |w| w["windowMinutes"] == 10_080),
            stamps(&sample, "expiresAt", |w| {
                w["label"].as_str().is_some_and(|l| l.contains("pack"))
            }),
            stamps(&sample, "expiresAt", |w| w["kind"] == "subscription"),
        ];
        for (count, ends) in passed.iter_mut().zip(ends) {
            *count += ends
                .iter()
                .filter(|at| (now + 1..=now + 8 * DAY).contains(at))
                .count();
        }
    }
    assert!(
        found.is_empty(),
        "{} words differ:\n{}",
        found.len(),
        found[..found.len().min(40)].join("\n")
    );
    assert!(compared > 400, "{compared} Homes were compared");
    assert!(
        passed.iter().all(|count| *count > 0),
        "5-hour resets, weekly resets, packs and subscriptions that end: {passed:?}"
    );
}

#[test]
fn a_reset_that_passes_takes_its_number_and_an_expiry_says_it_passed() {
    let sample = ending_sample();
    let now = sample.context.now;
    let first = answer(&sample, now).expect("served");
    let claude = |view: &HomeView| view.sections[0].rows[0].cells.clone();
    let card = |view: &HomeView, id: &str| {
        view.cards
            .iter()
            .find(|card| card.id == id)
            .cloned()
            .expect("card")
    };

    let soon = kept(&sample, &first, now + 10 * MINUTE);
    let cells = claude(&soon);
    assert_eq!(cells[0].value_text, "104");
    assert_eq!(cells[0].over_text, "4");
    assert_eq!(cells[0].reset, "resets in 2h 50m");
    assert!(
        card(&soon, "zai:one")
            .packs_note
            .starts_with("All 2 packs expire ")
    );

    let hours = kept(&sample, &first, now + 8 * HOUR);
    let cells = claude(&hours);
    assert!(!cells[0].has_value, "{:?}", cells[0]);
    assert_eq!(cells[0].value_text, "");
    assert_eq!(cells[0].over_text, "");
    assert!(cells[0].na_text.starts_with("Reset at "), "{:?}", cells[0]);
    assert_eq!(cells[0].na_sub, "New reading pending");
    assert_eq!(cells[1].value_text, "58", "the weekly reading stands");

    let days = kept(&sample, &first, now + 8 * DAY);
    assert!(claude(&days).iter().all(|cell| !cell.has_value));
    assert!(
        card(&days, "zai:one")
            .packs_note
            .starts_with("Reported expiry passed ")
    );
    assert!(
        card(&days, "qwen:one")
            .plan_note
            .starts_with("Plan subscription ends ")
    );
}

#[test]
fn an_account_the_newer_dashboard_does_not_name_leaves_the_kept_home() {
    let sample = ending_sample();
    let now = sample.context.now;
    let first = answer(&sample, now).expect("served");
    let mut reading = Reading::new(sample.context.clone(), &first);
    reading.keep_named(&first["dashboard"]);
    assert_eq!(reading.at(now).expect("view"), view_of(&first));
    let mut newer = first["dashboard"].clone();
    newer["accounts"]
        .as_array_mut()
        .expect("accounts")
        .retain(|account| account["id"] != "claude:one");
    reading.keep_named(&newer);
    let view = reading.at(now).expect("view");
    assert!(view.sections[0].rows.is_empty(), "{:?}", view.sections[0]);
    assert_eq!(view.cards, view_of(&first).cards);
    assert_eq!(reading.dashboard()["accounts"], newer["accounts"]);
}
