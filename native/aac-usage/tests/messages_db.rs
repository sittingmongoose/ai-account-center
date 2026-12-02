//! Per-message records from the database readers (history contract 1.4a): zcode's per-event
//! `model_usage` rows and Antigravity's counted steps become `messages[]`, and a store first
//! read before messages were asked for sends them on the first asking scan even though it did
//! not change (the line readers' unsent rule, for databases). Synthetic homes only.

use aac_usage::{discover::Env, protocol, util};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn scan(home: &Path, kinds: &[&str], prior: Option<&Value>, messages: bool) -> Value {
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
        "kinds": kinds, "minDateMs": 0, "deadlineMs": 60000, "presence": false,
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
fn antigravity_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".gemini/antigravity/conversations/fixture.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    // One timed step: fields as the reader reads them (8 = stamp, 24.12 = model, 9 = usage
    // with 2/5/4/3 = uncached/cached/written/output and 11 = a record id).
    let usage = [
        field_number(2, 100),
        field_number(5, 30),
        field_number(4, 7),
        field_number(3, 20),
        field_bytes(11, b"rec-1"),
    ]
    .concat();
    let metadata = [
        field_bytes(8, &field_number(1, 1_794_430_860)),
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(9, &usage),
    ]
    .concat();
    connection
        .execute("INSERT INTO steps VALUES (1, ?1)", [metadata])
        .unwrap();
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
