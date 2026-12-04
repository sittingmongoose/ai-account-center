use aac_usage::discover::Env;
use aac_usage::protocol;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const AT: &str = "2026-11-11T21:33:15.765Z";
const MODEL: &str = "grok-4.7";
const USAGE: &str = r#"{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,"cacheWriteTokens":0,"totalTokens":15}"#;

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn body() -> Value {
    json!({"kinds": ["cursor"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
           "presence": false, "messages": false})
}

fn request() -> protocol::Request {
    protocol::parse_request(body().to_string().as_bytes()).unwrap()
}

fn store(home: &Path, project: &str) -> PathBuf {
    let db = home
        .join(".cursor/projects")
        .join(project)
        .join("sdk-agent-store/s1/index.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    db
}

fn write_store(db: &Path, first: usize, count: usize) {
    let connection = Connection::open(db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE agents (agent_id TEXT PRIMARY KEY, workspace_ref TEXT);
             CREATE TABLE runs (run_id TEXT PRIMARY KEY, agent_id TEXT, model TEXT, usage_json TEXT,
               started_at TEXT, finished_at TEXT);
             INSERT INTO agents VALUES ('agent-1', '/home/u/p');",
        )
        .unwrap();
    let batch = connection.unchecked_transaction().unwrap();
    for index in first..first + count {
        batch
            .execute(
                "INSERT INTO runs VALUES (?1, 'agent-1', ?2, ?3, ?4, ?4)",
                rusqlite::params![format!("run-{index:05}"), MODEL, USAGE, AT],
            )
            .unwrap();
    }
    batch.commit().unwrap();
}

fn fixture() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = store(home.path(), "p");
    write_store(&db, 0, 240);
    home
}

fn complete(answer: &Value) -> Option<bool> {
    answer["kinds"]["cursor"]["cursorComplete"].as_bool()
}

#[test]
fn a_whole_cursor_scan_marks_its_kind_complete() {
    let home = fixture();
    let answer = protocol::scan(&request(), home.path(), &env(home.path()));
    assert_eq!(
        answer["kinds"]["cursor"]["cursorSnapshot"], "whole",
        "{answer}"
    );
    assert_eq!(complete(&answer), Some(true), "{answer}");
    assert_ne!(answer["truncated"], true, "{answer}");
}

#[test]
fn a_cut_cursor_page_does_not_mark_its_kind_complete() {
    let home = fixture();
    let full = protocol::scan(&request(), home.path(), &env(home.path()));
    assert_eq!(complete(&full), Some(true), "{full}");
    let cap = serde_json::to_vec(&full).unwrap().len() / 2;
    let page: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        request(),
        home.path(),
        &env(home.path()),
        cap,
    ))
    .unwrap();
    assert_eq!(page["truncated"], true, "{page}");
    assert_eq!(
        complete(&page),
        None,
        "a cut page must not mark the cursor kind complete: {page}"
    );
}
