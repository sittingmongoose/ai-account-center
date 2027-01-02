pub mod poll;
mod profile_rows;
pub(crate) mod step3_static;
pub(crate) mod tool_inventory;

pub(crate) use step3_static::{
    Delivered, Static, project as project_static, token as static_token,
};

use aac_views::{decline::Decline, js::parse_date};
use serde::Deserialize;
use serde_json::{Map, Value, json};

const MIN_TTL: i64 = 30_000;
const MAX_TTL: i64 = 300_000;
pub(super) const STAMPS: [&str; 3] = ["accessExpiresAt", "refreshExpiresAt", "loggedOutAt"];
const RENEWAL_FIELDS: [&str; 7] = [
    "email",
    "autoRenew",
    "renewFrom",
    "lastRenewAt",
    "lastResult",
    "nextVerifyAt",
    "reverts",
];

fn time(value: &Value) -> Result<Option<i64>, Decline> {
    match value.as_str() {
        Some(stamp) => parse_date(stamp).map_err(|_| Decline::Date),
        None => Ok(None),
    }
}

fn is_live(row: &Value) -> bool {
    matches!(row["state"].as_str(), Some("ok" | "warn" | "critical"))
}

/// Whether a live row's observable deadline crossed after its host read.
pub fn crossed(row: &Value, since: i64, now: i64) -> Result<bool, Decline> {
    if !is_live(row) {
        return Ok(false);
    }
    let end = time(&row["loggedOutAt"])?;
    let refresh = time(&row["refreshExpiresAt"])?;
    let access = time(&row["accessExpiresAt"])?;
    let passed = |at: Option<i64>| at.is_some_and(|at| at <= now);
    let crossing = |at: Option<i64>| at.is_some_and(|at| at > since && at <= now);
    Ok(passed(end) || (end.is_none() && passed(refresh)) || crossing(access) || crossing(refresh))
}

/// Normalize concurrent host reports collected on different clocks and calculate the cache TTL.
pub fn settle(
    mut machines: Map<String, Value>,
    since: i64,
    now: i64,
) -> Result<(Value, i64), Decline> {
    machines.entry("ubuntu").or_insert_with(|| {
        json!([{
            "name":"ubuntu", "provider":"claude", "platform":"ubuntu", "machine":"ubuntu",
            "state":"unavailable", "fixCommand":"",
            "error":"no collection route from this host"
        }])
    });
    let mut changed = false;
    let mut earliest = i64::MAX;
    for rows in machines.values_mut() {
        for row in rows.as_array_mut().ok_or(Decline::Shape)? {
            if crossed(row, since, now)? {
                row["state"] = json!("unavailable");
                for stamp in STAMPS {
                    row[stamp] = Value::Null;
                }
                row["error"] = json!("sign-in state changed during collection; recheck pending");
                changed = true;
            } else {
                for stamp in STAMPS {
                    if let Some(at) = time(&row[stamp])?.filter(|at| *at > now) {
                        earliest = earliest.min(at);
                    }
                }
            }
        }
    }
    let ttl = if changed {
        MIN_TTL
    } else {
        earliest.saturating_sub(now).clamp(MIN_TTL, MAX_TTL)
    };
    Ok((Value::Object(machines), ttl))
}

fn copy_renewal(row: &mut Map<String, Value>, renewal: &Value) -> Result<(), Decline> {
    let renewal = renewal.as_object().ok_or(Decline::Shape)?;
    for field in RENEWAL_FIELDS {
        if let Some(value) = renewal.get(field) {
            row.insert(field.to_owned(), value.clone());
        }
    }
    Ok(())
}

fn renewed(row: &Value, host: &str, now: i64, collector: Option<&Value>) -> Result<Value, Decline> {
    let end = time(&row["logoutAt"])?;
    let token_row = collector
        .and_then(|collector| collector["staticToken"].as_str())
        .is_some_and(|token| !token.is_empty())
        && row["usesSettingsToken"] != true;
    let end = if token_row { None } else { end };
    let state = match row["state"].as_str() {
        Some("logged_out" | "no_refresh_token") if token_row => "unavailable",
        Some("logged_out" | "no_refresh_token") => "logged_out",
        Some("ok") => match end.map(|end| end.saturating_sub(now)) {
            Some(delta) if delta <= 0 => "logged_out",
            Some(delta) if delta < 4 * 3_600_000 => "critical",
            Some(delta) if delta < 24 * 3_600_000 => "warn",
            _ => "ok",
        },
        _ => "unavailable",
    };
    let mut profile = json!({
        "name": row["profile"], "provider": "claude", "platform": host, "machine": host,
        "accessExpiresAt": null,
        "refreshExpiresAt": if token_row { Value::Null } else { row["signInEndsAt"].clone() },
        "loggedOutAt": if token_row { Value::Null } else { row["logoutAt"].clone() },
        "state": state, "fixCommand": "",
    });
    copy_renewal(profile.as_object_mut().ok_or(Decline::Internal)?, row)?;
    if let Some(collector) = collector {
        if state == "unavailable"
            && let Some(error) = collector["error"].as_str().filter(|text| !text.is_empty())
        {
            profile["error"] = json!(error);
        }
        if collector["settingsWarning"].as_str() == Some(aac_files::claude_settings::UNSAFE_ERROR) {
            profile["settingsWarning"] = json!(aac_files::claude_settings::UNSAFE_ERROR);
        } else if let Some(token) = collector["staticToken"]
            .as_str()
            .filter(|text| !text.is_empty())
        {
            profile["staticToken"] = json!(token);
        }
    }
    if token_row && time(&row["signInEndsAt"])?.is_some() {
        profile["savedLoginEndsAt"] = row["signInEndsAt"].clone();
    }
    Ok(profile)
}

/// Merge the current renewal report. A host the runner read replaces its Claude rows, keeping the
/// reason and the delivered token this computer's own scan found for the same profile. An
/// unsuccessfully read host keeps its collector rows and gets matching renewal annotations.
pub fn merge_renewal(
    mut machines: Map<String, Value>,
    renewal: &Value,
    now: i64,
) -> Result<Map<String, Value>, Decline> {
    if renewal.is_null() || renewal["stale"] == true {
        return Ok(machines);
    }
    let hosts = renewal["hosts"].as_array().ok_or(Decline::Shape)?;
    let rows = renewal["signIns"].as_array().ok_or(Decline::Shape)?;
    let mut by_host = Map::new();
    for row in rows {
        let host = row["host"].as_str().ok_or(Decline::Shape)?;
        let entry = by_host.entry(host).or_insert_with(|| json!([]));
        entry
            .as_array_mut()
            .ok_or(Decline::Internal)?
            .push(row.clone());
    }
    for (host, collection) in by_host {
        let entries = collection.as_array().ok_or(Decline::Internal)?;
        let read_ok = hosts.iter().any(|row| {
            row["host"] == host && (row["error"].is_null() || row["error"].as_str() == Some(""))
        });
        if read_ok {
            let collector = machines
                .get(&host)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let scanned = |r: &Value| {
                let name = r["profile"].as_str().unwrap_or("");
                collector
                    .iter()
                    .find(|row| row["provider"] == "claude" && row["name"] == name)
                    .cloned()
            };
            let mut result = entries
                .iter()
                .map(|r| renewed(r, &host, now, scanned(r).as_ref()))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(others) = machines.get(&host).and_then(Value::as_array) {
                result.extend(
                    others
                        .iter()
                        .filter(|r| {
                            r["provider"] != "claude"
                                || r["error"].as_str()
                                    == Some(aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP)
                        })
                        .cloned(),
                );
            }
            machines.insert(host, Value::Array(result));
        } else if let Some(rows) = machines.get_mut(&host).and_then(Value::as_array_mut) {
            for row in rows {
                if let Some(entry) = entries.iter().find(|entry| entry["profile"] == row["name"]) {
                    copy_renewal(row.as_object_mut().ok_or(Decline::Shape)?, entry)?;
                }
            }
        }
    }
    Ok(machines)
}

pub(crate) fn answer(bytes: &[u8]) -> Result<Value, Decline> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Settle {
        machines: Map<String, Value>,
        collected_at: i64,
        now: i64,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Merge {
        machines: Map<String, Value>,
        renewal: Value,
        now: i64,
    }
    if let Ok(p) =
        crate::json_object::from_slice::<Settle>(bytes, &["machines", "collectedAt", "now"])
    {
        let (machines, ttl) = settle(p.machines, p.collected_at, p.now)?;
        return Ok(json!({"machines":machines,"ttlMs":ttl}));
    }
    let p: Merge = crate::json_object::from_slice(bytes, &["machines", "renewal", "now"])
        .map_err(|_| Decline::Shape)?;
    Ok(json!({"machines":merge_renewal(p.machines, &p.renewal, p.now)?}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: i64 = 1_767_225_600_000;

    #[test]
    fn a_tokens_row_in_usage_json_carries_no_end_of_the_saved_login() {
        let input = json!({
            "machines": {"mac": [{
                "name": "party", "machine": "mac", "platform": "mac", "provider": "claude",
                "state": "ok", "fixCommand": "", "loggedOutAt": null,
                "staticToken": "sha256:b5d781900a1859d1"
            }]},
            "renewal": {
                "stale": false,
                "hosts": [{"host": "mac", "error": null}],
                "signIns": [{"profile": "party", "host": "mac", "state": "ok",
                             "logoutAt": "2026-12-01T00:00:00Z",
                             "signInEndsAt": "2026-12-01T00:00:00Z", "autoRenew": true}]
            },
            "now": AT
        });
        let answer = answer(input.to_string().as_bytes()).expect("merge");
        let row = &answer["machines"]["mac"][0];
        assert_eq!(row["staticToken"], "sha256:b5d781900a1859d1");
        assert_eq!(row["loggedOutAt"], serde_json::Value::Null, "{row}");
        assert_eq!(row["refreshExpiresAt"], serde_json::Value::Null, "{row}");
        assert_eq!(row["savedLoginEndsAt"], "2026-12-01T00:00:00Z", "{row}");
        assert_eq!(row["state"], "ok", "{row}");
    }

    #[test]
    fn settle_downgrades_a_crossed_row_and_adds_the_missing_ubuntu_route() {
        let input = json!({
            "machines": {"mac": [{
                "name": "fixture", "machine": "mac", "platform": "mac",
                "provider": "claude", "state": "ok", "fixCommand": "",
                "accessExpiresAt": "2026-01-01T00:00:01.000Z"
            }]},
            "collectedAt": AT,
            "now": AT + 5000
        });
        let answer = answer(input.to_string().as_bytes()).expect("settle");
        assert_eq!(
            answer,
            json!({
                "machines": {
                    "mac": [{
                        "name": "fixture", "machine": "mac", "platform": "mac",
                        "provider": "claude", "state": "unavailable", "fixCommand": "",
                        "accessExpiresAt": null, "refreshExpiresAt": null, "loggedOutAt": null,
                        "error": "sign-in state changed during collection; recheck pending"
                    }],
                    "ubuntu": [{
                        "name": "ubuntu", "provider": "claude", "platform": "ubuntu",
                        "machine": "ubuntu", "state": "unavailable", "fixCommand": "",
                        "error": "no collection route from this host"
                    }]
                },
                "ttlMs": 30_000
            })
        );
    }

    #[test]
    fn merge_replaces_a_read_host_and_annotates_an_unread_one() {
        let row = json!({
            "name": "fixture", "machine": "mac", "platform": "mac",
            "provider": "claude", "state": "ok", "fixCommand": "",
            "accessExpiresAt": null, "refreshExpiresAt": null, "loggedOutAt": null
        });
        let input = json!({
            "machines": {"mac": [row.clone()], "windows": [{
                "name": "fixture", "machine": "windows", "platform": "windows",
                "provider": "claude", "state": "ok", "fixCommand": "",
                "accessExpiresAt": null, "refreshExpiresAt": null, "loggedOutAt": null
            }]},
            "renewal": {
                "stale": false,
                "hosts": [{"host": "mac", "error": null}, {"host": "windows", "error": "unavailable"}],
                "signIns": [
                    {"profile": "fixture", "host": "mac", "state": "ok", "logoutAt": null,
                     "signInEndsAt": null, "email": "fixture@example.test", "autoRenew": true},
                    {"profile": "fixture", "host": "windows", "state": "logged_out",
                     "logoutAt": null, "signInEndsAt": null, "autoRenew": false}
                ]
            },
            "now": AT
        });
        let answer = answer(input.to_string().as_bytes()).expect("merge");
        let mac = &answer["machines"]["mac"][0];
        assert_eq!(mac["name"], "fixture");
        assert_eq!(mac["email"], "fixture@example.test");
        assert_eq!(mac["autoRenew"], true);
        assert_eq!(mac["state"], "ok");
        let windows = &answer["machines"]["windows"][0];
        assert_eq!(windows["autoRenew"], false);
        assert_eq!(windows["state"], "ok");
    }

    #[test]
    fn a_stale_renewal_report_leaves_the_collected_rows_alone() {
        let input = json!({
            "machines": {"mac": []},
            "renewal": {"stale": true, "hosts": [], "signIns": []},
            "now": AT
        });
        let answer = answer(input.to_string().as_bytes()).expect("merge");
        assert_eq!(answer, json!({"machines": {"mac": []}}));
    }

    #[test]
    fn the_merge_keeps_the_reason_the_scan_found_and_the_token_it_saw() {
        let input = json!({
            "machines": {"mac": [{
                "name": "party", "machine": "mac", "platform": "mac", "provider": "claude",
                "state": "unavailable", "fixCommand": "",
                "error": "credentials file missing or unreadable",
                "staticToken": "sha256:b5d781900a1859d1"
            }]},
            "renewal": {
                "stale": false,
                "hosts": [{"host": "mac", "error": null}],
                "signIns": [{"profile": "party", "host": "mac", "state": "not_signed_in",
                             "logoutAt": null, "signInEndsAt": null, "autoRenew": false}]
            },
            "now": AT
        });
        let answer = answer(input.to_string().as_bytes()).expect("merge");
        let row = &answer["machines"]["mac"][0];
        assert_eq!(row["state"], "unavailable");
        assert_eq!(row["error"], "credentials file missing or unreadable");
        assert_eq!(row["staticToken"], "sha256:b5d781900a1859d1");
    }

    #[test]
    fn a_row_that_runs_on_a_token_never_takes_logged_out_from_the_saved_login() {
        let saved_login = json!({"profile": "token-row", "host": "mac", "state": "logged_out",
                     "logoutAt": "2026-12-01T00:00:00Z", "signInEndsAt": "2026-12-01T00:00:00Z",
                     "autoRenew": false});
        let with_token = json!({
            "machines": {"mac": [{
                "name": "token-row", "machine": "mac", "platform": "mac", "provider": "claude",
                "state": "ok", "fixCommand": "", "staticToken": "sha256:0123456789abcdef"
            }]},
            "renewal": {"stale": false, "hosts": [{"host": "mac", "error": null}],
                        "signIns": [saved_login.clone()]},
            "now": AT
        });
        let merged = answer(with_token.to_string().as_bytes()).expect("merge");
        let row = &merged["machines"]["mac"][0];
        assert_eq!(
            row["state"], "unavailable",
            "the token's own reading has not arrived: {row}"
        );
        assert_eq!(row["loggedOutAt"], Value::Null);

        let without_token = json!({
            "machines": {"mac": [{
                "name": "token-row", "machine": "mac", "platform": "mac", "provider": "claude",
                "state": "ok", "fixCommand": ""
            }]},
            "renewal": {"stale": false, "hosts": [{"host": "mac", "error": null}],
                        "signIns": [saved_login]},
            "now": AT
        });
        let plain = answer(without_token.to_string().as_bytes()).expect("merge");
        assert_eq!(
            plain["machines"]["mac"][0]["state"], "logged_out",
            "a row with no token still reads its saved login"
        );
    }

    #[test]
    fn a_live_report_row_keeps_no_reason_from_the_scan() {
        let input = json!({
            "machines": {"windows": [{
                "name": "gmail", "machine": "windows", "platform": "windows", "provider": "claude",
                "state": "unavailable", "fixCommand": "",
                "error": "credentials file missing or unreadable"
            }]},
            "renewal": {
                "stale": false,
                "hosts": [{"host": "windows", "error": null}],
                "signIns": [{"profile": "gmail", "host": "windows", "state": "ok",
                             "logoutAt": "2026-12-01T00:00:00Z", "signInEndsAt": "2026-12-01T00:00:00Z",
                             "autoRenew": true}]
            },
            "now": AT
        });
        let answer = answer(input.to_string().as_bytes()).expect("merge");
        let row = &answer["machines"]["windows"][0];
        assert_eq!(row["state"], "ok");
        assert!(row.get("error").is_none(), "{row}");
    }

    #[cfg(windows)]
    fn run_icacls(path: &std::path::Path, args: &[&str]) -> std::io::Result<()> {
        let output = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "icacls {:?} failed: stdout={} stderr={}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        Ok(())
    }

    #[cfg(windows)]
    fn write_admin_owned_settings(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write as _;
        {
            let mut file = aac_files::windows_acl::create_owner_only(path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        run_icacls(path, &["/grant", "*S-1-5-18:F", "*S-1-5-32-544:F"])?;
        run_icacls(path, &["/setowner", "*S-1-5-32-544"])?;
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_settings_token_without_credentials_reads_as_delivered_signin() {
        let home = tempfile::tempdir().expect("tempdir");
        let profile = home.path().join(".claude-t3").join("party");
        std::fs::create_dir_all(&profile).expect("profile dir");
        let token = "sk-ant-oat01-TESTONLY-r74-windows-http";
        let body = serde_json::to_vec(&json!({
            "env": { "CLAUDE_CODE_OAUTH_TOKEN": token }
        }))
        .expect("serialize settings");
        write_admin_owned_settings(&profile.join("settings.json"), &body).expect("write settings");
        let fingerprint = aac_files::credential::fingerprint(token);
        let payload =
            json!({"protocol":1,"verb":"signin-expiry","id":"windows-static","deadlineMs":1000,
            "args":{"home":home.path(),"nowMs":1800000000123_i64}})
            .to_string()
                + "\n";
        let mut output = Vec::new();
        let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
            .await
            .expect("agent run");
        assert_eq!(code, 0);
        let text = String::from_utf8(output).expect("utf8 event");
        assert!(!text.contains(token), "{text}");
        let event: Value = serde_json::from_str(&text).expect("agent event");
        let rows = profile_rows::profiles(&event["value"], "windows").expect("profiles");
        let row = rows
            .iter()
            .find(|row| row["name"] == "party")
            .expect("party row")
            .clone();
        assert_eq!(row["state"], "ok");
        assert!(row.get("error").is_none(), "{row}");
        assert_eq!(row["staticToken"], fingerprint);
        assert!(row.get("settingsWarning").is_none(), "{row}");
        let ends = "2027-11-29T00:00:00Z";
        let projected = project_static(
            vec![row],
            &Static::new(
                "ubuntu",
                &[(
                    "windows",
                    fingerprint.as_str(),
                    "claude:fixture",
                    Some(ends),
                )],
            ),
            AT,
        );
        assert_eq!(projected[0]["state"], "ok");
        assert_eq!(projected[0]["loggedOutAt"], ends);
        assert_eq!(projected[0]["account"], "fixture");
        assert_eq!(projected[0]["renewedBy"], "none");
        assert!(projected[0].get("error").is_none());
        assert!(projected[0].get("settingsWarning").is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_renewal_host_profile_on_a_delivered_token_reads_as_that_token() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().expect("tempdir");
        let profile = home.path().join(".claude-t3").join("party");
        std::fs::create_dir_all(&profile).expect("profile dir");
        let token = "sk-ant-oat01-FIXTUREONLY-r75-ubuntu-profile";
        std::fs::write(
            profile.join("settings.json"),
            serde_json::to_vec(&json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": token}}))
                .expect("serialize settings"),
        )
        .expect("write settings");
        std::fs::set_permissions(
            profile.join("settings.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .expect("private settings");
        std::fs::write(
            profile.join(".credentials.json"),
            br#"{"claudeAiOauth":{"accessToken":"fixture-access","refreshToken":"fixture-refresh","expiresAt":1790000000000,"refreshTokenExpiresAt":1796000000000}}"#,
        )
        .expect("write the monthly credentials");
        let payload =
            json!({"protocol":1,"verb":"signin-expiry","id":"ubuntu-static","deadlineMs":1000,
            "args":{"home":home.path(),"nowMs":AT}})
            .to_string()
                + "\n";
        let mut output = Vec::new();
        let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
            .await
            .expect("agent run");
        assert_eq!(code, 0);
        let text = String::from_utf8(output).expect("utf8 event");
        assert!(!text.contains(token), "{text}");
        let event: Value = serde_json::from_str(&text).expect("agent event");
        let fingerprint = aac_files::credential::fingerprint(token);
        let rows = profile_rows::profiles(&event["value"], "ubuntu").expect("profiles");
        let row = rows
            .iter()
            .find(|row| row["name"] == "party")
            .expect("party row")
            .clone();
        assert_eq!(row["staticToken"], fingerprint);
        assert_eq!(row["state"], "ok");
        assert_eq!(
            row["refreshExpiresAt"],
            Value::Null,
            "the unused saved login's end is not the token's: {row}"
        );
        assert!(row.get("renewedBy").is_none(), "{row}");
        let ends = "2027-11-29T00:00:00Z";
        let projected = project_static(
            vec![row],
            &Static::new(
                "ubuntu",
                &[("ubuntu", fingerprint.as_str(), "claude:fixture", Some(ends))],
            ),
            AT,
        );
        assert_eq!(projected[0]["state"], "ok");
        assert_eq!(projected[0]["loggedOutAt"], ends);
        assert_eq!(projected[0]["refreshExpiresAt"], Value::Null);
        assert_eq!(projected[0]["account"], "fixture");
        assert_eq!(projected[0]["renewedBy"], "none");
        assert!(projected[0].get("error").is_none());
    }

    #[test]
    fn f2_profile_rows_and_merge_keep_unsafe_settings_attention() {
        let raw = json!({
            "schemaVersion": 1,
            "profiles": [{
                "name": "work",
                "provider": "claude",
                "configDir": "~/.claude-t3/work",
                "accessExpiresAt": "2026-12-01T00:00:00Z",
                "refreshExpiresAt": "2026-12-02T00:00:00Z",
                "loggedOutAt": null,
                "state": "ok",
                "fixCommand": "",
                "settingsWarning": "settings file is not private"
            }]
        });
        let rows = profile_rows::profiles(&raw, "mac").expect("profiles");
        assert_eq!(rows[0]["state"], "ok");
        assert_eq!(rows[0]["accessExpiresAt"], "2026-12-01T00:00:00Z");
        assert_eq!(rows[0]["settingsWarning"], "settings file is not private");
        assert!(rows[0].get("error").is_none());

        let input = json!({
            "machines": {"mac": rows},
            "renewal": {
                "stale": false,
                "hosts": [{"host": "mac", "error": null}],
                "signIns": [{
                    "profile": "work",
                    "host": "mac",
                    "state": "ok",
                    "logoutAt": "2026-12-01T00:00:00Z",
                    "signInEndsAt": "2026-12-02T00:00:00Z",
                    "autoRenew": true
                }]
            },
            "now": AT
        });
        let merged = answer(input.to_string().as_bytes()).expect("merge");
        let row = &merged["machines"]["mac"][0];
        assert_eq!(row["state"], "ok");
        assert_eq!(row["loggedOutAt"], "2026-12-01T00:00:00Z");
        assert_eq!(row["refreshExpiresAt"], "2026-12-02T00:00:00Z");
        assert_eq!(row["settingsWarning"], "settings file is not private");
        assert!(row.get("staticToken").is_none());

        let projected = project_static(
            vec![json!({
                "name": "work",
                "provider": "claude",
                "platform": "mac",
                "machine": "mac",
                "state": "ok",
                "fixCommand": "",
                "settingsWarning": "settings file is not private",
                "staticToken": "sha256:b5d781900a1859d1"
            })],
            &Static::new(
                "ubuntu",
                &[("mac", "sha256:b5d781900a1859d1", "claude:me", None)],
            ),
            AT,
        );
        assert_eq!(projected[0]["state"], "ok");
        assert_eq!(
            projected[0]["settingsWarning"],
            "settings file is not private"
        );
        assert!(projected[0].get("renewedBy").is_none());
        assert!(projected[0].get("account").is_none());
    }

    #[test]
    fn a_claude_desktop_unreadable_row_survives_the_renewal_merge() {
        let raw = json!({
            "schemaVersion": 1,
            "generatedAt": "2026-12-20T09:00:00.000Z",
            "profiles": [{
                "name": "Claude Desktop work",
                "provider": "claude",
                "email": "work@example.test",
                "state": "unavailable",
                "fixCommand": "",
                "error": aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP
            }]
        });
        let rows = profile_rows::profiles(&raw, "windows").expect("profiles");
        assert_eq!(
            rows[0]["error"],
            aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP
        );
        assert_eq!(rows[0]["email"], "work@example.test");
        assert_eq!(rows[0]["checkedAt"], "2026-12-20T09:00:00.000Z");
        let input = json!({
            "machines": {"windows": rows},
            "renewal": {
                "stale": false,
                "hosts": [{"host": "windows", "error": null}],
                "signIns": [{"profile": "default", "host": "windows", "state": "ok"}]
            },
            "now": AT
        });
        let merged = answer(input.to_string().as_bytes()).expect("merge");
        let rows = merged["machines"]["windows"]
            .as_array()
            .expect("windows rows");
        assert_eq!(rows.len(), 2, "{merged}");
        assert!(
            rows.iter().any(|row| {
                row["name"] == "Claude Desktop work"
                    && row["error"] == aac_core::signin::CLAUDE_DESKTOP_UNREADABLE_STEP
                    && row["email"] == "work@example.test"
                    && row["checkedAt"] == "2026-12-20T09:00:00.000Z"
            }),
            "{merged}"
        );
    }
}
