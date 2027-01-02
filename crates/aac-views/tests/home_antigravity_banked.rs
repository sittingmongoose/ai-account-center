//! The bars' own recorded fixture, plus one account whose sample now carries the banked rows the
//! dashboard reads from agy. A banked row is a balance, not a meter: it must not become a column,
//! and every old cell must stay byte for byte what the fixture rendered before.
use aac_status::read_context::Envelope;
use aac_views::home::build;
use serde_json::{Value, json};

const CASE: &str = "antigravity-plan#3";
const ACCOUNT: &str = "antigravity:profile:free";

fn case(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/spec/views/home/cases.json");
    let table: Value = serde_json::from_slice(&std::fs::read(&path).expect("cases.json"))
        .expect("cases.json json");
    table["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("case {name}"))
}

fn view(case: &Value, dashboard: Value) -> Result<Value, String> {
    let envelope: Envelope = serde_json::from_value(json!({
        "data": {
            "ctx": case["ctx"],
            "dashboard": dashboard,
            "profiles": case["profiles"],
            "antigravity": case["antigravity"],
        },
        "presentation": case["presentation"],
    }))
    .map_err(|error| format!("envelope: {error}"))?;
    serde_json::to_value(build(envelope).map_err(|decline| decline.0.to_string())?)
        .map_err(|error| error.to_string())
}

fn antigravity(view: &Value) -> Value {
    view["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|section| section["id"] == "antigravity")
        .cloned()
        .expect("the antigravity section")
}

fn cells(section: &Value) -> Vec<(Value, Value)> {
    section["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| (row["id"].clone(), row["cells"].clone()))
        .collect()
}

#[test]
fn a_banked_row_lands_in_the_account_that_holds_it_and_leaves_the_bars_alone() -> Result<(), String>
{
    let case = case(CASE);
    let before = antigravity(&view(&case, case["dashboard"].clone())?);
    let mut dashboard = case["dashboard"].clone();
    let account = dashboard["accounts"]
        .as_array_mut()
        .ok_or("dashboard.accounts")?
        .iter_mut()
        .find(|account| account["id"] == ACCOUNT)
        .ok_or("the account the fixture keeps")?;
    let windows = account["windows"].as_array_mut().ok_or("account windows")?;
    assert!(!windows.is_empty(), "the account needs its own meters");
    windows.push(json!({
        "key": "banked_resets", "kind": "balance", "remaining": 2, "unit": "resets",
        "claimable": true, "clears": ["weekly"], "label": "Weekly reset",
        "expiresAt": "2026-11-16T14:47:00Z", "sampledAt": "2026-11-09T14:47:00Z"
    }));
    windows.push(json!({
        "key": "banked_resets_2", "kind": "balance", "remaining": 1, "unit": "resets",
        "reason": "usage-below-threshold", "sampledAt": "2026-11-09T14:47:00Z"
    }));
    let after = antigravity(&view(&case, dashboard)?);
    assert_eq!(
        after["columns"], before["columns"],
        "a banked row must not add or remove a column"
    );
    assert_eq!(
        cells(&after),
        cells(&before),
        "a banked row must not change a cell"
    );
    assert!(
        cells(&after).iter().any(|(id, _)| id == ACCOUNT),
        "the account still has its row"
    );
    Ok(())
}

#[test]
fn the_accounts_own_row_says_how_many_resets_it_holds() -> Result<(), String> {
    let case = case(CASE);
    let mut dashboard = case["dashboard"].clone();
    let account = dashboard["accounts"]
        .as_array_mut()
        .ok_or("dashboard.accounts")?
        .iter_mut()
        .find(|account| account["id"] == ACCOUNT)
        .ok_or("the account the fixture keeps")?;
    account["windows"]
        .as_array_mut()
        .ok_or("account windows")?
        .push(json!({
            "key": "banked_resets", "kind": "balance", "remaining": 2, "unit": "resets",
            "claimable": true, "clears": ["gemini-weekly"], "label": "Banked reset",
            "expiresAt": "2026-11-16T14:47:00Z", "sampledAt": "2026-11-09T14:47:00Z"
        }));
    let section = antigravity(&view(&case, dashboard)?);
    let row = section["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["id"] == ACCOUNT)
        .cloned()
        .expect("the account row");
    assert_eq!(
        row["amountsLine"], "2 banked",
        "the account's own row does not say how many resets it holds: {row}"
    );
    Ok(())
}
