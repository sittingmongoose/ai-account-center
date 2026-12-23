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

#[test]
fn agy_usage_projects_full_and_weekly_only_accounts_onto_home() -> Result<(), String> {
    let case = case("antigravity-plan#3");
    let mut dashboard = case["dashboard"].clone();
    let windows = [
        ("gemini-5h", "Gemini Models · 5-hour", 21, 300),
        ("gemini-weekly", "Gemini Models · Weekly", 32, 10080),
        ("3p-5h", "Claude and GPT models · 5-hour", 43, 300),
        ("3p-weekly", "Claude and GPT models · Weekly", 54, 10080),
    ]
    .map(|(key, label, used, minutes)| {
        json!({"key": key, "label": label,
        "kind": "rate_limit", "usedPercent": used, "remainingPercent": 100 - used,
        "windowMinutes": minutes, "resetAt": null})
    });
    let mut template = dashboard["accounts"]
        .as_array()
        .ok_or("accounts")?
        .iter()
        .find(|account| account["provider"] == "antigravity")
        .ok_or("Antigravity")?
        .clone();
    template["status"] = json!("ok");
    template["quotaMethod"] = json!("agy-usage");
    let mut full = template.clone();
    full["id"] = json!("antigravity:profile:full");
    full["windows"] = json!(windows);
    let mut weekly = template;
    weekly["id"] = json!("antigravity:profile:weekly");
    weekly["windows"] = json!([windows[1]]);
    let mut legacy = weekly.clone();
    legacy["id"] = json!("antigravity:profile:legacy");
    legacy
        .as_object_mut()
        .ok_or("legacy account")?
        .remove("quotaMethod");
    let mut legacy_cli = windows[1].clone();
    legacy_cli["key"] = json!("cli-gemini-weekly");
    legacy_cli["usedPercent"] = json!(63);
    legacy_cli["remainingPercent"] = json!(37);
    let mut legacy_app = windows[1].clone();
    legacy_app["usedPercent"] = json!(99);
    legacy_app["remainingPercent"] = json!(1);
    legacy["windows"] = json!([legacy_app, legacy_cli]);
    dashboard["accounts"] = json!([full, weekly, legacy]);
    let view = build_case(&case, dashboard.clone())?;
    let section = view
        .sections
        .iter()
        .find(|s| s.id == "antigravity")
        .ok_or("section")?;
    assert_eq!(
        section
            .columns
            .iter()
            .map(|c| (c.key.as_str(), c.short_label.as_str()))
            .collect::<Vec<_>>(),
        [
            ("gemini-5h", "Gemini 5hr"),
            ("gemini-weekly", "Gemini wk"),
            ("3p-5h", "Claude GPT 5hr"),
            ("3p-weekly", "Claude GPT wk")
        ],
    );
    let readings = |id: &str| {
        section.rows.iter().find(|r| r.id == id).map(|row| {
            row.cells
                .iter()
                .map(|c| (c.has_value, c.value_text.clone()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        readings("antigravity:profile:full"),
        Some(
            [21, 32, 43, 54]
                .map(|value| (true, value.to_string()))
                .to_vec()
        )
    );
    assert_eq!(
        readings("antigravity:profile:weekly"),
        Some(vec![
            (false, String::new()),
            (true, "32".into()),
            (false, String::new()),
            (false, String::new()),
        ])
    );
    let legacy_readings = readings("antigravity:profile:legacy").ok_or("legacy readings")?;
    assert_eq!(legacy_readings[1], (true, "63".into()));
    assert_eq!(legacy_readings.iter().filter(|c| c.0).count(), 1);

    dashboard["accounts"] = json!([dashboard["accounts"][1]]);
    let view = build_case(&case, dashboard)?;
    let section = view
        .sections
        .iter()
        .find(|s| s.id == "antigravity")
        .ok_or("weekly section")?;
    assert_eq!(
        section
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        ["gemini-weekly"]
    );
    assert_eq!(section.rows[0].cells[0].value_text, "32");
    Ok(())
}

#[test]
fn agy_usage_extra_pools_follow_the_known_columns() -> Result<(), String> {
    let case = case("antigravity-plan#3");
    let mut dashboard = case["dashboard"].clone();
    let mut template = dashboard["accounts"]
        .as_array()
        .ok_or("accounts")?
        .iter()
        .find(|account| account["provider"] == "antigravity")
        .ok_or("Antigravity")?
        .clone();
    template["id"] = json!("antigravity:profile:extra");
    template["status"] = json!("ok");
    template["quotaMethod"] = json!("agy-usage");
    let window = |key: &str, label: &str, used: i32, minutes: i32| {
        json!({"key": key, "label": label, "kind": "rate_limit", "usedPercent": used,
            "remainingPercent": 100 - used, "windowMinutes": minutes, "resetAt": null})
    };
    let cli_window = |key: &str, label: &str, used: i32, minutes: i32| {
        let mut row = window(key, label, used, minutes);
        row["key"] = json!(format!("cli-{key}"));
        row
    };
    let marked_windows = vec![
        window("gemini-5h", "Gemini Models · 5-hour", 21, 300),
        window("gemini-weekly", "Gemini Models · Weekly", 32, 10080),
        window("3p-5h", "Claude and GPT models · 5-hour", 43, 300),
        window("3p-weekly", "Claude and GPT models · Weekly", 54, 10080),
        window(
            "gemini-argon-wtu-weekly",
            "Gemini 4 Argon · Weekly",
            17,
            10080,
        ),
    ];
    let mut marked = template.clone();
    marked["windows"] = json!(marked_windows);
    dashboard["accounts"] = json!([marked.clone()]);
    let view = build_case(&case, dashboard.clone())?;
    let section = view
        .sections
        .iter()
        .find(|section| section.id == "antigravity")
        .ok_or("marked section")?;
    assert_eq!(
        section
            .columns
            .iter()
            .map(|column| column.key.as_str())
            .collect::<Vec<_>>(),
        [
            "gemini-5h",
            "gemini-weekly",
            "3p-5h",
            "3p-weekly",
            "gemini-argon-wtu-weekly",
        ],
    );
    assert_eq!(
        section.columns[4].label, "Gemini 4 Argon · Weekly",
        "the extra column keeps the window's own label",
    );
    let row = section
        .rows
        .iter()
        .find(|row| row.id == "antigravity:profile:extra")
        .ok_or("marked row")?;
    assert_eq!(row.cells[4].value_text, "17");

    let mut silent = marked;
    let extra = silent["windows"]
        .as_array_mut()
        .ok_or("marked windows")?
        .get_mut(4)
        .ok_or("extra window")?
        .as_object_mut()
        .ok_or("extra object")?;
    extra.remove("usedPercent");
    extra.remove("remainingPercent");
    extra.remove("resetAt");
    dashboard["accounts"] = json!([silent]);
    let view = build_case(&case, dashboard.clone())?;
    let section = view
        .sections
        .iter()
        .find(|section| section.id == "antigravity")
        .ok_or("silent section")?;
    let row = section
        .rows
        .iter()
        .find(|row| row.id == "antigravity:profile:extra")
        .ok_or("silent row")?;
    let cell = &row.cells[4];
    assert!(!cell.has_value, "{cell:?}");
    assert_eq!(cell.value_text, "", "{cell:?}");
    assert_eq!(cell.na_text, "Unavailable", "{cell:?}");
    assert_eq!(cell.reset, "", "{cell:?}");
    assert_eq!(cell.reset_exact, "", "{cell:?}");

    let mut legacy = template;
    legacy
        .as_object_mut()
        .ok_or("legacy account")?
        .remove("quotaMethod");
    legacy["windows"] = json!([
        cli_window("gemini-5h", "Gemini Models · 5-hour", 21, 300),
        cli_window("gemini-weekly", "Gemini Models · Weekly", 32, 10080),
        cli_window("3p-5h", "Claude and GPT models · 5-hour", 43, 300),
        cli_window("3p-weekly", "Claude and GPT models · Weekly", 54, 10080),
        window(
            "gemini-argon-wtu-weekly",
            "Gemini 4 Argon · Weekly",
            17,
            10080
        ),
    ]);
    dashboard["accounts"] = json!([legacy]);
    let view = build_case(&case, dashboard)?;
    let section = view
        .sections
        .iter()
        .find(|section| section.id == "antigravity")
        .ok_or("legacy section")?;
    assert_eq!(
        section
            .columns
            .iter()
            .map(|column| column.key.as_str())
            .collect::<Vec<_>>(),
        [
            "cli-gemini-5h",
            "cli-gemini-weekly",
            "cli-3p-5h",
            "cli-3p-weekly",
        ],
    );
    Ok(())
}

fn agy_home_accounts(accounts: Value) -> Result<aac_api::home::SectionView, String> {
    let case = case("antigravity-plan#3");
    let mut dashboard = case["dashboard"].clone();
    dashboard["accounts"] = accounts;
    build_case(&case, dashboard)?
        .sections
        .into_iter()
        .find(|section| section.id == "antigravity")
        .ok_or_else(|| "missing Antigravity section".into())
}

#[test]
fn agy_home_mixed_rows_keep_only_legacy_cli_extras_in_legacy_cells() -> Result<(), String> {
    let legacy = json!({"id":"legacy", "provider":"antigravity", "status":"ok", "windows":[
        {"key":"cli-gemini-weekly","label":"Gemini Models · Weekly","usedPercent":37},
        {"key":"cli-legacy-first","label":"First CLI pool","usedPercent":72},
        {"key":"cli-legacy-second","label":"Second CLI pool","usedPercent":82},
        {"key":"agy-extra-first","label":"Not a CLI reading","usedPercent":98}
    ]});
    let marked = json!({"id":"marked", "provider":"antigravity", "status":"ok", "quotaMethod":"agy-usage", "windows":[
        {"key":"gemini-weekly","label":"Gemini Models · Weekly","usedPercent":21},
        {"key":"agy-extra-first","label":"First agy pool","usedPercent":92.75},
        {"key":"agy-extra-second","label":"Second agy pool"}
    ]});
    let alone = agy_home_accounts(json!([legacy]))?;
    let mixed = agy_home_accounts(json!([legacy, marked]))?;
    let index = |key: &str| mixed.columns.iter().position(|column| column.key == key);
    let first = index("agy-extra-first").ok_or("first agy extra")?;
    let second = index("agy-extra-second").ok_or("second agy extra")?;
    assert!(first >= 4 && second > first);
    for i in [first, second] {
        let cell = &mixed.rows[0].cells[i];
        assert!(
            cell.key.is_empty()
                && !cell.has_value
                && cell.value.is_none()
                && cell.na_text.is_empty()
        );
    }
    for (column, before) in alone.columns.iter().zip(&alone.rows[0].cells).skip(4) {
        let after = &mixed.rows[0].cells[index(&column.key).ok_or("legacy extra")?];
        assert_eq!(
            (&before.key, &before.value_text, &before.na_text),
            (&after.key, &after.value_text, &after.na_text)
        );
    }
    assert_eq!(mixed.rows[1].cells[first].value_text, "92.75");
    assert_eq!(mixed.rows[1].cells[second].na_text, "Unavailable");
    Ok(())
}

#[test]
fn agy_home_extra_captions_use_snapshot_labels_at_both_sizes() -> Result<(), String> {
    let section = agy_home_accounts(json!([{
        "id":"marked", "provider":"antigravity", "status":"ok", "quotaMethod":"agy-usage", "windows":[
            {"key":"gemini-weekly","label":"Gemini Models · Weekly","usedPercent":21},
            {"key":"cli-per-widget-weekly","label":"Widget model family · Weekly","windowMinutes":10080,"usedPercent":39},
            {"key":"seven_day_custom","label":"Custom model family · Weekly","windowMinutes":10080,"usedPercent":49},
            {"key":"other-pool","label":"","usedPercent":59}
        ]
    }]))?;
    assert_eq!(
        section.columns[1..]
            .iter()
            .map(|c| (c.key.as_str(), c.label.as_str(), c.short_label.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "cli-per-widget-weekly",
                "Widget model family · Weekly",
                "Widget model family · Weekly"
            ),
            (
                "seven_day_custom",
                "Custom model family · Weekly",
                "Custom model family · Weekly"
            ),
            ("other-pool", "Usage", "Usage"),
        ]
    );
    Ok(())
}

#[test]
fn agy_home_excludes_key_only_and_typed_non_meters() -> Result<(), String> {
    let section = agy_home_accounts(json!([{
        "id":"marked", "provider":"antigravity", "status":"ok", "quotaMethod":"agy-usage", "windows":[
            {"key":"gemini-weekly","label":"Gemini Models · Weekly","usedPercent":21},
            {"label":"No key","usedPercent":12},
            {"key":"session_reset_allowance","label":"Resets","unit":"resets","limit":4,"remaining":3},
            {"key":"credits","label":"Credits","kind":"balance","remaining":9},
            {"key":"overage","label":"Overage","kind":"extra_usage","usedPercent":12},
            {"key":"spend","label":"Spend","kind":"spend","usedPercent":17}
        ]
    }]))?;
    assert_eq!(
        section
            .columns
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        ["gemini-weekly"]
    );
    assert_eq!(section.rows[0].cells.len(), 1);
    Ok(())
}

#[test]
fn a_reading_from_a_t3_sign_in_on_another_computer_fills_its_home_row() -> Result<(), String> {
    let windows =
        |prefix: &str, used: [i32; 4]| {
            let names = [
                ("gemini-5h", "Gemini Models · 5-hour", 300),
                ("gemini-weekly", "Gemini Models · Weekly", 10080),
                ("3p-5h", "Claude and GPT models · 5-hour", 300),
                ("3p-weekly", "Claude and GPT models · Weekly", 10080),
            ];
            json!(names.iter().zip(used).map(|((key, label, minutes), used)| json!({
            "key": format!("{prefix}{key}"), "label": label, "kind": "rate_limit",
            "usedPercent": used, "remainingPercent": 100 - used, "windowMinutes": minutes,
            "resetAt": null
        })).collect::<Vec<_>>())
        };
    let vm = json!({"id":"antigravity:profile:vm", "provider":"antigravity", "status":"ok",
        "quotaMethod":"agy-usage", "windows": windows("", [11, 12, 13, 14])});
    let fallback = json!({"id":"antigravity:profile:t3", "provider":"antigravity", "status":"ok",
        "quotaMethod":"agy-usage", "source":"Verified quota on 1070ti (fallback)",
        "windows": windows("cli-", [21, 22, 23, 24])});
    for accounts in [json!([vm, fallback]), json!([fallback])] {
        let section = agy_home_accounts(accounts.clone())?;
        assert_eq!(
            section
                .columns
                .iter()
                .map(|column| column.key.as_str())
                .collect::<Vec<_>>(),
            ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"],
            "{accounts}"
        );
        let row = section
            .rows
            .iter()
            .find(|row| row.id == "antigravity:profile:t3")
            .ok_or("the fallback row")?;
        assert_eq!(
            row.cells
                .iter()
                .map(|cell| cell.value_text.as_str())
                .collect::<Vec<_>>(),
            ["21", "22", "23", "24"],
            "{accounts}"
        );
    }
    let mut unmarked = fallback;
    unmarked
        .as_object_mut()
        .ok_or("fallback account")?
        .remove("quotaMethod");
    let section = agy_home_accounts(json!([unmarked]))?;
    assert_eq!(
        section.rows[0]
            .cells
            .iter()
            .filter(|cell| cell.has_value)
            .count(),
        4,
        "a reading that lost its method still shows by its cli- names"
    );
    Ok(())
}

const SHARED_ROWS: &str = include_str!("../../../tests/fixtures/tray-shared-rows.json");

fn shared_rows() -> Result<Value, String> {
    serde_json::from_str(SHARED_ROWS).map_err(|error| error.to_string())
}

fn shared_home(accounts: Vec<Value>) -> Result<Value, String> {
    let case = case("antigravity-plan#9");
    let mut dashboard = case["dashboard"].clone();
    dashboard["accounts"] = Value::Array(accounts);
    let view = build_case(&case, dashboard)?;
    serde_json::to_value(view).map_err(|error| error.to_string())
}

fn antigravity_section(view: &Value) -> Result<&Value, String> {
    view["sections"]
        .as_array()
        .ok_or("sections")?
        .iter()
        .find(|section| section["id"] == "antigravity")
        .ok_or_else(|| "the antigravity section".to_string())
}

fn row_by_id<'a>(section: &'a Value, id: &str) -> Result<&'a Value, String> {
    section["rows"]
        .as_array()
        .ok_or("rows")?
        .iter()
        .find(|row| row["id"] == id)
        .ok_or_else(|| format!("row {id}"))
}

#[test]
fn shared_producer_antigravity_rows_follow_the_status_rule() -> Result<(), String> {
    let shared = shared_rows()?;
    let agy = &shared["antigravity"];
    let failed_row = agy["failed"].clone();
    let no_quota_row = agy["noQuota"].clone();
    let live_row = agy["live"].clone();
    assert!(failed_row.get("quotaMethod").is_none(), "{failed_row}");
    assert!(no_quota_row.get("quotaMethod").is_none(), "{no_quota_row}");
    assert_eq!(failed_row["status"], "unavailable");
    assert_eq!(no_quota_row["status"], "no_quota");

    let failed = shared_home(vec![failed_row.clone()])?;
    let failed_section = antigravity_section(&failed)?;
    let columns = failed_section["columns"].as_array().ok_or("columns")?;
    assert_eq!(
        columns
            .iter()
            .map(|column| column["key"].as_str().unwrap_or(""))
            .collect::<Vec<_>>(),
        ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]
    );
    let failed_row_view = row_by_id(failed_section, failed_row["id"].as_str().ok_or("id")?)?;
    let cells = failed_row_view["cells"].as_array().ok_or("cells")?;
    assert_eq!(cells.len(), 4);
    for cell in cells {
        assert_eq!(cell["naText"], "Unavailable", "{cell}");
        assert_eq!(cell["hasValue"], false, "{cell}");
        assert_eq!(cell["valueText"], "", "{cell}");
    }
    assert_eq!(failed_row_view["status"], "Unavailable");

    let no_quota = shared_home(vec![no_quota_row.clone()])?;
    let no_quota_section = antigravity_section(&no_quota)?;
    assert_eq!(
        no_quota_section["columns"]
            .as_array()
            .ok_or("columns")?
            .len(),
        0
    );
    let no_quota_row_view = row_by_id(no_quota_section, no_quota_row["id"].as_str().ok_or("id")?)?;
    assert_eq!(no_quota_row_view["status"], "No quota");
    assert_eq!(
        no_quota_row_view["cells"].as_array().ok_or("cells")?.len(),
        0
    );

    let mut failed_beside_row = failed_row.clone();
    failed_beside_row["id"] = json!("antigravity:profile:beta");
    failed_beside_row["label"] = json!("beta@example.test");
    failed_beside_row["email"] = json!("beta@example.test");
    let live_failed = shared_home(vec![live_row.clone(), failed_beside_row.clone()])?;
    let live_failed_section = antigravity_section(&live_failed)?;
    assert_eq!(
        live_failed_section["columns"]
            .as_array()
            .ok_or("columns")?
            .iter()
            .map(|column| column["key"].as_str().unwrap_or(""))
            .collect::<Vec<_>>(),
        ["gemini-5h", "gemini-weekly"]
    );
    let live = row_by_id(live_failed_section, live_row["id"].as_str().ok_or("id")?)?;
    assert_eq!(live["cells"][0]["valueText"], "21");
    assert_eq!(live["cells"][1]["valueText"], "32");
    let failed_beside = row_by_id(
        live_failed_section,
        failed_beside_row["id"].as_str().ok_or("id")?,
    )?;
    assert_eq!(failed_beside["cells"].as_array().ok_or("cells")?.len(), 2);
    for cell in failed_beside["cells"].as_array().ok_or("cells")? {
        assert_eq!(cell["naText"], "Unavailable", "{cell}");
        assert_eq!(cell["hasValue"], false, "{cell}");
    }

    let mut no_quota_beside_row = no_quota_row.clone();
    no_quota_beside_row["id"] = json!("antigravity:profile:gamma");
    no_quota_beside_row["label"] = json!("gamma@example.test");
    no_quota_beside_row["email"] = json!("gamma@example.test");
    let live_no_quota = shared_home(vec![live_row, no_quota_beside_row.clone()])?;
    let live_no_quota_section = antigravity_section(&live_no_quota)?;
    assert_eq!(
        live_no_quota_section["columns"]
            .as_array()
            .ok_or("columns")?
            .iter()
            .map(|column| column["key"].as_str().unwrap_or(""))
            .collect::<Vec<_>>(),
        ["gemini-5h", "gemini-weekly"]
    );
    let none_beside = row_by_id(
        live_no_quota_section,
        no_quota_beside_row["id"].as_str().ok_or("id")?,
    )?;
    let none_cells = none_beside["cells"].as_array().ok_or("cells")?;
    assert_eq!(none_cells.len(), 2);
    for cell in none_cells {
        assert_eq!(cell["key"], "", "{cell}");
        assert_eq!(cell["naText"], "", "{cell}");
        assert_eq!(cell["hasValue"], false, "{cell}");
    }
    Ok(())
}

#[test]
fn shared_muse_and_cursor_unlimited_windows_are_amounts() -> Result<(), String> {
    let shared = shared_rows()?;
    for provider in ["muse", "cursor"] {
        let all_row = shared["unlimited"][provider]["all"].clone();
        let one_row = shared["unlimited"][provider]["one"].clone();
        let all = shared_home(vec![all_row])?;
        let all_card = all["cards"]
            .as_array()
            .ok_or("cards")?
            .iter()
            .find(|card| card["provider"] == provider)
            .ok_or_else(|| format!("{provider} all card"))?;
        assert_eq!(all_card["meters"].as_array().ok_or("meters")?.len(), 0);
        assert_eq!(all_card["note"], "");
        let all_amounts = all_card["amounts"].as_array().ok_or("amounts")?;
        assert_eq!(
            all_amounts
                .iter()
                .map(|amount| amount["value"].as_str().unwrap_or(""))
                .collect::<Vec<_>>(),
            ["Unlimited", "Unlimited"],
            "{all_card}"
        );

        let one = shared_home(vec![one_row])?;
        let one_card = one["cards"]
            .as_array()
            .ok_or("cards")?
            .iter()
            .find(|card| card["provider"] == provider)
            .ok_or_else(|| format!("{provider} one card"))?;
        let meters = one_card["meters"].as_array().ok_or("meters")?;
        assert_eq!(meters.len(), 1, "{one_card}");
        assert_eq!(meters[0]["valueText"], "32", "{one_card}");
        let amounts = one_card["amounts"].as_array().ok_or("amounts")?;
        assert_eq!(
            amounts
                .iter()
                .map(|amount| amount["value"].as_str().unwrap_or(""))
                .collect::<Vec<_>>(),
            ["Unlimited"],
            "{one_card}"
        );
        assert_eq!(one_card["note"], "");
    }
    Ok(())
}

#[test]
fn an_unlimited_pool_is_not_a_home_meter_column() -> Result<(), String> {
    let accounts = |unlimited: bool| {
        json!([{
            "id": "marked", "provider": "antigravity", "status": "ok",
            "quotaMethod": "agy-usage", "windows": [
                {"key": "gemini-5h", "label": "Gemini Models · 5-hour",
                 "usedPercent": 21, "windowMinutes": 300, "unlimited": unlimited},
                {"key": "gemini-weekly", "label": "Gemini Models · Weekly",
                 "usedPercent": 32, "windowMinutes": 10080}
            ]
        }])
    };
    let hidden = agy_home_accounts(accounts(true))?;
    assert_eq!(
        hidden
            .columns
            .iter()
            .map(|column| column.key.as_str())
            .collect::<Vec<_>>(),
        ["gemini-weekly"]
    );
    assert_eq!(hidden.rows[0].cells.len(), 1);
    assert_eq!(hidden.rows[0].cells[0].value_text, "32");
    let shown = agy_home_accounts(accounts(false))?;
    assert_eq!(
        shown
            .columns
            .iter()
            .map(|column| column.key.as_str())
            .collect::<Vec<_>>(),
        ["gemini-5h", "gemini-weekly"]
    );
    assert_eq!(shown.rows[0].cells[0].value_text, "21");
    Ok(())
}
