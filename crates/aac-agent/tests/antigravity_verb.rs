//! The `antigravity` agent verb against a fake runtime.
#![allow(clippy::unwrap_used)]

use serde_json::json;
use std::fs;
use std::path::Path;
use tokio::io::BufReader;

#[tokio::test]
async fn antigravity_agent_verb_runs_runtime_health() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("venv")).unwrap();
    fs::write(
        dir.path().join("venv/pyvenv.cfg"),
        "version_info = 3.13.5\n",
    )
    .unwrap();
    let req = json!({
        "protocol": 1,
        "verb": "antigravity",
        "id": "ag-health-1",
        "deadlineMs": 5000,
        "args": {
            "action": "runtime-health",
            "bundle": Path::new(dir.path()).to_string_lossy(),
            "python": "3.14",
        }
    });
    let input = format!("{req}\n");
    let mut out = Vec::new();
    let code = aac_agent::run(BufReader::new(input.as_bytes()), &mut out)
        .await
        .unwrap();
    assert_eq!(code, 0, "out={}", String::from_utf8_lossy(&out));
    let event: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(event["type"], "result");
    assert_eq!(event["value"]["ok"], false);
    assert_eq!(event["value"]["reason"], "missing-python-module");
    assert_eq!(event["value"]["builtFor"], "3.13");
    assert_eq!(event["value"]["python"], "3.14");
}
