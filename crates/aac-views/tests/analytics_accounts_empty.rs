//! M3: a supplied empty dashboard account list stays empty through the quota join.
//! The release 56 script's rule (`analytics-quota.mjs` `quotaAccounts`) was
//! `Array.isArray(ctx.dashboard?.accounts) ? ctx.dashboard.accounts... : [...history.values()]`:
//! history stands in only when the dashboard carries no account list at all. The recorded
//! `7d-default` case holds 13 history accounts and 13 dashboard accounts (13 quota rows in
//! the recorded JS answer), so an explicit `dashboard.accounts=[]` must compose zero
//! current accounts, never the 13 historical ones.
use aac_views::analytics_accounts;
use serde_json::{Value, json};
use std::path::Path;

fn read(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/spec/views/analytics");
    std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The `7d-default` payload and dashboard, with the record's instant.
fn fixture() -> (Value, Value, i64) {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let now = record["now"].as_i64().expect("now");
    let case = record["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|c| c["name"] == "7d-default")
        .expect("the 7d-default case");
    (case["payload"].clone(), case["dashboard"].clone(), now)
}

fn count(payload: &Value, dashboard: Option<&Value>, now: i64) -> usize {
    analytics_accounts::accounts(payload, dashboard, None, now)
        .expect("the join composes")
        .len()
}

#[test]
fn the_full_dashboard_joins_every_history_account() {
    let (payload, dashboard, now) = fixture();
    // The recorded JS answer for this case draws 13 quota rows.
    assert_eq!(count(&payload, Some(&dashboard), now), 13);
}

#[test]
fn an_empty_dashboard_account_list_stays_empty() {
    let (payload, mut dashboard, now) = fixture();
    dashboard["accounts"] = json!([]);
    assert_eq!(
        count(&payload, Some(&dashboard), now),
        0,
        "a supplied empty account list must not repopulate from history"
    );
}

#[test]
fn an_absent_dashboard_uses_the_history() {
    let (payload, dashboard, now) = fixture();
    let full = count(&payload, Some(&dashboard), now);
    assert_eq!(count(&payload, None, now), full);
}

#[test]
fn a_dashboard_without_an_account_list_uses_the_history() {
    let (payload, mut dashboard, now) = fixture();
    let full = count(&payload, Some(&dashboard), now);
    dashboard
        .as_object_mut()
        .expect("a dashboard object")
        .remove("accounts");
    assert_eq!(count(&payload, Some(&dashboard), now), full);
}

#[test]
fn a_null_dashboard_account_list_uses_the_history() {
    let (payload, mut dashboard, now) = fixture();
    let full = count(&payload, Some(&dashboard), now);
    dashboard["accounts"] = Value::Null;
    assert_eq!(count(&payload, Some(&dashboard), now), full);
}
