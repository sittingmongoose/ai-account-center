//! The shipped `ai-account-center dashboard` writes its `tracing` events to the dashboard log.
//! Red before the dashboard path installed `aac_log`: the embedded service's start-up warning
//! (a deployed-build record that cannot be written) never reached `logs/current.jsonl`.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

fn write_private(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn entries(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every log line is one JSON entry"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dashboard_start_writes_service_warnings_to_the_dashboard_log() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let ccs = root.join("ccs");
    let home = root.join("home");
    let package = root.join("package");
    let stubs = root.join("stubs");
    let xdg = root.join("xdg");
    for dir in [&ccs, &home, &stubs, &xdg, &package.join("dist")] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::set_permissions(&ccs, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&xdg, fs::Permissions::from_mode(0o700)).unwrap();
    // `~/.ccs` is a file, so the running build cannot be recorded there: the service warns.
    fs::write(home.join(".ccs"), "not a directory").unwrap();
    fs::write(
        package.join("dist/build-info.json"),
        json!({"version": 1, "commit": "c".repeat(40), "branch": "main", "dirty": false})
            .to_string(),
    )
    .unwrap();
    for cmd in ["ssh", "simlock", "browser-check", "pm-mail"] {
        let path = stubs.join(cmd);
        fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    write_private(
        &ccs.join("config.yaml"),
        &json!({
            "version": 2,
            "dashboard_auth": {
                "enabled": true,
                "username": "fixture-admin",
                "password_hash": bcrypt::hash("fixture-log-password", 4).unwrap()
            }
        })
        .to_string(),
    );
    let path_env = std::env::join_paths([stubs, "/usr/bin".into(), "/bin".into()]).unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);

    let mut child = Command::new(env!("CARGO_BIN_EXE_ai-account-center"))
        .args(["dashboard", "--no-open", "--host", "127.0.0.1", "--port"])
        .arg(port.to_string())
        .arg("--config-dir")
        .arg(&ccs)
        .env_clear()
        .env("PATH", path_env)
        .env("HOME", &home)
        .env("CCS_DIR", &ccs)
        .env("XDG_RUNTIME_DIR", &xdg)
        .env("AAC_AGENT_REPORTS_DIR", root.join("reports"))
        .env("AAC_PM_MAIL_REGISTRY_DIR", root.join("registry"))
        .env("AAC_AGENT_TRANSPORT", "off")
        .env("AAC_AGENT_VERBS", "off")
        .env("AAC_STATUS_DOORBELL", "off")
        .env("AAC_STORE_SHARE_BACKUP_DIR", "off")
        .env("AAC_RUST_GROUP_RENEWAL", "off")
        .env("AAC_CURSOR_BILLING_ENABLED", "0")
        .env("AAC_AGENT_PACKAGE_ROOT", &package)
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(30), async {
        while let Ok(Some(line)) = lines.next_line().await {
            if line.contains("public listening on") {
                break;
            }
        }
    })
    .await
    .expect("dashboard listener started");
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

    let current = ccs.join("logs/current.jsonl");
    let is_warning = |entry: &Value| {
        entry["source"] == "rust-service"
            && entry["level"] == "warn"
            && entry["event"] == "web.deployed_build.unrecorded"
    };
    let mut found = Vec::new();
    for _ in 0..120 {
        found = entries(&current);
        if found.iter().any(is_warning) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let _ = child.start_kill();
    let _ = child.wait().await;

    let warnings: Vec<&Value> = found.iter().filter(|entry| is_warning(entry)).collect();
    assert_eq!(warnings.len(), 1, "one start-up warning in {found:#?}");
    assert_eq!(
        warnings[0]["message"],
        "Running build could not be recorded"
    );
    assert!(
        found.iter().any(|entry| entry["source"] == "rust-service"
            && entry["level"] == "info"
            && entry["message"] == "private service ready"),
        "service info entry in {found:#?}"
    );
    // The readers' entry shape: every line keeps its id, time, run and context.
    for entry in &found {
        for key in [
            "id",
            "timestamp",
            "level",
            "source",
            "event",
            "message",
            "runId",
        ] {
            assert!(entry[key].is_string(), "{key} in {entry}");
        }
        assert!(entry["context"].is_object(), "context in {entry}");
        assert!(entry["processId"].is_u64(), "processId in {entry}");
    }
}
