//! Phone UI review (2026-12-02, Medium): a Codex row whose reading has a five-hour window without a usable
//! percentage (a failed or refused read of that window) must keep a keyed meter, which says Unavailable. Only a
//! window the reading lacks is an empty cell, which Home labels "Not reported" on a good read. `view-model#10` has a
//! healthy `codex:c` with a five-hour reading (it supplies the column) and `codex:a` without one.
use aac_status::read_context::Envelope;
use aac_views::home::build;
use serde_json::{Value, json};

const FAILED_RESET_AT: &str = "2026-10-01T16:16:00.000Z";
const FAILED_RESET_MS: i64 = 1_790_871_360_000;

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

/// The five-hour cell of `codex:a` after `edit` changes its windows.
fn five_cell(edit: impl FnOnce(&mut Vec<Value>), only_failed_five: bool) -> Result<Value, String> {
    codex_cell(
        "five",
        if only_failed_five { "error" } else { "ok" },
        edit,
        only_failed_five,
    )
}

fn codex_cell(
    column_key: &str,
    read_status: &str,
    edit: impl FnOnce(&mut Vec<Value>),
    only_failed_five: bool,
) -> Result<Value, String> {
    let case = case("view-model#10");
    let mut dashboard = case["dashboard"].clone();
    let mut presentation = case["presentation"].clone();
    presentation["dates"][FAILED_RESET_MS.to_string()] = json!({
        "iso": FAILED_RESET_AT,
        "clock": "12:16 PM",
        "day": "Oct 1",
    });
    presentation["epochs"][FAILED_RESET_AT] = json!(FAILED_RESET_MS);
    let accounts = dashboard["accounts"]
        .as_array_mut()
        .ok_or("dashboard.accounts")?;
    if only_failed_five {
        for account in accounts.iter_mut() {
            account["windows"]
                .as_array_mut()
                .ok_or("windows")?
                .retain(|window| window["key"] != "five_hour");
        }
    }
    let account = accounts
        .iter_mut()
        .find(|account| account["id"] == "codex:a")
        .ok_or("codex:a")?;
    account["status"] = json!(read_status);
    edit(account["windows"].as_array_mut().ok_or("windows")?);
    let envelope: Envelope = serde_json::from_value(json!({
        "data": {
            "ctx": case["ctx"],
            "dashboard": dashboard,
            "profiles": case["profiles"],
            "antigravity": case["antigravity"],
        },
        "presentation": presentation,
    }))
    .map_err(|error| format!("envelope: {error}"))?;
    let view = serde_json::to_value(build(envelope).map_err(|decline| decline.0)?)
        .map_err(|error| error.to_string())?;
    let section = view["sections"]
        .as_array()
        .ok_or("sections")?
        .iter()
        .find(|section| section["id"] == "codex")
        .ok_or("the codex section")?
        .clone();
    let at = section["columns"]
        .as_array()
        .ok_or("columns")?
        .iter()
        .position(|column| column["key"] == column_key)
        .ok_or_else(|| format!("the {column_key} column"))?;
    let row = section["rows"]
        .as_array()
        .ok_or("rows")?
        .iter()
        .find(|row| row["id"] == "codex:a")
        .ok_or("the codex:a row")?;
    Ok(row["cells"].as_array().ok_or("cells")?[at].clone())
}

#[test]
fn an_absent_five_hour_window_is_an_empty_cell() -> Result<(), String> {
    let cell = five_cell(|_| {}, false)?;
    assert_eq!(
        cell["key"], "",
        "no five-hour window: an empty cell: {cell}"
    );
    Ok(())
}

#[test]
fn a_five_hour_window_without_a_percentage_keeps_an_unavailable_meter() -> Result<(), String> {
    assert_unavailable_five_cell(false, None)
}

#[test]
fn the_only_five_hour_window_keeps_the_column_even_when_it_failed() -> Result<(), String> {
    assert_unavailable_five_cell(true, None)
}

#[test]
fn a_failed_five_hour_window_drops_its_reset_metadata() -> Result<(), String> {
    assert_unavailable_five_cell(true, Some(FAILED_RESET_AT))
}

fn assert_unavailable_five_cell(
    only_failed_five: bool,
    reset_at: Option<&str>,
) -> Result<(), String> {
    let cell = five_cell(
        |windows| {
            windows.push(json!({
                "key": "five_hour", "label": "5h", "kind": "rate_limit", "usedPercent": null,
                "remainingPercent": null, "resetAt": reset_at, "windowMinutes": 300, "used": null,
                "limit": null, "unit": null, "status": "error",
            }));
        },
        only_failed_five,
    )?;
    assert_eq!(
        cell["key"], "codex:a|five_hour",
        "a keyed meter, never an empty cell: {cell}"
    );
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["naText"], "Unavailable", "{cell}");
    assert!(cell["value"].is_null(), "no value, never a zero: {cell}");
    assert_eq!(cell["reset"], "", "no reset time: {cell}");
    assert_eq!(cell["resetExact"], "", "no tooltip reset time: {cell}");
    assert_eq!(cell["resetSoon"], false, "no reset urgency: {cell}");
    Ok(())
}

fn assert_primary_only_weekly(
    read_status: &str,
    expected_words: &str,
    read_word: &str,
) -> Result<(), String> {
    let cell = codex_cell(
        "weekly",
        read_status,
        |windows| {
            *windows = vec![json!({
                "key": "five_hour", "label": "5h", "usedPercent": 24,
                "remainingPercent": 76, "resetAt": "2026-10-02T15:16:00.000Z", "windowMinutes": 300,
            })];
        },
        false,
    )?;
    assert_eq!(cell["key"], "codex:a|seven_day", "{cell}");
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["naText"], expected_words, "{cell}");
    assert_eq!(cell["value"], Value::Null, "{cell}");
    assert_eq!(cell["valueText"], "", "{cell}");
    assert_eq!(
        cell["source"],
        format!("Native quota · Ubuntu · {read_word}"),
        "the tooltip source names the read, as the cell does: {cell}"
    );
    Ok(())
}

#[test]
fn live_primary_only_weekly_is_not_reported_and_not_a_live_value() -> Result<(), String> {
    assert_primary_only_weekly("ok", "Not reported", "Unavailable")
}

#[test]
fn cached_primary_only_weekly_is_not_reported() -> Result<(), String> {
    assert_primary_only_weekly("cached", "Not reported", "Cached")
}

#[test]
fn failed_primary_only_weekly_is_unavailable() -> Result<(), String> {
    assert_primary_only_weekly("error", "Unavailable", "Refresh failed")
}
