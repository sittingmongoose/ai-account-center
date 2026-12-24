//! Home's money words for every known number, read through `aac_views::home::build`.
use aac_status::read_context::Envelope;
use aac_views::home::build;
use serde_json::{Value, json};

const ON: usize = 0;
const OFF: usize = 1;

fn recorded_case() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/spec/views/home/cases.json");
    let table: Value = serde_json::from_slice(&std::fs::read(&path).expect("cases.json"))
        .expect("cases.json json");
    table["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["name"] == "cursor-plans#1")
        .cloned()
        .expect("cursor-plans#1")
}

fn card_with(case: &Value, window: Value) -> Value {
    let mut dashboard = case["dashboard"].clone();
    dashboard["accounts"][0]["windows"] = json!([window]);
    let id = dashboard["accounts"][0]["id"].clone();
    let envelope: Envelope = serde_json::from_value(json!({
        "data": {
            "ctx": case["ctx"],
            "dashboard": dashboard,
            "profiles": case["profiles"],
            "antigravity": case["antigravity"],
        },
        "presentation": case["presentation"],
    }))
    .expect("envelope");
    let view = build(envelope).map_err(|decline| decline.0).expect("Home");
    serde_json::to_value(view).expect("Home json")["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|card| card["accountId"] == id)
        .cloned()
        .expect("the card")
}

fn shown(card: &Value) -> String {
    let amount = &card["amounts"][0];
    let words = |field: &str| amount[field].as_str().expect("words").to_owned();
    let main = [words("value"), words("unit")]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    format!("{main} | {}", words("sub"))
}

#[test]
fn every_known_money_number_is_shown_and_only_an_unknown_one_is_unavailable() {
    let used = json!({"used": 3.25});
    let left = json!({"remaining": 7.66});
    let limit = json!({"limit": 20.0});
    let percent = json!({"usedPercent": 40.0});
    let zero_limit = json!({"limit": 0.0});
    let rows: [(&str, &[&Value], [&str; 2]); 30] = [
        ("balance", &[&left], ["$7.66 | ", "$7.66 | Off"]),
        ("spend", &[&left], ["$7.66 left | ", "Off | $7.66 left"]),
        (
            "extra_usage",
            &[&left],
            ["$7.66 left | ", "Off | $7.66 left"],
        ),
        (
            "balance",
            &[&left, &limit],
            ["$7.66 of $20.00 left | ", "$7.66 of $20.00 left | Off"],
        ),
        (
            "spend",
            &[&left, &limit],
            ["$7.66 of $20.00 left | ", "Off | $7.66 of $20.00 left"],
        ),
        (
            "extra_usage",
            &[&left, &limit],
            ["$7.66 of $20.00 left | ", "Off | $7.66 of $20.00 left"],
        ),
        ("balance", &[&used], ["$3.25 used | ", "$3.25 used | Off"]),
        ("spend", &[&used], ["$3.25 spent | ", "Off | $3.25 spent"]),
        (
            "extra_usage",
            &[&used],
            ["$3.25 used | ", "Off | $3.25 used"],
        ),
        (
            "balance",
            &[&used, &limit],
            ["$3.25 of $20.00 used | ", "$3.25 of $20.00 used | Off"],
        ),
        (
            "spend",
            &[&used, &limit],
            ["$3.25 of $20.00 spent | ", "Off | $3.25 of $20.00 spent"],
        ),
        (
            "extra_usage",
            &[&used, &limit],
            ["$3.25 used | of $20.00", "Off | $3.25 used of $20.00"],
        ),
        ("balance", &[&percent], ["40% used | ", "40% used | Off"]),
        ("spend", &[&percent], ["40% used | ", "Off | 40% used"]),
        (
            "extra_usage",
            &[&percent],
            ["40% used | ", "Off | 40% used"],
        ),
        (
            "balance",
            &[&percent, &limit],
            ["40% used | of $20.00", "40% used | of $20.00 · Off"],
        ),
        (
            "spend",
            &[&percent, &limit],
            ["40% used | of $20.00", "Off | 40% used of $20.00"],
        ),
        (
            "extra_usage",
            &[&percent, &limit],
            ["40% used | of $20.00", "Off | 40% used of $20.00"],
        ),
        (
            "balance",
            &[&limit],
            ["Limit $20.00 | ", "Limit $20.00 | Off"],
        ),
        (
            "spend",
            &[&limit],
            ["Limit $20.00 | ", "Off | Limit $20.00"],
        ),
        (
            "extra_usage",
            &[&limit],
            ["Limit $20.00 | ", "Off | Limit $20.00"],
        ),
        (
            "balance",
            &[&left, &used],
            ["$7.66 | $3.25 used", "$7.66 | $3.25 used · Off"],
        ),
        (
            "spend",
            &[&left, &used, &limit],
            [
                "$3.25 of $20.00 spent | $7.66 left",
                "Off | $3.25 of $20.00 spent · $7.66 left",
            ],
        ),
        (
            "extra_usage",
            &[&left, &percent],
            ["40% used | $7.66 left", "Off | 40% used · $7.66 left"],
        ),
        (
            "balance",
            &[&left, &zero_limit, &percent],
            ["$7.66 | 40% used", "$7.66 | 40% used · Off"],
        ),
        (
            "balance",
            &[&left, &limit, &percent],
            ["$7.66 of $20.00 left | ", "$7.66 of $20.00 left | Off"],
        ),
        (
            "balance",
            &[&left, &percent],
            ["$7.66 | 40% used", "$7.66 | 40% used · Off"],
        ),
        ("balance", &[], ["Unavailable | ", "Off | "]),
        ("spend", &[], ["Unavailable | ", "Off | "]),
        ("extra_usage", &[], ["Unavailable | ", "Off | "]),
    ];
    let case = recorded_case();
    let mut wrong = Vec::new();
    for (kind, numbers, expected) in rows {
        for (state, enabled) in [(ON, true), (OFF, false)] {
            let mut window = json!({
                "key": "money", "label": "Money", "kind": kind, "unit": "USD", "enabled": enabled,
            });
            for (key, number) in numbers
                .iter()
                .flat_map(|part| part.as_object().expect("number"))
            {
                window[key] = number.clone();
            }
            let card = card_with(&case, window.clone());
            let nothing_known = numbers.is_empty() && enabled;
            let note = if nothing_known {
                "Usage unavailable"
            } else {
                ""
            };
            if shown(&card) != expected[state] || card["note"] != note {
                wrong.push(format!(
                    "{window}\n  shows {:?}, note {}\n  wants {:?}, note {note:?}",
                    shown(&card),
                    card["note"],
                    expected[state],
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn money_is_written_with_its_sign_in_front_two_decimals_and_home_s_thousands() {
    let numbers = [
        (2.5, "$2.50"),
        (20.0, "$20.00"),
        (1.0, "$1.00"),
        (-2.25, "-$2.25"),
        (-0.004, "-$0.00"),
        (0.004, "$0.00"),
        (1234.5, "$1,234.50"),
        (1_000_000.0, "$1,000,000.00"),
        (1.005, "$1.01"),
        (0.285, "$0.29"),
        (-0.415, "-$0.42"),
        (0.286, "$0.29"),
        (0.125, "$0.13"),
        (3.765, "$3.77"),
    ];
    let case = recorded_case();
    let mut wrong = Vec::new();
    for (number, wants) in numbers {
        let window = json!({
            "key": "money", "label": "Money", "kind": "balance", "unit": "USD",
            "remaining": number, "enabled": true,
        });
        let shown = shown(&card_with(&case, window));
        if shown != format!("{wants} | ") {
            wrong.push(format!("{number} shows {shown:?}, wants {wants:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn a_used_zero_beside_an_amount_left_says_nothing_new() {
    let window = json!({
        "key": "money", "label": "Money", "kind": "balance", "unit": "USD", "used": 0, "remaining": 7.66,
    });
    assert_eq!(shown(&card_with(&recorded_case(), window)), "$7.66 | ");
}
