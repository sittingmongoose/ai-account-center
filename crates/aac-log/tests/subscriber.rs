//! The installed `tracing` subscriber: events become entries, the first install wins, TRACE is
//! never written and secrets in fields are redacted. Its own test binary: the install is global.
#![allow(clippy::unwrap_used, missing_docs)]
use aac_log::Log;
use std::{fs, sync::Arc};

#[test]
fn installed_events_become_entries_once_and_trace_is_never_written() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    fs::write(
        first.path().join("config.yaml"),
        "version: 2\nlogging:\n  level: debug\n",
    )
    .unwrap();
    assert!(aac_log::install(
        Arc::new(Log::new(first.path().to_path_buf())),
        "rust-service"
    ));
    // A second boot in the same process keeps the first subscriber.
    assert!(!aac_log::install(
        Arc::new(Log::new(second.path().to_path_buf())),
        "other"
    ));

    tracing::warn!(target: "aac_http", event = "fixture.warned", token = "sk-secret-value", "warned {}", 7);
    tracing::debug!(target: "aac_http", "fixture.debugged");
    tracing::trace!(target: "h2", "fixture.traced");

    let text = fs::read_to_string(first.path().join("logs/current.jsonl")).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2, "{text}");
    let warned = &lines[0];
    assert_eq!(warned["source"], "rust-service");
    assert_eq!(warned["level"], "warn");
    assert_eq!(warned["event"], "fixture.warned");
    assert_eq!(warned["message"], "warned 7");
    assert_ne!(warned["context"]["token"], "sk-secret-value");
    assert_eq!(lines[1]["level"], "debug");
    assert_eq!(lines[1]["event"], "aac_http");
    assert!(!text.contains("fixture.traced"));
    assert!(!second.path().join("logs").exists());
}
