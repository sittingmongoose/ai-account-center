//! The Analytics quota rows' agenda against the JS composers' own recorded answer
//! (`tests/spec/views/analytics/cases.json`, recorded from the kit fixture at 2026-12-01T00:00:00Z in
//! America/New_York). The record carries the page's format probe and zone offsets, so the composer proves the
//! same style and zone the page did; every word and instant below is the script's answer, never a re-implementation.
use aac_num::intl;
use aac_views::analytics_accounts;
use aac_views::analytics_quota_view::{self, Ctx};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

fn spec_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/spec/views/analytics")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(spec_dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

struct Facts {
    now: i64,
    style: intl::Style,
    zone: intl::Zone,
}

fn facts(record: &Value) -> Facts {
    let probe: Vec<String> = record["probe"]
        .as_array()
        .expect("probe")
        .iter()
        .map(|v| v.as_str().expect("a probe word").to_owned())
        .collect();
    let style = aac_num::intl::proven_style(&probe).expect("the recorded probe proves a style");
    let rows: Vec<[i64; 2]> = record["zone"]["offsets"]
        .as_array()
        .expect("offsets")
        .iter()
        .map(|row| {
            let row = row.as_array().expect("an offset row");
            [
                row[0].as_i64().expect("start"),
                row[1].as_i64().expect("minutes"),
            ]
        })
        .collect();
    let zone = intl::Zone::proven(
        record["zone"]["from"].as_i64().expect("from"),
        record["zone"]["to"].as_i64().expect("to"),
        &rows,
    )
    .expect("the recorded offsets are one ordered window");
    Facts {
        now: record["now"].as_i64().expect("now"),
        style,
        zone,
    }
}

fn accounts_of(case: &Value, now: i64) -> Vec<analytics_accounts::Account> {
    let payload = &case["payload"];
    let dashboard = &case["dashboard"];
    let hidden = analytics_accounts::hidden_providers(Some(dashboard));
    analytics_accounts::accounts(payload, Some(dashboard), Some(&hidden), now)
        .unwrap_or_else(|e| panic!("{}: compose declined ({e:?})", case["name"]))
}

fn first_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (key, av) in x {
                match y.get(key) {
                    Some(bv) => {
                        if let Some(d) = first_diff(av, bv, &format!("{path}.{key}")) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{key}: ours only ({av})")),
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{path}.{k}: JS only ({})", y[k]))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: length {} != {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (av, bv))| first_diff(av, bv, &format!("{path}[{i}]")))
        }
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => None,
        _ if a != b => Some(format!("{path}: {a} != {b}")),
        _ => None,
    }
}

fn same(a: &Value, b: &Value) -> bool {
    first_diff(a, b, "").is_none()
}

#[test]
fn the_agenda_is_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    for case in record["cases"].as_array().expect("cases") {
        let accounts = accounts_of(case, facts.now);
        let agenda =
            analytics_accounts::agenda_view(&accounts, facts.now, &facts.zone, facts.style)
                .unwrap_or_else(|e| panic!("{}: agenda declined ({e:?})", case["name"]));
        let composed = analytics_accounts::agenda_json(&agenda);
        let expected = &case["views"]["agenda"];
        if composed != *expected {
            panic!(
                "{}: the agenda is not the recorded JS answer:\n{}",
                case["name"],
                first_diff(&composed, expected, "agenda").unwrap_or_default()
            );
        }
    }
}

#[test]
fn the_quota_block_is_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    for case in record["cases"].as_array().expect("cases") {
        let page = &case["page"];
        let set = |key: &str| -> HashSet<String> {
            page[key]
                .as_array()
                .expect("a page set")
                .iter()
                .map(|v| v.as_str().expect("an id").to_owned())
                .collect()
        };
        let open = set("open");
        let compare = set("compare");
        let collapsed = set("collapsed");
        let sizes = &page["sizes"];
        let ctx = Ctx {
            now: facts.now,
            dashboard: Some(&case["dashboard"]),
            hidden: None,
            open: &open,
            collapsed: &collapsed,
            focus_width: sizes["focus"]["w"].as_f64(),
            focus_height: sizes["focus"]["h"].as_f64(),
            compare: &compare,
        };
        let view =
            analytics_quota_view::quota_view(&case["payload"], &ctx, &facts.zone, facts.style)
                .unwrap_or_else(|e| panic!("{}: quota declined ({e:?})", case["name"]));
        let expected = &case["views"]["quota"];
        if !same(&view, expected) {
            let labels = |v: &Value| -> Vec<String> {
                v["focus"][0]["labels"]
                    .as_array()
                    .map(|l| {
                        l.iter()
                            .map(|x| {
                                format!(
                                    "{}:{}",
                                    x["text"].as_str().unwrap_or(""),
                                    x["plate"].as_bool().unwrap_or(false) as u8
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            panic!(
                "{}: the quota block is not the recorded JS answer:\n{}\n ours: {:?}\n  JS:  {:?}",
                case["name"],
                first_diff(&view, expected, "quota").unwrap_or_default(),
                labels(&view),
                labels(expected)
            );
        }
    }
}

#[test]
fn the_account_rows_are_the_scripts_own() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    for case in record["cases"].as_array().expect("cases") {
        let accounts = accounts_of(case, facts.now);
        let mut ours: Vec<(String, String)> = accounts
            .iter()
            .map(|a| (a.provider.clone(), a.id.clone()))
            .collect();
        ours.sort();
        let quota = &case["views"]["quota"];
        let mut expected: Vec<(String, String)> = quota["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .flat_map(|g| {
                g["rows"].as_array().expect("rows").iter().map(move |r| {
                    (
                        g["provider"].as_str().expect("provider").to_owned(),
                        r["id"].as_str().expect("id").to_owned(),
                    )
                })
            })
            .collect();
        expected.sort();
        assert_eq!(ours, expected, "{}: the account rows", case["name"]);
    }
}

fn renewal_case(name: &str) -> (i64, Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../aac-http/tests/fixtures/codex-renewal-rows.json");
    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .expect("the renewal fixture parses");
    let row = record["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("{name}: no such renewal case"))["row"]
        .clone();
    (record["now"].as_i64().expect("now"), row)
}

fn quota_row_for(row: &Value, now: i64) -> Value {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let facts = facts(&record);
    let case = &record["cases"][0];
    let dashboard = serde_json::json!({
        "schemaVersion": 1,
        "accounts": [row],
        "settings": {},
    });
    let empty = HashSet::new();
    let ctx = Ctx {
        now,
        dashboard: Some(&dashboard),
        hidden: None,
        open: &empty,
        collapsed: &empty,
        focus_width: None,
        focus_height: None,
        compare: &empty,
    };
    let view = analytics_quota_view::quota_view(&case["payload"], &ctx, &facts.zone, facts.style)
        .unwrap_or_else(|e| panic!("quota declined ({e:?})"));
    view["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .find(|r| r["id"] == row["id"])
        .expect("the account's quota row")
}

#[test]
fn a_rejected_login_that_keeps_its_last_windows_shows_no_current_quota_or_reset() {
    let (now, rejected) = renewal_case("note-failed-dead");
    assert_eq!(rejected["status"], "needs_sign_in");
    assert_eq!(rejected["windows"][0]["usedPercent"], 30);
    let mut signed_in = rejected.clone();
    signed_in["status"] = Value::from("ok");
    let live = quota_row_for(&signed_in, now);
    assert_eq!(live["hasValue"], true);
    assert_eq!(live["valueText"], "30");
    assert_ne!(live["next"], "");
    let row = quota_row_for(&rejected, now);
    assert_eq!(row["hasValue"], false, "{row}");
    assert_eq!(row["valueText"], "", "{row}");
    assert_eq!(row["next"], "", "{row}");
    assert_eq!(row["nextTip"], "", "{row}");
    assert_eq!(row["plan"], live["plan"]);
}

#[test]
fn an_antigravity_plan_without_quota_says_so_in_its_quota_row() {
    let record: Value = serde_json::from_str(&read("cases.json")).expect("cases.json parses");
    let now = record["now"].as_i64().expect("now");
    let no_quota = serde_json::json!({
        "id": "antigravity:profile:free",
        "provider": "antigravity",
        "email": "free@example.test",
        "platform": "ubuntu",
        "status": "no_quota",
        "message": "No Antigravity quota on this plan",
        "fetchedAt": null,
        "sampledAt": null,
        "windows": [],
        "capabilities": {"antigravityProfileId": "free"},
    });
    let row = quota_row_for(&no_quota, now);
    assert_eq!(row["provider"], "antigravity", "{row}");
    assert_eq!(row["na"], "No Antigravity quota on this plan");
    assert_eq!(row["hasValue"], false, "{row}");
    assert_eq!(row["valueText"], "", "{row}");
    assert_eq!(row["next"], "", "{row}");
}
