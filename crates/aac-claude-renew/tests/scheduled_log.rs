//! The public scheduled entry point must migrate a legacy log even while renewal is off.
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
