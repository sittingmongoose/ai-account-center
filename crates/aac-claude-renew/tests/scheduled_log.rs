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

/// Runs the scheduled command once over a scratch root with a seeded legacy log and this
/// `config.json` (`None`: no settings file at all). Returns the exit code and both streams.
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
