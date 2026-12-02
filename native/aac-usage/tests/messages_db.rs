//! Per-message records from the database readers (history contract 1.4a): zcode's per-event
//! `model_usage` rows and Antigravity's counted steps become `messages[]`, and a store first
//! read before messages were asked for sends them on the first asking scan even though it did
//! not change (the line readers' unsent rule, for databases). Synthetic homes only.

use aac_usage::{discover::Env, protocol, util};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn scan(home: &Path, kinds: &[&str], prior: Option<&Value>, messages: bool) -> Value {
    scan_from(home, kinds, prior, messages, 0)
}

fn scan_from(home: &Path, kinds: &[&str], prior: Option<&Value>, messages: bool, min_date_ms: i64) -> Value {
    let fingerprints: Value = prior
        .map(|answer| {
            let mut map = serde_json::Map::new();
            for kind in kinds {
                map.insert((*kind).to_string(), answer["kinds"][kind]["fingerprints"].clone());
            }
            Value::Object(map)
        })
        .unwrap_or_else(|| json!({}));
    let body = json!({
        "kinds": kinds, "minDateMs": min_date_ms, "deadlineMs": 60000, "presence": false,
        "messages": messages, "fingerprints": fingerprints,
    });
    let ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    protocol::scan(&ask, home, &env)
}

fn messages(answer: &Value) -> Vec<Value> {
    answer["messages"].as_array().cloned().unwrap_or_default()
}

fn key16(text: &str) -> String {
    util::sha256_hex(text.as_bytes())[..16].to_string()
}

// ---- zcode -------------------------------------------------------------------------------

fn zcode_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    // Two identical events (same session, time, model and counts) and one distinct event.
    // input_tokens includes the cache read, as the hourly rows already read it.
    connection
        .execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);
             INSERT INTO model_usage VALUES ('s-one', 'fixture-model', 'fixture-provider', 1794430860000, 130, 20, 30, 5);
             INSERT INTO model_usage VALUES ('s-one', 'fixture-model', 'fixture-provider', 1794430860000, 130, 20, 30, 5);
             INSERT INTO model_usage VALUES ('s-two', 'fixture-model', 'fixture-provider', 1794430920000, 50, 7, 0, 0);",
        )
        .unwrap();
    home
}

#[test]
fn zcode_emits_one_message_per_usage_row() {
    let home = zcode_home();
    let answer = scan(home.path(), &["zcode"], None, true);
    let sent = messages(&answer);
    assert_eq!(sent.len(), 3, "{answer}");
    let mut keys: Vec<&str> = sent.iter().map(|m| m["key"].as_str().unwrap_or("")).collect();
    assert!(keys.iter().all(|k| k.len() == 16));
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 3, "identical events keep distinct keys: {sent:?}");
    let one = sent
        .iter()
        .find(|m| m["at"] == 1_794_430_920_000u64)
        .expect("the distinct event");
    assert_eq!(one["k"], "zcode");
    assert_eq!(one["m"], "fixture-model");
    assert_eq!(one["p"], "fixture-provider");
    assert_eq!(
        (
            one["i"].as_u64(),
            one["o"].as_u64(),
            one["cr"].as_u64(),
            one["cw"].as_u64()
        ),
        (Some(50), Some(7), Some(0), Some(0))
    );
    assert_eq!(one["s"], util::session_key("zcode", Some("s-two")).unwrap().as_str());
    // The cache read is taken out of the input, exactly as the hourly rows count it.
    let dup = sent
        .iter()
        .find(|m| m["at"] == 1_794_430_860_000u64)
        .expect("a duplicated event");
    assert_eq!((dup["i"].as_u64(), dup["cr"].as_u64()), (Some(100), Some(30)));
    // The hourly rows are untouched by the new records.
    assert_eq!(
        answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["n"].as_u64().unwrap())
            .sum::<u64>(),
        3
    );
}

#[test]
fn zcode_messages_backfill_once_for_an_unchanged_database() {
    let home = zcode_home();
    let plain = scan(home.path(), &["zcode"], None, false);
    assert!(messages(&plain).is_empty());
    // The database did not change, but its messages were never sent: this scan sends them.
    let backfill = scan(home.path(), &["zcode"], Some(&plain), true);
    assert_eq!(messages(&backfill).len(), 3, "{backfill}");
    // Sent now: an unchanged rescan sends none again, and the keys were stable.
    let quiet = scan(home.path(), &["zcode"], Some(&backfill), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
    // The sent mark survives the quiet rescan's own prints: no later rescan sends them again.
    let quieter = scan(home.path(), &["zcode"], Some(&quiet), true);
    assert!(messages(&quieter).is_empty(), "{quieter}");
    let again = scan(home.path(), &["zcode"], None, true);
    let mut first: Vec<Value> = messages(&backfill).iter().map(|m| m["key"].clone()).collect();
    let mut fresh: Vec<Value> = messages(&again).iter().map(|m| m["key"].clone()).collect();
    first.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    fresh.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    assert_eq!(first, fresh);
}

// ---- Antigravity --------------------------------------------------------------------------

#[cfg(unix)]
fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

#[cfg(unix)]
fn field_number(field: u64, value: u64) -> Vec<u8> {
    [varint(field * 8), varint(value)].concat()
}

#[cfg(unix)]
fn field_bytes(field: u64, value: &[u8]) -> Vec<u8> {
    [varint(field * 8 + 2), varint(value.len() as u64), value.to_vec()].concat()
}

#[cfg(unix)]
fn antigravity_step(connection: &Connection, idx: i64, seconds: u64, record: &[u8]) {
    // One timed step: fields as the reader reads them (8 = stamp, 24.12 = model, 9 = usage
    // with 2/5/4/3 = uncached/cached/written/output and 11 = a record id).
    let usage = [
        field_number(2, 100),
        field_number(5, 30),
        field_number(4, 7),
        field_number(3, 20),
        field_bytes(11, record),
    ]
    .concat();
    let metadata = [
        field_bytes(8, &field_number(1, seconds)),
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(9, &usage),
    ]
    .concat();
    connection
        .execute("INSERT INTO steps VALUES (?1, ?2)", rusqlite::params![idx, metadata])
        .unwrap();
}

#[cfg(unix)]
fn antigravity_db(home: &Path) -> std::path::PathBuf {
    home.join(".gemini/antigravity/conversations/fixture.db")
}

#[cfg(unix)]
fn antigravity_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".gemini/antigravity/conversations/fixture.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    antigravity_step(&connection, 1, 1_794_430_860, b"rec-1");
    home
}

#[cfg(unix)]
#[test]
fn antigravity_emits_one_message_per_counted_step() {
    let home = antigravity_home();
    let answer = scan(home.path(), &["antigravity"], None, true);
    let sent = messages(&answer);
    assert_eq!(sent.len(), 1, "{answer}");
    let step = &sent[0];
    assert_eq!(step["k"], "antigravity");
    assert_eq!(step["at"], 1_794_430_860_000u64);
    assert_eq!(step["m"], "claude-opus-4-6");
    assert_eq!(
        (
            step["i"].as_u64(),
            step["o"].as_u64(),
            step["cr"].as_u64(),
            step["cw"].as_u64()
        ),
        (Some(100), Some(20), Some(30), Some(7))
    );
    assert_eq!(step["key"], key16("aac-msg-v1:antigravity:antigravity:11:rec-1"));
    assert!(step["s"].as_str().is_some_and(|s| s.len() == 16));
}

#[cfg(unix)]
#[test]
fn antigravity_messages_backfill_once_for_unchanged_stores() {
    let home = antigravity_home();
    let plain = scan(home.path(), &["antigravity"], None, false);
    let backfill = scan(home.path(), &["antigravity"], Some(&plain), true);
    assert_eq!(messages(&backfill).len(), 1, "{backfill}");
    let quiet = scan(home.path(), &["antigravity"], Some(&backfill), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
    let quieter = scan(home.path(), &["antigravity"], Some(&quiet), true);
    assert!(messages(&quieter).is_empty(), "{quieter}");
}

// ---- Devin (already emits; the unchanged store must still backfill once) ------------------

fn devin_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, backend_type TEXT, model TEXT,
               agent_mode TEXT, created_at INTEGER, last_activity_at INTEGER, title TEXT, main_chain_id TEXT,
               shell_last_seen_index INTEGER, cogs_json TEXT, workspace_dirs TEXT, hidden INTEGER, metadata TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, node_id TEXT,
               parent_node_id TEXT, chat_message TEXT, created_at INTEGER, metadata TEXT);
             INSERT INTO sessions (id, working_directory, model) VALUES ('devin-session-1', '/home/u/proj', 'swe-2-max');",
        )
        .unwrap();
    let message = json!({"message_id": "m-1", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:48:23.537068954Z", "generation_model": "swe-2-max",
                     "request_id": "r-m-1",
                     "metrics": {"input_tokens": 1000, "output_tokens": 40,
                                 "cache_read_tokens": 50000, "cache_creation_tokens": null}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (1, 'devin-session-1', 'node-1', NULL, ?1, 1789771814, NULL)",
            [message.to_string()],
        )
        .unwrap();
    home
}

#[test]
fn devin_messages_backfill_once_for_an_unchanged_database() {
    let home = devin_home();
    let plain = scan(home.path(), &["devin"], None, false);
    assert!(messages(&plain).is_empty());
    let backfill = scan(home.path(), &["devin"], Some(&plain), true);
    assert_eq!(messages(&backfill).len(), 1, "{backfill}");
    let quiet = scan(home.path(), &["devin"], Some(&backfill), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
    let quieter = scan(home.path(), &["devin"], Some(&quiet), true);
    assert!(messages(&quieter).is_empty(), "{quieter}");
}

// ---- Resume marks: a changed store sends only new rows, a capped store continues --------

#[test]
fn zcode_changed_store_sends_only_the_new_row() {
    let home = zcode_home();
    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(messages(&first).len(), 3, "{first}");
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO model_usage VALUES ('s-three', 'fixture-model', 'fixture-provider', 1794430980000, 60, 9, 0, 0)",
            [],
        )
        .unwrap();
    let grown = scan(home.path(), &["zcode"], Some(&first), true);
    let sent = messages(&grown);
    assert_eq!(
        sent.len(),
        2,
        "the mark row repeats (deduped by key), nothing older may: {grown}"
    );
    assert!(sent.iter().any(|m| m["at"] == 1_794_430_980_000u64), "{sent:?}");
}

#[test]
fn zcode_capped_store_continues_on_the_next_scan() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    tx.execute_batch(
        "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
          started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
          cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
    )
    .unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', ?1, 10, 1, 0, 0)")
            .unwrap();
        for i in 0..20_001i64 {
            insert.execute([1_794_430_860_000 + i]).unwrap();
        }
    }
    tx.commit().unwrap();
    drop(connection);

    let first = scan(home.path(), &["zcode"], None, true);
    let sent = messages(&first);
    assert_eq!(sent.len(), 20_000, "the answer cap");
    assert_eq!(first["messagesCut"], true, "{first}");
    let second = scan(home.path(), &["zcode"], Some(&first), true);
    let rest = messages(&second);
    assert!(
        rest.len() <= 2,
        "the mark row may repeat, nothing else may: {}",
        rest.len()
    );
    assert!(
        rest.iter().any(|m| m["at"] == 1_794_430_880_000u64),
        "row 20,001 arrives: {rest:?}"
    );
    let mut keys: Vec<&str> = sent
        .iter()
        .chain(&rest)
        .map(|m| m["key"].as_str().unwrap_or(""))
        .collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 20_001, "every row sent exactly once across both scans");
}

#[test]
fn zcode_message_totals_match_the_hour_rows_at_the_boundary_hour() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    // Hour H starts at 1794430800000; the window opens 1 ms into it. The cells drop that
    // boundary hour whole, so its rows must not become messages either.
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);
             INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', 1794430801000, 130, 20, 30, 5);
             INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', 1794430802000, 130, 20, 30, 5);
             INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', 1794434401000, 50, 7, 0, 0);
             INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', 1794434402000, 50, 7, 0, 0);",
        )
        .unwrap();
    let answer = scan_from(home.path(), &["zcode"], None, true, 1_794_430_800_001);
    let sent = messages(&answer);
    assert_eq!(sent.len(), 2, "{answer}");
    let sums = |rows: &[Value]| -> [u64; 4] {
        let mut total = [0u64; 4];
        for row in rows {
            for (slot, field) in total.iter_mut().zip(["i", "o", "cr", "cw"]) {
                *slot += row[field].as_u64().unwrap_or(0);
            }
        }
        total
    };
    assert_eq!(sums(&sent), sums(answer["rows"].as_array().unwrap()), "{answer}");
}

#[test]
fn devin_changed_store_sends_only_the_new_reply() {
    let home = devin_home();
    let first = scan(home.path(), &["devin"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let message = json!({"message_id": "m-2", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:49:23.537068954Z", "generation_model": "swe-2-max",
                     "request_id": "r-m-2",
                     "metrics": {"input_tokens": 500, "output_tokens": 40,
                                 "cache_read_tokens": 60000, "cache_creation_tokens": null}}});
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO message_nodes VALUES (2, 'devin-session-1', 'node-2', NULL, ?1, 1789771874, NULL)",
            [message.to_string()],
        )
        .unwrap();
    let grown = scan(home.path(), &["devin"], Some(&first), true);
    let sent = messages(&grown);
    assert_eq!(
        sent.len(),
        2,
        "the mark reply repeats (deduped by key), plus the new one: {grown}"
    );
    assert!(
        sent.iter()
            .any(|m| m["key"] == key16("aac-msg-v1:devin:devin-session-1:m-2")),
        "{sent:?}"
    );
}

#[cfg(unix)]
#[test]
fn antigravity_changed_store_sends_only_the_new_step() {
    let home = antigravity_home();
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");
    let connection = Connection::open(antigravity_db(home.path())).unwrap();
    antigravity_step(&connection, 2, 1_794_430_920, b"rec-2");
    drop(connection);
    let grown = scan(home.path(), &["antigravity"], Some(&first), true);
    let sent = messages(&grown);
    assert_eq!(
        sent.len(),
        2,
        "the mark step repeats (deduped by key), plus the new one: {grown}"
    );
    assert!(
        sent.iter()
            .any(|m| m["key"] == key16("aac-msg-v1:antigravity:antigravity:11:rec-2")),
        "{sent:?}"
    );
}

#[test]
fn zcode_row_appended_at_the_mark_still_sends() {
    let home = zcode_home();
    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(messages(&first).len(), 3, "{first}");
    // Appended after the completed send, with the last sent row's own started_at: inclusive
    // resume plus key dedupe, or this row would never send.
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO model_usage VALUES ('s-four', 'fixture-model', 'fixture-provider', 1794430920000, 70, 11, 0, 0)",
            [],
        )
        .unwrap();
    let grown = scan(home.path(), &["zcode"], Some(&first), true);
    let sent = messages(&grown);
    assert!(
        sent.iter()
            .any(|m| m["s"] == util::session_key("zcode", Some("s-four")).unwrap().as_str()),
        "the row at the mark arrives: {sent:?}"
    );
}
