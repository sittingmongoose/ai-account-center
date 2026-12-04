//! The public scheduled entry point must migrate a legacy log even while renewal is off, not
//! set up, or refusing its settings (M10; the missing and bad-settings cases are Neon L4).
use std::fs;
use std::process::Command;

#[test]
fn scheduled_tick_redacts_the_existing_log_while_renewal_is_off() {
    let root = tempfile::tempdir().expect("scratch CCS root");
    let state = root.path().join("claude-renew");
    fs::create_dir(&state).expect("state directory");
    let config = r#"{"enabled":false,"hosts":[{"name":"mac","os":"mac","ssh":"fixture.invalid"}]}"#;
    fs::write(state.join("config.json"), config).expect("disabled configuration");
    let address = "fixture-account@example.invalid";
    let log = state.join("renew.log");
    fs::write(&log, format!("old sign-in for {address}\n")).expect("legacy log");
    let tick = || {
        Command::new(env!("CARGO_BIN_EXE_aac-claude-renew"))
            .arg("--ccs")
            .arg(root.path())
            .arg("tick")
            .output()
            .expect("scheduled command")
    };

    let result = tick();
    assert!(
        result.status.success(),
        "disabled scheduled command succeeds"
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("renewal is turned off"));
    assert!(
        !fs::read_to_string(&log)
            .expect("redacted log")
            .contains(address),
        "the disabled scheduled command left a legacy address"
    );
    assert_eq!(
        fs::read_to_string(state.join("config.json")).expect("config"),
        config
    );
    assert!(
        !state.join("state.json").exists(),
        "disabled renewal must not run a tick"
    );

    fs::write(&log, format!("old sign-in for {address}\n")).expect("legacy log");
    let lock = aac_claude_renew::service::Lock::take(&state).expect("exclusive lock");
    assert_eq!(
        tick().status.code(),
        Some(3),
        "the scheduled command respects a held lock"
    );
    assert!(
        fs::read_to_string(&log)
            .expect("legacy log")
            .contains(address),
        "migration must wait for the service lock"
    );
    drop(lock);
}

#[test]
fn a_scheduled_tick_records_the_off_switch_in_the_published_file() {
    let root = tempfile::tempdir().expect("scratch CCS root");
    let state = root.path().join("claude-renew");
    fs::create_dir(&state).expect("state directory");
    let publish = tempfile::tempdir().expect("scratch snapshot folder");
    let config = format!(
        r#"{{"enabled":false,"publishDir":{},"hosts":[{{"name":"mac","os":"mac","ssh":"fixture.invalid"}}]}}"#,
        serde_json::to_string(&publish.path().display().to_string()).expect("publish dir")
    );
    fs::write(state.join("config.json"), &config).expect("disabled configuration");
    let published = serde_json::json!({
        "version": 1, "runner": "server", "runnerVersion": "2.0.0",
        "generatedAt": "2026-12-03T18:40:38.761Z", "staleAfterSeconds": 3600,
        "renewWithinHours": 12, "needsYou": [], "hosts": [], "signIns": [],
        "browserSessions": []
    });
    let file = publish.path().join("claude-signins.json");
    fs::write(
        &file,
        serde_json::to_vec_pretty(&published).expect("published document"),
    )
    .expect("published file");

    let result = Command::new(env!("CARGO_BIN_EXE_aac-claude-renew"))
        .arg("--ccs")
        .arg(root.path())
        .arg("tick")
        .output()
        .expect("scheduled command");
    assert!(
        result.status.success(),
        "disabled scheduled command succeeds"
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("renewal is turned off"));
    let after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).expect("published file")).expect("json");
    assert_eq!(after["enabled"], false, "the switch reaches the snapshot");
    assert_eq!(
        after["generatedAt"], published["generatedAt"],
        "an off run must not claim a renewal run happened"
    );
    assert_eq!(after["signIns"], published["signIns"]);
    assert!(
        !state.join("state.json").exists(),
        "disabled renewal must not run a tick"
    );
    assert!(
        !publish.path().join("claude-signins.md").exists(),
        "an off run leaves the summary as the last run wrote it"
    );
}

fn tick_once(config: Option<&str>) -> (Option<i32>, String, String, tempfile::TempDir) {
    let root = tempfile::tempdir().expect("scratch CCS root");
    let state = root.path().join("claude-renew");
    fs::create_dir(&state).expect("state directory");
    if let Some(config) = config {
        fs::write(state.join("config.json"), config).expect("configuration");
    }
    let address = "fixture-account@example.invalid";
    fs::write(
        state.join("renew.log"),
        format!("old sign-in for {address}\n"),
    )
    .expect("legacy log");
    let result = Command::new(env!("CARGO_BIN_EXE_aac-claude-renew"))
        .arg("--ccs")
        .arg(root.path())
        .arg("tick")
        .output()
        .expect("scheduled command");
    let migrated = fs::read_to_string(state.join("renew.log")).expect("migrated log");
    assert!(
        !migrated.contains(address),
        "the scheduled command left a legacy address: {migrated:?}"
    );
    assert!(
        !state.join("state.json").exists(),
        "a refused run must not run a tick"
    );
    (
        result.status.code(),
        String::from_utf8_lossy(&result.stdout).into_owned(),
        String::from_utf8_lossy(&result.stderr).into_owned(),
        root,
    )
}

#[test]
fn scheduled_tick_redacts_the_existing_log_when_not_set_up() {
    let (code, _, stderr, _root) = tick_once(None);
    assert_eq!(code, Some(2), "missing settings refuse: {stderr}");
    assert!(
        stderr.contains("settings file is missing"),
        "the refusal names the missing settings: {stderr}"
    );
}

#[test]
fn scheduled_tick_redacts_the_existing_log_with_bad_settings() {
    let (code, _, stderr, root) = tick_once(Some("{ not json"));
    assert_eq!(code, Some(2), "bad settings refuse: {stderr}");
    assert_eq!(
        fs::read_to_string(root.path().join("claude-renew").join("config.json")).expect("config"),
        "{ not json",
        "the refused settings are left untouched"
    );
}
