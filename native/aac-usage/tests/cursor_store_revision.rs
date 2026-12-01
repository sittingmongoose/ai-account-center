//! Cursor store identity, paging, and copies across real protocol requests.

use aac_usage::discover::Env;
use aac_usage::protocol::{self, Request};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const AT: &str = "2026-11-11T21:33:15.765Z";
const MODEL_A: &str = "grok-4.7";
const MODEL_B: &str = "swe-2-max";
const USAGE: &str = r#"{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,"cacheWriteTokens":0,"totalTokens":15}"#;

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn request() -> Request {
    protocol::parse_request(
        json!({"kinds": ["cursor"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "presence": false, "messages": false})
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

/// A request that hands back an earlier answer's prints, as the server does.
fn scan_with_prior(home: &Path, prior: &Value) -> Value {
    let ask = protocol::parse_request(
        json!({"kinds": ["cursor"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "messages": false,
               "fingerprints": {"cursor": prior["kinds"]["cursor"]["fingerprints"].clone()}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    protocol::scan(&ask, home, &env(home))
}

/// Cursor runs actually counted by this answer (`n` is the event count).
fn events(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["k"] == "cursor")
        .map(|row| row["n"].as_u64().unwrap())
        .sum()
}

fn store(home: &Path, project: &str) -> PathBuf {
    let db = home
        .join(".cursor/projects")
        .join(project)
        .join("sdk-agent-store/s1/index.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    db
}

/// A run store with `count` runs from `first`, all in one hour and model, so one row carries them.
fn write_store(db: &Path, model: &str, first: usize, count: usize) {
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
                rusqlite::params![format!("run-{index:05}"), model, USAGE, AT],
            )
            .unwrap();
    }
    batch.commit().unwrap();
}

fn append_run(db: &Path, id: &str, model: &str) {
    let connection = Connection::open(db).unwrap();
    connection
        .execute(
            "INSERT INTO runs VALUES (?1, 'agent-1', ?2, ?3, ?4, ?4)",
            rusqlite::params![id, model, USAGE, AT],
        )
        .unwrap();
}

fn print(answer: &Value) -> &Value {
    answer["kinds"]["cursor"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
}

#[test]
fn a_replaced_cursor_store_restarts_after_the_first_page() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = store(h, "p");
    write_store(&db, MODEL_A, 0, 4_100);
    let first = protocol::scan(&request(), h, &env(h));
    assert_eq!(events(&first), 4_000);
    assert_eq!(print(&first)["readState"]["afterRow"], 4_000);

    let replacement = db.with_extension("replacement");
    write_store(&replacement, MODEL_B, 0, 4_100);
    fs::rename(&replacement, &db).unwrap();

    let restarted = scan_with_prior(h, &first);
    assert_eq!(events(&restarted), 4_000, "replacement starts from the beginning");
    assert_ne!(print(&first)["fileIdentity"], print(&restarted)["fileIdentity"]);
    assert!(print(&restarted).get("readFrom").is_none());
    assert!(
        restarted["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["m"] == MODEL_B)
    );
    let last = scan_with_prior(h, &restarted);
    assert_eq!(events(&last), 100);
    assert_eq!(print(&last)["readFrom"], 4_000);
    assert!(print(&last).get("readState").is_none());
    assert_eq!(events(&scan_with_prior(h, &last)), 0);
}

#[test]
fn copied_cursor_stores_count_only_unique_runs_across_pages() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let a = store(h, "pa");
    let b = store(h, "pb");
    write_store(&a, MODEL_A, 0, 4_100);
    fs::copy(&a, &b).unwrap();
    append_run(&b, "run-extra", MODEL_A);

    let mut next = protocol::scan(&request(), h, &env(h));
    for expected in [4_000, 100, 1, 0] {
        assert_eq!(events(&next), expected, "{}", next["kinds"]["cursor"]);
        next = scan_with_prior(h, &next);
    }
}

#[test]
fn cursor_counts_zero_and_negative_rowids() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = store(h, "p");
    write_store(&db, MODEL_A, 0, 4_100);
    let connection = Connection::open(&db).unwrap();
    connection.execute("UPDATE runs SET rowid = -rowid", []).unwrap();
    connection
        .execute("UPDATE runs SET rowid = 0 WHERE rowid = -1", [])
        .unwrap();
    drop(connection);
    let first = protocol::scan(&request(), h, &env(h));
    assert_eq!(events(&first), 4_000);
    let last = scan_with_prior(h, &first);
    assert_eq!(events(&last), 100);
    assert_eq!(events(&scan_with_prior(h, &last)), 0);
}
