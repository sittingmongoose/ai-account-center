//! A kept Home tells the ages of the same Home built later.

use aac_api::home::HomeView;
use aac_status::read_context::Envelope;
use aac_views::home::{aged, build};
use serde_json::{Value, json};

fn cases() -> Vec<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/spec/views/home/cases.json");
    let table: Value =
        serde_json::from_slice(&std::fs::read(path).expect("cases.json")).expect("JSON");
    table["cases"].as_array().expect("cases").clone()
}

fn built(case: &Value, now: i64) -> Option<HomeView> {
    let mut ctx = case["ctx"].clone();
    ctx["now"] = json!(now);
    let envelope: Envelope = serde_json::from_value(json!({
        "data": {
            "ctx": ctx,
            "dashboard": case["dashboard"],
            "profiles": case["profiles"],
            "antigravity": case["antigravity"],
        },
        "presentation": case["presentation"],
    }))
    .ok()?;
    build(envelope).ok()
}

fn differences(kept: &Value, fresh: &Value, at: &str, found: &mut Vec<String>) {
    match (kept, fresh) {
        (Value::Object(kept), Value::Object(fresh)) if kept.len() == fresh.len() => {
            for (name, value) in kept {
                let other = fresh.get(name).unwrap_or(&Value::Null);
                differences(value, other, &format!("{at}/{name}"), found);
            }
        }
        (Value::Array(kept), Value::Array(fresh)) if kept.len() == fresh.len() => {
            for (index, (value, other)) in kept.iter().zip(fresh).enumerate() {
                differences(value, other, &format!("{at}/{index}"), found);
            }
        }
        _ if kept == fresh => {}
        _ => found.push(format!("{at}: kept {kept}, built {fresh}")),
    }
}

#[test]
fn a_kept_home_tells_the_same_ages_as_one_built_later() {
    let (mut compared, mut moved) = (0, 0);
    let mut found = Vec::new();
    for case in cases() {
        let Some(now) = case["ctx"]["now"].as_i64() else {
            continue;
        };
        for later in [now + 60_000, now + 25 * 60_000, now + 31 * 60_000] {
            let (Some(served), Some(fresh)) = (built(&case, now), built(&case, later)) else {
                continue;
            };
            let kept = aged::at(served.clone(), &case["dashboard"], later);
            let at = format!("{} +{} min", case["name"], (later - now) / 60_000);
            differences(
                &json!(kept.sections),
                &json!(fresh.sections),
                &at,
                &mut found,
            );
            differences(&json!(kept.cards), &json!(fresh.cards), &at, &mut found);
            compared += 1;
            moved += usize::from(kept.sections != served.sections || kept.cards != served.cards);
        }
    }
    assert!(
        found.is_empty(),
        "{} words differ:\n{}",
        found.len(),
        found[..found.len().min(40)].join("\n")
    );
    assert!(compared > 100, "{compared} views were compared");
    assert!(moved > 100, "{moved} views moved their ages");
}

#[test]
fn a_row_the_dashboard_does_not_name_keeps_its_words() {
    let case = cases()
        .into_iter()
        .find(|case| {
            built(case, case["ctx"]["now"].as_i64().unwrap_or_default())
                .is_some_and(|view| view.sections.iter().any(|section| !section.rows.is_empty()))
        })
        .expect("a case with rows");
    let now = case["ctx"]["now"].as_i64().expect("now");
    let served = built(&case, now).expect("view");
    let kept = aged::at(served.clone(), &json!({"accounts": []}), now + 3_600_000);
    assert_eq!(kept, served);
}
