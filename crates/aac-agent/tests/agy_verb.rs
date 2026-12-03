//! The `agy-usage` agent verb against fake `agy` binaries.
#![allow(clippy::unwrap_used)]
#![cfg(target_os = "linux")]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn credential_bytes() -> Vec<u8> {
    json!({
        "auth_method": "consumer",
        "token": {
            "access_token": "fixture-access",
            "refresh_token": "fixture-refresh",
            "token_type": "Bearer",
            "expiry": "2026-12-03T10:00:00Z"
        }
    })
    .to_string()
    .into_bytes()
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-usage.json");
    let all: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    all[name].clone()
}

fn fake_agy(dir: &Path, body: &str) -> PathBuf {
    let bin_dir = dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let bin = bin_dir.join("agy");
    fs::write(&bin, body).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    bin
}

fn verb_args(home: &Path, bin: &Path) -> Value {
    json!({
        "profileId": "alpha",
        "credentialBase64": STANDARD.encode(credential_bytes()),
        "home": home.to_string_lossy(),
        "agyBinary": bin.to_string_lossy(),
    })
}

#[tokio::test]
async fn verb_returns_agy_windows_from_the_copied_token() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let out = dir.path().join("ok.json");
    fs::write(&out, fixture("ok")["stdout"].to_string()).unwrap();
    let seen = dir.path().join("seen-token.json");
    let bin = fake_agy(
        dir.path(),
        &format!(
            "#!/bin/sh\ncp \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\" \"{}\" || exit 91\ncat \"{}\"\n",
            seen.display(),
            out.display()
        ),
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &bin))
        .await
        .unwrap();
    assert_eq!(reply["status"], "ok", "{reply}");
    assert_eq!(reply["quotaMethod"], "agy-usage");
    let windows = reply["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 4, "{reply}");
    let gemini_5h = windows
        .iter()
        .find(|w| w["key"] == "gemini-5h")
        .unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(gemini_5h["label"], "Gemini Models · 5-hour");
    assert_eq!(gemini_5h["windowMinutes"], 300.0);
    assert_eq!(gemini_5h["resetAt"], "2026-12-03T04:00:00Z");
    let used = gemini_5h["usedPercent"].as_f64().unwrap();
    assert!((used - 29.68).abs() < 0.01, "{used}");
    let copied = fs::read(&seen).unwrap();
    assert_eq!(copied, credential_bytes());
}

#[tokio::test]
async fn verb_reports_sign_in_and_update_from_agy_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let sign_in_bin = fake_agy(
        &dir.path().join("sign-in"),
        "#!/bin/sh\nprintf '%s' 'Error: Please sign in to view account usage.' >&2\nexit 1\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &sign_in_bin))
        .await
        .unwrap();
    assert_eq!(reply["status"], "needs_sign_in", "{reply}");

    let old_bin = fake_agy(
        &dir.path().join("old"),
        "#!/bin/sh\nprintf '%s' 'Error: unexpected argument \"usage\".' >&2\nexit 2\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &old_bin))
        .await
        .unwrap();
    assert_eq!(reply["status"], "update_antigravity", "{reply}");
}

#[tokio::test]
async fn verb_without_agy_or_with_failing_agy_is_honest() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let missing = dir.path().join("bin/agy");
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &missing))
        .await
        .unwrap();
    assert_eq!(reply["status"], "no_agy", "{reply}");
    assert!(reply["windows"].is_null() || reply["windows"] == json!([]));

    let failing = fake_agy(
        &dir.path().join("failing"),
        "#!/bin/sh\nprintf '%s' 'Error: connection refused' >&2\nexit 1\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &failing))
        .await
        .unwrap();
    assert_eq!(reply["status"], "unavailable", "{reply}");
    assert!(
        reply["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty() && !reason.contains("refused")),
        "{reply}"
    );
}

#[test]
fn epoch_reset_means_the_window_has_not_started() {
    let summary = json!({
        "groups": [{
            "displayName": "Gemini Models",
            "buckets": [{
                "bucketId": "gemini-5h",
                "window": "5h",
                "remainingFraction": 1.0,
                "resetTime": "1970-01-01T00:00:00Z"
            }]
        }]
    });
    let windows = aac_agent::agy_usage::summary_windows(&summary);
    assert_eq!(windows.len(), 1);
    assert!(windows[0]["resetAt"].is_null(), "{windows:?}");
    assert_eq!(windows[0]["usedPercent"], 0.0);
}
