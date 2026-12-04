//! M1 (batch 5 review): Home's Antigravity columns are shared across accounts, so one account's
//! extra CLI pool (here Gemini 4 Argon) can be missing from another account. `antigravity-plan#3`
//! in the recorded corpus has exactly that shape; this test makes the second account's only CLI
//! meters passed-reset readings. A passed reset no longer describes the window, so it is not
//! evidence of a live reading: the missing cell must read "Unavailable", never "Not reported"
//! (the JavaScript view's `antigravityHasLiveReading`, web-dashboard/public/antigravity-data.mjs).
use aac_api::home::{HomeView, RowView};
use aac_status::read_context::Envelope;
use aac_views::home::build;
use serde_json::{Value, json};

const POOL: &str = "cli-gemini-argon-wtu-weekly";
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

fn build_case(case: &Value, dashboard: Value) -> Result<HomeView, String> {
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
    build(envelope).map_err(|decline| decline.0.to_string())
}

#[test]
fn a_passed_reset_reading_is_not_live_for_an_extra_pool() -> Result<(), String> {
    let case = case("antigravity-plan#3");
    let mut dashboard = case["dashboard"].clone();
    let accounts = dashboard["accounts"]
        .as_array_mut()
        .ok_or("dashboard.accounts")?;
    let account = accounts
        .iter_mut()
        .find(|account| account["id"] == ACCOUNT)
        .ok_or("the second account")?;
    let windows = account["windows"].as_array_mut().ok_or("account windows")?;
    assert!(!windows.is_empty(), "the account needs CLI meters");
    for window in windows {
        window["resetPassed"] = json!(true);
    }
    let view =
        serde_json::to_value(build_case(&case, dashboard)?).map_err(|error| error.to_string())?;
    let section = view["sections"]
        .as_array()
        .ok_or("sections")?
        .iter()
        .find(|section| section["id"] == "antigravity")
        .ok_or("the antigravity section")?;
    let at = section["columns"]
        .as_array()
        .ok_or("columns")?
        .iter()
        .position(|column| column["key"] == POOL)
        .ok_or("the extra pool column")?;
    let row = section["rows"]
        .as_array()
        .ok_or("rows")?
        .iter()
        .find(|row| row["id"] == ACCOUNT)
        .ok_or("the second account's row")?;
    let cell = &row["cells"].as_array().ok_or("cells")?[at];
    assert_eq!(
        cell["naText"], "Unavailable",
        "a passed-reset meter is not a live reading: {cell}"
    );
    assert_eq!(cell["hasValue"], false, "{cell}");
    Ok(())
}

fn enterprise_quota_row(read_status: &str) -> Result<RowView, String> {
    let case = case("antigravity-plan#9");
    let mut dashboard = case["dashboard"].clone();
    let account_id = "antigravity:profile:workspace";
    let account = dashboard["accounts"]
        .as_array_mut()
        .ok_or("dashboard.accounts")?
        .iter_mut()
        .find(|account| account["id"] == account_id)
        .ok_or("the Enterprise account")?;
    account["status"] = json!(read_status);
    let section = build_case(&case, dashboard)?
        .sections
        .into_iter()
        .find(|section| section.id == "antigravity")
        .ok_or("the Antigravity section")?;
    assert_eq!(section.columns.len(), 4);
    let row = section
        .rows
        .into_iter()
        .find(|row| row.id == account_id)
        .ok_or("the Enterprise row")?;
    assert_eq!(row.cells.len(), 4);
    Ok(row)
}

fn assert_unavailable_enterprise_quota(
    read_status: &str,
    status_label: &str,
) -> Result<(), String> {
    let row = enterprise_quota_row(read_status)?;
    assert_eq!(row.status, status_label);
    for cell in &row.cells {
        assert_eq!(cell.na_text, "Unavailable");
        assert!(!cell.has_value);
        assert_eq!(cell.value_text, "");
    }
    assert!(row.amounts_line.is_empty());
    assert!(row.amounts_runs.is_empty());
    Ok(())
}

#[test]
fn failed_enterprise_quota_is_unavailable() -> Result<(), String> {
    assert_unavailable_enterprise_quota("error", "Refresh failed")
}

#[test]
fn enterprise_quota_requiring_sign_in_is_unavailable() -> Result<(), String> {
    assert_unavailable_enterprise_quota("needs_sign_in", "Sign-in needed")
}

#[test]
fn live_and_cached_enterprise_reads_show_unavailable_cells_and_no_plan_line() -> Result<(), String>
{
    for read_status in ["ok", "cached"] {
        let row = enterprise_quota_row(read_status)?;
        assert!(row.amounts_line.is_empty());
        assert!(row.amounts_runs.is_empty());
        for cell in &row.cells {
            assert_eq!(cell.na_text, "Unavailable");
            assert!(!cell.has_value);
        }
    }
    Ok(())
}

#[test]
fn a_no_quota_enterprise_read_shows_no_sentence_and_no_meter() -> Result<(), String> {
    let row = enterprise_quota_row("no_quota")?;
    assert_eq!(row.status, "No quota");
    assert!(row.amounts_line.is_empty(), "{row:?}");
    assert!(row.amounts_runs.is_empty(), "{row:?}");
    assert!(row.amounts_words.is_empty(), "{row:?}");
    assert!(!row.note.contains("quota on this plan"), "{row:?}");
    assert_eq!(row.cells.len(), 4);
    for cell in &row.cells {
        assert_eq!(cell.na_text, "", "{cell:?}");
        assert!(!cell.has_value, "{cell:?}");
        assert!(cell.key.is_empty(), "{cell:?}");
    }
    Ok(())
}
