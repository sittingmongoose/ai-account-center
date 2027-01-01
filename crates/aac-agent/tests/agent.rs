//! The built binary is exercised over the same bounded transport used for a remote agent.
#![allow(clippy::unwrap_used)]
use aac_config::{ComputerConfig, OperatingSystem, TransportConfig};
use aac_core::{Cause, ComputerId, sha256_hex};
use aac_protocol::{Event, Request};
use aac_transport::*;
use serde_json::json;
use std::time::Duration;

fn computer() -> Computer {
    Computer::new(
        ComputerConfig {
            id: ComputerId::new("local-fixture").unwrap(),
            label: "Fixture".into(),
            os: OperatingSystem::Linux,
            transport: TransportConfig::Local,
            roles: Vec::new(),
            metadata: Default::default(),
        },
        SshPolicy::new("/unused/known_hosts".into(), "/unused/run".into()),
    )
    .unwrap()
}

#[tokio::test]
async fn built_agent_hash_handshake_and_health_work_through_local_transport() {
    let binary = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let hash = sha256_hex(std::fs::read(&binary).unwrap());
    let size = std::fs::metadata(&binary).unwrap().len();
    assert!(
        size <= artifact_cap() as u64,
        "the fixture agent is {size} bytes, over the {}-byte shipping cap; keep the dev/test profiles without debug info",
        artifact_cap()
    );
    let artifact = AgentArtifact::load(binary, hash, aac_agent::handshake())
        .expect("the fixture fits the shipping cap");
    let client = AgentClient::new(computer(), artifact);
    let request = Request {
        protocol: 1,
        verb: "health".into(),
        id: "health-fixture".into(),
        deadline_ms: 1000,
        args: json!({}),
    };
    let output = client
        .call(&request, &CallOptions::new(Duration::from_secs(30), 4096))
        .await
        .unwrap();
    assert!(
        matches!(output.last(), Some(Event::Result { value, .. }) if value["status"] == "ok" && value["observedAt"].as_u64().is_some())
    );
}

#[tokio::test]
async fn protocol_failures_are_terminal_and_never_dispatch_unknown_verbs() {
    for (payload, cause) in [
        ("{bad}\n", Cause::Damaged),
        (
            "{\"protocol\":2,\"verb\":\"health\",\"id\":\"fixture\",\"deadlineMs\":1000,\"args\":{}}\n",
            Cause::AgentMismatch,
        ),
        (
            "{\"protocol\":1,\"verb\":\"scan-usage\",\"id\":\"fixture\",\"deadlineMs\":1000,\"args\":{}}\n",
            Cause::Refused,
        ),
        (
            "{\"protocol\":1,\"verb\":\"health\",\"id\":\"fixture\",\"deadlineMs\":1000,\"args\":{\"path\":\"/unused\"}}\n",
            Cause::Refused,
        ),
    ] {
        let computer = computer();
        let output = computer
            .execute(
                &[env!("CARGO_BIN_EXE_aac-agent").into()],
                payload.as_bytes(),
                &CallOptions::new(Duration::from_secs(30), 4096),
            )
            .await
            .unwrap();
        assert_eq!(output.code, Some(1));
        let event: Event = serde_json::from_slice(&output.stdout).unwrap();
        assert!(matches!(event, Event::Failure { failure, .. } if failure.cause == cause));
        assert_eq!(output.stdout.iter().filter(|c| **c == b'\n').count(), 1);
    }
}

#[tokio::test]
async fn cancellation_on_open_stdin_is_a_classified_terminal_failure() {
    let input = b"{\"protocol\":1,\"verb\":\"health\",\"id\":\"fixture\",\"deadlineMs\":1000,\"args\":{}}\n{\"cancel\":true}\n";
    let mut output = Vec::new();
    assert_eq!(
        aac_agent::run(tokio::io::BufReader::new(&input[..]), &mut output)
            .await
            .unwrap(),
        1
    );
    assert!(
        matches!(serde_json::from_slice::<Event>(&output).unwrap(), Event::Failure { failure, .. } if failure.cause == Cause::Cancelled)
    );
}

#[tokio::test]
async fn frame_caps_and_truncated_frames_are_enforced() {
    let bytes = b"12345\n";
    let mut reader = tokio::io::BufReader::new(&bytes[..]);
    assert_eq!(
        aac_agent::read_line(&mut reader, 5)
            .await
            .unwrap_err()
            .cause,
        Cause::OutputTooLarge
    );
    let mut reader = tokio::io::BufReader::new(&b"truncated"[..]);
    assert_eq!(
        aac_agent::read_line(&mut reader, 100)
            .await
            .unwrap_err()
            .cause,
        Cause::Damaged
    );
}

#[tokio::test(start_paused = true)]
async fn idle_stdin_has_a_bounded_initial_read_deadline() {
    let (input, _keep_open) = tokio::io::duplex(128);
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(input), &mut output)
        .await
        .unwrap();
    assert_eq!(code, 1);
    assert!(
        matches!(serde_json::from_slice::<Event>(&output).unwrap(), Event::Failure { failure, .. } if failure.cause == Cause::Timeout)
    );
}

#[tokio::test]
async fn signin_fixture_is_read_only_and_reports_existing_expiry() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude");
    std::fs::create_dir(&dir).unwrap();
    let credentials = br#"{"claudeAiOauth":{"accessToken":"fixture-access","refreshToken":"fixture-refresh","expiresAt":1800007200123,"refreshTokenExpiresAt":1800108000123}}"#;
    std::fs::write(dir.join(".credentials.json"), credentials).unwrap();
    let payload = json!({"protocol":1,"verb":"signin-expiry","id":"expiry","deadlineMs":1000,"args":{"home":home.path(),"nowMs":1800000000123_i64}}).to_string()+"\n";
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    assert_eq!(code, 0);
    let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(event["value"]["profiles"][0]["state"], "ok");
    assert_eq!(
        std::fs::read(dir.join(".credentials.json")).unwrap(),
        credentials
    );
    assert!(
        !String::from_utf8(output)
            .unwrap()
            .contains("fixture-access")
    );
}

#[cfg(windows)]
fn write_owner_only(path: &std::path::Path, text: &str) {
    use std::io::Write;
    aac_files::windows_acl::create_owner_only(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

#[cfg(not(windows))]
fn write_owner_only(path: &std::path::Path, text: &str) {
    std::fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_settings_file_nobody_can_read_is_not_a_sign_out() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let settings =
        json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": "sk-ant-oat01-FIXTURESTATICTOKEN"}}).to_string();
    for (name, mode) in [("closed", 0o000), ("loose", 0o644), ("private", 0o600)] {
        let dir = home.path().join(".claude-t3").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        write_owner_only(
            &dir.join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#,
        );
        write_owner_only(&dir.join("settings.json"), &settings);
        std::fs::set_permissions(
            dir.join("settings.json"),
            std::fs::Permissions::from_mode(mode),
        )
        .unwrap();
    }
    let payload = json!({"protocol":1,"verb":"signin-expiry","id":"review","deadlineMs":5000,
        "args":{"home":home.path(),"nowMs":1800000000123_i64}})
    .to_string()
        + "\n";
    let mut output = Vec::new();
    aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let row = |name: &str| {
        event["value"]["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(row("loose")["state"], "unavailable");
    assert_eq!(row("private")["state"], "ok");
    assert_ne!(row("closed")["state"], "logged_out");
    assert_eq!(row("closed")["state"], "unavailable");
    assert!(
        row("closed")["error"]
            .as_str()
            .is_some_and(|error| error.contains("not readable")),
        "{}",
        row("closed")["error"]
    );
}

#[tokio::test]
async fn signin_reports_a_static_token_fingerprint_and_never_the_token() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude-t3/party");
    std::fs::create_dir_all(&dir).unwrap();
    let token = "sk-ant-oat01-FIXTURESTATICTOKEN";
    write_owner_only(
        &dir.join("settings.json"),
        &json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": token, "OTHER": "kept"}}).to_string(),
    );
    let payload = json!({"protocol":1,"verb":"signin-expiry","id":"static","deadlineMs":1000,
        "args":{"home":home.path(),"nowMs":1800000000123_i64}})
    .to_string()
        + "\n";
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    assert_eq!(code, 0);
    let text = String::from_utf8(output).unwrap();
    assert!(!text.contains(token), "{text}");
    let event: serde_json::Value = serde_json::from_str(&text).unwrap();
    let row = event["value"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "party")
        .expect("party row");
    assert_eq!(
        row["state"], "ok",
        "the token in the settings file is the sign-in"
    );
    assert!(row.get("error").is_none(), "{row}");
    assert_eq!(
        row["staticToken"], "sha256:b5d781900a1859d1",
        "the dashboard's fingerprint of the delivered token"
    );
    write_owner_only(
        &dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#,
    );
    let mut output = Vec::new();
    aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let cleared = event["value"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "party")
        .expect("party row");
    assert_eq!(
        cleared["state"], "ok",
        "a cleared saved login is not a sign-out while the token is there: {cleared}"
    );
    assert_eq!(
        cleared["staticToken"], "sha256:b5d781900a1859d1",
        "the token stays said where it was seen: {cleared}"
    );
    let plain = home.path().join(".claude-t3/me");
    std::fs::create_dir_all(&plain).unwrap();
    let mut output = Vec::new();
    aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let me = event["value"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "me")
        .expect("me row");
    assert!(me.get("staticToken").is_none(), "{me}");
}

#[cfg(unix)]
#[tokio::test]
async fn f2_signin_refuses_loose_or_linked_settings_json_and_reports_attention() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let token = "sk-ant-oat01-FIXTUREUNSAFETOKEN000";
    let creds = r#"{"claudeAiOauth":{"accessToken":"fixture-access","refreshToken":"fixture-refresh","expiresAt":1800007200123,"refreshTokenExpiresAt":1800108000123}}"#;

    let dotfiles_default = home.path().join("dotfiles/claude-default");
    std::fs::create_dir_all(&dotfiles_default).unwrap();
    std::fs::write(
        dotfiles_default.join("settings.json"),
        json!({"model": "opus"}).to_string(),
    )
    .unwrap();
    std::fs::write(dotfiles_default.join(".credentials.json"), creds).unwrap();
    std::os::unix::fs::symlink(&dotfiles_default, home.path().join(".claude")).unwrap();

    let loose = home.path().join(".claude-t3/loose");
    std::fs::create_dir_all(&loose).unwrap();
    std::fs::write(
        loose.join("settings.json"),
        json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": token}}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(
        loose.join("settings.json"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();

    let loose_live = home.path().join(".claude-t3/loose-live");
    std::fs::create_dir_all(&loose_live).unwrap();
    std::fs::write(
        loose_live.join("settings.json"),
        json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": token}}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(
        loose_live.join("settings.json"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    std::fs::write(loose_live.join(".credentials.json"), creds).unwrap();

    let linked = home.path().join(".claude-t3/linked");
    std::fs::create_dir_all(&linked).unwrap();
    let outside = home.path().join("other-settings.json");
    std::fs::write(
        &outside,
        json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": token}}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&outside, linked.join("settings.json")).unwrap();

    let hardlinked = home.path().join(".claude-t3/hardlinked");
    std::fs::create_dir_all(&hardlinked).unwrap();
    let hl_settings = hardlinked.join("settings.json");
    std::fs::write(
        &hl_settings,
        json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": token}}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&hl_settings, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::hard_link(&hl_settings, hardlinked.join("extra-copy")).unwrap();

    let plain = home.path().join(".claude-t3/plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(
        plain.join("settings.json"),
        json!({"model": "opus"}).to_string(),
    )
    .unwrap();
    std::fs::set_permissions(
        plain.join("settings.json"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    std::fs::write(plain.join(".credentials.json"), creds).unwrap();

    let symlink_clean = home.path().join(".claude-t3/symlink-clean");
    std::fs::create_dir_all(&symlink_clean).unwrap();
    let clean_target = home.path().join("dotfiles/clean-settings.json");
    std::fs::write(&clean_target, json!({"model": "opus"}).to_string()).unwrap();
    std::os::unix::fs::symlink(&clean_target, symlink_clean.join("settings.json")).unwrap();
    std::fs::write(symlink_clean.join(".credentials.json"), creds).unwrap();

    let symlink_ext = home.path().join(".claude-t3/symlink-ext");
    std::fs::create_dir_all(&symlink_ext).unwrap();
    let ext_target = external.path().join("nix-settings.json");
    std::fs::write(&ext_target, json!({"model": "opus"}).to_string()).unwrap();
    std::os::unix::fs::symlink(&ext_target, symlink_ext.join("settings.json")).unwrap();
    std::fs::write(symlink_ext.join(".credentials.json"), creds).unwrap();

    let oversized = home.path().join(".claude-t3/oversized");
    std::fs::create_dir_all(&oversized).unwrap();
    std::fs::write(
        oversized.join("settings.json"),
        json!({"model": "opus", "pad": "x".repeat(70_000)}).to_string(),
    )
    .unwrap();
    std::fs::write(oversized.join(".credentials.json"), creds).unwrap();

    let payload = json!({"protocol":1,"verb":"signin-expiry","id":"f2","deadlineMs":1000,
        "args":{"home":home.path(),"nowMs":1800000000123_i64}})
    .to_string()
        + "\n";
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    assert_eq!(code, 0);
    let text = String::from_utf8(output).unwrap();
    assert!(!text.contains(token), "{text}");
    let event: serde_json::Value = serde_json::from_str(&text).unwrap();
    let profiles = event["value"]["profiles"].as_array().unwrap();

    for name in ["loose", "linked", "hardlinked"] {
        let row = profiles
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(row["state"], "unavailable", "{name}: {row}");
        assert_eq!(
            row["error"], "settings file is not private",
            "{name}: {row}"
        );
        assert_eq!(
            row["settingsWarning"], "settings file is not private",
            "{name}: {row}"
        );
        assert!(row.get("staticToken").is_none(), "{name}: {row}");
    }

    let loose_live_row = profiles
        .iter()
        .find(|row| row["name"] == "loose-live")
        .expect("loose-live row");
    assert_eq!(
        loose_live_row["state"], "unavailable",
        "a settings file others can read is not readable, never a sign-out: {loose_live_row}"
    );
    assert!(
        loose_live_row["accessExpiresAt"].is_null(),
        "{loose_live_row}"
    );
    assert!(
        loose_live_row["refreshExpiresAt"].is_null(),
        "{loose_live_row}"
    );
    assert!(loose_live_row["loggedOutAt"].is_null(), "{loose_live_row}");
    assert_eq!(
        loose_live_row["error"], "settings file is not private",
        "{loose_live_row}"
    );
    assert_eq!(
        loose_live_row["settingsWarning"], "settings file is not private",
        "{loose_live_row}"
    );
    assert!(
        loose_live_row.get("staticToken").is_none(),
        "{loose_live_row}"
    );

    for name in [
        "default",
        "plain",
        "symlink-clean",
        "symlink-ext",
        "oversized",
    ] {
        let row = profiles
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(row["state"], "ok", "{name}: {row}");
        assert!(row["accessExpiresAt"].is_string(), "{name}: {row}");
        assert!(row["refreshExpiresAt"].is_string(), "{name}: {row}");
        assert!(row.get("error").is_none(), "{name}: {row}");
        assert!(row.get("settingsWarning").is_none(), "{name}: {row}");
        assert!(row.get("staticToken").is_none(), "{name}: {row}");
    }
}

#[tokio::test]
async fn signin_expiry_reads_t3_settings_and_credentials_with_non_ascii_and_floats() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join(".credentials.json"),
        "{\"claudeAiOauth\":{\"accessToken\":\"fixture-access\",\"refreshToken\":\"fixture-refresh\",\"expiresAt\":1800007200123,\"refreshTokenExpiresAt\":1800108000123,\"ratio\":0.5,\"label\":\"caf\u{e9}\"}}",
    )
    .unwrap();
    std::fs::create_dir_all(home.path().join(".t3/userdata")).unwrap();
    std::fs::write(
        home.path().join(".t3/userdata/settings.json"),
        "{\"ratio\": 0.5, \"providerInstances\": {\"claude_me\": {\"driver\": \"claudeAgent\", \"displayName\": \"Claude \u{b7} me\"}}}",
    )
    .unwrap();
    let payload = json!({"protocol":1,"verb":"signin-expiry","id":"expiry","deadlineMs":1000,"args":{"home":home.path(),"nowMs":1800000000123_i64}}).to_string()+"\n";
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
        .await
        .unwrap();
    assert_eq!(code, 0);
    let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert!(event["value"].get("fallback").is_none(), "{event}");
    assert_eq!(event["value"]["profiles"][0]["state"], "ok", "{event}");
    assert!(!event.to_string().contains("fixture-access"));
}

#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_settings_leaf_is_incomplete_discovery_not_a_verb_decline() {
    use std::os::unix::fs::PermissionsExt;
    if aac_files::path::uid() == 0 {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let userdata = home.path().join(".t3/userdata");
    std::fs::create_dir_all(&userdata).unwrap();
    let settings = userdata.join("settings.json");
    std::fs::write(&settings, json!({"providerInstances":{}}).to_string()).unwrap();
    std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o000)).unwrap();
    let payload = json!({"protocol":1,"verb":"signin-expiry","id":"leaf","deadlineMs":5000,"args":{"home":home.path(),"nowMs":1800000000123_i64}}).to_string()+"\n";
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output).await;
    std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o600)).unwrap();
    let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
    if aac_files::read::search_capable() {
        assert_eq!(code.unwrap(), 0);
        assert_eq!(event["type"], "result");
        let value = &event["value"];
        let profiles = value["profiles"].as_array().expect("an inventory answers");
        assert!(
            profiles
                .iter()
                .any(|p| p["name"] == "saved-profiles" && p["state"] == "unavailable"),
            "read_failed() marks discovery incomplete: {value}"
        );
    } else {
        assert_eq!(code.unwrap(), 1);
        assert_eq!(event["type"], "failure", "{event}");
        assert_eq!(event["failure"]["cause"], "refused", "{event}");
    }
}

#[cfg(not(feature = "parity-fixtures"))]
#[derive(Default)]
struct RefusalWorker(Option<std::process::Child>);

#[cfg(not(feature = "parity-fixtures"))]
impl RefusalWorker {
    fn start(&mut self, home: &std::path::Path, stall: bool) {
        let output = std::fs::File::create(home.join("worker.log")).expect("fixture worker output");
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("fixture executable"));
        command.env_clear();
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        self.0 = Some(
            command
                .args([
                    "--exact",
                    "production_verbs_refuse_fixture_injection",
                    "--nocapture",
                ])
                .env("HOME", home)
                .env("USERPROFILE", home)
                .env("CCS_HOME", home.join("ccs"))
                .env("AAC_REFUSAL_WORKER_HOME", home)
                .env("AAC_REFUSAL_WORKER_STALL", if stall { "1" } else { "0" })
                .stdin(std::process::Stdio::null())
                .stderr(output.try_clone().expect("fixture worker error output"))
                .stdout(output)
                .spawn()
                .expect("start the fixture refusal worker"),
        );
    }

    fn wait_or_stop(&mut self, budget: Duration) -> Option<std::process::ExitStatus> {
        if let Some(status) = self.wait(budget) {
            return Some(status);
        }
        self.stop();
        None
    }

    fn wait(&mut self, budget: Duration) -> Option<std::process::ExitStatus> {
        let child = self.0.as_mut().expect("started fixture refusal worker");
        let deadline = std::time::Instant::now() + budget;
        loop {
            if let Some(status) = child.try_wait().expect("check fixture refusal worker") {
                return Some(status);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn stop(&mut self) {
        let Some(child) = self.0.as_mut() else {
            return;
        };
        let _ = child.kill();
        if self.wait(Duration::from_secs(30)).is_none() {
            if std::thread::panicking() {
                eprintln!("fixture refusal worker could not be reaped within 30 seconds");
            } else {
                panic!("fixture refusal worker could not be reaped within 30 seconds");
            }
        }
    }
}

#[cfg(not(feature = "parity-fixtures"))]
impl Drop for RefusalWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(feature = "parity-fixtures"))]
fn refusal_worker_checks(home: &std::path::Path) {
    let (finished, watchdog) = std::sync::mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        if watchdog.recv_timeout(Duration::from_secs(25))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            eprintln!("fixture refusal worker exceeded its own real-time cap");
            std::process::exit(124);
        }
    });
    let clock = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("agent test runtime");
    if std::env::var_os("AAC_REFUSAL_WORKER_STALL").is_some_and(|value| value == "1") {
        std::fs::write(home.join("worker-ready"), b"").expect("fixture worker readiness");
        std::thread::sleep(Duration::from_secs(20));
        panic!("the stalled fixture refusal worker was not stopped");
    }
    clock.block_on(async {
        for (verb, args) in [
            ("signin-expiry", json!({"home": home, "keychain":{}})),
            ("inventory", json!({"probe":"cores=1","platform":"linux"})),
            (
                "scan-usage",
                json!({"kinds":["codex"],"minDateMs":0,"_scanFixture":{"home":home,"env":{}}}),
            ),
        ] {
            let payload =
                json!({"protocol":1,"verb":verb,"id":"fixture","deadlineMs":1000,"args":args})
                    .to_string()
                    + "\n";
            let mut output = Vec::new();
            let code =
                aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output).await;
            assert_eq!(code.unwrap(), 1, "{verb} must decline fixture arguments");
            let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
            assert_eq!(event["failure"]["cause"], "refused", "{verb}");
        }
    });
    clock.shutdown_timeout(Duration::from_secs(1));
    drop(finished);
    watchdog.join().expect("fixture refusal watchdog");
}

#[cfg(not(feature = "parity-fixtures"))]
#[test]
fn production_verbs_refuse_fixture_injection() {
    if let Some(home) = std::env::var_os("AAC_REFUSAL_WORKER_HOME") {
        refusal_worker_checks(std::path::Path::new(&home));
        return;
    }
    let home = tempfile::tempdir().expect("synthetic home");
    let mut worker = RefusalWorker::default();
    worker.start(home.path(), false);
    let status = worker
        .wait_or_stop(Duration::from_secs(15))
        .expect("the fixture refusal replies did not arrive within 15 seconds");
    assert!(
        status.success(),
        "fixture refusal worker failed: {}",
        std::fs::read_to_string(home.path().join("worker.log")).expect("fixture worker output")
    );
}

#[cfg(not(feature = "parity-fixtures"))]
#[test]
fn production_verbs_refusal_timeout_reaps_a_stalled_worker() {
    let home = tempfile::tempdir().expect("synthetic home");
    let mut worker = RefusalWorker::default();
    worker.start(home.path(), true);
    let ready = home.path().join("worker-ready");
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !ready.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the fixture worker never reached the stall"
        );
        assert!(
            worker.wait(Duration::from_millis(5)).is_none(),
            "the fixture worker exited before its stall"
        );
    }
    assert!(
        worker.wait_or_stop(Duration::from_millis(100)).is_none(),
        "the stalled worker must time out"
    );
    let status = worker
        .wait(Duration::ZERO)
        .expect("the timeout must reap the worker before returning");
    assert!(
        !status.success(),
        "the stalled worker should have been killed"
    );
}

#[cfg(feature = "parity-fixtures")]
#[tokio::test]
async fn scan_uses_the_shared_library_without_changing_its_reply_bytes() {
    let home_agent = tempfile::tempdir().unwrap();
    let home_lib = tempfile::tempdir().unwrap();
    let home_stateless = tempfile::tempdir().unwrap();
    let args = json!({"kinds":["codex","claude","cursor","devin"],"minDateMs":0,"presence":true,"cwd":false});
    let parsed = aac_usage::protocol::parse_request(&serde_json::to_vec(&args).unwrap()).unwrap();
    let env = aac_usage::discover::env_from(std::iter::empty::<(String, String)>());
    let cap = aac_protocol::MAX_SCAN_FRAME_BYTES - 64;
    let expected = String::from_utf8(aac_usage::protocol::scan_persistent_bounded_bytes(
        parsed.clone(),
        home_lib.path(),
        &env,
        cap,
    ))
    .unwrap();
    let mut persistent: serde_json::Value = serde_json::from_str(&expected).unwrap();
    assert_eq!(persistent["reader"]["tombstones"], json!(true));
    let stateless = aac_usage::protocol::scan(&parsed, home_stateless.path(), &env);
    assert!(stateless["reader"].get("tombstones").is_none());
    persistent["reader"]
        .as_object_mut()
        .unwrap()
        .remove("tombstones");
    assert_eq!(persistent, stateless);
    let mut fixture_args = args;
    fixture_args["_scanFixture"] = json!({"home":home_agent.path(),"env":{}});
    let input = json!({"protocol":1,"verb":"scan-usage","id":"scan-fixture","deadlineMs":5000,"args":fixture_args}).to_string() + "\n";
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(input.as_bytes())?;
            child.wait_with_output()
        })
        .unwrap();
    assert!(output.status.success());
    let bytes = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        bytes,
        format!(
            "{{\"type\":\"result\",\"protocol\":1,\"id\":\"scan-fixture\",\"value\":{expected}}}\n"
        )
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_scan_reads_its_files_with_huge_pages_off() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap().join("home");
    let project = home.join(".claude/projects/-work");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("00000000-0000-4000-8000-000000000001.jsonl");
    std::fs::write(&transcript, "{\"type\":\"summary\"}\n").unwrap();
    let receipt = root.path().join("receipt");
    let args = json!({"kinds":["claude"],"minDateMs":0,"presence":true,"cwd":false});
    let input =
        json!({"protocol":1,"verb":"scan-usage","id":"huge-pages","deadlineMs":60000,"args":args})
            .to_string()
            + "\n";
    let output = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .env_clear()
        .env("HOME", &home)
        .env("CCS_HOME", home.join(".ccs"))
        .env(
            "LD_PRELOAD",
            aac_test_support::gated_read_shim(root.path()).unwrap(),
        )
        .env("AAC_GATED_READ_PATH", &transcript)
        .env("AAC_GATED_READ_RECEIPT", &receipt)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child.stdin.take().unwrap().write_all(input.as_bytes())?;
            child.wait_with_output()
        })
        .unwrap();
    assert!(output.status.success());
    let receipt = std::fs::read_to_string(&receipt).expect("the scan never read the transcript");
    let seen: Vec<_> = receipt
        .lines()
        .filter_map(|line| line.strip_prefix("huge-pages-off "))
        .collect();
    assert!(!seen.is_empty(), "{receipt}");
    assert!(
        seen.iter().all(|off| *off == "1"),
        "the scan read a transcript with huge pages on: {receipt}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_app_update_child_keeps_huge_pages_enabled() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let bin = root.path().join("bin");
    let state = root.path().join("state");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let marker = root.path().join("child-thp");
    let claude = bin.join("claude");
    aac_test_support::write_executable(
        &claude,
        format!(
            "#!/bin/sh\n/bin/sed -n 's/^THP_enabled:[[:space:]]*//p' /proc/self/status > '{}'\nexit 1\n",
            marker.display()
        )
        .as_bytes(),
        0o755,
    )
    .unwrap();
    let payload = "{\"protocol\":1,\"verb\":\"apps\",\"id\":\"thp-child\",\"deadlineMs\":10000,\"args\":{\"platform\":\"ubuntu\",\"jobId\":\"cdc2d248a04f48a894be80bd777d866d\",\"action\":\"update\",\"apps\":[\"claude-code\"]}}\n";
    let output = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .env_clear()
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("CCS_HOME", home.join(".ccs"))
        .env("AAC_APP_UPDATE_STATE_DIR", &state)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child.stdin.take().unwrap().write_all(payload.as_bytes())?;
            child.wait_with_output()
        })
        .unwrap();
    let seen = std::fs::read_to_string(&marker).unwrap_or_else(|error| {
        panic!(
            "the app-update child did not run: {error}; stdout={}; stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert_eq!(
        seen.trim(),
        "1",
        "an app-update child inherited disabled huge pages"
    );
}

#[test]
fn aac_agent_runs_on_tuned_mimalloc() {
    let home = tempfile::tempdir().unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_aac-agent"));
    command
        .arg("--version")
        .env_clear()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("CCS_HOME", home.path().join(".ccs"))
        .env("MIMALLOC_VERBOSE", "1");
    for kept in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(kept) {
            command.env(kept, value);
        }
    }
    let output = command.output().unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("mimalloc: process init: 0x") || stderr.contains("option 'purge_delay'"),
        "aac-agent did not start on mimalloc:\n{stderr}"
    );
    let mut options = std::collections::BTreeMap::new();
    for line in stderr.lines() {
        let Some(rest) = line.trim().strip_prefix("option '") else {
            continue;
        };
        let Some((name, tail)) = rest.split_once("':") else {
            continue;
        };
        let Some(token) = tail.split_whitespace().next() else {
            continue;
        };
        if let Ok(value) = token.parse::<i64>() {
            options.insert(name.to_owned(), value);
        }
    }
    assert_eq!(
        options.get("arena_eager_commit").copied(),
        Some(0),
        "{stderr}"
    );
    assert_eq!(options.get("purge_decommits").copied(), Some(1), "{stderr}");
    assert_eq!(options.get("purge_delay").copied(), Some(0), "{stderr}");
    let eager = options
        .get("deprecated_eager_commit")
        .or_else(|| options.get("eager_commit"))
        .copied();
    assert_eq!(eager, Some(0), "{stderr}");
}

#[cfg(target_os = "linux")]
fn run_and_measure_max_rss_kib(
    binary: &std::path::Path,
    home: &std::path::Path,
    frame: &[u8],
) -> (bool, Vec<u8>, Vec<u8>, u64) {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, ExitStatus, Stdio};

    struct Probe(Option<Child>);

    impl Probe {
        fn wait(&mut self, duration: Duration) -> Option<ExitStatus> {
            let deadline = std::time::Instant::now() + duration;
            let child = self.0.as_mut().expect("started memory probe");
            loop {
                if let Some(status) = child.try_wait().expect("check memory probe process") {
                    drop(self.0.take());
                    return Some(status);
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            let Some(child) = &self.0 else {
                return;
            };
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(child.id() as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
            if self.wait(Duration::from_secs(30)).is_none() {
                if std::thread::panicking() {
                    eprintln!("memory probe process did not stop within 30 seconds");
                } else {
                    panic!("memory probe process did not stop within 30 seconds");
                }
            }
        }
    }

    let probe_files = tempfile::tempdir_in(home).expect("memory probe files");
    let input = probe_files.path().join("input");
    let output = probe_files.path().join("output");
    let errors = probe_files.path().join("errors");
    let metric = probe_files.path().join("maxrss");
    std::fs::write(&input, frame).expect("write scanner frame");
    let mut cmd = if ["/usr/bin/time", "/usr/bin/timeout"]
        .into_iter()
        .all(|path| std::path::Path::new(path).is_file())
    {
        let mut command = Command::new("/usr/bin/timeout");
        command
            .args(["--kill-after=2s", "40s", "/usr/bin/time", "-o"])
            .arg(&metric)
            .args(["-f", "%M", "--"])
            .arg(binary);
        command
    } else {
        let mut command = Command::new("python3");
        command
            .arg("-c")
            .arg(
                r#"import os, signal, sys
pid = os.fork()
if pid == 0:
    os.execv(sys.argv[2], [sys.argv[2]])
timed_out = False
def abort(signum, frame):
    global timed_out
    timed_out = True
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
signal.signal(signal.SIGALRM, abort)
signal.alarm(40)
_, status, usage = os.wait4(pid, 0)
signal.alarm(0)
with open(sys.argv[1], 'w') as metric:
    metric.write(str(usage.ru_maxrss))
sys.exit(124 if timed_out else os.waitstatus_to_exitcode(status))"#,
            )
            .arg(&metric)
            .arg(binary);
        command
    };
    let mut probe = Probe(None);
    probe.0 = Some(
        cmd.env_clear()
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("CCS_HOME", home.join(".ccs"))
            .process_group(0)
            .stdin(Stdio::from(
                std::fs::File::open(&input).expect("open scanner frame"),
            ))
            .stdout(Stdio::from(
                std::fs::File::create(&output).expect("open scanner output"),
            ))
            .stderr(Stdio::from(
                std::fs::File::create(&errors).expect("open scanner errors"),
            ))
            .spawn()
            .expect("start bounded scanner memory probe"),
    );
    let status = probe
        .wait(Duration::from_secs(45))
        .expect("memory probe must finish within 45 seconds");
    assert_ne!(
        status.code(),
        Some(124),
        "agent memory probe exceeded its 40 second cap"
    );
    let stdout = std::fs::read(output).expect("read scanner output");
    let stderr = std::fs::read(errors).expect("read scanner errors");
    let max_rss_kib = std::fs::read_to_string(metric)
        .expect("max RSS metric file")
        .trim()
        .parse::<u64>()
        .expect("valid max RSS KiB");
    (status.success(), stdout, stderr, max_rss_kib)
}

#[cfg(target_os = "linux")]
fn live_shaped_codex_checkpoint_memory(legacy: bool) {
    use serde_json::Value;
    use std::io::{Read, Write};
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, UNIX_EPOCH};

    let home = tempfile::tempdir().unwrap();
    let codex_dir = home.path().join(".codex/sessions/2026/11/14");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let settled_file =
        codex_dir.join("rollout-2026-11-14T12-00-00-3e43c7f5-744b-4790-9d0b-06042ecf0a20.jsonl");
    let settled_body = concat!(
        "{\"type\":\"session_meta\",\"payload\":{\"id\":\"settled-sess\",\"model_provider\":\"openai\"}}\n",
        "{\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-6.1-sol\"}}\n",
        "{\"timestamp\":\"2026-11-14T12:00:00Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":100,\"output_tokens\":10}}}}\n"
    );
    std::fs::write(&settled_file, settled_body).unwrap();
    let old_ms: i64 = 1_794_657_600_000;
    std::fs::File::options()
        .write(true)
        .open(&settled_file)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis(old_ms as u64))
        .unwrap();
    let meta = std::fs::metadata(&settled_file).unwrap();
    let settled_path_key = aac_usage::util::filekey("codex", &settled_file);
    let settled_key = aac_usage::read::codex::file_key_for("settled-sess");
    let settled_fp = aac_usage::util::fingerprint(&settled_file).unwrap();

    struct SettledJsonGen {
        first: String,
        idx: u32,
        total: u32,
        old_ms: i64,
        buf: Vec<u8>,
        pos: usize,
        done: bool,
    }
    impl Read for SettledJsonGen {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            while self.pos >= self.buf.len() {
                if self.done {
                    return Ok(0);
                }
                self.buf.clear();
                self.pos = 0;
                if !self.first.is_empty() {
                    self.buf.extend_from_slice(self.first.as_bytes());
                    self.first.clear();
                } else if self.idx < self.total {
                    let i = self.idx;
                    self.idx += 1;
                    let mix = |mut x: u64| -> u64 {
                        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
                        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                        x ^ (x >> 31)
                    };
                    let b = u64::from(i).wrapping_mul(16);
                    let (k0, k1, k2, k3) = (mix(b), mix(b + 1), mix(b + 2), mix(b + 3));
                    let (h0, h1, h2, h3) = (mix(b + 4), mix(b + 5), mix(b + 6), mix(b + 7));
                    let (t0, t1, t2, t3) = (mix(b + 8), mix(b + 9), mix(b + 10), mix(b + 11));
                    let (p0, p1, p2, p3) = (mix(b + 12), mix(b + 13), mix(b + 14), mix(b + 15));
                    let _ = write!(
                        self.buf,
                        ",\"{k0:016x}{k1:016x}{k2:016x}{k3:016x}\":{{\"newestUsageMs\":{ms},\"size\":{sz},\"mtimeMs\":{ms},\"head\":\"{h0:016x}{h1:016x}{h2:016x}{h3:016x}\",\"tail\":\"{t0:016x}{t1:016x}{t2:016x}{t3:016x}\",\"pathKey\":\"{p0:016x}{p1:016x}{p2:016x}{p3:016x}\",\"fileIdentity\":\"fd00:{i:x}\",\"settledCheckedSlot\":2991000,\"appendState\":{{\"head\":\"{h0:016x}{h1:016x}{h2:016x}{h3:016x}\",\"tail\":\"{t0:016x}{t1:016x}{t2:016x}{t3:016x}\",\"parser\":{{\"model\":\"gpt-6.1-sol\",\"provider\":\"openai\",\"previous\":[{inp}.0,{out}.0,{cr}.0,0.0],\"sessionDigest\":\"{k0:016x}\"}}}}}}",
                        ms = self.old_ms,
                        sz = 4096u64 + u64::from(i),
                        inp = 10_000 + (i % 50_000),
                        out = 500 + (i % 4_000),
                        cr = 4_000 + (i % 20_000),
                    );
                } else {
                    self.buf.push(b'}');
                    self.done = true;
                }
            }
            let n = out.len().min(self.buf.len() - self.pos);
            out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    let env = aac_usage::discover::Env::from([
        (
            "HOME".to_owned(),
            home.path().to_string_lossy().into_owned(),
        ),
        (
            "CCS_HOME".to_owned(),
            home.path().join(".ccs").to_string_lossy().into_owned(),
        ),
        ("PATH".to_owned(), String::new()),
    ]);
    let cold_request = json!({
        "kinds":["codex"], "minDateMs":0, "deadlineMs":5000,
        "presence":false, "fingerprints":{"_store":{}}
    });
    let request = aac_usage::protocol::parse_request(cold_request.to_string().as_bytes())
        .expect("cold request");
    let cold = aac_usage::protocol::scan_persistent(&request, home.path(), &env);
    let prefix =
        cold["kinds"]["codex"]["fingerprints"][&settled_key]["appendState"]["parser"]["prefixHash"]
            .as_str()
            .filter(|hash| hash.len() == 64)
            .expect("fixture prefix hash");
    let mut first = json!({
        "newestUsageMs": old_ms,
        "size": meta.len(),
        "mtimeMs": aac_usage::util::mtime_ms(&meta),
        "head": settled_fp.head,
        "tail": settled_fp.tail,
        "pathKey": settled_path_key,
        "fileIdentity":format!("{:x}:{:x}", meta.dev(), meta.ino()),
        "settledCheckedSlot":2_991_000,
        "appendState":{
            "head": settled_fp.head,
            "tail": settled_fp.tail,
            "parser":{
                "model":"gpt-6.1-sol","provider":"openai",
                "previous":[100.0,10.0,0.0,0.0],"sessionDigest":"0123456789abcdef"
            }
        }
    });
    if !legacy {
        first["appendState"]["parser"]["prefixHash"] = json!(prefix);
    }
    let measured_scan = |saved: &Value, phase| {
        let mut first = json!({settled_key.clone(): saved}).to_string();
        assert_eq!(first.pop(), Some('}'));
        let packed = aac_usage::protocol::pack_settled_from_reader(SettledJsonGen {
            first,
            idx: 0,
            total: 35_000,
            old_ms,
            buf: Vec::with_capacity(1024),
            pos: 0,
            done: false,
        })
        .expect("pack settled fixture");
        let frame = json!({
            "protocol": 1,
            "verb": "scan-usage",
            "id": "r4-vmhwm-fixture",
            "deadlineMs": 30_000,
            "args": {
                "kinds": ["codex"],
                "minDateMs": 0,
                "cwd": false,
                "fingerprints": {
                    "_store": {
                        "settledBefore": {"codex": old_ms + 86_400_000},
                        "settledSlot": 2_991_000u64,
                        "settledPacked": {"codex": packed}
                    },
                    "codex": {}
                }
            }
        })
        .to_string()
            + "\n";
        let frame_mib = frame.len() as f64 / (1024.0 * 1024.0);
        let binary = std::env::var_os("AAC_AGENT_BENCH_BIN")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent")));
        let (ok, stdout, stderr, max_rss_kib) =
            run_and_measure_max_rss_kib(&binary, home.path(), frame.as_bytes());
        assert!(
            ok,
            "aac-agent failed (frame={frame_mib:.2} MiB) stderr={}",
            String::from_utf8_lossy(&stderr)
        );
        let event: Value = serde_json::from_slice(&stdout).expect("scanner result");
        assert_eq!(event["type"], "result");
        assert_eq!(event["value"]["kinds"]["codex"]["state"], "ok");
        assert_eq!(event["value"]["kinds"]["codex"]["settledPacked"], true);
        let max_rss_mib = max_rss_kib as f64 / 1024.0;
        eprintln!(
            "aac-agent live-shaped {phase} VmHWM: {max_rss_mib:.2} MiB ({max_rss_kib} KiB), wire frame: {frame_mib:.2} MiB"
        );
        const BUDGET_KIB: u64 = 56 * 1024;
        assert!(
            max_rss_kib <= BUDGET_KIB,
            "aac-agent {phase} VmHWM exceeded the {BUDGET_KIB} KiB budget: {max_rss_mib:.2} MiB ({max_rss_kib} KiB)"
        );
        event
    };

    let first = measured_scan(
        &first,
        if legacy {
            "release 78 replay"
        } else {
            "settled pass"
        },
    );
    let value = &first["value"];
    let kind = &value["kinds"]["codex"];
    let print = &kind["fingerprints"][&settled_key];
    if legacy {
        assert_ne!(print["settledConfirmed"], true);
        assert_eq!(print["appendState"]["parser"]["prefixHash"], prefix);
        assert_eq!(kind["replacedFiles"], json!([settled_key]));
        assert_eq!(value["rows"][0]["i"], 100);
        let next = measured_scan(print, "post-replay settled pass");
        assert_eq!(next["value"]["rows"], json!([]));
        let next_kind = &next["value"]["kinds"]["codex"];
        assert!(next_kind["replacedFiles"].is_null());
        assert_eq!(
            next_kind["fingerprints"][&settled_key]["settledConfirmed"],
            true
        );
    } else {
        assert_eq!(value["rows"], json!([]));
        assert_eq!(print["settledConfirmed"], true);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn scan_usage_live_shaped_settled_packed_stays_under_56_mib_vmhwm() {
    live_shaped_codex_checkpoint_memory(false);
}

#[cfg(target_os = "linux")]
#[test]
fn scan_usage_live_shaped_release_78_replays_once_under_56_mib_vmhwm() {
    live_shaped_codex_checkpoint_memory(true);
}

#[tokio::test]
async fn large_history_frames_do_not_loosen_other_verb_limits() {
    for (verb, expected) in [
        ("claude-history", Cause::Refused),
        ("quota-read", Cause::OutputTooLarge),
    ] {
        let mut bytes=serde_json::to_vec(&json!({"protocol":1,"id":"history-budget","verb":verb,"deadlineMs":1000,"args":{"mode":"collect","padding":"x".repeat(aac_protocol::MAX_FRAME_BYTES)}})).expect("large synthetic envelope");
        bytes.push(b'\n');
        let mut output = Vec::new();
        assert_eq!(
            aac_agent::run(tokio::io::BufReader::new(bytes.as_slice()), &mut output)
                .await
                .expect("bounded agent"),
            1
        );
        match serde_json::from_slice::<Event>(&output).expect("failure event") {
            Event::Failure { failure, .. } => assert_eq!(failure.cause, expected, "{verb}"),
            event => panic!("unexpected event: {event:?}"),
        }
    }
}

#[tokio::test]
async fn a_failover_frame_that_fails_the_strict_input_check_is_refused_honestly() {
    for (action, args) in [
        (
            "collect",
            r#"{"version":1,"action":"collect","provider":"claude","homeDir":"/home/café"}"#,
        ),
        (
            "inventory",
            r#"{"version":1.0,"action":"inventory","provider":"codex"}"#,
        ),
        (
            "inventory",
            r#"{"version":1,"action":"inventory","provider":"claude","provider":"claude"}"#,
        ),
    ] {
        let payload = format!(
            r#"{{"protocol":1,"verb":"failover-inventory","id":"strict","deadlineMs":5000,"args":{args}}}"#
        ) + "\n";
        let mut output = Vec::new();
        let code = aac_agent::run(tokio::io::BufReader::new(payload.as_bytes()), &mut output)
            .await
            .unwrap();
        assert_eq!(code, 0);
        let event: serde_json::Value = serde_json::from_slice(&output).unwrap();
        let value = &event["value"];
        assert_ne!(value, &json!({"fallback":"python"}), "{args}");
        assert_eq!(value["action"], action, "{value}");
        assert_eq!(value["reason"], "request-not-proven", "{value}");
        if action == "collect" {
            assert_eq!(value["failureCode"], "unavailable");
            assert_eq!(value["sample"], serde_json::Value::Null);
        } else {
            assert_eq!(value["failed"], true);
            assert_eq!(value["candidates"], json!([]));
        }
    }
}

#[test]
fn t3_helper_subcommands_run_before_agent_framing() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .arg("--t3-issuer")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("agent runs");
    assert_eq!(status.code(), Some(125));
}

fn build_input_closing_wrapper(folder: &std::path::Path) -> std::path::PathBuf {
    let wrapper = folder.join(format!("wrapper{}", std::env::consts::EXE_SUFFIX));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let built = std::process::Command::new(rustc)
        .args(["--edition", "2024"])
        .arg("tests/fixtures/input_closing_wrapper.rs")
        .arg("-o")
        .arg(&wrapper)
        .status()
        .unwrap();
    assert!(built.success(), "build the input-closing wrapper");
    wrapper
}

#[tokio::test]
async fn controls_written_after_the_peer_closed_its_input_keep_the_finished_reply() {
    let gate = tempfile::tempdir().unwrap();
    let wrapper = build_input_closing_wrapper(gate.path());
    let request = b"{\"protocol\":1,\"verb\":\"health\",\"id\":\"late-control\",\"deadlineMs\":1000,\"args\":{}}\n";
    let computer = computer();
    let options = CallOptions::new(Duration::from_secs(20), 4096);
    let (control, controls) = tokio::sync::mpsc::channel(2);
    let (output, _streamed) = tokio::sync::mpsc::channel(4);
    let argv = [
        wrapper.into(),
        env!("CARGO_BIN_EXE_aac-agent").into(),
        gate.path().into(),
    ];
    let call =
        computer.execute_controlled(&argv, request.to_vec().into(), &options, controls, output);
    tokio::pin!(call);
    let input_closed = gate.path().join("input-closed");
    tokio::select! {
        biased;
        ended = &mut call => panic!(
            "the call ended while its wrapper was held: {:?}",
            ended.map(|output| output.code)
        ),
        _ = async {
            while !input_closed.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        } => {}
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        while control.send(b"{\"cancel\":true}\n".to_vec()).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the transport met the closed input while the wrapper was alive");
    std::fs::write(gate.path().join("release"), b"").unwrap();
    let output = call.await.unwrap();
    assert_eq!(output.code, Some(0));
    assert!(
        matches!(
            serde_json::from_slice::<Event>(&output.stdout),
            Ok(Event::Result { ref id, .. }) if id == "late-control"
        ),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

const SOONER_THAN_THE_AGENT_WAITS_FOR_ITS_OWN_WORK: Duration = Duration::from_millis(1500);

#[test]
fn the_agent_exits_after_its_terminal_frame_with_stdin_still_open() {
    use std::io::{BufRead, Write};
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(b"{\"protocol\":1,\"verb\":\"health\",\"id\":\"fixture\",\"deadlineMs\":1000,\"args\":{}}\n")
        .unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(
        matches!(
            serde_json::from_str::<Event>(&line).unwrap(),
            Event::Result { .. }
        ),
        "{line}"
    );
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > SOONER_THAN_THE_AGENT_WAITS_FOR_ITS_OWN_WORK {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(stdin);
    assert!(
        status.is_some(),
        "aac-agent stayed alive after its terminal frame while stdin was open"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn codex_reset_subcommand_runs_isolated_step3_read_and_send_with_guards() {
    use base64::Engine;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("vm-home");
    let xdg = dir.path().join("xdg");
    let local_bin = home.join(".local").join("bin");
    let t3_dir = home.join(".codex-t3").join("work");
    for d in [&home, &xdg, &local_bin, &t3_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let stamp = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let jwt = |claims: serde_json::Value| {
        format!("{}.{}.c2ln", encode(json!({"alg":"none"})), encode(claims))
    };
    let write_auth = |exp_s: i64, refreshed: Option<&str>| {
        let mut auth = json!({"tokens":{
            "id_token": jwt(json!({
                "email": "work@example.test",
                "https://api.openai.com/auth": {"chatgpt_account_id": "acct-work-1"}
            })),
            "access_token": jwt(json!({"exp": exp_s})),
            "refresh_token": "SYNTHETIC-NEVER-EXPOSE-REFRESH",
            "account_id": "acct-work-1",
        }});
        if let Some(r) = refreshed {
            auth["last_refresh"] = json!(r);
        }
        let bytes = auth.to_string();
        std::fs::write(t3_dir.join("auth.json"), &bytes).unwrap();
        std::fs::set_permissions(
            t3_dir.join("auth.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        bytes
    };
    let auth_before = write_auth((now_ms / 1000) + 86_400, Some(&stamp(now_ms)));
    let pin_identity = sha256_hex(
        serde_json::to_vec(&json!([
            "codex",
            ["acct-work-1", null, null, null, "work@example.test"]
        ]))
        .unwrap(),
    );

    let launches_log = dir.path().join("launches.jsonl");
    let mode_file = dir.path().join("mode.txt");
    std::fs::write(&mode_file, "ok").unwrap();
    let fake_codex = local_bin.join("codex");
    aac_test_support::write_executable(&fake_codex, format!(
            r#"#!/usr/bin/python3
import json, os, stat, sys
home = os.environ['CODEX_HOME']
auth = json.load(open(os.path.join(home, 'auth.json')))
tokens = auth['tokens']
with open({launches:?}, 'a') as f:
    f.write(json.dumps({{
        'codex_home': home,
        'home': os.environ.get('HOME'),
        'dir_mode': stat.S_IMODE(os.stat(home).st_mode),
        'auth_mode': auth.get('auth_mode'),
        'refresh_token': tokens.get('refresh_token'),
        'leaked_env': sorted(k for k in os.environ if k.startswith(('OPENAI_', 'CODEX_API', 'AWS_', 'CCS_', 'XDG_'))),
    }}) + '\n')
mode = open({mode:?}).read().strip()
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
    elif m == 'account/read':
        if mode == '401-read':
            print(json.dumps({{'id': req['id'], 'error': {{'code': -32000, 'message': 'workspace routing discovery unauthorized (401)'}}}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'account': {{'type': 'chatgpt', 'email': 'work@example.test'}}}}}}), flush=True)
    elif m == 'account/rateLimits/read':
        print(json.dumps({{'id': req['id'], 'result': {{
            'accountId': 'acct-work-1',
            'rateLimits': {{'primary': {{'usedPercent': 20}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'c1', 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}}}), flush=True)
    elif m == 'account/rateLimitResetCredit/consume':
        if mode == '401-consume':
            print(json.dumps({{'id': req['id'], 'error': {{'code': -32000, 'message': 'unauthorized (401)'}}}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'outcome': 'reset'}}}}), flush=True)
    else:
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
"#,
            launches = launches_log.to_string_lossy(),
            mode = mode_file.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let call_agent = |req: serde_json::Value| -> (i32, String, serde_json::Value) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
            .arg("--codex-reset")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &xdg)
            .env("OPENAI_FEDERATION_RULE_ID", "should-never-leak")
            .env("OPENAI_API_KEY", "sk-never-leak")
            .env("CODEX_API_KEY", "sk-never-leak")
            .env("AWS_ACCESS_KEY_ID", "AKIA-never-leak")
            .env("CCS_HOME", &home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(json!({"request": req}).to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            !text.contains("SYNTHETIC-NEVER-EXPOSE-REFRESH"),
            "no refresh token on wire"
        );
        assert!(!text.contains("eyJ"), "no JWT token on wire: {text}");
        let val = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
        (out.status.code().unwrap_or(-1), text, val)
    };

    let (code, _, cap) = call_agent(json!({
        "action": "capture",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0, "{cap}");
    assert_eq!(cap["account"], "acct-work-1", "{cap}");
    assert_eq!(cap["email"], "work@example.test", "{cap}");
    let auth_binding = cap["authBinding"].as_str().unwrap().to_owned();
    assert_eq!(auth_binding.len(), 64);
    assert!(!launches_log.exists(), "capture must never launch codex");

    let (code, _, read_out) = call_agent(json!({
        "action": "read",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-work-1",
        "expectedAuthBinding": auth_binding,
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0, "{read_out}");
    let snapshot = &read_out["snapshot"];
    assert_eq!(snapshot["identity"]["account"], "acct-work-1", "{read_out}");
    assert_eq!(snapshot["accountLabel"], "work@example.test");
    let source_binding = snapshot["sourceBinding"].as_str().unwrap().to_owned();
    let grants = snapshot["grants"].clone();

    let launches: Vec<serde_json::Value> = std::fs::read_to_string(&launches_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0]["dir_mode"], 0o700);
    assert_eq!(launches[0]["auth_mode"], "chatgptAuthTokens");
    assert_eq!(launches[0]["refresh_token"], "");
    assert_eq!(launches[0]["home"], launches[0]["codex_home"]);
    assert_eq!(launches[0]["leaked_env"], json!([]));
    assert!(
        !std::path::Path::new(launches[0]["codex_home"].as_str().unwrap()).exists(),
        "temp CODEX_HOME must be deleted on exit"
    );
    assert_eq!(
        std::fs::read_to_string(t3_dir.join("auth.json")).unwrap(),
        auth_before
    );

    let (code, _, stale) = call_agent(json!({
        "action": "read",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-work-1",
        "expectedAuthBinding": "f".repeat(64),
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0);
    assert_eq!(stale["unavailable"], true);
    assert_eq!(stale["reason"], "stale-inventory");
    assert_eq!(
        std::fs::read_to_string(&launches_log)
            .unwrap()
            .lines()
            .count(),
        1
    );

    let write = json!({
        "method": "account/rateLimitResetCredit/consume",
        "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
        "identity": {"provider": "codex", "account": "acct-work-1", "organization": "", "profile": "work", "host": "ubuntu"},
        "sourceBinding": source_binding,
    });
    let (code, _, sent) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-work-1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{sent}");
    assert_eq!(sent["result"]["outcome"], "reset", "{sent}");

    std::fs::write(&mode_file, "401-read").unwrap();
    let (code, _, pre401) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-work-1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{pre401}");
    assert_eq!(
        pre401,
        json!({"outcome": "not-sent", "reason": "step3-reset-renewal-due"})
    );

    std::fs::write(&mode_file, "401-consume").unwrap();
    let (code, _, post401) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-work-1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{post401}");
    assert_eq!(post401["unavailable"], true, "{post401}");
    assert_ne!(post401["outcome"], "not-sent");

    std::fs::write(&mode_file, "ok").unwrap();
    write_auth((now_ms / 1000) + 172_800, Some(&stamp(now_ms)));
    let before_count = std::fs::read_to_string(&launches_log)
        .unwrap()
        .lines()
        .count();
    let (code, _, rotated) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-work-1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{rotated}");
    assert_eq!(
        rotated,
        json!({"outcome": "not-sent", "reason": "identity-changed"}),
        "rotated credential must return distinct pre-consume not-sent refusal"
    );
    assert_eq!(
        std::fs::read_to_string(&launches_log)
            .unwrap()
            .lines()
            .count(),
        before_count,
        "rotated credential must fail binding check before launching codex"
    );

    let ccs = home.join(".ccs");
    let canonical_ccs = std::fs::canonicalize(&ccs).unwrap_or(ccs);
    let tag = &sha256_hex(canonical_ccs.to_string_lossy().as_bytes())[..12];
    let runtime_parent = xdg.join(format!("aac-reset-codex-{tag}"));
    std::fs::create_dir_all(&runtime_parent).unwrap();
    std::fs::set_permissions(&runtime_parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let dead_orphan = runtime_parent.join("aac-codex-reset-99999999-dead");
    let live_sibling = runtime_parent.join(format!("aac-codex-reset-{}-live", std::process::id()));
    let outside = dir.path().join("outside-keep");
    let link_decoy = runtime_parent.join("aac-codex-reset-99999999-link");
    for d in [&dead_orphan, &live_sibling, &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(outside.join("sentinel.txt"), b"ok").unwrap();
    std::os::unix::fs::symlink(&outside, &link_decoy).unwrap();

    let (code, _, _) = call_agent(json!({
        "action": "capture",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0);
    assert!(!dead_orphan.exists(), "dead-PID orphan must be reclaimed");
    assert!(
        live_sibling.exists(),
        "live-PID sibling must NOT be deleted"
    );
    assert!(
        outside.join("sentinel.txt").exists(),
        "symlink target untouched"
    );
    assert!(
        std::fs::symlink_metadata(&link_decoy).is_ok(),
        "symlink decoy untouched"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn logins_quarantine_offhost_verifies_t3_codex_over_ssh_and_data_root_and_renewal_host() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let container_home = dir.path().join("container-home");
    let ccs = dir.path().join("explicit-data-root");
    let vm_home = dir.path().join("vm-home");
    let bin_dir = dir.path().join("bin");
    let pkg = dir.path().join("pkg");
    for d in [
        &container_home,
        &ccs,
        &vm_home,
        &bin_dir,
        &container_home.join(".ssh"),
        &pkg.join("config"),
        &ccs.join("claude-renew"),
        &ccs.join("codex-instances").join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for private in [&container_home, &ccs, &vm_home] {
        std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(container_home.join(".ssh").join("known_hosts"), "").unwrap();

    let agent_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let agent_sha = sha256_hex(std::fs::read(&agent_bin).unwrap());
    std::fs::write(
        pkg.join("config").join("agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": agent_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let id_token = format!(
        "{}.{}.c2ln",
        encode(json!({"alg": "none"})),
        encode(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct-offhost",
                "chatgpt_user_id": "user-offhost",
                "chatgpt_plan_type": "pro"
            },
            "sub": "sub-offhost",
            "iss": "iss-offhost"
        }))
    );
    let auth_bytes = json!({"tokens":{
        "id_token": id_token,
        "access_token": "TESTONLY-offhost-access",
        "account_id": "acct-offhost"
    }})
    .to_string();
    let saved_auth = ccs.join("codex-instances").join("work").join("auth.json");
    std::fs::write(&saved_auth, &auth_bytes).unwrap();
    std::fs::set_permissions(&saved_auth, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(
        ccs.join("codex-profiles.yaml"),
        "version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-renew").join("config.json"),
        r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"},{"name":"nas1","os":"linux","ssh":"nas1-agent"}]}"#,
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-renew").join("state.json"),
        r#"{"version":1,"profiles":{
            "ubuntu/default":{"email":"own@example.test"},
            "ubuntu/tokentest":{"email":"own@example.test"}
        }}"#,
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-desktop-profiles.json"),
        r#"{"version":1,"profiles":[{"id":"work","email":"own@example.test"}]}"#,
    )
    .unwrap();

    let ssh_log = dir.path().join("ssh-calls.jsonl");
    let fake_ssh = bin_dir.join("ssh");
    aac_test_support::write_executable(&fake_ssh, format!(
            r#"#!/usr/bin/python3
import json, os, subprocess, sys
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
remote_cmd = argv[sep + 2]
stdin_bytes = sys.stdin.buffer.read()
with open({log:?}, 'a') as f:
    f.write(json.dumps({{'alias': alias, 'remote_cmd': remote_cmd, 'stdin': stdin_bytes.decode('utf-8')}}) + '\n')
assert alias == 'ubuntu-vm', alias
assert {sha:?} in remote_cmd, remote_cmd
env = dict(os.environ)
env['HOME'] = {vm_home:?}
env.pop('CCS_DIR', None)
env.pop('CCS_HOME', None)
p = subprocess.run([{agent:?}], input=stdin_bytes, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
sys.stdout.buffer.write(p.stdout)
sys.exit(p.returncode)
"#,
            log = ssh_log.to_string_lossy(),
            sha = agent_sha,
            vm_home = vm_home.to_string_lossy(),
            agent = agent_bin.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let path_env =
        std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let run_quarantine = |extra_args: &[&str]| {
        let mut cmd = Command::new(&agent_bin);
        cmd.arg("--logins-quarantine")
            .args(extra_args)
            .env_clear()
            .env("PATH", &path_env)
            .env("HOME", &container_home)
            .env("AAC_DASHBOARD_COMPUTER", "none")
            .env("AAC_AGENT_PACKAGE_ROOT", &pkg);
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };

    let ccs_str = ccs.to_str().unwrap();

    let (code, stdout) = run_quarantine(&[
        "--codex",
        "--claude-renewal-host",
        "ubuntu",
        "--data-root",
        ccs_str,
        "--dry-run",
    ]);
    assert_eq!(
        code, 1,
        "must refuse without seen token / T3 login: {stdout}"
    );
    assert!(
        !stdout.contains("which is not this computer"),
        "off-host placement must not falsely claim 'not this computer': {stdout}"
    );

    let vm_ccs = vm_home.join(".ccs");
    std::fs::create_dir_all(&vm_ccs).unwrap();
    std::fs::set_permissions(&vm_ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
    let vm_key = aac_files::credential::computer_key(&vm_ccs).unwrap();
    let vm_host = aac_files::process::hostname()
        .filter(|h| aac_files::credential::valid_host(h))
        .unwrap_or_else(|| "unnamed".to_owned());
    let claude_secret = "sk-ant-oat01-TESTONLY-combined-fixture-static-token-000000000";
    let fp = aac_files::credential::fingerprint(claude_secret);
    std::fs::write(
        ccs.join("logins-registry.json"),
        json!({
            "version": 1,
            "checkedAt": "2026-11-29T14:00:00Z",
            "computers": [{"computer": "ubuntu", "key": vm_key, "host": vm_host, "enrolledAt": "2026-11-29T00:00:00Z", "seen": null}],
            "notes": [],
            "logins": [{
                "loginId": "0a1b2c3d",
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:work",
                "fingerprint": fp,
                "expiresAt": null,
                "createdAt": "2026-11-29T00:00:00Z",
                "holders": [{"computer": "ubuntu", "fingerprint": fp, "deliveredAt": "2026-11-29T00:00:00Z", "seen": "seen"}]
            }]
        })
        .to_string(),
    )
    .unwrap();
    let vm_t3 = vm_home.join(".codex-t3").join("work");
    std::fs::create_dir_all(&vm_t3).unwrap();
    std::fs::write(vm_t3.join("auth.json"), &auth_bytes).unwrap();
    std::fs::set_permissions(
        vm_t3.join("auth.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let (code, stdout) = run_quarantine(&[
        "--codex",
        "--claude-renewal-host",
        "ubuntu",
        "--data-root",
        ccs_str,
        "--dry-run",
    ]);
    assert_eq!(
        code, 1,
        "stale registry delivery without live Claude token file on VM must refuse: {stdout}"
    );
    assert!(
        !stdout.contains('@'),
        "no email in stale-delivery refusal output: {stdout}"
    );

    let claude_record = aac_files::credential::Record::new(
        aac_files::credential::Summary {
            login_id: "0a1b2c3d".into(),
            kind: aac_files::credential::Kind::ClaudeToken,
            provider: "claude".into(),
            account: "claude:work".into(),
            fingerprint: fp,
            expires_at: None,
            written_at: "2026-11-29T00:00:00Z".into(),
        },
        claude_secret.into(),
    )
    .unwrap();
    let cred_file =
        aac_files::credential::CredentialFile::claim_as_agent(&vm_ccs, "claude", "0a1b2c3d")
            .unwrap();
    cred_file.replace(&claude_record, |_| Ok(())).unwrap();
    drop(cred_file);
    std::fs::remove_file(vm_t3.join("auth.json")).unwrap();
    let (code, stdout) = run_quarantine(&[
        "--codex",
        "--claude-renewal-host",
        "ubuntu",
        "--data-root",
        ccs_str,
        "--dry-run",
    ]);
    assert_eq!(
        code, 1,
        "missing T3 login on ubuntu-vm must refuse (no false EXIT=0): {stdout}"
    );
    assert!(stdout.contains("work"), "{stdout}");
    assert!(
        !stdout.contains("@"),
        "no email in refusal output: {stdout}"
    );

    std::fs::write(vm_t3.join("auth.json"), &auth_bytes).unwrap();
    std::fs::set_permissions(
        vm_t3.join("auth.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let (code, stdout) = run_quarantine(&[
        "--codex",
        "--claude-renewal-host",
        "ubuntu",
        "--data-root",
        ccs_str,
        "--dry-run",
    ]);
    assert_eq!(
        code, 0,
        "matched T3 login + live Claude static token on pinned VM must pass dry run: {stdout}"
    );
    assert!(stdout.contains("on static token 0a1b2c3d"), "{stdout}");
    assert!(
        stdout.contains("would move codex saved copy   work"),
        "{stdout}"
    );
    assert!(saved_auth.exists(), "dry run must never move files");
}

#[cfg(target_os = "linux")]
#[test]
fn codex_reset_send_preconsume_refusals_and_before_grants_proof() {
    use base64::Engine;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    let local_bin = home.join(".local/bin");
    let t3_dir = home.join(".codex-t3/work");
    for d in [&home, &xdg, &local_bin, &t3_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let stamp = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let jwt = |claims: serde_json::Value| {
        format!("{}.{}.c2ln", encode(json!({"alg":"none"})), encode(claims))
    };
    let write_auth = |exp_s: i64| {
        let auth = json!({"tokens":{
            "id_token": jwt(json!({
                "email": "work@example.test",
                "https://api.openai.com/auth": {"chatgpt_account_id": "acct-r1"}
            })),
            "access_token": jwt(json!({"exp": exp_s})),
            "refresh_token": "SYNTHETIC-REFRESH-NEVER-EXPOSE",
            "account_id": "acct-r1",
        }, "last_refresh": stamp(now_ms)});
        let path = t3_dir.join("auth.json");
        std::fs::write(&path, auth.to_string()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    write_auth((now_ms / 1000) + 86_400);
    let pin_identity = sha256_hex(
        serde_json::to_vec(&json!([
            "codex",
            ["acct-r1", null, null, null, "work@example.test"]
        ]))
        .unwrap(),
    );

    let launches_log = dir.path().join("launches.jsonl");
    let fake_codex = local_bin.join("codex");
    aac_test_support::write_executable(
        &fake_codex,
        format!(
            r#"#!/usr/bin/python3
import json, os, sys
with open({launches:?}, 'a') as f:
    f.write(json.dumps({{'codex_home': os.environ['CODEX_HOME']}}) + '\n')
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        res = {{}}
    elif m == 'account/read':
        res = {{'account': {{'type': 'chatgpt', 'email': 'work@example.test'}}}}
    elif m == 'account/rateLimits/read':
        res = {{
            'accountId': 'acct-r1',
            'rateLimits': {{'primary': {{'usedPercent': 20}}}},
            'rateLimitResetCredits': {{
                'availableCount': 1,
                'credits': [{{'id': 'c1', 'resetType': 'codexRateLimits', 'status': 'available'}}]
            }}
        }}
    elif m == 'account/rateLimitResetCredit/consume':
        res = {{'outcome': 'reset'}}
    else:
        res = {{}}
    print(json.dumps({{'id': req['id'], 'result': res}}), flush=True)
"#,
            launches = launches_log.to_string_lossy(),
        ),
        0o755,
    )
    .unwrap();

    let call_agent = |req: serde_json::Value| -> (i32, serde_json::Value) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
            .arg("--codex-reset")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &xdg)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(json!({"request": req}).to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let val = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
        (out.status.code().unwrap_or(-1), val)
    };

    let (code, cap) = call_agent(json!({
        "action": "capture",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0, "{cap}");
    let auth_binding = cap["authBinding"].as_str().unwrap().to_owned();
    let (code, read_out) = call_agent(json!({
        "action": "read",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-r1",
        "expectedAuthBinding": auth_binding,
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0, "{read_out}");
    let source_binding = read_out["snapshot"]["sourceBinding"]
        .as_str()
        .unwrap()
        .to_owned();
    let grants = read_out["snapshot"]["grants"].clone();
    let launch_count = || {
        std::fs::read_to_string(&launches_log)
            .unwrap_or_default()
            .lines()
            .count()
    };
    assert_eq!(launch_count(), 1);

    write_auth((now_ms / 1000) + 172_800);

    let write = json!({
        "method": "account/rateLimitResetCredit/consume",
        "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
        "identity": {"provider": "codex", "account": "acct-r1", "organization": "", "profile": "work", "host": "ubuntu"},
        "sourceBinding": source_binding,
    });

    let (code, omitted) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-r1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
    }));
    assert_eq!(code, 0, "{omitted}");
    assert!(omitted.get("result").is_none(), "{omitted}");
    assert_eq!(
        launch_count(),
        1,
        "H2: omitted beforeGrants must refuse before launching codex: {omitted}"
    );

    let (code, null_grants) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-r1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": null,
    }));
    assert_eq!(code, 0, "{null_grants}");
    assert!(null_grants.get("result").is_none(), "{null_grants}");
    assert_eq!(
        launch_count(),
        1,
        "H2: null beforeGrants must refuse before launching codex: {null_grants}"
    );

    let (code, rotated) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-r1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{rotated}");
    assert_eq!(
        rotated,
        json!({"outcome": "not-sent", "reason": "identity-changed"}),
        "H1: pre-consume rotation refusal must carry distinct not-sent outcome"
    );
    assert_eq!(launch_count(), 1, "H1: rotation must never launch codex");
}

#[cfg(target_os = "linux")]
#[test]
fn logins_quarantine_offhost_claude_cut_refuses_stale_or_unreadable_delivery() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let container_home = dir.path().join("container-home");
    let ccs = dir.path().join("data-root");
    let vm_home = dir.path().join("vm-home");
    let bin_dir = dir.path().join("bin");
    let pkg = dir.path().join("pkg");
    for d in [
        &container_home,
        &ccs,
        &vm_home,
        &vm_home.join(".ccs"),
        &bin_dir,
        &container_home.join(".ssh"),
        &pkg.join("config"),
        &ccs.join("claude-renew"),
        &ccs.join("codex-instances").join("work"),
        &vm_home.join(".codex-t3").join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for private in [&container_home, &ccs, &vm_home, &vm_home.join(".ccs")] {
        std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(container_home.join(".ssh").join("known_hosts"), "").unwrap();

    let agent_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let agent_sha = sha256_hex(std::fs::read(&agent_bin).unwrap());
    std::fs::write(
        pkg.join("config").join("agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": agent_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let id_token = format!(
        "{}.{}.c2ln",
        encode(json!({"alg": "none"})),
        encode(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct-h3",
                "chatgpt_user_id": "user-h3",
                "chatgpt_plan_type": "pro"
            },
            "sub": "sub-h3",
            "iss": "iss-h3"
        }))
    );
    let auth_bytes = json!({"tokens":{
        "id_token": id_token,
        "access_token": "TESTONLY-h3-access",
        "account_id": "acct-h3"
    }})
    .to_string();
    for path in [
        ccs.join("codex-instances").join("work").join("auth.json"),
        vm_home.join(".codex-t3").join("work").join("auth.json"),
    ] {
        std::fs::write(&path, &auth_bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(
        ccs.join("codex-profiles.yaml"),
        "version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-renew").join("config.json"),
        r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#,
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-renew").join("state.json"),
        r#"{"version":1,"profiles":{
            "ubuntu/default":{"email":"own@example.test"},
            "ubuntu/tokentest":{"email":"own@example.test"}
        }}"#,
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-desktop-profiles.json"),
        r#"{"version":1,"profiles":[{"id":"work","email":"own@example.test"}]}"#,
    )
    .unwrap();

    let vm_key = aac_files::credential::computer_key(&vm_home.join(".ccs")).unwrap();
    let vm_host = aac_files::process::hostname()
        .filter(|h| aac_files::credential::valid_host(h))
        .unwrap_or_else(|| "unnamed".to_owned());
    let secret = "sk-ant-oat01-TESTONLY-h3-static-token-never-crosses-ssh-000000000";
    let fp = aac_files::credential::fingerprint(secret);
    std::fs::write(
        ccs.join("logins-registry.json"),
        json!({
            "version": 1,
            "checkedAt": "2026-11-29T14:00:00Z",
            "computers": [{"computer": "ubuntu", "key": vm_key, "host": vm_host, "enrolledAt": "2026-11-29T00:00:00Z", "seen": null}],
            "notes": [],
            "logins": [{
                "loginId": "0a1b2c3d",
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:work",
                "fingerprint": fp,
                "expiresAt": null,
                "createdAt": "2026-11-29T00:00:00Z",
                "holders": [{"computer": "ubuntu", "fingerprint": fp, "deliveredAt": "2026-11-29T00:00:00Z", "seen": "seen"}]
            }]
        })
        .to_string(),
    )
    .unwrap();

    let ssh_log = dir.path().join("ssh-h3.jsonl");
    let fake_ssh = bin_dir.join("ssh");
    aac_test_support::write_executable(&fake_ssh, format!(
            r#"#!/usr/bin/python3
import json, os, subprocess, sys
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
remote_cmd = argv[sep + 2]
stdin_bytes = sys.stdin.buffer.read()
env = dict(os.environ)
env['HOME'] = {vm_home:?}
env.pop('CCS_DIR', None)
env.pop('CCS_HOME', None)
p = subprocess.run([{agent:?}], input=stdin_bytes, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
with open({log:?}, 'a') as f:
    f.write(json.dumps({{
        'alias': alias,
        'stdin': stdin_bytes.decode('utf-8'),
        'stdout': p.stdout.decode('utf-8', errors='replace'),
    }}) + '\n')
sys.stdout.buffer.write(p.stdout)
sys.exit(p.returncode)
"#,
            log = ssh_log.to_string_lossy(),
            vm_home = vm_home.to_string_lossy(),
            agent = agent_bin.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let path_env =
        std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let run_quarantine = || {
        let mut cmd = Command::new(&agent_bin);
        cmd.arg("--logins-quarantine")
            .args([
                "--codex",
                "--claude-renewal-host",
                "ubuntu",
                "--data-root",
                ccs.to_str().unwrap(),
                "--dry-run",
            ])
            .env_clear()
            .env("PATH", &path_env)
            .env("HOME", &container_home)
            .env("AAC_DASHBOARD_COMPUTER", "none")
            .env("AAC_AGENT_PACKAGE_ROOT", &pkg);
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };

    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 1,
        "H3: stale registry entry with absent file on VM must be refused: {stdout}"
    );
    assert!(!stdout.contains('@'), "no email in refusal: {stdout}");

    let record = aac_files::credential::Record::new(
        aac_files::credential::Summary {
            login_id: "0a1b2c3d".into(),
            kind: aac_files::credential::Kind::ClaudeToken,
            provider: "claude".into(),
            account: "claude:work".into(),
            fingerprint: fp.clone(),
            expires_at: None,
            written_at: "2026-11-29T00:00:00Z".into(),
        },
        secret.into(),
    )
    .unwrap();
    let file = aac_files::credential::CredentialFile::claim_as_agent(
        &vm_home.join(".ccs"),
        "claude",
        "0a1b2c3d",
    )
    .unwrap();
    file.replace(&record, |_| Ok(())).unwrap();
    drop(file);
    let cred_path = vm_home
        .join(".ccs")
        .join(aac_files::credential::FOLDER)
        .join("claude-0a1b2c3d.json");

    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 0,
        "H3: live matching Claude static token on pinned VM must pass: {stdout}"
    );
    assert!(stdout.contains("on static token 0a1b2c3d"), "{stdout}");
    let wire_log = std::fs::read_to_string(&ssh_log).unwrap();
    assert!(
        wire_log.contains("login-inventory"),
        "H3: off-host check must query login-inventory on renewal host: {wire_log}"
    );
    assert!(
        !wire_log.contains("sk-ant-oat01"),
        "H3: static token secret must NEVER cross SSH"
    );

    std::fs::remove_file(&cred_path).unwrap();
    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 1,
        "H3: deleted token file on VM must refuse despite stale registry: {stdout}"
    );

    std::fs::write(&cred_path, b"{corrupt").unwrap();
    std::fs::set_permissions(&cred_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 1,
        "H3: unreadable token file on VM must refuse: {stdout}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn logins_quarantine_offhost_follows_private_computers_json_and_refuses_stale_endpoint() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let container_home = dir.path().join("container-home");
    let ccs = dir.path().join("data-root");
    let stale_vm_home = dir.path().join("stale-vm-home");
    let replacement_vm_home = dir.path().join("replacement-vm-home");
    let bin_dir = dir.path().join("bin");
    let pkg = dir.path().join("pkg");
    for d in [
        &container_home,
        &ccs,
        &stale_vm_home,
        &replacement_vm_home,
        &bin_dir,
        &container_home.join(".ssh"),
        &pkg.join("config"),
        &ccs.join("codex-instances").join("work"),
        &stale_vm_home.join(".codex-t3").join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for private in [&container_home, &ccs, &stale_vm_home, &replacement_vm_home] {
        std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(container_home.join(".ssh").join("known_hosts"), "").unwrap();

    let agent_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let agent_sha = sha256_hex(std::fs::read(&agent_bin).unwrap());
    std::fs::write(
        pkg.join("config").join("agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": agent_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let id_token = format!(
        "{}.{}.c2ln",
        encode(json!({"alg": "none"})),
        encode(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct-h4",
                "chatgpt_user_id": "user-h4",
                "chatgpt_plan_type": "pro"
            }
        }))
    );
    let auth_bytes = json!({"tokens":{
        "id_token": id_token,
        "access_token": "TESTONLY-h4-access",
        "account_id": "acct-h4"
    }})
    .to_string();
    for path in [
        ccs.join("codex-instances").join("work").join("auth.json"),
        stale_vm_home
            .join(".codex-t3")
            .join("work")
            .join("auth.json"),
    ] {
        std::fs::write(&path, &auth_bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(
        ccs.join("codex-profiles.yaml"),
        "version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
    )
    .unwrap();
    std::fs::write(
        ccs.join("computers.json"),
        json!({
            "ubuntu": {
                "label": "Replacement VM",
                "os": "linux",
                "sshAlias": "replacement-vm",
                "machineId": "vm",
                "legacy": true
            }
        })
        .to_string(),
    )
    .unwrap();

    let ssh_log = dir.path().join("ssh-h4.jsonl");
    let fake_ssh = bin_dir.join("ssh");
    aac_test_support::write_executable(&fake_ssh, format!(
            r#"#!/usr/bin/python3
import json, os, subprocess, sys
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
stdin_bytes = sys.stdin.buffer.read()
with open({log:?}, 'a') as f:
    f.write(json.dumps({{'alias': alias}}) + '\n')
homes = {{
    'ubuntu-vm': {stale:?},
    'replacement-vm': {replacement:?},
}}
env = dict(os.environ)
env['HOME'] = homes[alias]
env.pop('CCS_DIR', None)
env.pop('CCS_HOME', None)
p = subprocess.run([{agent:?}], input=stdin_bytes, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
sys.stdout.buffer.write(p.stdout)
sys.exit(p.returncode)
"#,
            log = ssh_log.to_string_lossy(),
            stale = stale_vm_home.to_string_lossy(),
            replacement = replacement_vm_home.to_string_lossy(),
            agent = agent_bin.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let path_env =
        std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let run_quarantine = || {
        let mut cmd = Command::new(&agent_bin);
        cmd.arg("--logins-quarantine")
            .args(["--codex", "--data-root", ccs.to_str().unwrap(), "--dry-run"])
            .env_clear()
            .env("PATH", &path_env)
            .env("HOME", &container_home)
            .env("AAC_DASHBOARD_COMPUTER", "none")
            .env("AAC_AGENT_PACKAGE_ROOT", &pkg);
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };

    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 1,
        "H4: quarantine must check replacement-vm from private computers.json, not stale ubuntu-vm: {stdout}"
    );
    let aliases: Vec<String> = std::fs::read_to_string(&ssh_log)
        .unwrap_or_default()
        .lines()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["alias"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(aliases, vec!["replacement-vm"]);

    let repl_t3 = replacement_vm_home.join(".codex-t3/work");
    std::fs::create_dir_all(&repl_t3).unwrap();
    std::fs::write(repl_t3.join("auth.json"), &auth_bytes).unwrap();
    std::fs::set_permissions(
        repl_t3.join("auth.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 0,
        "H4: replacement-vm with matching login must pass: {stdout}"
    );
    let aliases: Vec<String> = std::fs::read_to_string(&ssh_log)
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["alias"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert!(aliases.iter().all(|a| a == "replacement-vm"), "{aliases:?}");

    std::fs::write(
        ccs.join("computers.json"),
        json!({"ubuntu": {"label": "Ubuntu", "os": "linux", "sshAlias": null}}).to_string(),
    )
    .unwrap();
    let before = aliases.len();
    let (code, stdout) = run_quarantine();
    assert_eq!(
        code, 1,
        "H4: off-host with no SSH route must refuse: {stdout}"
    );
    let after = std::fs::read_to_string(&ssh_log).unwrap().lines().count();
    assert_eq!(after, before, "no SSH call when SSH route is absent");
}

#[cfg(target_os = "linux")]
#[test]
fn logins_quarantine_offhost_ssh_bounds_probe_and_strips_caller_environment() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let container_home = dir.path().join("container-home");
    let ccs = dir.path().join("data-root");
    let vm_home = dir.path().join("vm-home");
    let bin_dir = dir.path().join("bin");
    let pkg = dir.path().join("pkg");
    for d in [
        &container_home,
        &ccs,
        &vm_home,
        &bin_dir,
        &container_home.join(".ssh"),
        &pkg.join("config"),
        &ccs.join("codex-instances").join("work"),
        &vm_home.join(".codex-t3").join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for private in [&container_home, &ccs, &vm_home] {
        std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(container_home.join(".ssh").join("known_hosts"), "").unwrap();

    let agent_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let agent_sha = sha256_hex(std::fs::read(&agent_bin).unwrap());
    std::fs::write(
        pkg.join("config").join("agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": agent_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let id_token = format!(
        "{}.{}.c2ln",
        encode(json!({"alg": "none"})),
        encode(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {"chatgpt_account_id": "acct-m4", "chatgpt_user_id": "user-m4"}
        }))
    );
    let auth_bytes = json!({"tokens":{
        "id_token": id_token,
        "access_token": "TESTONLY-m4-access",
        "account_id": "acct-m4"
    }})
    .to_string();
    for path in [
        ccs.join("codex-instances").join("work").join("auth.json"),
        vm_home.join(".codex-t3").join("work").join("auth.json"),
    ] {
        std::fs::write(&path, &auth_bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(
        ccs.join("codex-profiles.yaml"),
        "version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
    )
    .unwrap();

    let probe_mode = dir.path().join("probe-mode.txt");
    let ssh_log = dir.path().join("ssh-m4.jsonl");
    std::fs::write(&probe_mode, "ok").unwrap();
    let fake_ssh = bin_dir.join("ssh");
    aac_test_support::write_executable(&fake_ssh, format!(
            r#"#!/usr/bin/python3
import json, os, subprocess, sys, time
argv = sys.argv[1:]
marker = os.environ.get('AAC_TEST_SSH_ENV_MARKER')
is_probe = '-G' in argv
with open({log:?}, 'a') as f:
    f.write(json.dumps({{
        'probe': is_probe,
        'argv': argv,
        'has_marker': marker is not None,
    }}) + '\n')
if is_probe:
    if open({mode:?}).read().strip() == 'stall':
        time.sleep(30)
    sys.exit(0)
stdin_bytes = sys.stdin.buffer.read()
env = dict(os.environ)
env['HOME'] = {vm_home:?}
env.pop('CCS_DIR', None)
env.pop('CCS_HOME', None)
p = subprocess.run([{agent:?}], input=stdin_bytes, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
sys.stdout.buffer.write(p.stdout)
sys.exit(p.returncode)
"#,
            log = ssh_log.to_string_lossy(),
            mode = probe_mode.to_string_lossy(),
            vm_home = vm_home.to_string_lossy(),
            agent = agent_bin.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let path_env =
        std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let run_quarantine = || {
        let mut cmd = Command::new(&agent_bin);
        cmd.arg("--logins-quarantine")
            .args(["--codex", "--data-root", ccs.to_str().unwrap(), "--dry-run"])
            .env_clear()
            .env("PATH", &path_env)
            .env("HOME", &container_home)
            .env("AAC_DASHBOARD_COMPUTER", "none")
            .env("AAC_AGENT_PACKAGE_ROOT", &pkg)
            .env("AAC_TEST_SSH_ENV_MARKER", "harmless-fixture-marker");
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };

    let (code, stdout) = run_quarantine();
    assert_eq!(code, 0, "{stdout}");
    let entries: Vec<serde_json::Value> = std::fs::read_to_string(&ssh_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(entries.iter().any(|e| e["probe"] == true), "{entries:?}");
    assert!(entries.iter().any(|e| e["probe"] == false), "{entries:?}");
    for entry in &entries {
        assert_eq!(
            entry["has_marker"], false,
            "M4: caller environment marker must not reach ssh probe or inventory: {entry}"
        );
        if entry["probe"] == true {
            let argv: Vec<&str> = entry["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert!(
                argv.windows(2).any(|w| w == ["-F", "none"]),
                "M4: ssh -G probe must isolate user config with -F none: {argv:?}"
            );
        }
    }

    std::fs::write(&probe_mode, "stall").unwrap();
    let started = std::time::Instant::now();
    let (code, stdout) = run_quarantine();
    let elapsed = started.elapsed();
    assert_eq!(code, 1, "M4: stalled ssh probe must fail closed: {stdout}");
    assert!(
        elapsed < std::time::Duration::from_secs(8),
        "M4: stalled ssh probe must be bounded (took {elapsed:?})"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn codex_reset_send_same_jsonrpc_error_pre_vs_post_consume() {
    use base64::Engine;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    let local_bin = home.join(".local/bin");
    let t3_dir = home.join(".codex-t3/work");
    for d in [&home, &xdg, &local_bin, &t3_dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let stamp = chrono::DateTime::from_timestamp_millis(now_ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let jwt = |claims: serde_json::Value| {
        format!("{}.{}.c2ln", encode(json!({"alg":"none"})), encode(claims))
    };
    let auth = json!({"tokens":{
        "id_token": jwt(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {"chatgpt_account_id": "acct-f1"}
        })),
        "access_token": jwt(json!({"exp": (now_ms / 1000) + 86_400})),
        "refresh_token": "SYNTHETIC-REFRESH-NEVER-EXPOSE",
        "account_id": "acct-f1",
    }, "last_refresh": stamp});
    let auth_path = t3_dir.join("auth.json");
    std::fs::write(&auth_path, auth.to_string()).unwrap();
    std::fs::set_permissions(&auth_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let pin_identity = sha256_hex(
        serde_json::to_vec(&json!([
            "codex",
            ["acct-f1", null, null, null, "work@example.test"]
        ]))
        .unwrap(),
    );

    let mode_file = dir.path().join("mode.txt");
    let consume_log = dir.path().join("consume.log");
    std::fs::write(&mode_file, "ok").unwrap();
    let fake_codex = local_bin.join("codex");
    aac_test_support::write_executable(&fake_codex, format!(
            r#"#!/usr/bin/python3
import json, sys
mode = open({mode:?}).read().strip()
err = {{'code': -32000, 'message': 'temporary upstream backend failure'}}
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req:
        continue
    m = req['method']
    if m == 'initialize':
        print(json.dumps({{'id': req['id'], 'result': {{}}}}), flush=True)
    elif m == 'account/read':
        print(json.dumps({{'id': req['id'], 'result': {{'account': {{'type': 'chatgpt', 'email': 'work@example.test'}}}}}}), flush=True)
    elif m == 'account/rateLimits/read':
        if mode == 'fail-rate-limits':
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{
                'accountId': 'acct-f1',
                'rateLimits': {{'primary': {{'usedPercent': 20}}}},
                'rateLimitResetCredits': {{
                    'availableCount': 1,
                    'credits': [{{'id': 'c1', 'resetType': 'codexRateLimits', 'status': 'available'}}]
                }}
            }}}}), flush=True)
    elif m == 'account/rateLimitResetCredit/consume':
        with open({consume:?}, 'a') as f:
            f.write('1\n')
        if mode == 'fail-consume':
            print(json.dumps({{'id': req['id'], 'error': err}}), flush=True)
        else:
            print(json.dumps({{'id': req['id'], 'result': {{'outcome': 'reset'}}}}), flush=True)
"#,
            mode = mode_file.to_string_lossy(),
            consume = consume_log.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let call_agent = |req: serde_json::Value| -> (i32, serde_json::Value) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
            .arg("--codex-reset")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &xdg)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(json!({"request": req}).to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let val = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
        (out.status.code().unwrap_or(-1), val)
    };

    let (code, cap) = call_agent(json!({
        "action": "capture",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0, "{cap}");
    let auth_binding = cap["authBinding"].as_str().unwrap().to_owned();
    let (code, read_out) = call_agent(json!({
        "action": "read",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-f1",
        "expectedAuthBinding": auth_binding,
        "profile": "work",
        "host": "ubuntu",
    }));
    assert_eq!(code, 0, "{read_out}");
    let source_binding = read_out["snapshot"]["sourceBinding"]
        .as_str()
        .unwrap()
        .to_owned();
    let grants = read_out["snapshot"]["grants"].clone();
    let write = json!({
        "method": "account/rateLimitResetCredit/consume",
        "body": {"creditId": "c1", "idempotencyKey": "4".repeat(64)},
        "identity": {"provider": "codex", "account": "acct-f1", "organization": "", "profile": "work", "host": "ubuntu"},
        "sourceBinding": source_binding,
    });

    std::fs::write(&mode_file, "fail-rate-limits").unwrap();
    let (code, pre_reply) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-f1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{pre_reply}");
    assert_eq!(
        pre_reply["outcome"], "not-sent",
        "Finding 1: pre-consume JSON-RPC error on rateLimits/read must return not-sent: {pre_reply}"
    );
    assert!(
        !consume_log.exists(),
        "Finding 1: pre-consume error must never invoke consume"
    );

    std::fs::write(&mode_file, "fail-consume").unwrap();
    let (code, post_reply) = call_agent(json!({
        "action": "send",
        "pinIdentity": pin_identity,
        "pinEmail": "work@example.test",
        "expectedAccount": "acct-f1",
        "profile": "work",
        "host": "ubuntu",
        "write": write,
        "beforeGrants": grants,
    }));
    assert_eq!(code, 0, "{post_reply}");
    assert_eq!(
        post_reply,
        json!({"unavailable": true, "reason": "app-server-error"}),
        "Finding 1: post-consume JSON-RPC error must remain ambiguous: {post_reply}"
    );
    assert_eq!(
        std::fs::read_to_string(&consume_log)
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[cfg(target_os = "linux")]
#[test]
fn logins_quarantine_offhost_refuses_yaml_sequence_hostname_override_ipv6_and_renewal_mismatch() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let container_home = dir.path().join("container-home");
    let ccs = dir.path().join("data-root");
    let old_vm_home = dir.path().join("old-vm-home");
    let repl_vm_home = dir.path().join("repl-vm-home");
    let bin_dir = dir.path().join("bin");
    let pkg = dir.path().join("pkg");
    for d in [
        &container_home,
        &ccs,
        &old_vm_home,
        &old_vm_home.join(".ccs"),
        &repl_vm_home,
        &repl_vm_home.join(".ccs"),
        &bin_dir,
        &container_home.join(".ssh"),
        &pkg.join("config"),
        &ccs.join("claude-renew"),
        &ccs.join("codex-instances").join("work"),
        &old_vm_home.join(".codex-t3").join("work"),
        &repl_vm_home.join(".codex-t3").join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for private in [
        &container_home,
        &ccs,
        &old_vm_home,
        &old_vm_home.join(".ccs"),
        &repl_vm_home,
        &repl_vm_home.join(".ccs"),
    ] {
        std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(container_home.join(".ssh").join("known_hosts"), "").unwrap();

    let agent_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let agent_sha = sha256_hex(std::fs::read(&agent_bin).unwrap());
    std::fs::write(
        pkg.join("config").join("agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": agent_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let id_token = format!(
        "{}.{}.c2ln",
        encode(json!({"alg": "none"})),
        encode(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct-f23",
                "chatgpt_user_id": "user-f23"
            }
        }))
    );
    let auth_bytes = json!({"tokens":{
        "id_token": id_token,
        "access_token": "TESTONLY-f23-access",
        "account_id": "acct-f23"
    }})
    .to_string();
    for path in [
        ccs.join("codex-instances").join("work").join("auth.json"),
        old_vm_home.join(".codex-t3").join("work").join("auth.json"),
        repl_vm_home
            .join(".codex-t3")
            .join("work")
            .join("auth.json"),
    ] {
        std::fs::write(&path, &auth_bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(
        ccs.join("codex-profiles.yaml"),
        "version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-renew").join("state.json"),
        r#"{"version":1,"profiles":{
            "ubuntu/default":{"email":"own@example.test"},
            "ubuntu/tokentest":{"email":"own@example.test"}
        }}"#,
    )
    .unwrap();
    std::fs::write(
        ccs.join("claude-desktop-profiles.json"),
        r#"{"version":1,"profiles":[{"id":"work","email":"own@example.test"}]}"#,
    )
    .unwrap();

    let repl_key = aac_files::credential::computer_key(&repl_vm_home.join(".ccs")).unwrap();
    let old_key = aac_files::credential::computer_key(&old_vm_home.join(".ccs")).unwrap();
    let host_name = aac_files::process::hostname()
        .filter(|h| aac_files::credential::valid_host(h))
        .unwrap_or_else(|| "unnamed".to_owned());
    let secret = "sk-ant-oat01-TESTONLY-f23-static-token-never-crosses-ssh-0000000";
    let fp = aac_files::credential::fingerprint(secret);
    let write_token = |vm_ccs: &std::path::Path| {
        let record = aac_files::credential::Record::new(
            aac_files::credential::Summary {
                login_id: "0a1b2c3d".into(),
                kind: aac_files::credential::Kind::ClaudeToken,
                provider: "claude".into(),
                account: "claude:work".into(),
                fingerprint: fp.clone(),
                expires_at: None,
                written_at: "2026-11-29T00:00:00Z".into(),
            },
            secret.into(),
        )
        .unwrap();
        let file =
            aac_files::credential::CredentialFile::claim_as_agent(vm_ccs, "claude", "0a1b2c3d")
                .unwrap();
        file.replace(&record, |_| Ok(())).unwrap();
    };
    write_token(&repl_vm_home.join(".ccs"));

    let write_registry = |key: &str| {
        std::fs::write(
            ccs.join("logins-registry.json"),
            json!({
                "version": 1,
                "checkedAt": "2026-11-29T14:00:00Z",
                "computers": [{"computer": "ubuntu", "key": key, "host": host_name, "enrolledAt": "2026-11-29T00:00:00Z", "seen": null}],
                "notes": [],
                "logins": [{
                    "loginId": "0a1b2c3d",
                    "kind": "claude-token",
                    "provider": "claude",
                    "account": "claude:work",
                    "fingerprint": fp,
                    "expiresAt": null,
                    "createdAt": "2026-11-29T00:00:00Z",
                    "holders": [{"computer": "ubuntu", "fingerprint": fp, "deliveredAt": "2026-11-29T00:00:00Z", "seen": "seen"}]
                }]
            })
            .to_string(),
        )
        .unwrap();
    };
    write_registry(&repl_key);

    let ssh_log = dir.path().join("ssh-f23.jsonl");
    let fake_ssh = bin_dir.join("ssh");
    aac_test_support::write_executable(&fake_ssh, format!(
            r#"#!/usr/bin/python3
import json, os, subprocess, sys
argv = sys.argv[1:]
if '-G' in argv:
    sys.exit(0)
sep = argv.index('--')
alias = argv[sep + 1]
stdin_bytes = sys.stdin.buffer.read()
with open({log:?}, 'a') as f:
    f.write(json.dumps({{'alias': alias}}) + '\n')
homes = {{
    'ubuntu-vm': {old:?},
    'replacement-vm': {repl:?},
    '2001:db8::1': {old:?},
}}
env = dict(os.environ)
env['HOME'] = homes.get(alias, {old:?})
env.pop('CCS_DIR', None)
env.pop('CCS_HOME', None)
p = subprocess.run([{agent:?}], input=stdin_bytes, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
sys.stdout.buffer.write(p.stdout)
sys.exit(p.returncode)
"#,
            log = ssh_log.to_string_lossy(),
            old = old_vm_home.to_string_lossy(),
            repl = repl_vm_home.to_string_lossy(),
            agent = agent_bin.to_string_lossy(),
        ), 0o755)
    .unwrap();

    let path_env =
        std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let run_quarantine = |extra: &[&str]| {
        let mut cmd = Command::new(&agent_bin);
        cmd.arg("--logins-quarantine")
            .args(extra)
            .args(["--data-root", ccs.to_str().unwrap(), "--dry-run"])
            .env_clear()
            .env("PATH", &path_env)
            .env("HOME", &container_home)
            .env("AAC_DASHBOARD_COMPUTER", "none")
            .env("AAC_AGENT_PACKAGE_ROOT", &pkg);
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let ssh_calls = || {
        std::fs::read_to_string(&ssh_log)
            .unwrap_or_default()
            .lines()
            .count()
    };

    std::fs::write(
        ccs.join("claude-renew/config.json"),
        r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#,
    )
    .unwrap();
    std::fs::write(
        ccs.join("computers.json"),
        json!({"ubuntu": {"label": "Replacement VM", "os": "linux", "sshAlias": "replacement-vm"}})
            .to_string(),
    )
    .unwrap();
    let (code, stdout) = run_quarantine(&["--claude-renewal-host", "ubuntu"]);
    assert_eq!(
        code, 1,
        "Finding 3: mismatched renewal vs dashboard alias must refuse: {stdout}"
    );
    let (code, stdout) = run_quarantine(&["--codex"]);
    assert_eq!(
        code, 1,
        "Finding 3: codex quarantine with mismatched renewal alias must refuse: {stdout}"
    );
    assert_eq!(ssh_calls(), 0, "Finding 3 refusal must happen before SSH");

    let _ = std::fs::remove_file(ccs.join("computers.json"));
    std::fs::write(
        ccs.join("config.yaml"),
        "computers:\n- id: ubuntu\n  label: Replacement VM\n  os: linux\n  transport:\n    kind: ssh\n    host: replacement-vm\n    key: /keys/id\n",
    )
    .unwrap();
    let (code, stdout) = run_quarantine(&["--codex"]);
    assert_eq!(
        code, 1,
        "Finding 2: YAML sequence table in config.yaml must refuse: {stdout}"
    );
    assert_eq!(
        ssh_calls(),
        0,
        "YAML sequence refusal must happen before SSH"
    );

    let _ = std::fs::remove_file(ccs.join("config.yaml"));
    std::fs::write(
        ccs.join("computers.json"),
        json!({
            "ubuntu": {
                "label": "Replacement VM",
                "os": "linux",
                "sshAlias": "ubuntu-vm",
                "transport": {"kind": "ssh", "host": "replacement-vm", "key": "/keys/id"}
            }
        })
        .to_string(),
    )
    .unwrap();
    let (code, stdout) = run_quarantine(&["--codex"]);
    assert_eq!(
        code, 1,
        "Finding 2: Hostname override in computers.json must refuse: {stdout}"
    );
    assert_eq!(
        ssh_calls(),
        0,
        "Hostname override refusal must happen before SSH"
    );

    for ipv6 in ["2001:db8::1", "[::1]"] {
        std::fs::write(
            ccs.join("computers.json"),
            json!({"ubuntu": {"label": "Ubuntu", "os": "linux", "sshAlias": ipv6}}).to_string(),
        )
        .unwrap();
        let (code, stdout) = run_quarantine(&["--codex"]);
        assert_eq!(
            code, 1,
            "Finding 2: IPv6 route {ipv6} must refuse: {stdout}"
        );
    }
    assert_eq!(ssh_calls(), 0, "IPv6 refusal must happen before SSH");

    let _ = std::fs::remove_file(ccs.join("computers.json"));
    write_token(&old_vm_home.join(".ccs"));
    write_registry(&old_key);
    let (code, stdout) = run_quarantine(&["--codex", "--claude-renewal-host", "ubuntu"]);
    assert_eq!(
        code, 0,
        "plain matching dashboard and renewal alias must succeed: {stdout}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn logins_quarantine_offhost_ssh_probe_bounds_descendant_holding_stderr() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = tempfile::tempdir().unwrap();
    let container_home = dir.path().join("container-home");
    let ccs = dir.path().join("data-root");
    let bin_dir = dir.path().join("bin");
    let pkg = dir.path().join("pkg");
    for d in [
        &container_home,
        &ccs,
        &bin_dir,
        &container_home.join(".ssh"),
        &pkg.join("config"),
        &ccs.join("codex-instances").join("work"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for private in [&container_home, &ccs] {
        std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(container_home.join(".ssh").join("known_hosts"), "").unwrap();

    let agent_bin = std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-agent"));
    let agent_sha = sha256_hex(std::fs::read(&agent_bin).unwrap());
    std::fs::write(
        pkg.join("config").join("agent-artifacts.json"),
        json!({"artifacts": [{
            "target": "x86_64-unknown-linux-gnu",
            "version": "0.1.0",
            "sha256": agent_sha,
            "file": "dist/agent/x86_64-unknown-linux-gnu/aac-agent"
        }]})
        .to_string(),
    )
    .unwrap();

    let encode = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let id_token = format!(
        "{}.{}.c2ln",
        encode(json!({"alg": "none"})),
        encode(json!({
            "email": "work@example.test",
            "https://api.openai.com/auth": {"chatgpt_account_id": "acct-f4", "chatgpt_user_id": "user-f4"}
        }))
    );
    let auth_path = ccs.join("codex-instances").join("work").join("auth.json");
    std::fs::write(
        &auth_path,
        json!({"tokens": {
            "id_token": id_token,
            "access_token": "TESTONLY-f4-access",
            "account_id": "acct-f4"
        }})
        .to_string(),
    )
    .unwrap();
    std::fs::set_permissions(&auth_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(
        ccs.join("codex-profiles.yaml"),
        "version: '1'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-11-01T00:00:00Z'\n    last_used: null\n",
    )
    .unwrap();

    let descendant_pid = dir.path().join("descendant.pid");
    let ssh_wrapper = bin_dir.join("ssh");
    aac_test_support::write_executable(
        &ssh_wrapper,
        format!(
            "#!/bin/sh\nsleep 12 </dev/null >/dev/null &\necho $! > '{}'\nsleep 12\n",
            descendant_pid.display()
        ),
        0o755,
    )
    .unwrap();

    let path_env =
        std::env::join_paths([bin_dir.clone(), "/usr/bin".into(), "/bin".into()]).unwrap();
    let started = std::time::Instant::now();
    let out = Command::new(&agent_bin)
        .args([
            "--logins-quarantine",
            "--codex",
            "--data-root",
            ccs.to_str().unwrap(),
            "--dry-run",
        ])
        .env_clear()
        .env("PATH", &path_env)
        .env("HOME", &container_home)
        .env("AAC_DASHBOARD_COMPUTER", "none")
        .env("AAC_AGENT_PACKAGE_ROOT", &pkg)
        .output()
        .unwrap();
    let elapsed = started.elapsed();

    if let Ok(text) = std::fs::read_to_string(&descendant_pid)
        && let Ok(pid) = text.trim().parse::<i32>()
        && pid > 0
    {
        let _ = Command::new("/bin/kill")
            .args(["-9", &pid.to_string()])
            .status();
    }

    assert_eq!(
        out.status.code(),
        Some(1),
        "Finding 4: hanging ssh wrapper with descendant must refuse: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        elapsed < std::time::Duration::from_secs(7),
        "Finding 4: probe must not block on descendant holding stderr open (took {elapsed:?})"
    );
}
