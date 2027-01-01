//! `claude-signins.json` and `claude-signins.md` in the usage snapshot folder: the same schema
//! (version 1) the Python runner published, so the dashboard (`aac_renewal::claude`) and
//! `aac-usage signins` read it unchanged.

use crate::HOUR_MS;
use crate::config::Config;
use crate::hostcmd::iso;
use crate::state::State;
use serde_json::{Value, json};
use std::path::Path;

/// The published JSON file name.
pub const PUBLISH_JSON: &str = "claude-signins.json";
/// The published summary file name.
pub const PUBLISH_MD: &str = "claude-signins.md";
/// This renewal's version, as `runnerVersion`.
pub const VERSION: &str = "2.0.0";
const MAX_SWITCH_BYTES: u64 = 512 * 1024;

fn t(ms: Option<i64>) -> Value {
    ms.map_or(Value::Null, |m| Value::String(iso(m)))
}

/// The published document.
pub fn document(cfg: &Config, st: &State, runner: &str, now: i64) -> Value {
    let skip: std::collections::HashSet<&str> = cfg.skip.iter().map(String::as_str).collect();
    let within = Config::ms(cfg.renew_within_hours);
    let eligible = |key: &str| {
        let profile = key.split_once('/').map_or("", |(_, p)| p);
        !cfg.ignore_profiles.iter().any(|i| i == profile)
    };
    let renewed = crate::step3::renewed(
        &cfg.step3,
        st.profiles.iter().filter_map(|(key, p)| {
            if !eligible(key) {
                return None;
            }
            let (host, profile) = key.split_once('/')?;
            Some((host, profile, p.email.as_deref()))
        }),
    );
    let rows: Vec<Value> = st
        .profiles
        .iter()
        .filter(|(key, _)| eligible(key))
        .filter_map(|(key, p)| {
            let (host, profile) = key.split_once('/')?;
            let state = p.state.as_deref().unwrap_or("not_signed_in");
            Some(json!({
                "host": host,
                "profile": profile,
                "email": p.email,
                "state": state,
                "signInEndsAt": t(p.ends_at),
                "logoutAt": t(p.ends_at),
                "renewFrom": t(p.ends_at.map(|e| e - within)),
                "usesSettingsToken": p.settings_token,
                "savedLoginEndsAt": t(p.saved_login_ends_at),
                "autoRenew": !skip.contains(key.as_str())
                    && renewed.as_ref().is_none_or(|keys| keys.contains(key)),
                "lastRenewAt": t(p.last_renew_at),
                "lastResult": p.last_result,
                "nextVerifyAt": t(p.verify.iter().min().copied()),
                "retryAfter": t(p.retry_after.filter(|r| *r > now)),
                "reverts": p.reverts,
                "readAt": t(p.read_at),
                "note": Value::Null,
            }))
        })
        .collect();
    let needs: Vec<Value> = st
        .accounts
        .iter()
        .filter_map(|(email, a)| {
            Some(json!({
                "email": email,
                "reason": a.needs.as_deref()?,
                "how": a.needs_how,
                "since": t(a.needs_since),
            }))
        })
        .collect();
    let sessions: Vec<Value> = st
        .accounts
        .iter()
        .filter(|(_, a)| a.session_checked_at.is_some())
        .map(|(email, a)| {
            json!({
                "email": email,
                "signedIn": a.session_ends_at.is_some_and(|e| e > now),
                "sessionEndsAt": t(a.session_ends_at),
                "checkedAt": t(a.session_checked_at),
                "visitExtends": a.visit_extends,
            })
        })
        .collect();
    let hosts: Vec<Value> = st
        .hosts
        .iter()
        .map(|(name, h)| json!({"host": name, "readAt": t(h.read_at), "error": h.error}))
        .collect();
    json!({
        "version": 1,
        "source": "AI Account Center claude-renew",
        "runnerVersion": VERSION,
        "generatedAt": iso(now),
        "runner": runner,
        "enabled": cfg.enabled,
        "tickSeconds": 600,
        "staleAfterSeconds": 3600,
        "renewWithinHours": cfg.renew_within_hours,
        "needsYou": needs,
        "hosts": hosts,
        "signIns": rows,
        "browserSessions": sessions,
    })
}

fn when(value: &Value, now: i64) -> String {
    let Some(ms) = value.as_str().and_then(crate::hostcmd::parse_iso_ms) else {
        return "unknown".into();
    };
    let hours = (ms - now) / HOUR_MS;
    let date = &iso(ms)[..16];
    if hours >= 0 {
        format!("{date} UTC (in {}d {}h)", hours / 24, hours % 24)
    } else {
        format!("{date} UTC ({}h ago)", -hours)
    }
}

/// The plain-words summary beside the JSON.
pub fn markdown(doc: &Value, now: i64) -> String {
    let mut out = String::from("# Claude sign-ins\n\n");
    let needs = doc["needsYou"].as_array().cloned().unwrap_or_default();
    if needs.is_empty() {
        out.push_str("Nothing needs you.\n\n");
    } else {
        out.push_str("## Needs you\n\n");
        for n in needs {
            out.push_str(&format!(
                "- **{}**: {}\n",
                n["email"].as_str().unwrap_or(""),
                n["how"].as_str().unwrap_or("")
            ));
        }
        out.push('\n');
    }
    out.push_str("| Computer | Profile | Account | State | Ends | Last result |\n| --- | --- | --- | --- | --- | --- |\n");
    for r in doc["signIns"].as_array().into_iter().flatten() {
        let ends = if r["usesSettingsToken"] == json!(true) && r["signInEndsAt"].is_null() {
            "the token in the settings file, end not read on this computer".to_string()
        } else {
            when(&r["signInEndsAt"], now)
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            r["host"].as_str().unwrap_or(""),
            r["profile"].as_str().unwrap_or(""),
            r["email"].as_str().unwrap_or(""),
            r["state"].as_str().unwrap_or(""),
            ends,
            r["lastResult"].as_str().unwrap_or("")
        ));
    }
    out.push_str(&format!(
        "\nGenerated {} by AI Account Center claude-renew {VERSION}.\n",
        iso(now)
    ));
    out
}

/// Writes both files into the folder: the summary first, then the JSON, so the JSON's
/// `generatedAt` says the summary beside it is from the same run.
pub fn write(dir: &Path, doc: &Value, now: i64) -> std::io::Result<()> {
    let md = markdown(doc, now);
    write_shared(&dir.join(PUBLISH_MD), md.as_bytes())?;
    let mut json = serde_json::to_string_pretty(doc).map_err(std::io::Error::other)?;
    json.push('\n');
    write_shared(&dir.join(PUBLISH_JSON), json.as_bytes())
}

fn write_shared(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Writes the renewal switch into the published document, so the readers say nothing about a renewal
/// that is turned off instead of warning about a runner that stopped. The last run's time and
/// rows stay as they were: an off run is not a run. Returns whether the file changed; a missing,
/// unreadable or other-version file is left alone.
pub fn record_switch(dir: &Path, enabled: bool) -> std::io::Result<bool> {
    let path = dir.join(PUBLISH_JSON);
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_SWITCH_BYTES => {}
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut doc: Value = match serde_json::from_str(&text) {
        Ok(doc) => doc,
        Err(_) => return Ok(false),
    };
    if doc["version"] != json!(1) || doc["enabled"] == json!(enabled) {
        return Ok(false);
    }
    doc["enabled"] = json!(enabled);
    let mut json = serde_json::to_string_pretty(&doc).map_err(std::io::Error::other)?;
    json.push('\n');
    write_shared(&path, json.as_bytes())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{AccountState, ProfileState};

    #[test]
    fn document_has_the_runner_schema_and_no_secrets() {
        let cfg =
            Config::parse(r#"{"hosts":[{"name":"mac","os":"mac","ssh":"m"}],"skip":["mac/old"]}"#)
                .expect("cfg");
        let now = 1_800_000_000_000;
        let mut st = State::default();
        st.profiles.insert(
            "mac/party".into(),
            ProfileState {
                email: Some("p@x.party".into()),
                state: Some("ok".into()),
                ends_at: Some(now + 48 * HOUR_MS),
                last_result: Some("renewed".into()),
                verify: vec![now + 9 * HOUR_MS],
                retry_after: Some(now - 1),
                ..Default::default()
            },
        );
        st.profiles
            .insert("mac/old".into(), ProfileState::default());
        st.accounts.insert(
            "p@x.party".into(),
            AccountState {
                needs: Some("captcha".into()),
                needs_how: Some(
                    "Solve the check in the Chrome window for p@x.party on the Mac.".into(),
                ),
                needs_since: Some(now),
                session_ends_at: Some(now + HOUR_MS),
                session_checked_at: Some(now),
                ..Default::default()
            },
        );
        let doc = document(&cfg, &st, "ubuntu", now);
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["staleAfterSeconds"], 3600);
        assert_eq!(doc["runnerVersion"], VERSION);
        let rows = doc["signIns"].as_array().expect("rows");
        assert_eq!(rows.len(), 2);
        let party = rows
            .iter()
            .find(|r| r["profile"] == "party")
            .expect("party");
        assert_eq!(party["renewFrom"], iso(now + 24 * HOUR_MS));
        assert_eq!(party["nextVerifyAt"], iso(now + 9 * HOUR_MS));
        assert_eq!(party["retryAfter"], Value::Null);
        assert_eq!(party["autoRenew"], true);
        assert_eq!(
            rows.iter().find(|r| r["profile"] == "old").expect("old")["autoRenew"],
            false
        );
        let mut cut = cfg.clone();
        cut.step3 = crate::step3::Step3::RenewOnly("ubuntu".into());
        let rows = document(&cut, &st, "ubuntu", now)["signIns"].clone();
        assert!(
            rows.as_array()
                .expect("rows")
                .iter()
                .all(|r| r["autoRenew"] == false),
            "{rows:?}"
        );
        let mut ignored = cfg.clone();
        ignored.step3 = crate::step3::Step3::RenewOnly("mac".into());
        ignored.ignore_profiles = vec!["aaa".into()];
        let mut same = st.clone();
        same.profiles.insert(
            "mac/aaa".into(),
            ProfileState {
                email: Some("p@x.party".into()),
                ..Default::default()
            },
        );
        same.profiles.insert(
            "mac/work".into(),
            ProfileState {
                email: Some("p@x.party".into()),
                ..Default::default()
            },
        );
        same.profiles.insert(
            "mac/party".into(),
            ProfileState {
                email: Some("other@example.test".into()),
                ..same.profiles["mac/party"].clone()
            },
        );
        let rows = document(&ignored, &same, "ubuntu", now)["signIns"].clone();
        assert_eq!(
            rows.as_array()
                .expect("rows")
                .iter()
                .find(|r| r["profile"] == "work")
                .expect("work")["autoRenew"],
            true,
            "{rows:?}"
        );

        assert_eq!(doc["needsYou"][0]["reason"], "captcha");
        assert_eq!(doc["browserSessions"][0]["signedIn"], true);
        let text = doc.to_string();
        assert!(!text.contains("https://"));
        let md = markdown(&doc, now);
        assert!(md.contains("| mac | party | p@x.party | ok |"));
        assert!(md.contains("## Needs you"));
        let dir = tempfile::tempdir().expect("dir");
        write(dir.path(), &doc, now).expect("write");
        let back: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join(PUBLISH_JSON)).expect("read"),
        )
        .expect("json");
        assert_eq!(back, doc);
    }
    #[test]
    fn a_settings_token_is_published_as_the_sign_in_and_the_saved_login_as_unused() {
        let cfg = Config::parse(
            r#"{"hosts":[{"name":"mac","os":"mac","ssh":"m"}],"publishDir":"/snapshot"}"#,
        )
        .expect("cfg");
        let now = 1_800_000_000_000;
        let saved_login = now - 5 * 24 * HOUR_MS;
        let mut st = State::default();
        st.profiles.insert(
            "ubuntu/default".into(),
            ProfileState {
                state: Some("no_end_date".into()),
                settings_token: true,
                saved_login_ends_at: Some(saved_login),
                ..Default::default()
            },
        );
        let rows = document(&cfg, &st, "server", now)["signIns"].clone();
        let row = &rows.as_array().expect("rows")[0];
        assert_eq!(row["usesSettingsToken"], true, "{row}");
        assert_eq!(
            row["signInEndsAt"],
            Value::Null,
            "the token has no end in the files"
        );
        assert_eq!(row["logoutAt"], Value::Null, "{row}");
        assert_eq!(row["savedLoginEndsAt"], iso(saved_login), "{row}");
        let md = markdown(&document(&cfg, &st, "server", now), now);
        assert!(
            md.contains("| the token in the settings file, end not read on this computer |"),
            "{md}"
        );
    }

    #[test]
    fn the_published_document_carries_the_switch() {
        let mut cfg = Config::parse(
            r#"{"hosts":[{"name":"mac","os":"mac","ssh":"m"}],"publishDir":"/snapshot"}"#,
        )
        .expect("cfg");
        let now = 1_800_000_000_000;
        let st = State::default();
        assert_eq!(document(&cfg, &st, "ubuntu", now)["enabled"], true);
        cfg.enabled = false;
        let doc = document(&cfg, &st, "ubuntu", now);
        assert_eq!(doc["enabled"], false);
        assert_eq!(
            doc["generatedAt"],
            iso(now),
            "the run time stays the run time"
        );
    }

    #[test]
    fn an_ignored_historical_profile_does_not_win_renewal_publication() {
        let mut cfg = Config::parse(
            r#"{"hosts":[{"name":"mac","os":"mac","ssh":"m"}],"ignoreProfiles":["aaa"]}"#,
        )
        .expect("cfg");
        cfg.step3 = crate::step3::Step3::RenewOnly("mac".into());
        let now = 1_800_000_000_000;
        let mut st = State::default();
        for profile in ["aaa", "work"] {
            st.profiles.insert(
                format!("mac/{profile}"),
                ProfileState {
                    email: Some("account@example.test".into()),
                    state: Some("ok".into()),
                    ends_at: Some(now + 48 * HOUR_MS),
                    ..Default::default()
                },
            );
        }
        let rows = document(&cfg, &st, "ubuntu", now)["signIns"].clone();
        let rows = rows.as_array().expect("rows");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["profile"], "work");
        assert_eq!(
            rows[0]["autoRenew"], true,
            "ignored aaa must not win the one-per-account choice: {rows:?}"
        );
    }
}
