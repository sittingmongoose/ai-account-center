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

fn scan_with_prior(home: &Path, prior: &Value) -> Value {
    scan_prior(home, prior, false)
}

fn scan_prior(home: &Path, prior: &Value, incremental: bool) -> Value {
    let ask = protocol::parse_request(
        json!({"kinds": ["cursor"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "messages": false,
               "fingerprints": {"_store":{"cursorIncremental": incremental}, "cursor": prior["kinds"]["cursor"]["fingerprints"].clone()}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    protocol::scan(&ask, home, &env(home))
}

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

fn assert_whole_read(answer: &Value) {
    let prints = answer["kinds"]["cursor"]["fingerprints"].as_object().expect("prints");
    for print in prints.values() {
        assert!(
            print.get("readState").is_none_or(Value::is_null),
            "a page cursor survived: {print}"
        );
        assert!(
            print.get("readFrom").is_none_or(Value::is_null),
            "a page continuation survived: {print}"
        );
    }
}

#[test]
fn a_replaced_cursor_store_is_read_whole_not_from_the_old_rows() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = store(h, "p");
    write_store(&db, MODEL_A, 0, 4_100);
    let first = protocol::scan(&request(), h, &env(h));
    assert_eq!(events(&first), 4_100, "{}", first["kinds"]["cursor"]);
    assert_whole_read(&first);

    let replacement = db.with_extension("replacement");
    write_store(&replacement, MODEL_B, 0, 4_100);
    fs::rename(&replacement, &db).unwrap();

    let second = scan_with_prior(h, &first);
    assert_eq!(
        events(&second),
        4_100,
        "the replacement was resumed instead of read whole: {}",
        second["kinds"]["cursor"]
    );
    let models: Vec<&str> = second["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["k"] == "cursor")
        .filter_map(|row| row["m"].as_str())
        .collect();
    assert!(models.iter().all(|model| *model == MODEL_B), "{models:?}");
    assert_whole_read(&second);
}

#[test]
fn copied_cursor_stores_do_not_accumulate_across_passes() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let a = store(h, "pa");
    let b = store(h, "pb");
    write_store(&a, MODEL_A, 0, 4_100);
    fs::copy(&a, &b).unwrap();

    let first = protocol::scan(&request(), h, &env(h));
    assert_eq!(events(&first), 4_100, "{}", first["kinds"]["cursor"]);
    assert_whole_read(&first);

    let second = scan_with_prior(h, &first);
    assert_eq!(
        events(&second),
        0,
        "an unchanged pass re-sent rows: {}",
        second["kinds"]["cursor"]
    );

    append_run(&b, "run-extra", MODEL_A);
    let third = scan_with_prior(h, &second);
    assert_eq!(
        events(&third),
        4_101,
        "the copies did not count each run once: {}",
        third["kinds"]["cursor"]
    );
    assert_whole_read(&third);

    let fourth = scan_with_prior(h, &third);
    assert_eq!(
        events(&fourth),
        0,
        "an unchanged pass re-sent rows: {}",
        fourth["kinds"]["cursor"]
    );
}

#[test]
fn a_cursor_store_sends_only_new_runs_across_repeated_appends() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = store(h, "p");
    write_store(&db, MODEL_A, 0, 4_100);

    let first = protocol::scan(&request(), h, &env(h));
    assert_eq!(events(&first), 4_100);
    append_run(&db, "append-one", MODEL_A);
    let second = scan_prior(h, &first, true);
    assert_eq!(events(&second), 1);
    append_run(&db, "append-two", MODEL_A);
    let third = scan_prior(h, &second, true);
    assert_eq!(events(&third), 1);
    assert_eq!(events(&scan_prior(h, &third, true)), 0);
}

#[test]
fn an_interior_rewrite_uses_the_current_store_rows() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = store(h, "p");
    write_store(&db, MODEL_A, 0, 3);
    let before = protocol::scan(&request(), h, &env(h));

    let connection = Connection::open(&db).unwrap();
    connection
        .execute("UPDATE runs SET model = ?1 WHERE run_id = 'run-00001'", [MODEL_B])
        .unwrap();
    drop(connection);
    fs::OpenOptions::new()
        .write(true)
        .open(&db)
        .unwrap()
        .set_modified(
            std::time::UNIX_EPOCH
                + std::time::Duration::from_millis(
                    before["kinds"]["cursor"]["fingerprints"]
                        .as_object()
                        .unwrap()
                        .values()
                        .next()
                        .unwrap()["mtimeMs"]
                        .as_u64()
                        .unwrap(),
                ),
        )
        .unwrap();

    let after = scan_prior(h, &before, true);
    assert_eq!(events(&after), 3);
    assert!(after["rows"].as_array().unwrap().iter().any(|row| row["m"] == MODEL_B));
}

#[test]
fn a_capped_cursor_scan_publishes_no_earlier_store_rows() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write_store(&store(h, "a"), MODEL_A, 0, 3);
    write_store(&store(h, "b"), MODEL_B, 3, 3);
    let ask = Request {
        line_budget: Some(4),
        ..request()
    };
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(answer["truncated"], true);
    assert_eq!(answer["kinds"]["cursor"]["partial"], true);
    assert_eq!(answer["kinds"]["cursor"]["fingerprints"], json!({}));
    assert_eq!(events(&answer), 0);
}

#[test]
fn a_discarded_cursor_scan_claims_no_whole_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write_store(&store(h, "a"), MODEL_A, 0, 3);
    write_store(&store(h, "b"), MODEL_B, 3, 3);
    let whole = protocol::scan(&request(), h, &env(h));
    assert_eq!(whole["kinds"]["cursor"]["cursorSnapshot"], "whole");
    assert_eq!(events(&whole), 6);
    let with_prior = protocol::parse_request(
        json!({"kinds": ["cursor"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "messages": false,
               "fingerprints": {"cursor": whole["kinds"]["cursor"]["fingerprints"]}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let cut = protocol::scan(
        &Request {
            line_budget: Some(4),
            ..with_prior
        },
        h,
        &env(h),
    );
    assert_eq!(cut["truncated"], true);
    assert_eq!(cut["kinds"]["cursor"]["state"], "ok");
    assert_eq!(cut["kinds"]["cursor"]["partial"], true);
    assert_eq!(cut["kinds"]["cursor"]["fingerprints"], json!({}));
    assert_eq!(events(&cut), 0);
    assert!(
        cut["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "a discarded set still claims a snapshot: {cut}"
    );
    assert!(
        cut["kinds"]["cursor"].get("replacedFiles").is_none(),
        "a discarded set still names the files it would replace: {cut}"
    );
}

#[test]
fn a_failed_cursor_inventory_claims_no_whole_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let damaged = store(h, "broken");
    fs::create_dir_all(damaged.parent().unwrap()).unwrap();
    fs::write(&damaged, b"not a Cursor database").unwrap();
    let failed = protocol::scan(&request(), h, &env(h));
    assert_eq!(failed["kinds"]["cursor"]["state"], "error");
    assert!(
        failed["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "a failed inventory still claims a snapshot: {failed}"
    );
}

#[cfg(unix)]
#[test]
fn unix_permissions_an_unlistable_cursor_inventory_claims_no_whole_snapshot() {
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let projects = h.join(".cursor/projects");
    fs::create_dir_all(&projects).unwrap();
    fs::set_permissions(&projects, fs::Permissions::from_mode(0o000)).unwrap();
    let answer = protocol::scan(&request(), h, &env(h));
    fs::set_permissions(&projects, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok");
    assert_eq!(answer["kinds"]["cursor"]["partial"], true);
    assert_eq!(answer["kinds"]["cursor"]["fingerprints"], json!({}));
    assert!(
        answer["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "an inventory that could not be listed still claims a snapshot: {answer}"
    );
}

#[test]
fn a_partial_cursor_read_failure_claims_no_whole_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write_store(&store(h, "readable"), MODEL_A, 0, 3);
    let damaged = store(h, "damaged");
    fs::create_dir_all(damaged.parent().unwrap()).unwrap();
    fs::write(&damaged, b"not a Cursor database").unwrap();
    let answer = protocol::scan(&request(), h, &env(h));
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok");
    assert_eq!(answer["kinds"]["cursor"]["partial"], true);
    assert_eq!(answer["kinds"]["cursor"]["readFailures"], 1);
    assert_eq!(events(&answer), 3);
    assert!(
        answer["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "a scan that could not read one of several stores still claims a whole snapshot: {answer}"
    );
}

#[cfg(unix)]
#[test]
fn unix_permissions_an_unreadable_store_folder_beside_a_readable_store_claims_no_whole_snapshot() {
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write_store(&store(h, "readable"), MODEL_A, 0, 3);
    let blocked = store(h, "blocked");
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    let folder = h.join(".cursor/projects/blocked/sdk-agent-store");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
    let answer = protocol::scan(&request(), h, &env(h));
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok");
    assert_eq!(answer["kinds"]["cursor"]["partial"], true);
    assert_eq!(answer["kinds"]["cursor"]["unreadableFolders"], 1);
    assert_eq!(events(&answer), 3);
    assert!(
        answer["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "an unreadable store folder beside a readable store still claims a whole snapshot: {answer}"
    );
}
