//! The published launcher enters the native offline reader without booting the dashboard.
use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn native_usage_entrypoint_reads_only_the_explicit_snapshot() {
    let root = tempfile::tempdir().expect("isolated usage folder").keep();
    fs::write(root.join("usage.json"),json!({"accounts":[{"provider":"codex","sampledAt":"2000-01-01T00:00:00Z","windows":[{"key":"hourly","burn":{"pace":1}}]},{"provider":"claude"}]}).to_string()).expect("offline snapshot");
    let output = Command::new(env!("CARGO_BIN_EXE_ccs"))
        .args(["usage", "--dir"])
        .arg(&root)
        .args(["--provider", "openai", "--json"])
        .env("HOME", &root)
        .env("CCS_HOME", &root)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native offline CLI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let doc: Value = serde_json::from_slice(&output.stdout).expect("JSON output");
    assert_eq!(
        doc["accounts"].as_array().expect("filtered accounts").len(),
        1
    );
    // HD-1: the burn check read through an index chain, so a missing window, an empty
    // `windows` array or an account without windows all satisfied it. Pin the window the
    // reader must have kept before asking what it did to the burn.
    let windows = doc["accounts"][0]["windows"]
        .as_array()
        .expect("the account keeps its windows");
    assert_eq!(windows.len(), 1, "windows: {windows:?}");
    assert_eq!(windows[0]["key"], "hourly", "windows: {windows:?}");
    assert!(
        windows[0]["burn"].is_null(),
        "a stale window keeps no burn: {windows:?}"
    );
    assert!(!root.join(".ccs").exists());
}
