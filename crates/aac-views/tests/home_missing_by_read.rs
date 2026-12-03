//! Phone UI fix round 2 (2026-12-02): a cell for a window the reading lacks is worded by the account's read, never by
//! the row's display status. "Not reported" (Fable: "Not reported yet") only on a Live or Cached read; a failed read
//! gives "Unavailable". The review's blocking Medium: a failed Claude Max row's Fable cell said "Not reported yet".
//! Its Low 1: a good read under "Sign-in needed on Mac" said "Unavailable". `view-model#32` has one cached Max account
//! with a Weekly reading; these tests add Claude accounts beside it, sampled at the case's own times.
use aac_status::read_context::Envelope;
use aac_views::home::build;
use serde_json::{Value, json};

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

fn claude_rows(extra: Vec<Value>) -> Result<Vec<Row>, String> {
    let case = case("view-model#32");
    let mut dashboard = case["dashboard"].clone();
    let mut presentation = case["presentation"].clone();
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
    for (key, c) in &failed.2 {
        assert!(
            !c["naText"]
                .as_str()
                .unwrap_or("")
                .starts_with("Not reported"),
            "{key}: {c}"
        );
    }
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

const FAILED_RESET_AT: &str = "2026-10-01T16:16:00.000Z";
const FAILED_RESET_MS: i64 = 1_790_871_360_000;

fn fable_window(used_percent: Option<f64>, status: Option<&str>, reset_at: &str) -> Value {
    let mut window = json!({
        "key": "seven_day_fable", "label": "Weekly Fable usage", "kind": "rate_limit",
        "usedPercent": used_percent, "remainingPercent": used_percent.map(|used| 100.0 - used),
        "resetAt": reset_at, "windowMinutes": 10080, "used": null, "limit": null, "unit": null,
    });
    if let Some(status) = status {
        window["status"] = json!(status);
    }
    window
}

fn claude_section(name: &str, edit: impl FnOnce(&mut Vec<Value>)) -> Result<Value, String> {
    let case = case(name);
    let mut dashboard = case["dashboard"].clone();
    let mut presentation = case["presentation"].clone();
    presentation["dates"][FAILED_RESET_MS.to_string()] = json!({
        "iso": FAILED_RESET_AT,
        "clock": "12:16 PM",
        "day": "Oct 1",
    });
    presentation["epochs"][FAILED_RESET_AT] = json!(FAILED_RESET_MS);
    edit(
        dashboard["accounts"]
            .as_array_mut()
            .ok_or("dashboard.accounts")?,
    );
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
    view["sections"]
        .as_array()
        .ok_or("sections")?
        .iter()
        .find(|section| section["id"] == "claude")
        .cloned()
        .ok_or_else(|| "the claude section".to_string())
}

fn fable_cell(section: &Value, row_id: &str) -> Result<Value, String> {
    let at = section["columns"]
        .as_array()
        .ok_or("columns")?
        .iter()
        .position(|column| column["key"] == "seven_day_fable")
        .ok_or_else(|| format!("no Fable column: {}", section["columns"]))?;
    let row = section["rows"]
        .as_array()
        .ok_or("rows")?
        .iter()
        .find(|row| row["id"] == row_id)
        .ok_or_else(|| format!("the {row_id} row"))?;
    Ok(row["cells"].as_array().ok_or("cells")?[at].clone())
}

fn windows_of<'a>(accounts: &'a mut [Value], id: &str) -> &'a mut Vec<Value> {
    accounts
        .iter_mut()
        .find(|account| account["id"] == id)
        .and_then(|account| account["windows"].as_array_mut())
        .unwrap_or_else(|| panic!("{id} windows"))
}

fn replace_fable(windows: &mut Vec<Value>, window: Value) {
    windows.retain(|w| w["key"] != "seven_day_fable");
    windows.push(window);
}

fn assert_reading(cell: &Value, key: &str, percent: f64) {
    assert_eq!(cell["key"], key, "{cell}");
    assert_eq!(
        cell["hasValue"], true,
        "a reported Fable window shows: {cell}"
    );
    assert_eq!(cell["value"].as_f64(), Some(percent), "{cell}");
    assert_eq!(
        cell["naText"], "",
        "never Not on plan over a reading: {cell}"
    );
}

fn assert_unavailable(cell: &Value) {
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["naText"], "Unavailable", "{cell}");
    assert!(cell["value"].is_null(), "no value, never a zero: {cell}");
    assert_eq!(cell["reset"], "", "{cell}");
    assert_eq!(
        cell["resetExact"], "",
        "no reset from a failed window: {cell}"
    );
    assert_eq!(cell["resetSoon"], false, "{cell}");
}

#[test]
fn a_pro_fable_reading_beside_a_max_row_shows_its_percentage() -> Result<(), String> {
    let section = claude_section("view-model#4", |accounts| {
        replace_fable(
            windows_of(accounts, "claude:pro"),
            fable_window(Some(7.0), None, "2026-10-02T15:16:00.000Z"),
        );
    })?;
    assert_reading(
        &fable_cell(&section, "claude:pro")?,
        "claude:pro|seven_day_fable",
        7.0,
    );
    Ok(())
}

#[test]
fn a_pro_fable_reading_alone_adds_the_fable_column() -> Result<(), String> {
    let section = claude_section("guards#2", |_| {})?;
    assert_reading(
        &fable_cell(&section, "claude:scoped")?,
        "claude:scoped|seven_day_fable",
        7.0,
    );
    Ok(())
}

#[test]
fn a_pro_row_without_a_fable_window_says_not_on_plan() -> Result<(), String> {
    let section = claude_section("view-model#4", |accounts| {
        windows_of(accounts, "claude:pro").retain(|w| w["key"] != "seven_day_fable");
    })?;
    let cell = fable_cell(&section, "claude:pro")?;
    assert_eq!(cell["key"], "claude:pro|seven_day_fable", "{cell}");
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["naText"], "Not on plan", "{cell}");
    Ok(())
}

#[test]
fn a_pro_section_without_a_fable_window_has_no_fable_column() -> Result<(), String> {
    let section = claude_section("guards#2", |accounts| {
        windows_of(accounts, "claude:scoped").retain(|w| w["key"] != "seven_day_fable");
    })?;
    assert!(
        section["columns"]
            .as_array()
            .ok_or("columns")?
            .iter()
            .all(|column| column["key"] != "seven_day_fable"),
        "{}",
        section["columns"]
    );
    Ok(())
}

#[test]
fn a_failed_fable_window_on_a_good_max_read_is_unavailable() -> Result<(), String> {
    let section = claude_section("view-model#4", |accounts| {
        replace_fable(
            windows_of(accounts, "claude:max-reported"),
            fable_window(None, Some("error"), FAILED_RESET_AT),
        );
    })?;
    assert_unavailable(&fable_cell(&section, "claude:max-reported")?);
    Ok(())
}

#[test]
fn a_failed_fable_window_on_a_pro_row_is_unavailable_not_off_plan() -> Result<(), String> {
    let section = claude_section("view-model#4", |accounts| {
        replace_fable(
            windows_of(accounts, "claude:pro"),
            fable_window(None, Some("error"), FAILED_RESET_AT),
        );
    })?;
    let cell = fable_cell(&section, "claude:pro")?;
    assert_eq!(cell["key"], "claude:pro|seven_day_fable", "{cell}");
    assert_unavailable(&cell);
    Ok(())
}

#[test]
fn an_absent_fable_window_on_a_good_max_read_is_not_reported_yet() -> Result<(), String> {
    let section = claude_section("view-model#4", |_| {})?;
    let cell = fable_cell(&section, "claude:max-missing")?;
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["naText"], "Not reported yet", "{cell}");
    Ok(())
}

#[test]
fn a_present_fable_window_without_a_reading_says_unavailable_not_missing() -> Result<(), String> {
    let section = claude_section("view-model#4", |accounts| {
        let mut window = fable_window(None, None, FAILED_RESET_AT);
        window["unlimited"] = json!(true);
        replace_fable(windows_of(accounts, "claude:max-reported"), window);
    })?;
    let cell = fable_cell(&section, "claude:max-reported")?;
    assert_eq!(cell["hasValue"], false, "{cell}");
    assert_eq!(cell["naText"], "Unavailable", "{cell}");
    Ok(())
}
