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
    aac_test_support::write_executable(&bin, body, 0o700).unwrap();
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
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &bin), 30_000)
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
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &sign_in_bin), 30_000)
        .await
        .unwrap();
    assert_eq!(reply["status"], "needs_sign_in", "{reply}");

    let old_bin = fake_agy(
        &dir.path().join("old"),
        "#!/bin/sh\nprintf '%s' 'Error: unexpected argument \"usage\".' >&2\nexit 2\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &old_bin), 30_000)
        .await
        .unwrap();
    assert_eq!(reply["status"], "update_antigravity", "{reply}");
}

#[tokio::test]
async fn verb_takes_a_revoked_grant_as_a_login_that_is_gone_and_a_dropped_line_as_no_answer() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let revoked_bin = fake_agy(
        &dir.path().join("revoked"),
        "#!/bin/sh\nprintf '%s' 'Error: the login token could not be renewed: invalid_grant' >&2\nexit 1\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &revoked_bin), 30_000)
        .await
        .unwrap();
    assert_eq!(reply["status"], "needs_sign_in", "{reply}");

    let offline_bin = fake_agy(
        &dir.path().join("offline"),
        "#!/bin/sh\nprintf '%s' 'Error: network is unreachable' >&2\nexit 1\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &offline_bin), 30_000)
        .await
        .unwrap();
    assert_eq!(reply["status"], "unavailable", "{reply}");
}

#[tokio::test]
async fn verb_without_agy_or_with_failing_agy_is_honest() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let missing = dir.path().join("bin/agy");
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &missing), 30_000)
        .await
        .unwrap();
    assert_eq!(reply["status"], "no_agy", "{reply}");
    assert!(reply["windows"].is_null() || reply["windows"] == json!([]));

    let failing = fake_agy(
        &dir.path().join("failing"),
        "#!/bin/sh\nprintf '%s' 'Error: connection refused' >&2\nexit 1\n",
    );
    let reply = aac_agent::agy_usage::run_verb(&verb_args(&home, &failing), 30_000)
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

fn process_runs(pid: i32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    match stat.rsplit_once(") ") {
        Some((_, rest)) => !matches!(rest.as_bytes().first(), Some(b'Z') | Some(b'X')),
        None => true,
    }
}

fn running_from(dir: &Path) -> Vec<i32> {
    use std::os::unix::ffi::OsStrExt;
    let marker = dir.as_os_str().as_bytes();
    let names_the_folder = |file: String| {
        fs::read(file).is_ok_and(|bytes| bytes.windows(marker.len()).any(|window| window == marker))
    };
    fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| {
            process_runs(*pid)
                && (names_the_folder(format!("/proc/{pid}/cmdline"))
                    || names_the_folder(format!("/proc/{pid}/environ")))
        })
        .collect()
}

fn still_running_from(dir: &Path, after: std::time::Duration) -> Vec<i32> {
    let deadline = std::time::Instant::now() + after;
    loop {
        let running = running_from(dir);
        if running.is_empty() || std::time::Instant::now() >= deadline {
            return running;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn recorded(pid_file: &Path) -> i32 {
    let text = fs::read_to_string(pid_file).unwrap_or_default();
    text.trim()
        .parse()
        .unwrap_or_else(|_| panic!("no pid was recorded in {}", pid_file.display()))
}

#[test]
fn a_grandchild_that_holds_stdout_never_stretches_the_read_window() {
    use aac_agent::agy_usage::{AgyUsageOutcome, run_agy_usage_with_runtime_dir};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let out = dir.path().join("ok.json");
    fs::write(&out, fixture("ok")["stdout"].to_string()).unwrap();
    let helper_pid = dir.path().join("helper.pid");
    let bin = fake_agy(
        dir.path(),
        &format!(
            "#!/bin/sh\nsleep {HELPER_SLEEP_SECS} &\nprintf '%s' \"$!\" > \"{}\"\ncat \"{}\"\nexit 0\n",
            helper_pid.display(),
            out.display()
        ),
    );
    let started = std::time::Instant::now();
    let outcome = run_agy_usage_with_runtime_dir(&bin, &home, None, &credential_bytes(), 5_000);
    let took = started.elapsed();
    assert!(
        matches!(outcome, AgyUsageOutcome::Ok { .. }),
        "the answered read is parsed from the pipe: {outcome:?}"
    );
    assert!(
        took < std::time::Duration::from_secs(2),
        "a helper holding stdout held the read for {took:?}"
    );
    let helper = recorded(&helper_pid);
    assert!(
        exited_within(helper, WELL_INSIDE_THE_HELPERS_SLEEP),
        "the helper {helper} outlived the read that already answered"
    );
}

const HELPER_SLEEP_SECS: u64 = 45;
const WELL_INSIDE_THE_HELPERS_SLEEP: std::time::Duration =
    std::time::Duration::from_secs(HELPER_SLEEP_SECS / 3);
const AGY_START_TO_RETURN_LIMIT_SECS: f64 = 2.0;

fn uptime_secs() -> f64 {
    fs::read_to_string("/proc/uptime")
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn exited_within(pid: i32, budget: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + budget;
    while std::time::Instant::now() < deadline {
        if !process_runs(pid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    !process_runs(pid)
}

#[test]
fn a_timeout_stops_the_agy_helpers_and_the_staged_token_home() {
    use aac_agent::agy_usage::{
        AgyUsageOutcome, DEFAULT_TIMEOUT_MS, run_agy_usage_with_runtime_dir,
    };
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let staged_home = dir.path().join("staged-home.txt");
    let helper_pid = dir.path().join("helper.pid");
    let started_uptime = dir.path().join("started.uptime");
    let bin = fake_agy(
        dir.path(),
        &format!(
            "#!/bin/sh\nread up _ < /proc/uptime\nprintf '%s' \"$up\" > \"{}\"\nprintf '%s' \"$HOME\" > \"{}\"\nsleep {HELPER_SLEEP_SECS} &\nprintf '%s' \"$!\" > \"{}\"\nsleep {HELPER_SLEEP_SECS}\n",
            started_uptime.display(),
            staged_home.display(),
            helper_pid.display()
        ),
    );
    let started = std::time::Instant::now();
    let outcome = run_agy_usage_with_runtime_dir(&bin, &home, None, &credential_bytes(), 400);
    let returned_uptime = uptime_secs();
    assert_eq!(outcome, AgyUsageOutcome::Timeout);
    assert!(
        started.elapsed() < std::time::Duration::from_millis(DEFAULT_TIMEOUT_MS),
        "the timeout stretched past the product's own default read budget: {:?}",
        started.elapsed()
    );
    let started_uptime: f64 = fs::read_to_string(&started_uptime)
        .unwrap_or_else(|_| panic!("agy recorded no start time at {}", started_uptime.display()))
        .trim()
        .parse()
        .unwrap();
    let since_start = returned_uptime - started_uptime;
    assert!(
        since_start < AGY_START_TO_RETURN_LIMIT_SECS,
        "agy's start to the read's return was {since_start:.3}s, past its 400 ms deadline and the margin"
    );
    let helper = recorded(&helper_pid);
    assert!(
        exited_within(helper, WELL_INSIDE_THE_HELPERS_SLEEP),
        "the helper {helper} outlived the timed-out read"
    );
    let staged = fs::read_to_string(&staged_home).unwrap();
    assert!(
        !Path::new(&staged).exists(),
        "the staged token home {staged} stayed on disk"
    );
}

#[test]
fn the_agent_deadline_stops_agy_and_its_staged_token_before_the_agent_exits() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let runtime = dir.path().join("runtime");
    for path in [&home, &runtime] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    const AGY_SLEEPS_SECS: u64 = 30;
    const WELL_INSIDE_AGYS_SLEEP: std::time::Duration =
        std::time::Duration::from_secs(AGY_SLEEPS_SECS / 3);
    let staged_home = dir.path().join("staged-home.txt");
    let agy_pid = dir.path().join("agy.pid");
    let bin = fake_agy(
        dir.path(),
        &format!(
            "#!/bin/sh\nprintf '%s' \"$HOME\" > \"{}\"\nprintf '%s' \"$$\" > \"{}\"\nsleep {AGY_SLEEPS_SECS}\n",
            staged_home.display(),
            agy_pid.display()
        ),
    );
    let request = json!({
        "protocol": 1,
        "verb": "agy-usage",
        "id": "agy-deadline",
        "deadlineMs": 400,
        "args": verb_args(&home, &bin),
    });
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .env_clear()
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &runtime)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(format!("{request}\n").as_bytes()).unwrap();
    stdin.flush().unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut answer).unwrap();
    let status = child.wait().unwrap();
    drop(stdin);
    assert_eq!(status.code(), Some(1), "{answer}");
    let event: Value = serde_json::from_str(answer.trim()).unwrap();
    assert_eq!(event["type"], json!("failure"), "{answer}");
    assert_eq!(event["failure"]["cause"], json!("timeout"), "{answer}");
    if let Some(pid) = fs::read_to_string(&agy_pid)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
    {
        assert!(
            !process_runs(pid),
            "agy {pid} outlived the agent deadline and is now an orphan"
        );
    }
    if let Ok(staged) = fs::read_to_string(&staged_home) {
        assert!(
            !Path::new(&staged).exists(),
            "the staged token home {staged} outlived the agent deadline"
        );
    }
    let orphans = still_running_from(dir.path(), WELL_INSIDE_AGYS_SLEEP);
    assert!(
        orphans.is_empty(),
        "processes started for agy outlived the agent deadline and are now orphans: {orphans:?}"
    );
    let left_staged: Vec<PathBuf> = [
        runtime.join("aac-agy-usage"),
        home.join(".cache/ai-account-center/agy-usage"),
    ]
    .iter()
    .filter_map(|parent| fs::read_dir(parent).ok())
    .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
    .collect();
    assert!(
        left_staged.is_empty(),
        "staged token homes outlived the agent deadline: {left_staged:?}"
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
