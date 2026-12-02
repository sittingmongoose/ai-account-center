//! Phone UI fix round 2 (2026-12-02): a cell for a window the reading lacks is worded by the account's read, never by
//! the row's display status. "Not reported" (Fable: "Not reported yet") only on a Live or Cached read; a failed read
//! gives "Unavailable". The review's blocking Medium: a failed Claude Max row's Fable cell said "Not reported yet".
//! Its Low 1: a good read under "Sign-in needed on Mac" said "Unavailable". `view-model#32` has one cached Max account
//! with a Weekly reading; these tests add Claude accounts beside it, sampled at the case's own times.
use aac_status::read_context::Envelope;
use aac_views::home::build;
use serde_json::{Value, json};

/// A Claude row: its id, its status words and its cells by column key.
type Row = (String, String, Vec<(String, Value)>);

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

fn five_hour() -> Value {
    json!({
        "key": "five_hour", "label": "5h", "kind": "rate_limit", "usedPercent": 20,
        "remainingPercent": 80, "resetAt": "2026-10-02T15:16:00.000Z", "windowMinutes": 300, "used": null,
        "limit": null, "unit": null,
    })
}

/// A Claude account with only a five-hour reading.
fn claude(id: &str, plan: &str, status: &str, sign_in: &[&str]) -> Value {
    json!({
        "id": format!("claude:{id}"), "provider": "claude", "providerLabel": "Claude", "label": id,
        "email": format!("{id}@example.test"), "plan": plan, "platform": "mac", "source": "Native quota",
        "status": status, "message": if status == "error" { json!("refresh failed") } else { Value::Null },
        "fetchedAt": "2026-10-01T15:15:00.000Z", "sampledAt": "2026-10-01T15:15:00.000Z", "isActive": false,
        "windows": [five_hour()],
        "capabilities": {"codexProfile": null, "claudeProfileId": id, "claudePlatforms": ["mac", "windows"]},
        "signInNeeded": sign_in,
    })
}

/// The Claude section's rows, as `(id, status, column key -> cell)`.
fn claude_rows(extra: Vec<Value>) -> Result<Vec<Row>, String> {
    let case = case("view-model#32");
    let mut dashboard = case["dashboard"].clone();
    let mut presentation = case["presentation"].clone();
    // Each added account gets its sort rank, as the front door feeds one per account; its times are the case's own.
    for (rank, account) in extra.iter().enumerate() {
        presentation["order"][account["id"].as_str().ok_or("id")?] = json!(rank + 1);
    }
    dashboard["accounts"]
        .as_array_mut()
        .ok_or("dashboard.accounts")?
        .extend(extra);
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
        .find(|section| section["id"] == "claude")
        .ok_or("the claude section")?
        .clone();
    let keys: Vec<String> = section["columns"]
        .as_array()
        .ok_or("columns")?
        .iter()
        .map(|column| column["key"].as_str().unwrap_or("").to_string())
        .collect();
    Ok(section["rows"]
        .as_array()
        .ok_or("rows")?
        .iter()
        .map(|row| {
            let cells = row["cells"].as_array().cloned().unwrap_or_default();
            (
                row["id"].as_str().unwrap_or("").to_string(),
                row["status"].as_str().unwrap_or("").to_string(),
                keys.iter().cloned().zip(cells).collect(),
            )
        })
        .collect())
}

fn row<'r>(rows: &'r [Row], id: &str) -> Result<&'r Row, String> {
    rows.iter()
        .find(|row| row.0 == id)
        .ok_or_else(|| format!("row {id} in {rows:?}"))
}

fn cell<'r>(row: &'r Row, key: &str) -> Result<&'r Value, String> {
    row.2
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, cell)| cell)
        .ok_or_else(|| format!("{} has no {key} cell: {row:?}", row.0))
}

/// No meter of a missing window shows a value, an amount, a track or a reset time.
fn shows_nothing(cell: &Value) {
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["valueText"], "", "{cell}");
    assert_eq!(cell["amount"], "", "{cell}");
    assert_eq!(cell["reset"], "", "{cell}");
    assert_eq!(cell["resetExact"], "", "{cell}");
}

#[test]
fn a_failed_max_row_says_unavailable_in_every_missing_cell() -> Result<(), String> {
    let rows = claude_rows(vec![claude("max-e", "max", "error", &[])])?;
    let failed = row(&rows, "claude:max-e")?;
    assert_eq!(failed.1, "Refresh failed", "{failed:?}");
    let fable = cell(failed, "seven_day_fable")?;
    assert_ne!(fable["key"], "", "Max keeps a keyed Fable meter: {fable}");
    assert_eq!(
        fable["naText"], "Unavailable",
        "a failed read never says Not reported: {fable}"
    );
    shows_nothing(fable);
    let weekly = cell(failed, "weekly")?;
    assert_eq!(
        weekly["key"], "",
        "no Weekly window: an empty cell: {weekly}"
    );
    assert_eq!(weekly["naText"], "Unavailable", "{weekly}");
    // No cell of the failed row says Not reported, keyed or not.
    for (key, c) in &failed.2 {
        assert!(
            !c["naText"]
                .as_str()
                .unwrap_or("")
                .starts_with("Not reported"),
            "{key}: {c}"
        );
    }
    // The cached Max row beside it keeps Not reported yet: its read succeeded.
    let cached = row(&rows, "claude:fake-one")?;
    assert_eq!(
        cell(cached, "seven_day_fable")?["naText"],
        "Not reported yet"
    );
    assert_eq!(cell(cached, "five")?["naText"], "Not reported");
    Ok(())
}

#[test]
fn a_good_read_under_sign_in_needed_says_not_reported() -> Result<(), String> {
    let rows = claude_rows(vec![
        claude("pro-ok", "pro", "ok", &["mac"]),
        claude("max-ok", "max", "ok", &["mac"]),
        claude("pro-bad", "pro", "error", &["mac"]),
    ])?;
    let good = row(&rows, "claude:pro-ok")?;
    assert_eq!(good.1, "Sign-in needed on Mac", "{good:?}");
    let weekly = cell(good, "weekly")?;
    assert_eq!(weekly["key"], "", "{weekly}");
    assert_eq!(
        weekly["naText"], "Not reported",
        "a Live read words by its read: {weekly}"
    );
    let max = row(&rows, "claude:max-ok")?;
    assert_eq!(max.1, "Sign-in needed on Mac", "{max:?}");
    assert_eq!(cell(max, "weekly")?["naText"], "Not reported");
    let fable = cell(max, "seven_day_fable")?;
    assert_eq!(fable["naText"], "Not reported yet", "{fable}");
    shows_nothing(fable);
    let bad = row(&rows, "claude:pro-bad")?;
    assert_eq!(bad.1, "Sign-in needed on Mac", "{bad:?}");
    assert_eq!(
        cell(bad, "weekly")?["naText"],
        "Unavailable",
        "a failed read: {bad:?}"
    );
    Ok(())
}
