use aac_usage::{discover::Env, protocol, util};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, time::UNIX_EPOCH};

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
    let answer = protocol::scan(&ask, home, &env);
    until_a_later_write_time();
    answer
}

fn until_a_later_write_time() {
    let folder = tempfile::tempdir().unwrap();
    let probe = folder.path().join("write-time");
    let write_time_ms = || {
        fs::write(&probe, b"x").unwrap();
        let written = fs::metadata(&probe).unwrap().modified().unwrap();
        written.duration_since(UNIX_EPOCH).unwrap().as_millis()
    };
    let at_the_scan = write_time_ms();
    let started = std::time::Instant::now();
    loop {
        if write_time_ms() != at_the_scan {
            return;
        }
        let waited = started.elapsed();
        assert!(
            waited < std::time::Duration::from_secs(2),
            "a file written {waited:?} later kept the same write time"
        );
        std::thread::yield_now();
    }
}

fn messages(answer: &Value) -> Vec<Value> {
    answer["messages"].as_array().cloned().unwrap_or_default()
}

fn key16(text: &str) -> String {
    util::sha256_hex(text.as_bytes())[..16].to_string()
}

fn zcode_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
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
    let dup = sent
        .iter()
        .find(|m| m["at"] == 1_794_430_860_000u64)
        .expect("a duplicated event");
    assert_eq!((dup["i"].as_u64(), dup["cr"].as_u64()), (Some(100), Some(30)));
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
    let backfill = scan(home.path(), &["zcode"], Some(&plain), true);
    assert_eq!(messages(&backfill).len(), 3, "{backfill}");
    let quiet = scan(home.path(), &["zcode"], Some(&backfill), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
    let quieter = scan(home.path(), &["zcode"], Some(&quiet), true);
    assert!(messages(&quieter).is_empty(), "{quieter}");
    let again = scan(home.path(), &["zcode"], None, true);
    let mut first: Vec<Value> = messages(&backfill).iter().map(|m| m["key"].clone()).collect();
    let mut fresh: Vec<Value> = messages(&again).iter().map(|m| m["key"].clone()).collect();
    first.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    fresh.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    assert_eq!(first, fresh);
}

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn field_number(field: u64, value: u64) -> Vec<u8> {
    [varint(field * 8), varint(value)].concat()
}

fn field_bytes(field: u64, value: &[u8]) -> Vec<u8> {
    [varint(field * 8 + 2), varint(value.len() as u64), value.to_vec()].concat()
}

#[cfg(unix)]
fn antigravity_step(connection: &Connection, idx: i64, seconds: u64, record: &[u8]) {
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

#[test]
fn zcode_changed_store_sends_only_the_new_row() {
    let home = zcode_home();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO model_usage VALUES ('s-old', 'fixture-model', 'fixture-provider', 1794423660000, 40, 5, 0, 0)",
            [],
        )
        .unwrap();
    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(messages(&first).len(), 4, "{first}");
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
        4,
        "lookback window rows repeat (deduped by key) plus the new one, nothing older than lookback may: {grown}"
    );
    assert!(sent.iter().any(|m| m["at"] == 1_794_430_980_000u64), "{sent:?}");
    assert!(
        !sent.iter().any(|m| m["at"] == 1_794_423_660_000u64),
        "row outside lookback window must not re-send: {sent:?}"
    );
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
    assert_eq!(
        rest.len(),
        1,
        "resuming by (ms, rowid) sends only the capped row: {second}"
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
fn a_future_dated_devin_wal_converges_without_new_reply_keys() {
    use std::time::{Duration, SystemTime};

    let home = devin_home();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let writer = Connection::open(&db).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE fixture(v); INSERT INTO fixture VALUES(1);")
        .unwrap();
    let future = SystemTime::now() + Duration::from_secs(3600);
    for path in [&db, &db.with_file_name("sessions.db-wal")] {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(future)
            .unwrap();
    }
    let mut prior = scan(home.path(), &["devin"], None, true);
    let first = messages(&prior);
    assert_eq!(first.len(), 1, "{prior}");
    let prints = prior["kinds"]["devin"]["fingerprints"].as_object_mut().unwrap();
    let print = prints.values_mut().next().unwrap();
    assert!(print["writeTimeProof"].is_object());
    print["writeTimeProof"]["since"] = json!(SystemTime::now() - Duration::from_secs(60));

    let settled = scan(home.path(), &["devin"], Some(&prior), true);
    for message in messages(&settled) {
        assert_eq!(message["key"], first[0]["key"], "{settled}");
    }
    prior = settled;
    for _ in 2..30 {
        prior = scan(home.path(), &["devin"], Some(&prior), true);
        assert!(messages(&prior).is_empty(), "{prior}");
        assert!(prior["rows"].as_array().unwrap().is_empty(), "{prior}");
    }
}

#[test]
fn devin_changed_store_sends_only_the_new_reply() {
    let home = devin_home();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let before = fs::metadata(&db).unwrap();
    let first = scan(home.path(), &["devin"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");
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
    fs::OpenOptions::new()
        .write(true)
        .open(&db)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();
    let after = fs::metadata(&db).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());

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
    let quiet = scan(home.path(), &["devin"], Some(&grown), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
    assert!(quiet["rows"].as_array().unwrap().is_empty(), "{quiet}");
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

#[test]
fn zcode_overlapping_earlier_turn_emits_within_lookback_and_unchanged_stays_quiet() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);
             INSERT INTO model_usage VALUES ('s-old', 'fixture-model', 'fixture-provider', 1794423670000, 40, 5, 0, 0);
             INSERT INTO model_usage VALUES ('s-fast', 'fixture-model', 'fixture-provider', 1794430870000, 50, 7, 0, 0);",
        )
        .unwrap();

    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    connection
        .execute(
            "INSERT INTO model_usage VALUES ('s-slow', 'fixture-model', 'fixture-provider', 1794430860000, 80, 12, 0, 0)",
            [],
        )
        .unwrap();
    drop(connection);

    let second = scan(home.path(), &["zcode"], Some(&first), true);
    let sent = messages(&second);
    let slow_s = util::session_key("zcode", Some("s-slow")).unwrap();
    let old_s = util::session_key("zcode", Some("s-old")).unwrap();
    assert!(
        sent.iter().any(|m| m["s"] == slow_s.as_str()),
        "overlapping slower turn must emit within lookback: {sent:?}"
    );
    assert!(
        !sent.iter().any(|m| m["s"] == old_s.as_str()),
        "rows older than the lookback window must not re-emit: {sent:?}"
    );

    let quiet = scan(home.path(), &["zcode"], Some(&second), true);
    assert!(messages(&quiet).is_empty(), "unchanged store must stay quiet: {quiet}");
}

#[test]
fn devin_streaming_reply_completing_before_mark_emits_on_next_scan() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
               chat_message TEXT, created_at INTEGER);
             INSERT INTO sessions VALUES ('s-devin', '/home/u/proj', 'swe-2-max');",
        )
        .unwrap();
    let old_msg = json!({"message_id": "m-old", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T19:33:20Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 100, "output_tokens": 10,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    let slow_streaming = json!({"message_id": "m-slow", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:48:24Z", "generation_model": "swe-2-max",
                     "metrics": {}}});
    let fast_done = json!({"message_id": "m-fast", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:48:34Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 200, "output_tokens": 20,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (1, 's-devin', ?1, 1789760000)",
            [old_msg.to_string()],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (2, 's-devin', ?1, 1789771704)",
            [slow_streaming.to_string()],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (3, 's-devin', ?1, 1789771714)",
            [fast_done.to_string()],
        )
        .unwrap();

    let first = scan(home.path(), &["devin"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    let slow_done = json!({"message_id": "m-slow", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:48:24Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 300, "output_tokens": 90,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    connection
        .execute(
            "UPDATE message_nodes SET chat_message = ?1 WHERE row_id = 2",
            [slow_done.to_string()],
        )
        .unwrap();
    drop(connection);

    let second = scan(home.path(), &["devin"], Some(&first), true);
    let sent = messages(&second);
    let slow_key = key16("aac-msg-v1:devin:s-devin:m-slow");
    let old_key = key16("aac-msg-v1:devin:s-devin:m-old");
    assert!(
        sent.iter().any(|m| m["key"] == slow_key.as_str()),
        "completed streaming reply must emit within lookback: {sent:?}"
    );
    assert!(
        !sent.iter().any(|m| m["key"] == old_key.as_str()),
        "replies older than the lookback window must not re-emit: {sent:?}"
    );

    let quiet = scan(home.path(), &["devin"], Some(&second), true);
    assert!(messages(&quiet).is_empty(), "unchanged store must stay quiet: {quiet}");
}

#[cfg(unix)]
#[test]
fn antigravity_overlapping_conversation_step_emits_within_lookback() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    let open_conv = |name: &str| {
        let conn = Connection::open(dir.join(name)).unwrap();
        conn.execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
            .unwrap();
        conn
    };
    let old_conn = open_conv("conv-old.db");
    antigravity_step(&old_conn, 1, 1_794_423_670, b"rec-old");
    drop(old_conn);
    let b_conn = open_conv("conv-b.db");
    antigravity_step(&b_conn, 1, 1_794_430_870, b"rec-b");
    drop(b_conn);

    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    let a_conn = open_conv("conv-a.db");
    antigravity_step(&a_conn, 1, 1_794_430_860, b"rec-a");
    drop(a_conn);

    let second = scan(home.path(), &["antigravity"], Some(&first), true);
    let sent = messages(&second);
    let a_key = key16("aac-msg-v1:antigravity:antigravity:11:rec-a");
    let old_key = key16("aac-msg-v1:antigravity:antigravity:11:rec-old");
    assert!(
        sent.iter().any(|m| m["key"] == a_key.as_str()),
        "overlapping Antigravity step must emit within lookback: {sent:?}"
    );
    assert!(
        !sent.iter().any(|m| m["key"] == old_key.as_str()),
        "steps older than the lookback window must not re-emit: {sent:?}"
    );

    let quiet = scan(home.path(), &["antigravity"], Some(&second), true);
    assert!(messages(&quiet).is_empty(), "unchanged store must stay quiet: {quiet}");
}

#[test]
fn zcode_future_dated_row_is_skipped_and_does_not_poison_mark() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);
             INSERT INTO model_usage VALUES ('s-1', 'fixture-model', 'fixture-provider', 1794430860000, 50, 7, 0, 0);
             INSERT INTO model_usage VALUES ('s-future', 'fixture-model', 'fixture-provider', 2050000000000, 99, 9, 0, 0);",
        )
        .unwrap();

    let first = scan(home.path(), &["zcode"], None, true);
    let sent1 = messages(&first);
    assert_eq!(sent1.len(), 1, "future-dated row must be skipped: {first}");
    assert_eq!(sent1[0]["at"], 1_794_430_860_000u64);
    let fp1 = first["kinds"]["zcode"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(
        fp1["msgThrough"], 1_794_430_860_000u64,
        "future row must not poison msgThrough: {fp1}"
    );

    connection
        .execute(
            "INSERT INTO model_usage VALUES ('s-real-new', 'fixture-model', 'fixture-provider', 1794430920000, 60, 8, 0, 0)",
            [],
        )
        .unwrap();
    drop(connection);

    let second = scan(home.path(), &["zcode"], Some(&first), true);
    let sent2 = messages(&second);
    let new_s = util::session_key("zcode", Some("s-real-new")).unwrap();
    assert!(
        sent2.iter().any(|m| m["s"] == new_s.as_str()),
        "normal row after a future-dated row must still emit: {sent2:?}"
    );
    assert!(
        !sent2.iter().any(|m| m["at"] == 2_050_000_000_000u64),
        "future-dated row must never emit: {sent2:?}"
    );
}

#[test]
fn devin_null_created_at_reply_retries_when_cut_by_message_cap() {
    let home = tempfile::tempdir().unwrap();
    let zdb = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(zdb.parent().unwrap()).unwrap();
    let mut zconn = Connection::open(&zdb).unwrap();
    let tx = zconn.transaction().unwrap();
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
        for i in 0..20_000i64 {
            insert.execute([1_794_430_860_000 + i]).unwrap();
        }
    }
    tx.commit().unwrap();
    drop(zconn);

    let ddb = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(ddb.parent().unwrap()).unwrap();
    let dconn = Connection::open(&ddb).unwrap();
    dconn
        .execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
               chat_message TEXT, created_at INTEGER);
             INSERT INTO sessions VALUES ('devin-null', '/home/u/proj', 'swe-2-max');",
        )
        .unwrap();
    let msg = json!({"message_id": "m-null-ts", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:48:23.537068954Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 100, "output_tokens": 25,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    dconn
        .execute(
            "INSERT INTO message_nodes VALUES (1, 'devin-null', ?1, NULL)",
            [msg.to_string()],
        )
        .unwrap();
    drop(dconn);

    let pass1 = scan(home.path(), &["zcode", "devin"], None, true);
    assert_eq!(messages(&pass1).len(), 20_000);
    assert_eq!(pass1["messagesCut"], true);
    assert!(
        !messages(&pass1).iter().any(|m| m["k"] == "devin"),
        "zcode filled the cap before devin"
    );

    let pass2 = scan(home.path(), &["zcode", "devin"], Some(&pass1), true);
    let sent2 = messages(&pass2);
    let want = key16("aac-msg-v1:devin:devin-null:m-null-ts");
    assert!(
        sent2.iter().any(|m| m["k"] == "devin" && m["key"] == want.as_str()),
        "NULL created_at devin reply must retry and arrive on pass 2: {sent2:?}"
    );

    let pass3 = scan(home.path(), &["zcode", "devin"], Some(&pass2), true);
    assert!(messages(&pass3).is_empty(), "steady state must be quiet: {pass3}");
}

#[test]
fn devin_interrupted_reply_without_a_node_time_is_sent_once() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let shown = json!([{"uid": "output_tokens", "group_title": "Token Usage", "kind": {"CumulativeMetric": {
        "label": "Output tokens", "value": 120.0, "tail": " token", "plural_tail": " tokens", "prefix": ""}}}]);
    let interrupted = json!({"message_id": "m-interrupted", "role": "assistant",
        "metadata": {"created_at": util::iso_from_ms(1_794_430_000_000), "generation_model": "swe-2-max",
                     "request_id": "req-m-interrupted", "finish_reason": null, "response_dimensions": shown,
                     "metrics": {"ttft_ms": 900, "total_time_ms": 4000, "input_tokens": null, "output_tokens": 0,
                                 "cache_read_tokens": null, "cache_creation_tokens": null}}});
    conn.execute(
        "INSERT INTO message_nodes VALUES (1, 's-devin', ?1, NULL)",
        [interrupted.to_string()],
    )
    .unwrap();
    let first = scan(home.path(), &["devin"], None, true);
    let want = key16("aac-msg-v1:devin:s-devin:m-interrupted");
    let sent = messages(&first);
    assert!(
        sent.iter()
            .any(|m| m["key"] == want.as_str() && m["i"] == 0 && m["o"] == 120),
        "{sent:?}"
    );
    assert!(first["kinds"]["devin"].get("unreadableRecords").is_none(), "{first}");
    devin_insert(&conn, 2, "m-later", 1_794_430_060, 100);
    let second = scan(home.path(), &["devin"], Some(&first), true);
    let resent = messages(&second);
    assert!(
        !resent.iter().any(|m| m["key"] == want.as_str()),
        "the interrupted reply is in the null-time digest, so it is not sent again: {resent:?}"
    );
    assert!(
        resent
            .iter()
            .any(|m| m["key"] == key16("aac-msg-v1:devin:s-devin:m-later").as_str()),
        "{resent:?}"
    );
}

#[test]
fn devin_prints_from_another_reader_revision_are_read_again() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    devin_insert(&conn, 1, "m-whole", 1_794_430_000, 71);
    let shown = json!([{"uid": "output_tokens", "group_title": "Token Usage", "kind": {"CumulativeMetric": {
        "label": "Output tokens", "value": 120.0, "tail": " token", "plural_tail": " tokens", "prefix": ""}}}]);
    let interrupted = json!({"message_id": "m-interrupted", "role": "assistant",
        "metadata": {"created_at": util::iso_from_ms(1_794_430_060_000), "generation_model": "swe-2-max",
                     "request_id": "req-m-interrupted", "finish_reason": null, "response_dimensions": shown,
                     "metrics": {"ttft_ms": 900, "total_time_ms": 4000, "input_tokens": null, "output_tokens": 0,
                                 "cache_read_tokens": null, "cache_creation_tokens": null}}});
    conn.execute(
        "INSERT INTO message_nodes VALUES (2, 's-devin', ?1, 1794430060)",
        [interrupted.to_string()],
    )
    .unwrap();
    let want = key16("aac-msg-v1:devin:s-devin:m-interrupted");
    let output = |answer: &Value| -> u64 {
        answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["o"].as_u64().unwrap_or(0))
            .sum()
    };
    let cold = scan(home.path(), &["devin"], None, true);
    let mut earlier = cold.clone();
    for print in earlier["kinds"]["devin"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        let print = print.as_object_mut().unwrap();
        print.remove("readerRevision");
        print.insert("unreadableRecords".into(), json!(1));
        print.insert("oldestUnreadableMs".into(), json!(1_794_430_060_000_i64));
    }
    let upgraded = scan(home.path(), &["devin"], Some(&earlier), true);
    let devin = &upgraded["kinds"]["devin"];
    assert!(
        devin.get("unreadableRecords").is_none() && devin.get("partial").is_none(),
        "a print another reader revision made is read again, not replayed: {devin}"
    );
    assert_eq!(devin["state"], "ok", "{devin}");
    assert_eq!(output(&upgraded), output(&cold));
    assert_eq!(output(&cold), 130);
    assert!(
        messages(&upgraded)
            .iter()
            .any(|m| m["key"] == want.as_str() && m["i"] == 0 && m["o"] == 120),
        "{upgraded}"
    );
    for print in cold["kinds"]["devin"]["fingerprints"].as_object().unwrap().values() {
        assert_eq!(print["readerRevision"], 1, "{print}");
    }
    let steady = scan(home.path(), &["devin"], Some(&upgraded), true);
    assert!(
        messages(&steady).is_empty(),
        "the current revision's print is reused: {steady}"
    );
    assert!(steady["rows"].as_array().unwrap().is_empty(), "{steady}");
    assert_eq!(steady["kinds"]["devin"]["state"], "ok");
    assert!(steady["kinds"]["devin"].get("unreadableRecords").is_none());
}

#[test]
fn store_messages_false_changed_read_preserves_mark_and_sends_new_rows() {
    let home = tempfile::tempdir().unwrap();
    let zdb = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(zdb.parent().unwrap()).unwrap();
    let zconn = Connection::open(&zdb).unwrap();
    zconn
        .execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);
             INSERT INTO model_usage VALUES ('s-old', 'fixture-model', 'fixture-provider', 1794423660000, 40, 5, 0, 0);
             INSERT INTO model_usage VALUES ('s-1', 'fixture-model', 'fixture-provider', 1794430860000, 50, 7, 0, 0);",
        )
        .unwrap();

    let ddb = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(ddb.parent().unwrap()).unwrap();
    let dconn = Connection::open(&ddb).unwrap();
    dconn
        .execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
               chat_message TEXT, created_at INTEGER);
             INSERT INTO sessions VALUES ('devin-s', '/home/u/proj', 'swe-2-max');",
        )
        .unwrap();
    let m_old = json!({"message_id": "m-old", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T19:33:20Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 100, "output_tokens": 10,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    let m_1 = json!({"message_id": "m-1", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:50:14Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 120, "output_tokens": 15,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    dconn
        .execute(
            "INSERT INTO message_nodes VALUES (1, 'devin-s', ?1, 1789760000)",
            [m_old.to_string()],
        )
        .unwrap();
    dconn
        .execute(
            "INSERT INTO message_nodes VALUES (2, 'devin-s', ?1, 1789771814)",
            [m_1.to_string()],
        )
        .unwrap();

    let pass1 = scan(home.path(), &["zcode", "devin"], None, true);
    assert_eq!(messages(&pass1).len(), 4, "{pass1}");

    zconn
        .execute(
            "INSERT INTO model_usage VALUES ('s-2', 'fixture-model', 'fixture-provider', 1794430920000, 60, 8, 0, 0)",
            [],
        )
        .unwrap();
    let m_2 = json!({"message_id": "m-2", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T22:51:14Z", "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 150, "output_tokens": 20,
                                 "cache_read_tokens": 0, "cache_creation_tokens": 0}}});
    dconn
        .execute(
            "INSERT INTO message_nodes VALUES (3, 'devin-s', ?1, 1789771874)",
            [m_2.to_string()],
        )
        .unwrap();
    drop(zconn);
    drop(dconn);

    let pass2 = scan(home.path(), &["zcode", "devin"], Some(&pass1), false);
    assert!(messages(&pass2).is_empty());

    let pass3 = scan(home.path(), &["zcode", "devin"], Some(&pass2), true);
    let sent3 = messages(&pass3);
    let z_new = util::session_key("zcode", Some("s-2")).unwrap();
    let z_old = util::session_key("zcode", Some("s-old")).unwrap();
    let d_new = key16("aac-msg-v1:devin:devin-s:m-2");
    let d_old = key16("aac-msg-v1:devin:devin-s:m-old");
    assert!(sent3.iter().any(|m| m["s"] == z_new.as_str()), "{sent3:?}");
    assert!(sent3.iter().any(|m| m["key"] == d_new.as_str()), "{sent3:?}");
    assert!(
        !sent3.iter().any(|m| m["s"] == z_old.as_str()),
        "messages:false read must not wipe zcode mark and re-send old history: {sent3:?}"
    );
    assert!(
        !sent3.iter().any(|m| m["key"] == d_old.as_str()),
        "messages:false read must not wipe devin mark and re-send old history: {sent3:?}"
    );

    let pass4 = scan(home.path(), &["zcode", "devin"], Some(&pass3), true);
    assert!(messages(&pass4).is_empty(), "steady state must be quiet: {pass4}");
}

#[cfg(unix)]
#[test]
fn antigravity_messages_false_changed_read_preserves_mark_and_sends_new_step() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    let open_conv = |name: &str| {
        let conn = Connection::open(dir.join(name)).unwrap();
        conn.execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
            .unwrap();
        conn
    };
    let old_conn = open_conv("conv-old.db");
    antigravity_step(&old_conn, 1, 1_794_423_660, b"rec-old");
    drop(old_conn);
    let c1 = open_conv("conv-1.db");
    antigravity_step(&c1, 1, 1_794_430_860, b"rec-1");
    drop(c1);

    let pass1 = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(messages(&pass1).len(), 2, "{pass1}");

    let c2 = open_conv("conv-2.db");
    antigravity_step(&c2, 1, 1_794_430_920, b"rec-2");
    drop(c2);

    let pass2 = scan(home.path(), &["antigravity"], Some(&pass1), false);
    assert!(messages(&pass2).is_empty());

    let pass3 = scan(home.path(), &["antigravity"], Some(&pass2), true);
    let sent3 = messages(&pass3);
    let new_key = key16("aac-msg-v1:antigravity:antigravity:11:rec-2");
    let old_key = key16("aac-msg-v1:antigravity:antigravity:11:rec-old");
    assert!(sent3.iter().any(|m| m["key"] == new_key.as_str()), "{sent3:?}");
    assert!(
        !sent3.iter().any(|m| m["key"] == old_key.as_str()),
        "messages:false read must not wipe antigravity mark and re-send old history: {sent3:?}"
    );

    let pass4 = scan(home.path(), &["antigravity"], Some(&pass3), true);
    assert!(messages(&pass4).is_empty(), "steady state must be quiet: {pass4}");
}

#[test]
fn zcode_store_with_one_millisecond_past_the_cap_continues() {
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
            .prepare(
                "INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', \
                 1794430860000, 10, 1, 0, 0)",
            )
            .unwrap();
        for i in 0..20_003i64 {
            insert.execute([format!("s-{i:05}")]).unwrap();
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
    assert_eq!(
        rest.len(),
        3,
        "the tie mark continues past the capped page instead of repeating it: {second}"
    );
    let mut first_keys: Vec<&str> = sent.iter().map(|m| m["key"].as_str().unwrap_or("")).collect();
    let mut rest_keys: Vec<&str> = rest.iter().map(|m| m["key"].as_str().unwrap_or("")).collect();
    first_keys.sort();
    rest_keys.sort();
    assert!(
        rest_keys.iter().all(|key| !first_keys.contains(key)),
        "no page repeats: {rest:?}"
    );

    let third = scan(home.path(), &["zcode"], Some(&second), true);
    assert!(messages(&third).is_empty(), "the completed send stays quiet: {third}");
}

#[test]
fn devin_widened_window_sends_the_reply_it_now_includes() {
    let home = devin_home();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let earlier = json!({"message_id": "m-0", "role": "assistant",
        "metadata": {"created_at": "2026-09-18T20:48:23.537068954Z", "generation_model": "swe-2-max",
                     "request_id": "r-m-0",
                     "metrics": {"input_tokens": 300, "output_tokens": 10,
                                 "cache_read_tokens": 1000, "cache_creation_tokens": null}}});
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO message_nodes VALUES (0, 'devin-session-1', 'node-0', NULL, ?1, 1789764503, NULL)",
            [earlier.to_string()],
        )
        .unwrap();

    let narrow = scan_from(home.path(), &["devin"], None, true, 1_789_768_000_000);
    assert_eq!(
        messages(&narrow).len(),
        1,
        "only the reply in the narrow window: {narrow}"
    );

    let widened = scan_from(home.path(), &["devin"], Some(&narrow), true, 0);
    let sent = messages(&widened);
    assert!(
        sent.iter()
            .any(|m| m["key"] == key16("aac-msg-v1:devin:devin-session-1:m-0")),
        "the earlier reply the widened window now covers arrives: {sent:?}"
    );
}

#[cfg(unix)]
fn antigravity_step_ids(connection: &Connection, idx: i64, seconds: u64, field7: Option<&[u8]>, record11: &[u8]) {
    let mut usage = [
        field_number(2, 100),
        field_number(5, 30),
        field_number(4, 7),
        field_number(3, 20),
    ]
    .concat();
    if let Some(value) = field7 {
        usage.extend(field_bytes(7, value));
    }
    usage.extend(field_bytes(11, record11));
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
#[test]
fn antigravity_later_record_linking_two_steps_keeps_the_sent_key() {
    let home = tempfile::tempdir().unwrap();
    let db = antigravity_db(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    antigravity_step_ids(&connection, 1, 1_794_430_860, Some(b"shared"), b"rec-b");
    drop(connection);
    let first = scan(home.path(), &["antigravity"], None, true);
    let sent_key = key16("aac-msg-v1:antigravity:antigravity:11:rec-b");
    assert_eq!(messages(&first).len(), 1, "{first}");
    assert_eq!(messages(&first)[0]["key"], sent_key.as_str(), "{first}");

    let connection = Connection::open(&db).unwrap();
    antigravity_step_ids(&connection, 2, 1_794_430_920, Some(b"shared"), b"rec-a");
    drop(connection);
    let linked = scan(home.path(), &["antigravity"], Some(&first), true);
    let sent = messages(&linked);
    let moved = key16("aac-msg-v1:antigravity:antigravity:11:rec-a");
    assert!(
        !sent.iter().any(|m| m["key"] == moved.as_str()),
        "the linked step keeps the key it was first sent with: {sent:?}"
    );
    assert!(
        sent.iter().all(|m| m["key"] == sent_key.as_str()),
        "only the first key is sent again: {sent:?}"
    );
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn cursor_db(home: &Path) -> std::path::PathBuf {
    home.join(".cursor/projects/project/sdk-agent-store/store/index.db")
}

fn cursor_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = cursor_db(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
              finished_at TEXT, usage_json TEXT);",
        )
        .unwrap();
    home
}

fn cursor_usage(input: u64) -> String {
    json!({"inputTokens":input,"outputTokens":20,"cacheReadTokens":0,
           "cacheWriteTokens":0,"totalTokens":input + 20})
    .to_string()
}

fn cursor_run(db: &Path, id: &str, at_ms: i64, input: u64) {
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
            rusqlite::params![id, util::iso_from_ms(at_ms), cursor_usage(input)],
        )
        .unwrap();
}

#[test]
fn cursor_changed_store_sends_only_the_new_run() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 2 * 3_600_000, 200);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    cursor_run(&db, "run-three", now - 3_600_000, 300);
    let grown = scan(home.path(), &["cursor"], Some(&first), true);
    let sent = messages(&grown);
    assert_eq!(sent.len(), 1, "only the appended run: {grown}");
    assert_eq!(sent[0]["key"], key16("aac-msg-v1:cursor:run-three").as_str());
}

#[test]
fn cursor_capped_store_continues_past_the_cap_after_a_change() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)")
            .unwrap();
        for i in 0..20_001i64 {
            insert
                .execute(rusqlite::params![
                    format!("run-{i:05}"),
                    util::iso_from_ms(now - 24 * 3_600_000 + i * 1000),
                    cursor_usage(10),
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    drop(connection);

    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 20_000, "the answer cap");
    assert_eq!(first["messagesCut"], true, "{first}");

    cursor_run(&db, "run-extra", now - 3_600_000, 400);
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    let rest = messages(&second);
    assert_eq!(
        rest.len(),
        2,
        "the one capped row and the appended run, not the capped page again: {second}"
    );
    assert!(
        rest.iter()
            .any(|m| m["key"] == key16("aac-msg-v1:cursor:run-extra").as_str()),
        "{rest:?}"
    );
}

#[test]
fn cursor_messages_false_changed_read_keeps_the_mark() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 2 * 3_600_000, 200);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    cursor_run(&db, "run-three", now - 3_600_000, 300);
    let hours_only = scan(home.path(), &["cursor"], Some(&first), false);
    assert!(messages(&hours_only).is_empty(), "{hours_only}");

    let after = scan(home.path(), &["cursor"], Some(&hours_only), true);
    let sent = messages(&after);
    assert_eq!(
        sent.len(),
        1,
        "only the run appended during the hours-only pass: {after}"
    );
    assert_eq!(sent[0]["key"], key16("aac-msg-v1:cursor:run-three").as_str());

    let quiet = scan(home.path(), &["cursor"], Some(&after), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
}

#[test]
fn cursor_edited_earlier_run_is_sent_again_in_the_same_pass() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 2 * 3_600_000, 200);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE runs SET usage_json = ?1 WHERE run_id = 'run-one'",
            [cursor_usage(555)],
        )
        .unwrap();
    cursor_run(&db, "run-three", now - 3_600_000, 300);
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    let sent = messages(&second);
    for run in ["run-one", "run-three"] {
        let key = key16(&format!("aac-msg-v1:cursor:{run}"));
        assert!(sent.iter().any(|m| m["key"] == key.as_str()), "{run} arrives: {second}");
    }
    let quiet = scan(home.path(), &["cursor"], Some(&second), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
}

#[test]
fn cursor_store_shrunk_below_the_mark_sends_its_window_again() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 2 * 3_600_000, 200);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    Connection::open(&db)
        .unwrap()
        .execute("DELETE FROM runs WHERE run_id = 'run-two'", [])
        .unwrap();
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    let sent = messages(&second);
    assert!(
        sent.iter()
            .any(|m| m["key"] == key16("aac-msg-v1:cursor:run-one").as_str()),
        "{second}"
    );
}

#[test]
fn cursor_incremental_messages_false_pass_keeps_the_mark() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 2 * 3_600_000, 200);
    let incremental_scan = |prior: Option<&Value>, messages: bool| {
        let mut fingerprints = json!({"_store": {"cursorIncremental": true}});
        if let Some(prior) = prior {
            fingerprints["cursor"] = prior["kinds"]["cursor"]["fingerprints"].clone();
        }
        let body = json!({
            "kinds": ["cursor"], "minDateMs": 0, "deadlineMs": 60000, "presence": false,
            "messages": messages, "fingerprints": fingerprints,
        });
        let ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
        let env = Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&ask, home.path(), &env)
    };
    let first = incremental_scan(None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    cursor_run(&db, "run-three", now - 3_600_000, 300);
    let hours_only = incremental_scan(Some(&first), false);
    assert!(messages(&hours_only).is_empty(), "{hours_only}");

    let after = incremental_scan(Some(&hours_only), true);
    let sent = messages(&after);
    assert_eq!(sent.len(), 1, "{after}");
    assert_eq!(sent[0]["key"], key16("aac-msg-v1:cursor:run-three").as_str());
}

fn zcode_fixture_key(session: &str, ms: i64) -> String {
    key16(&format!(
        "aac-msg-v1:zcode:z:{session}|{ms}|fixture-model|fixture-provider|[10, 1, 0, 0]|0"
    ))
}

fn message_keys(answer: &Value) -> BTreeSet<String> {
    messages(answer)
        .iter()
        .map(|value| value["key"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn zcode_late_row_at_the_last_delivered_millisecond_survives_the_cut() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
          started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
          cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
    )
    .unwrap();
    let last_delivered = UNIX_EPOCH.elapsed().unwrap().as_millis() as i64 - 7_200_000;
    let first_omitted = last_delivered + 3_600_000;
    let insert = "INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)";
    let tx = conn.transaction().unwrap();
    {
        let mut statement = tx.prepare(insert).unwrap();
        for n in 0..20_000i64 {
            statement
                .execute(params![
                    format!("fixture-session-{:02}", n % 16),
                    last_delivered - (19_999 - n) * 60_000
                ])
                .unwrap();
        }
        statement.execute(params!["later-session", first_omitted]).unwrap();
    }
    tx.commit().unwrap();

    let first = scan(home.path(), &["zcode"], None, true);
    let mut delivered = message_keys(&first);
    assert_eq!(delivered.len(), 20_000);
    assert_eq!(first["messagesCut"], true, "{first}");
    assert!(delivered.contains(&zcode_fixture_key("fixture-session-15", last_delivered)));
    conn.execute(insert, params!["late-session", last_delivered]).unwrap();

    let second = scan(home.path(), &["zcode"], Some(&first), true);
    delivered.extend(message_keys(&second));
    let third = scan(home.path(), &["zcode"], Some(&second), true);
    delivered.extend(message_keys(&third));
    assert!(
        delivered.contains(&zcode_fixture_key("late-session", last_delivered)),
        "a row inserted at the last delivered millisecond after the cut is sent: {second}"
    );
    assert!(delivered.contains(&zcode_fixture_key("later-session", first_omitted)));
    assert_eq!(delivered.len(), 20_002);
    assert!(messages(&third).is_empty(), "steady state must be quiet: {third}");
}

fn antigravity_linked_copy(step_at: Option<u64>, id: &[u8]) -> Vec<u8> {
    let usage = [
        field_number(2, 100),
        field_number(3, 20),
        field_number(5, 30),
        field_bytes(7, b"shared-call"),
        field_bytes(11, id),
    ]
    .concat();
    let mut meta = [
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(9, &usage),
    ]
    .concat();
    if let Some(at) = step_at {
        meta.extend(field_bytes(8, &field_number(1, at)));
    }
    meta
}

#[test]
fn antigravity_later_timestamped_linked_copy_keeps_the_published_key() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".gemini/antigravity/conversations/fixture.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE steps (idx INTEGER, metadata BLOB);
        CREATE TABLE trajectory_metadata_blob (data BLOB);",
    )
    .unwrap();
    let hour = (UNIX_EPOCH.elapsed().unwrap().as_secs() / 3600 - 2) * 3600;
    conn.execute(
        "INSERT INTO trajectory_metadata_blob VALUES (?1)",
        [field_bytes(2, &field_number(1, hour + 60))],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO steps VALUES (1, ?1)",
        [antigravity_linked_copy(None, b"rec-a")],
    )
    .unwrap();
    let initial = scan(home.path(), &["antigravity"], None, true);
    let first = messages(&initial);
    assert_eq!(first.len(), 1, "{initial}");
    assert_eq!(first[0]["at"], (hour + 60) * 1000);

    conn.execute(
        "INSERT INTO steps VALUES (2, ?1)",
        [antigravity_linked_copy(Some(hour + 90), b"rec-z")],
    )
    .unwrap();
    let next = scan(home.path(), &["antigravity"], Some(&initial), true);
    let second = messages(&next);
    assert_eq!(second.len(), 1, "{next}");
    assert_eq!(
        second[0]["at"],
        (hour + 90) * 1000,
        "the better timestamp still wins: {next}"
    );
    assert_eq!(next["rows"][0]["i"], 100);
    assert_eq!(
        first[0]["key"], second[0]["key"],
        "the same usage keeps its published key within one hour: {next}"
    );
}

fn antigravity_dated_copy_db(path: &Path, record_id: &[u8], stamp: u64) {
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    connection
        .execute(
            "INSERT INTO steps VALUES (1, ?1)",
            [[
                antigravity_linked_copy(None, record_id),
                field_bytes(8, &field_number(1, stamp)),
            ]
            .concat()],
        )
        .unwrap();
}

#[test]
fn antigravity_linked_copy_in_an_earlier_sorting_database_keeps_the_published_key() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&dir).unwrap();
    let hour = (UNIX_EPOCH.elapsed().unwrap().as_secs() / 3600 - 2) * 3600;
    antigravity_dated_copy_db(&dir.join("z-original.db"), b"rec-a", hour + 60);
    let first = scan(home.path(), &["antigravity"], None, true);
    let before = messages(&first);
    assert_eq!(before.len(), 1, "{first}");
    assert_eq!(before[0]["at"], (hour + 60) * 1000);
    assert_eq!(before[0]["i"], 100);

    antigravity_dated_copy_db(&dir.join("a-later.db"), b"rec-z", hour + 90);
    let second = scan(home.path(), &["antigravity"], Some(&first), true);
    let after = messages(&second);
    assert_eq!(after.len(), 1, "{second}");
    assert_eq!(after[0]["at"], before[0]["at"], "{second}");
    assert_eq!(second["rows"][0]["i"], 100);
    assert_eq!(
        before[0]["key"], after[0]["key"],
        "a linked copy found earlier in the walk keeps the published key: {second}"
    );
}

fn agy_copy(step_at: Option<u64>, record: Option<&[u8]>, call: &[u8]) -> Vec<u8> {
    let mut usage = [
        field_number(2, 100),
        field_number(3, 20),
        field_number(5, 30),
        field_bytes(7, call),
    ]
    .concat();
    if let Some(record) = record {
        usage.extend(field_bytes(11, record));
    }
    let mut meta = [
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(9, &usage),
    ]
    .concat();
    if let Some(at) = step_at {
        meta.extend(field_bytes(8, &field_number(1, at)));
    }
    meta
}

fn agy_conversation(path: &Path, trajectory: Option<u64>) -> Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE steps (idx INTEGER, metadata BLOB);
        CREATE TABLE trajectory_metadata_blob (data BLOB);",
    )
    .unwrap();
    if let Some(at) = trajectory {
        conn.execute(
            "INSERT INTO trajectory_metadata_blob VALUES (?1)",
            [field_bytes(2, &field_number(1, at))],
        )
        .unwrap();
    }
    conn
}

fn agy_step(conn: &Connection, idx: i64, meta: Vec<u8>) {
    conn.execute("INSERT INTO steps VALUES (?1, ?2)", rusqlite::params![idx, meta])
        .unwrap();
}

fn agy_key(record: &str) -> String {
    key16(&format!("aac-msg-v1:antigravity:antigravity:{record}"))
}

fn agy_hour() -> u64 {
    (UNIX_EPOCH.elapsed().unwrap().as_secs() / 3600 - 3) * 3600
}

fn agy_dir(home: &Path) -> std::path::PathBuf {
    home.join(".gemini/antigravity/conversations")
}

fn sent_keys(answer: &Value) -> Vec<String> {
    messages(answer)
        .iter()
        .map(|m| m["key"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn antigravity_untimed_copy_with_only_the_call_id_keeps_the_published_key() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), Some(hour));
    agy_step(
        &conn,
        1,
        agy_copy(Some(hour + 300), Some(b"step-rec-a"), b"shared-call"),
    );
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("11:step-rec-a")], "{first}");

    agy_step(&conn, 2, agy_copy(None, None, b"shared-call"));
    let next = scan(home.path(), &["antigravity"], Some(&first), true);
    assert!(
        sent_keys(&next).iter().all(|key| *key == agy_key("11:step-rec-a")),
        "an untimed copy that shares only the call id keeps the published key: {next}"
    );
    assert!(messages(&next).iter().all(|m| m["at"] == (hour + 300) * 1000), "{next}");
}

#[test]
fn antigravity_later_copy_with_the_same_time_and_a_smaller_id_keeps_the_published_key() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(hour + 110), Some(b"rec-z"), b"shared-call"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("11:rec-z")], "{first}");

    agy_step(&conn, 2, agy_copy(Some(hour + 110), Some(b"rec-a"), b"shared-call"));
    let second = scan(home.path(), &["antigravity"], Some(&first), true);
    assert!(
        sent_keys(&second).iter().all(|key| *key == agy_key("11:rec-z")),
        "a same-time copy with a smaller id keeps the published key: {second}"
    );

    agy_step(&conn, 3, agy_copy(Some(hour + 200), Some(b"rec-other"), b"other-call"));
    let third = scan(home.path(), &["antigravity"], Some(&second), true);
    let keys = sent_keys(&third);
    assert!(keys.contains(&agy_key("11:rec-other")), "{third}");
    assert!(
        !keys.contains(&agy_key("11:rec-a")),
        "the pinned key holds on later scans: {third}"
    );
}

#[test]
fn antigravity_later_copy_dated_earlier_keeps_the_published_key() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let dir = agy_dir(home.path());
    let original = agy_conversation(&dir.join("z-original.db"), None);
    agy_step(&original, 1, agy_copy(Some(hour + 110), Some(b"rec-a"), b"shared-call"));
    drop(original);
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("11:rec-a")], "{first}");

    let copy = agy_conversation(&dir.join("a-copy.db"), None);
    agy_step(&copy, 1, agy_copy(Some(hour + 80), Some(b"rec-z"), b"shared-call"));
    drop(copy);
    let next = scan(home.path(), &["antigravity"], Some(&first), true);
    assert!(
        sent_keys(&next).iter().all(|key| *key == agy_key("11:rec-a")),
        "an earlier-dated copy found later keeps the published key: {next}"
    );
}

#[test]
fn antigravity_dated_copy_after_a_file_time_original_keeps_the_published_key() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let dir = agy_dir(home.path());
    let original_path = dir.join("z-original.db");
    let original = agy_conversation(&original_path, None);
    agy_step(&original, 1, agy_copy(None, Some(b"rec-a"), b"shared-call"));
    drop(original);
    fs::File::options()
        .write(true)
        .open(&original_path)
        .unwrap()
        .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(hour + 60))
        .unwrap();
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("11:rec-a")], "{first}");

    let copy = agy_conversation(&dir.join("a-copy.db"), None);
    agy_step(&copy, 1, agy_copy(Some(hour + 90), Some(b"rec-z"), b"shared-call"));
    drop(copy);
    let next = scan(home.path(), &["antigravity"], Some(&first), true);
    assert!(
        sent_keys(&next).iter().all(|key| *key == agy_key("11:rec-a")),
        "a dated copy of a file-time record keeps the published key: {next}"
    );
}

#[test]
fn antigravity_keys_match_the_smallest_id_rule_already_published() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let dir = agy_dir(home.path());
    let conn = agy_conversation(&dir.join("conv-b.db"), None);
    agy_step(&conn, 1, agy_copy(Some(hour + 60), Some(b"rec-z"), b"call-b"));
    agy_step(&conn, 2, agy_copy(Some(hour + 90), Some(b"rec-a"), b"call-b"));
    drop(conn);
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(
        sent_keys(&first),
        vec![agy_key("11:rec-a")],
        "the released rule's key, so an upgrade sends no second key: {first}"
    );

    let mut released = first.clone();
    if let Some(prints) = released["kinds"]["antigravity"]["fingerprints"].as_object_mut() {
        for print in prints.values_mut() {
            if let Some(print) = print.as_object_mut() {
                print.remove("msgIds");
            }
        }
    }
    let unrelated = agy_conversation(&dir.join("conv-unrelated.db"), None);
    agy_step(&unrelated, 1, agy_copy(Some(hour + 600), Some(b"rec-c"), b"call-c"));
    drop(unrelated);
    let upgraded = scan(home.path(), &["antigravity"], Some(&released), true);
    let keys = sent_keys(&upgraded);
    assert!(keys.contains(&agy_key("11:rec-c")), "{upgraded}");
    assert!(
        !keys.contains(&agy_key("11:rec-z")),
        "a merged group keeps the released key after an upgrade: {upgraded}"
    );
}

#[test]
fn antigravity_key_ledger_holds_only_the_resume_window() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(hour + 60), Some(b"rec-old"), b"call-old"));
    agy_step(&conn, 2, agy_copy(Some(hour + 7200), Some(b"rec-new"), b"call-new"));
    drop(conn);
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first).len(), 2, "{first}");
    let ledgers: Vec<Vec<String>> = first["kinds"]["antigravity"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|print| print["msgIds"]["sent"].as_object())
        .map(|sent| sent.keys().cloned().collect())
        .collect();
    assert_eq!(ledgers, vec![vec![agy_key("11:rec-new")]], "{first}");
}

#[test]
fn antigravity_better_time_across_an_hour_keeps_the_key() {
    let home = tempfile::tempdir().unwrap();
    let boundary = agy_hour() + 3600;
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), Some(boundary - 10));
    agy_step(&conn, 1, agy_copy(None, Some(b"rec-a"), b"shared-call"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("11:rec-a")], "{first}");
    assert_eq!(messages(&first)[0]["at"], (boundary - 10) * 1000);

    agy_step(&conn, 2, agy_copy(Some(boundary + 10), Some(b"rec-z"), b"shared-call"));
    let next = scan(home.path(), &["antigravity"], Some(&first), true);
    assert_eq!(sent_keys(&next), vec![agy_key("11:rec-a")], "{next}");
    assert_eq!(messages(&next)[0]["at"], (boundary + 10) * 1000, "{next}");
}

fn cursor_store_at(home: &Path, project: &str, rowid: bool) -> std::path::PathBuf {
    let db = home.join(format!(".cursor/projects/{project}/sdk-agent-store/store/index.db"));
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let table = if rowid {
        "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
          finished_at TEXT, usage_json TEXT);"
    } else {
        "CREATE TABLE runs (run_id TEXT PRIMARY KEY, agent_id TEXT, model TEXT, started_at TEXT,
          finished_at TEXT, usage_json TEXT) WITHOUT ROWID;"
    };
    Connection::open(&db).unwrap().execute_batch(table).unwrap();
    db
}

fn cursor_runs(db: &Path, count: i64, start_ms: i64) {
    let mut connection = Connection::open(db).unwrap();
    let tx = connection.transaction().unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)")
            .unwrap();
        for i in 0..count {
            insert
                .execute(rusqlite::params![
                    format!("run-{i:05}"),
                    util::iso_from_ms(start_ms + i * 1000),
                    cursor_usage(10),
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
}

#[test]
fn cursor_surviving_copy_is_sent_after_the_original_store_drops_the_run() {
    let home = tempfile::tempdir().unwrap();
    let original = cursor_store_at(home.path(), "a-original", true);
    let copy = cursor_store_at(home.path(), "b-copy", true);
    let now = now_ms();
    cursor_run(&original, "shared-run", now - 2 * 3_600_000, 100);
    cursor_run(&original, "keeper-run", now - 2 * 3_600_000 + 1000, 50);
    cursor_run(&copy, "shared-run", now - 2 * 3_600_000, 160);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    Connection::open(&original)
        .unwrap()
        .execute("DELETE FROM runs WHERE run_id = 'shared-run'", [])
        .unwrap();
    cursor_run(&copy, "fresh-run", now - 3_600_000, 30);
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    let third = scan(home.path(), &["cursor"], Some(&second), true);
    let later: Vec<Value> = messages(&second).into_iter().chain(messages(&third)).collect();
    let shared = key16("aac-msg-v1:cursor:shared-run");
    assert!(
        later
            .iter()
            .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
        "the surviving copy's run is sent once the original drops it: {later:?}"
    );
    assert!(
        later
            .iter()
            .any(|m| m["key"] == key16("aac-msg-v1:cursor:fresh-run").as_str()),
        "{later:?}"
    );
    assert!(messages(&third).is_empty(), "steady state is quiet: {third}");
}

#[test]
fn cursor_revised_store_with_an_old_cursor_sends_the_revised_run() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 3 * 3_600_000 + 1000, 200);
    cursor_run(&db, "run-three", now - 3 * 3_600_000 + 2000, 300);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 3, "{first}");

    Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE runs SET run_id = 'run-two-b', usage_json = ?1 WHERE run_id = 'run-two'",
            [cursor_usage(800)],
        )
        .unwrap();
    let revised = scan(home.path(), &["cursor"], Some(&first), true);
    let mut refused = revised.clone();
    let old = first["kinds"]["cursor"]["fingerprints"].clone();
    if let Some(prints) = refused["kinds"]["cursor"]["fingerprints"].as_object_mut() {
        for (key, print) in prints.iter_mut() {
            print["msgThrough"] = old[key]["msgThrough"].clone();
            print["msgHead"] = old[key]["msgHead"].clone();
        }
    }
    let after = scan(home.path(), &["cursor"], Some(&refused), true);
    let revised_key = key16("aac-msg-v1:cursor:run-two-b");
    assert!(
        messages(&after).iter().any(|m| m["key"] == revised_key.as_str()),
        "a cursor saved without proof of its sent rows does not skip the revised run: {after}"
    );
}

fn page_through(home: &Path, pages: usize) -> (Vec<usize>, std::collections::BTreeSet<String>) {
    let mut counts = Vec::new();
    let mut keys = std::collections::BTreeSet::new();
    let mut prior: Option<Value> = None;
    for _ in 0..pages {
        let answer = scan(home, &["cursor"], prior.as_ref(), true);
        counts.push(messages(&answer).len());
        keys.extend(sent_keys(&answer));
        prior = Some(answer);
    }
    (counts, keys)
}

#[test]
fn cursor_without_rowid_store_past_the_cap_continues() {
    let home = tempfile::tempdir().unwrap();
    let db = cursor_store_at(home.path(), "project", false);
    cursor_runs(&db, 20_003, now_ms() - 24 * 3_600_000);
    let (counts, keys) = page_through(home.path(), 3);
    assert_eq!(counts, vec![20_000, 3, 0], "an unchanged WITHOUT ROWID store pages on");
    assert_eq!(keys.len(), 20_003);
}

#[test]
fn cursor_without_rowid_store_appended_between_pages_continues() {
    let home = tempfile::tempdir().unwrap();
    let db = cursor_store_at(home.path(), "project", false);
    cursor_runs(&db, 20_003, now_ms() - 24 * 3_600_000);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 20_000);
    cursor_run(&db, "a-late-1", now_ms() - 3_600_000, 10);
    cursor_run(&db, "a-late-2", now_ms() - 3_500_000, 10);
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    assert_eq!(
        messages(&second).len(),
        5,
        "runs added with ids that sort first still page on: {}",
        messages(&second).len()
    );
    let third = scan(home.path(), &["cursor"], Some(&second), true);
    assert_eq!(messages(&third).len(), 0);
}

#[test]
fn cursor_store_with_a_future_dated_run_past_the_cap_continues() {
    let home = tempfile::tempdir().unwrap();
    let db = cursor_store_at(home.path(), "project", true);
    cursor_run(&db, "run-future", now_ms() + 2 * 24 * 3_600_000, 10);
    cursor_runs(&db, 20_003, now_ms() - 24 * 3_600_000);
    let (counts, keys) = page_through(home.path(), 3);
    assert_eq!(counts, vec![20_000, 3, 0], "a future-dated run does not stop paging");
    assert_eq!(keys.len(), 20_003);
}

fn cursor_bounded_scan(home: &Path, prior: Option<&Value>, cap: usize) -> Value {
    bounded_scan(home, "cursor", prior, cap)
}

fn bounded_scan(home: &Path, kind: &str, prior: Option<&Value>, cap: usize) -> Value {
    let mut fingerprints = serde_json::Map::new();
    if let Some(answer) = prior {
        fingerprints.insert(kind.to_string(), answer["kinds"][kind]["fingerprints"].clone());
    }
    let body = json!({
        "kinds": [kind], "minDateMs": 0, "deadlineMs": 60000, "presence": false,
        "messages": true, "fingerprints": fingerprints,
    });
    let ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(ask, home, &env, cap)).unwrap()
}

#[test]
fn cursor_copy_of_a_run_deferred_by_a_file_page_is_sent_after_the_original_loses_it() {
    let home = tempfile::tempdir().unwrap();
    let original = cursor_store_at(home.path(), "a-original", true);
    let copy = cursor_store_at(home.path(), "b-copy", true);
    let now = now_ms();
    cursor_run(&original, "shared-run", now - 2 * 3_600_000, 100);
    cursor_run(&original, "keeper-run", now - 2 * 3_600_000 + 1000, 50);
    cursor_run(&copy, "shared-run", now - 2 * 3_600_000, 100);
    let fallback = cursor_bounded_scan(home.path(), None, 1);
    let paged = fallback["kinds"]["cursor"]["fingerprints"].as_object().unwrap();
    assert_eq!(paged.len(), 1, "one store per page: {fallback}");
    assert_eq!(fallback["kinds"]["cursor"]["partial"], true, "{fallback}");
    assert_eq!(fallback["truncated"], true, "{fallback}");
    assert!(
        messages(&fallback)
            .iter()
            .all(|m| paged.contains_key(m["f"].as_str().unwrap())),
        "{fallback}"
    );

    Connection::open(&original)
        .unwrap()
        .execute("DELETE FROM runs WHERE run_id = 'shared-run'", [])
        .unwrap();
    let second = scan(home.path(), &["cursor"], Some(&fallback), true);
    let third = scan(home.path(), &["cursor"], Some(&second), true);
    let later: Vec<Value> = messages(&second).into_iter().chain(messages(&third)).collect();
    assert!(
        later
            .iter()
            .any(|m| m["key"] == key16("aac-msg-v1:cursor:shared-run").as_str()),
        "the copy is sent once the original no longer holds the run: {later:?}"
    );
    assert!(messages(&third).is_empty(), "steady state is quiet: {third}");
}

fn wait_until(at_ms: i64) {
    while now_ms() < at_ms {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn refused(answer: &Value, old: &Value, kind: &str) -> Value {
    let mut refused = answer.clone();
    let old_prints = &old["kinds"][kind]["fingerprints"];
    if let Some(prints) = refused["kinds"][kind]["fingerprints"].as_object_mut() {
        for (key, print) in prints.iter_mut() {
            let Some(print) = print.as_object_mut() else {
                continue;
            };
            for field in ["msgThrough", "msgHead", "msgFutureAfter", "msgCopies", "msgIds"] {
                match old_prints[key.as_str()].get(field) {
                    Some(value) => {
                        print.insert(field.to_string(), value.clone());
                    }
                    None => {
                        print.remove(field);
                    }
                }
            }
        }
    }
    refused
}

fn future_store(home: &Path, project: &str) -> (std::path::PathBuf, i64) {
    let db = cursor_store_at(home, project, true);
    let future_at = now_ms() + 3_600_000 + 2_500;
    cursor_run(&db, "run-future", future_at, 250);
    cursor_run(&db, "run-normal", now_ms() - 3_600_000, 100);
    (db, future_at)
}

fn sent_future(answers: &[&Value]) -> bool {
    let future_key = key16("aac-msg-v1:cursor:run-future");
    answers
        .iter()
        .flat_map(|answer| messages(answer))
        .any(|m| m["key"] == future_key.as_str())
}

#[test]
fn cursor_future_run_matured_during_a_paused_pass_is_sent() {
    let home = tempfile::tempdir().unwrap();
    let (_, future_at) = future_store(home.path(), "project");
    let first = scan(home.path(), &["cursor"], None, true);
    wait_until(future_at - 3_600_000 + 500);
    let paused = scan(home.path(), &["cursor"], Some(&first), false);
    let later = scan(home.path(), &["cursor"], Some(&paused), true);
    assert!(
        sent_future(&[&first, &later]),
        "a run that came due during a messages:false pass is sent: {later}"
    );
}

#[test]
fn cursor_future_run_matured_across_a_refused_then_paused_pass_is_sent() {
    let home = tempfile::tempdir().unwrap();
    let (_, future_at) = future_store(home.path(), "project");
    let first = scan(home.path(), &["cursor"], None, true);
    wait_until(future_at - 3_600_000 + 500);
    let refused_pass = refused(&scan(home.path(), &["cursor"], Some(&first), true), &first, "cursor");
    let paused = scan(home.path(), &["cursor"], Some(&refused_pass), false);
    let later = scan(home.path(), &["cursor"], Some(&paused), true);
    assert!(
        sent_future(&[&first, &later]),
        "a run that came due in a refused pass is sent after the pause: {later}"
    );
}

#[test]
fn cursor_future_run_matured_while_an_earlier_store_is_cut_is_sent() {
    let home = tempfile::tempdir().unwrap();
    let big = cursor_store_at(home.path(), "a-big", true);
    cursor_run(&big, "big-first", now_ms() - 9 * 3_600_000, 10);
    let (_, future_at) = future_store(home.path(), "b-future");
    let first = scan(home.path(), &["cursor"], None, true);
    cursor_runs(&big, 20_001, now_ms() - 8 * 3_600_000);
    wait_until(future_at - 3_600_000 + 500);
    let cut = scan(home.path(), &["cursor"], Some(&first), true);
    assert_eq!(messages(&cut).len(), 20_000, "the earlier store fills the page");
    let rest = scan(home.path(), &["cursor"], Some(&cut), true);
    let last = scan(home.path(), &["cursor"], Some(&rest), true);
    assert!(
        sent_future(&[&first, &cut, &rest, &last]),
        "a run that came due behind a cut page is sent on a later page"
    );
}

#[test]
fn cursor_newer_copy_is_sent_when_the_original_ages_out() {
    let home = tempfile::tempdir().unwrap();
    let original = cursor_store_at(home.path(), "a-original", true);
    let copy = cursor_store_at(home.path(), "b-copy", true);
    let now = now_ms();
    cursor_run(&original, "shared-run", now - 10 * 3_600_000, 100);
    cursor_run(&original, "keeper-run", now - 2 * 3_600_000, 50);
    cursor_run(&copy, "shared-run", now - 3 * 3_600_000, 160);
    let first = scan_from(home.path(), &["cursor"], None, true, now - 24 * 3_600_000);
    assert_eq!(messages(&first).len(), 2, "{first}");
    let later = scan_from(home.path(), &["cursor"], Some(&first), true, now - 5 * 3_600_000);
    let shared = key16("aac-msg-v1:cursor:shared-run");
    assert!(
        messages(&later)
            .iter()
            .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
        "the newer copy is sent once the window drops the original's run: {later}"
    );
}

#[test]
fn antigravity_key_ledger_survives_a_dropped_answer() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(hour + 60), Some(b"rec-z"), b"shared-call"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("11:rec-z")], "{first}");
    agy_step(
        &conn,
        2,
        agy_copy(Some(hour + 60 + 40 * 60), Some(b"rec-late"), b"call-late"),
    );
    let dropped = bounded_scan(home.path(), "antigravity", Some(&first), 1);
    assert!(dropped.get("messages").is_none(), "hours-only answer: {dropped}");
    agy_step(&conn, 3, agy_copy(Some(hour + 60), Some(b"rec-a"), b"shared-call"));
    let next = scan(home.path(), &["antigravity"], Some(&dropped), true);
    assert!(
        !sent_keys(&next).contains(&agy_key("11:rec-a")),
        "a replay after a dropped answer keeps the published key: {next}"
    );
}

#[test]
fn antigravity_untimed_copy_older_than_the_window_keeps_its_key_when_its_step_arrives() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), Some(hour));
    agy_step(&conn, 1, agy_copy(Some(hour + 35 * 60), Some(b"step-1"), b"call-1"));
    agy_step(&conn, 2, agy_copy(None, None, b"call-2"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert!(sent_keys(&first).contains(&agy_key("7:call-2")), "{first}");
    agy_step(&conn, 3, agy_copy(Some(hour + 35 * 60 + 1), Some(b"step-2"), b"call-2"));
    let next = scan(home.path(), &["antigravity"], Some(&first), true);
    let keys = sent_keys(&next);
    assert!(
        !keys.contains(&agy_key("11:step-2")),
        "the step of an untimed copy keeps the copy's key: {next}"
    );
    assert!(keys.contains(&agy_key("7:call-2")), "{next}");
}

#[test]
fn antigravity_untimed_copy_keeps_its_key_across_passes_until_its_step_arrives() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), Some(hour + 5 * 60));
    agy_step(&conn, 1, agy_copy(Some(hour + 34 * 60), Some(b"step-1"), b"call-1"));
    agy_step(&conn, 2, agy_copy(None, None, b"call-2"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert!(sent_keys(&first).contains(&agy_key("7:call-2")), "{first}");
    agy_step(&conn, 3, agy_copy(Some(hour + 36 * 60), Some(b"step-3"), b"call-3"));
    let second = scan(home.path(), &["antigravity"], Some(&first), true);
    agy_step(&conn, 4, agy_copy(Some(hour + 36 * 60 + 5), Some(b"step-2"), b"call-2"));
    let third = scan(home.path(), &["antigravity"], Some(&second), true);
    let keys = sent_keys(&third);
    assert!(
        !keys.contains(&agy_key("11:step-2")),
        "an unrelated pass does not drop the copy's key: {third}"
    );
    assert!(keys.contains(&agy_key("7:call-2")), "{third}");
}

#[test]
fn antigravity_record_added_in_place_keeps_the_call_key() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(hour + 60), None, b"shared-call"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&first), vec![agy_key("7:shared-call")], "{first}");
    conn.execute(
        "UPDATE steps SET metadata = ?1 WHERE idx = 1",
        params![agy_copy(Some(hour + 60), Some(b"rec-a"), b"shared-call")],
    )
    .unwrap();
    let next = scan(home.path(), &["antigravity"], Some(&first), true);
    assert!(
        sent_keys(&next).iter().all(|key| *key == agy_key("7:shared-call")),
        "a record id added to the same step keeps the published key: {next}"
    );
}

#[test]
fn cursor_revised_run_kept_by_a_refused_write_survives_paused_passes() {
    let home = cursor_home();
    let db = cursor_db(home.path());
    let now = now_ms();
    cursor_run(&db, "run-one", now - 3 * 3_600_000, 100);
    cursor_run(&db, "run-two", now - 3 * 3_600_000 + 1000, 200);
    cursor_run(&db, "run-three", now - 3 * 3_600_000 + 2000, 300);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 3, "{first}");
    Connection::open(&db)
        .unwrap()
        .execute(
            "UPDATE runs SET run_id = 'run-two-b', usage_json = ?1 WHERE run_id = 'run-two'",
            [cursor_usage(800)],
        )
        .unwrap();
    let revised = refused(&scan(home.path(), &["cursor"], Some(&first), true), &first, "cursor");
    let paused = refused(
        &scan(home.path(), &["cursor"], Some(&revised), false),
        &revised,
        "cursor",
    );
    let paused_again = scan(home.path(), &["cursor"], Some(&paused), false);
    let after = scan(home.path(), &["cursor"], Some(&paused_again), true);
    let revised_key = key16("aac-msg-v1:cursor:run-two-b");
    assert!(
        messages(&after).iter().any(|m| m["key"] == revised_key.as_str()),
        "paused passes keep the unproven message head, so the revised run is sent: {after}"
    );
}

#[test]
fn cursor_matured_run_does_not_move_the_cursor_past_held_rows() {
    let home = tempfile::tempdir().unwrap();
    let fill = cursor_store_at(home.path(), "a-fill", true);
    cursor_run(&fill, "fill-first", now_ms() - 9 * 3_600_000, 10);
    let held = cursor_store_at(home.path(), "b-held", true);
    let start = now_ms() - 6 * 3_600_000;
    for i in 1..=10 {
        cursor_run(&held, &format!("held-{i:02}"), start + i * 1000, 10);
    }
    let future_at = now_ms() + 3_600_000 + 2_500;
    cursor_run(&held, "held-future", future_at, 250);
    cursor_run(&held, "held-last", start + 20_000, 10);
    let first = scan(home.path(), &["cursor"], None, true);
    wait_until(future_at - 3_600_000 + 500);
    Connection::open(&held)
        .unwrap()
        .execute(
            "UPDATE runs SET run_id = 'held-02-edited', usage_json = ?1 WHERE run_id = 'held-02'",
            [cursor_usage(700)],
        )
        .unwrap();
    cursor_runs(&fill, 19_999, now_ms() - 8 * 3_600_000);
    let cut = scan(home.path(), &["cursor"], Some(&first), true);
    let rest = scan(home.path(), &["cursor"], Some(&cut), true);
    let last = scan(home.path(), &["cursor"], Some(&rest), true);
    let edited = key16("aac-msg-v1:cursor:held-02-edited");
    assert!(
        [&cut, &rest, &last]
            .iter()
            .flat_map(|answer| messages(answer))
            .any(|m| m["key"] == edited.as_str()),
        "the edited row held behind a matured run is sent on a later page"
    );
}

fn bounded_scan_from(home: &Path, kind: &str, prior: Option<&Value>, cap: usize, min_date_ms: i64) -> Value {
    let mut fingerprints = serde_json::Map::new();
    if let Some(answer) = prior {
        fingerprints.insert(kind.to_string(), answer["kinds"][kind]["fingerprints"].clone());
    }
    let body = json!({
        "kinds": [kind], "minDateMs": min_date_ms, "deadlineMs": 60000, "presence": false,
        "messages": true, "fingerprints": fingerprints,
    });
    let ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(ask, home, &env, cap)).unwrap()
}

fn cap_for_messages(home: &Path, kind: &str, prior: Option<&Value>, keep: usize) -> usize {
    let full = scan(home, &[kind], prior, true);
    let hours = scan(home, &[kind], prior, false);
    let mut lo = serde_json::to_vec(&hours).unwrap().len();
    let mut hi = serde_json::to_vec(&full).unwrap().len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let reply = bounded_scan(home, kind, prior, mid);
        let got = reply["messages"].as_array().map_or(0, Vec::len);
        if got < keep {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

fn zcode_open(home: &Path) -> Connection {
    let db = home.join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
          started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
          cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
    )
    .unwrap();
    conn
}

fn zcode_insert(conn: &Connection, session: &str, started_at: i64) {
    conn.execute(
        "INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)",
        params![session, started_at],
    )
    .unwrap();
}

fn devin_open(home: &Path) -> Connection {
    let db = home.join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE IF NOT EXISTS message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
           chat_message TEXT, created_at INTEGER);
         INSERT OR IGNORE INTO sessions VALUES ('s-devin', '/home/u/proj', 'swe-2-max');",
    )
    .unwrap();
    conn
}

fn devin_insert(conn: &Connection, row_id: i64, msg_id: &str, secs: i64, input: u64) {
    let msg = json!({
        "message_id": msg_id,
        "role": "assistant",
        "metadata": {
            "created_at": util::iso_from_ms(secs * 1000),
            "generation_model": "swe-2-max",
            "request_id": format!("req-{msg_id}"),
            "metrics": {
                "input_tokens": input,
                "output_tokens": 10,
                "cache_read_tokens": 0,
                "cache_creation_tokens": 0
            }
        }
    })
    .to_string();
    conn.execute(
        "INSERT INTO message_nodes VALUES (?1, 's-devin', ?2, ?3)",
        params![row_id, msg, secs],
    )
    .unwrap();
}

#[test]
fn zcode_bounded_bytes_partial_cut_keeps_late_and_overlap_rows() {
    let home = tempfile::tempdir().unwrap();
    let conn = zcode_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3_600_000;
    let t1 = t0 + 3_600_000;
    for i in 0..10 {
        zcode_insert(&conn, &format!("s-{i:02}"), t0);
    }
    zcode_insert(&conn, "s-later", t1);
    let cap = cap_for_messages(home.path(), "zcode", None, 10);
    let page1 = bounded_scan(home.path(), "zcode", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 10, "{page1}");

    zcode_insert(&conn, "s-late-t0", t0);
    zcode_insert(&conn, "s-overlap", t0 + 10 * 60_000);
    let page2 = scan(home.path(), &["zcode"], Some(&page1), true);
    let keys2 = message_keys(&page2);
    assert!(keys2.contains(&zcode_fixture_key("s-late-t0", t0)), "{page2}");
    assert!(
        keys2.contains(&zcode_fixture_key("s-overlap", t0 + 10 * 60_000)),
        "{page2}"
    );
    assert!(keys2.contains(&zcode_fixture_key("s-later", t1)), "{page2}");
    let page3 = scan(home.path(), &["zcode"], Some(&page2), true);
    assert!(messages(&page3).is_empty(), "{page3}");
}

#[test]
fn antigravity_bounded_bytes_partial_cut_keeps_overlap_step() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let t0 = hour + 60;
    let t1 = t0 + 3600;
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(t0), Some(b"rec-1"), b"call-1"));
    agy_step(&conn, 2, agy_copy(Some(t0), Some(b"rec-2"), b"call-2"));
    agy_step(&conn, 3, agy_copy(Some(t1), Some(b"rec-later"), b"call-later"));
    let cap = cap_for_messages(home.path(), "antigravity", None, 2);
    let page1 = bounded_scan(home.path(), "antigravity", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 2, "{page1}");

    agy_step(
        &conn,
        4,
        agy_copy(Some(t0 + 600), Some(b"rec-overlap"), b"call-overlap"),
    );
    let page2 = scan(home.path(), &["antigravity"], Some(&page1), true);
    let keys2 = sent_keys(&page2);
    assert!(keys2.contains(&agy_key("11:rec-overlap")), "{page2}");
    assert!(keys2.contains(&agy_key("11:rec-later")), "{page2}");
}

#[test]
fn devin_bounded_bytes_partial_cut_keeps_overlap_reply() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3600;
    let t1 = t0 + 3600;
    devin_insert(&conn, 1, "m-1", t0, 100);
    devin_insert(&conn, 2, "m-2", t0, 110);
    devin_insert(&conn, 3, "m-later", t1, 120);
    let cap = cap_for_messages(home.path(), "devin", None, 2);
    let page1 = bounded_scan(home.path(), "devin", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 2, "{page1}");

    devin_insert(&conn, 4, "m-overlap", t0 + 600, 130);
    let page2 = scan(home.path(), &["devin"], Some(&page1), true);
    let keys2 = message_keys(&page2);
    assert!(keys2.contains(&key16("aac-msg-v1:devin:s-devin:m-overlap")), "{page2}");
    assert!(keys2.contains(&key16("aac-msg-v1:devin:s-devin:m-later")), "{page2}");
}

#[test]
fn zcode_hours_only_fallback_preserves_lookback_for_overlapping_turn() {
    let home = tempfile::tempdir().unwrap();
    let conn = zcode_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3_600_000 + 30 * 60_000;
    zcode_insert(&conn, "s-base", t0);
    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");

    zcode_insert(&conn, "s-next", t0 + 25 * 60_000);
    let fallback = bounded_scan(home.path(), "zcode", Some(&first), 1);
    assert!(fallback.get("messages").is_none(), "{fallback}");

    zcode_insert(&conn, "s-overlap", t0 - 10 * 60_000);
    let third = scan(home.path(), &["zcode"], Some(&fallback), true);
    let keys3 = message_keys(&third);
    assert!(
        keys3.contains(&zcode_fixture_key("s-overlap", t0 - 10 * 60_000)),
        "{third}"
    );
    assert!(
        keys3.contains(&zcode_fixture_key("s-next", t0 + 25 * 60_000)),
        "{third}"
    );
}

#[test]
fn antigravity_hours_only_fallback_preserves_lookback_for_overlapping_step() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let t0 = hour + 1800;
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(t0), Some(b"rec-base"), b"call-base"));
    let first = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");

    agy_step(&conn, 2, agy_copy(Some(t0 + 1500), Some(b"rec-next"), b"call-next"));
    let fallback = bounded_scan(home.path(), "antigravity", Some(&first), 1);
    assert!(fallback.get("messages").is_none(), "{fallback}");

    agy_step(
        &conn,
        3,
        agy_copy(Some(t0 - 600), Some(b"rec-overlap"), b"call-overlap"),
    );
    let third = scan(home.path(), &["antigravity"], Some(&fallback), true);
    let keys3 = sent_keys(&third);
    assert!(keys3.contains(&agy_key("11:rec-overlap")), "{third}");
    assert!(keys3.contains(&agy_key("11:rec-next")), "{third}");
}

#[test]
fn devin_hours_only_fallback_preserves_lookback_for_overlapping_reply() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3600 + 1800;
    devin_insert(&conn, 1, "m-base", t0, 100);
    let first = scan(home.path(), &["devin"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");

    devin_insert(&conn, 2, "m-next", t0 + 1500, 110);
    let fallback = bounded_scan(home.path(), "devin", Some(&first), 1);
    assert!(fallback.get("messages").is_none(), "{fallback}");

    devin_insert(&conn, 3, "m-overlap", t0 - 600, 120);
    let third = scan(home.path(), &["devin"], Some(&fallback), true);
    let keys3 = message_keys(&third);
    assert!(keys3.contains(&key16("aac-msg-v1:devin:s-devin:m-overlap")), "{third}");
    assert!(keys3.contains(&key16("aac-msg-v1:devin:s-devin:m-next")), "{third}");
}

#[test]
fn antigravity_bounded_bytes_partial_cut_keeps_delivered_key_in_ledger() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), Some(hour));
    agy_step(&conn, 1, agy_copy(Some(hour), None, b"call-2"));
    agy_step(&conn, 2, agy_copy(Some(hour + 300), Some(b"step-mid"), b"call-mid"));
    agy_step(
        &conn,
        3,
        agy_copy(Some(hour + 7200), Some(b"step-later"), b"call-later"),
    );
    let cap = cap_for_messages(home.path(), "antigravity", None, 1);
    let page1 = bounded_scan(home.path(), "antigravity", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(sent_keys(&page1), vec![agy_key("7:call-2")], "{page1}");

    agy_step(&conn, 4, agy_copy(Some(hour + 600), Some(b"step-2"), b"call-2"));
    let page2 = scan(home.path(), &["antigravity"], Some(&page1), true);
    let keys2 = sent_keys(&page2);
    assert!(!keys2.contains(&agy_key("11:step-2")), "{page2}");
    assert!(keys2.contains(&agy_key("7:call-2")), "{page2}");
    assert!(keys2.contains(&agy_key("11:step-mid")), "{page2}");
    assert!(keys2.contains(&agy_key("11:step-later")), "{page2}");
}

#[test]
fn antigravity_fresh_ledger_keeps_untimed_copy_across_later_db_step() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let dir = agy_dir(home.path());
    let conv_a = agy_conversation(&dir.join("conv-a.db"), Some(hour + 2 * 60));
    agy_step(&conv_a, 1, agy_copy(None, None, b"call-2"));
    let conv_b = agy_conversation(&dir.join("conv-b.db"), None);
    agy_step(
        &conv_b,
        1,
        agy_copy(Some(hour + 65 * 60), Some(b"other-step"), b"other-call"),
    );
    let first = scan(home.path(), &["antigravity"], None, true);
    assert!(sent_keys(&first).contains(&agy_key("7:call-2")), "{first}");

    agy_step(&conv_a, 2, agy_copy(Some(hour + 55 * 60), Some(b"step-2"), b"call-2"));
    let second = scan(home.path(), &["antigravity"], Some(&first), true);
    let keys2 = sent_keys(&second);
    assert!(!keys2.contains(&agy_key("11:step-2")), "{second}");
    assert!(keys2.contains(&agy_key("7:call-2")), "{second}");
}

#[test]
fn zcode_warm_bounded_bytes_partial_cut_converges() {
    let home = tempfile::tempdir().unwrap();
    let conn = zcode_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 2) * 3_600_000;
    zcode_insert(&conn, "s-00", t0);
    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");

    for i in 1..=12i64 {
        zcode_insert(&conn, &format!("s-{i:02}"), t0 + i * 1000);
    }
    let cap = cap_for_messages(home.path(), "zcode", Some(&first), 5);
    let mut prior = first;
    let mut seen = BTreeSet::new();
    let mut finished = false;
    for _ in 0..8 {
        let page = bounded_scan(home.path(), "zcode", Some(&prior), cap);
        seen.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            finished = true;
            break;
        }
    }
    assert!(finished);
    for i in 1..=12i64 {
        assert!(seen.contains(&zcode_fixture_key(&format!("s-{i:02}"), t0 + i * 1000)));
    }
}

#[test]
fn devin_widened_window_hours_only_fallback_sends_older_reply() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let now = now_ms();
    let t_old = (now - 10 * 3_600_000) / 1000;
    let t_new = (now - 2 * 3_600_000) / 1000;
    let narrow = now - 5 * 3_600_000;
    devin_insert(&conn, 1, "m-old", t_old, 100);
    devin_insert(&conn, 2, "m-new", t_new, 200);
    let first = scan_from(home.path(), &["devin"], None, true, narrow);
    assert_eq!(messages(&first).len(), 1, "{first}");

    let fallback = bounded_scan_from(home.path(), "devin", Some(&first), 1, 0);
    assert!(fallback.get("messages").is_none(), "{fallback}");

    let third = scan_from(home.path(), &["devin"], Some(&fallback), true, 0);
    let keys3 = message_keys(&third);
    assert!(keys3.contains(&key16("aac-msg-v1:devin:s-devin:m-old")), "{third}");
}

#[test]
fn zcode_hourly_usage_keeps_each_session_in_the_same_and_next_hour() {
    let home = zcode_home();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    Connection::open(db)
        .unwrap()
        .execute_batch(
            "INSERT INTO model_usage VALUES ('s-two', 'fixture-model', 'fixture-provider', 1794434520000, 75, 8, 0, 0);
             INSERT INTO model_usage VALUES (NULL, 'fixture-model', 'fixture-provider', 1794434520000, 90, 9, 0, 0);",
        )
        .unwrap();
    let answer = scan(home.path(), &["zcode"], None, false);
    let a = util::session_key("zcode", Some("s-one")).unwrap();
    let b = util::session_key("zcode", Some("s-two")).unwrap();
    let mut hours = answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["h"].as_str().unwrap(),
                row["s"].as_str(),
                row["i"].as_u64().unwrap(),
                row["o"].as_u64().unwrap(),
                row["cr"].as_u64().unwrap(),
                row["cw"].as_u64().unwrap(),
                row["n"].as_u64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let first = util::hour_label(1_794_430_860_000, 1_794_434_520_000).unwrap();
    let second = util::hour_label(1_794_434_520_000, 1_794_434_520_000).unwrap();
    let mut expected = vec![
        (first.as_str(), Some(a.as_str()), 200, 40, 60, 10, 2),
        (first.as_str(), Some(b.as_str()), 50, 7, 0, 0, 1),
        (second.as_str(), Some(b.as_str()), 75, 8, 0, 0, 1),
        (second.as_str(), Some(""), 90, 9, 0, 0, 1),
    ];
    hours.sort_unstable();
    expected.sort_unstable();
    assert_eq!(hours, expected);

    let quiet = scan(home.path(), &["zcode"], Some(&answer), false);
    assert_eq!(quiet["rows"].as_array().unwrap().len(), 0);
    let mut legacy = answer.clone();
    for print in legacy["kinds"]["zcode"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print.as_object_mut().unwrap().remove("sqliteMinDateMs");
    }
    let reread = scan(home.path(), &["zcode"], Some(&legacy), false);
    assert_eq!(reread["rows"], answer["rows"]);
}

fn standalone_scan(home: &Path, request: &Value, budget: Option<usize>) -> Vec<u8> {
    standalone_scan_with(
        Path::new(env!("CARGO_BIN_EXE_aac-usage-scan")),
        home,
        request,
        budget,
        false,
    )
}

fn standalone_scan_with_fixture_clock(home: &Path, request: &Value, budget: Option<usize>) -> Vec<u8> {
    standalone_scan_with(
        Path::new(env!("CARGO_BIN_EXE_aac-usage-scan")),
        home,
        request,
        budget,
        true,
    )
}

fn standalone_scan_with(
    executable: &Path,
    home: &Path,
    request: &Value,
    budget: Option<usize>,
    fixture_clock: bool,
) -> Vec<u8> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(executable);
    if let Some(budget) = budget {
        cmd.args(["--max-output-bytes", &budget.to_string()]);
    }
    cmd.env_clear();
    if fixture_clock {
        cmd.env("AAC_USAGE_FIXTURE_CLOCK", "1");
    }
    let mut child = cmd
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("CCS_HOME", home.join("ccs"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(request).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    output.stdout
}

#[test]
fn standalone_scanner_resumes_a_page_within_the_caller_byte_budget() {
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join(".omp/agent/sessions/2026-09-18T22-48-24_paged.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let turns: String = (0..24)
        .map(|i| {
            json!({"type": "message", "id": format!("turn-{i}"),
                "timestamp": "2026-09-18T22:48:24Z",
                "message": { "role": "assistant", "model": "fixture-model",
                    "usage": { "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0 } }})
            .to_string()
                + "\n"
        })
        .collect();
    fs::write(log, turns).unwrap();
    let mut request = json!({"kinds": ["omp"], "minDateMs": 1789000000000i64, "messages": false});
    let hours_only = standalone_scan(home.path(), &request, None).len();
    request["messages"] = json!(true);
    let full = standalone_scan(home.path(), &request, None);
    let all: Value = serde_json::from_slice(&full).unwrap();
    let expected: std::collections::BTreeSet<_> = messages(&all)
        .iter()
        .map(|msg| msg["key"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(expected.len(), 24);
    let budget = hours_only + (full.len() - hours_only) / 2;

    let mut delivered = std::collections::BTreeSet::new();
    for _ in 0..5 {
        let bytes = standalone_scan(home.path(), &request, Some(budget));
        assert!(bytes.len() <= budget, "{} bytes exceeded {budget}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let sent = messages(&page);
        assert!(!sent.is_empty(), "page made no progress: {page}");
        for message in sent {
            assert!(delivered.insert(message["key"].as_str().unwrap().to_owned()));
        }
        if page["messagesCut"] != true {
            break;
        }
        request["fingerprints"]["omp"] = page["kinds"]["omp"]["fingerprints"].clone();
    }
    assert_eq!(delivered, expected);
}

#[test]
fn devin_reply_finalized_behind_a_page_cursor_emits_once_across_processes() {
    devin_reply_finalized_behind_cursor("output_tokens");
}

#[test]
fn r70_devin_input_metrics_arriving_last_are_recovered() {
    devin_reply_finalized_behind_cursor("input_tokens");
}

fn devin_reply_finalized_behind_cursor(last_metric: &str) {
    let home = devin_home();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    let early_node = 1_789_771_815i64;
    let mut streaming = json!({"message_id": "streaming", "role": "assistant",
        "metadata": {"metrics": {"input_tokens": 300, "output_tokens": 90}}});
    streaming["metadata"]["metrics"]
        .as_object_mut()
        .unwrap()
        .remove(last_metric);
    tx.execute(
        "INSERT INTO message_nodes (session_id, chat_message, created_at)
         VALUES ('devin-session-1', ?1, ?2)",
        rusqlite::params![streaming.to_string(), early_node],
    )
    .unwrap();
    let cap = aac_usage::collector::MAX_MESSAGES;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
             VALUES ('devin-session-1', ?1, ?2)",
            )
            .unwrap();
        for i in 0..cap {
            let reply = json!({"message_id": format!("finished-{i}"), "role": "assistant",
                "metadata": {"metrics": {"input_tokens": 100, "output_tokens": 5}}});
            insert
                .execute(rusqlite::params![reply.to_string(), early_node + 7200 + i as i64])
                .unwrap();
        }
    }
    tx.commit().unwrap();

    let mut request = json!({"kinds": ["devin"], "minDateMs": 1789000000000i64, "messages": true});
    let first: Value =
        serde_json::from_slice(&standalone_scan_with_fixture_clock(home.path(), &request, None)).unwrap();
    assert_eq!(messages(&first).len(), cap);
    assert_eq!(first["messagesCut"], true);
    streaming["metadata"]["metrics"][last_metric] = if last_metric == "input_tokens" {
        json!(300)
    } else {
        json!(90)
    };
    connection
        .execute(
            "UPDATE message_nodes SET chat_message = ?1 WHERE created_at = ?2",
            rusqlite::params![streaming.to_string(), early_node],
        )
        .unwrap();
    drop(connection);

    request["fingerprints"]["devin"] = first["kinds"]["devin"]["fingerprints"].clone();
    let mut hours_request = request.clone();
    hours_request["messages"] = json!(false);
    let budget = standalone_scan_with_fixture_clock(home.path(), &hours_request, None).len() + 96;
    let bounded_bytes = standalone_scan_with_fixture_clock(home.path(), &request, Some(budget));
    assert!(bounded_bytes.len() <= budget);
    let bounded: Value = serde_json::from_slice(&bounded_bytes).unwrap();
    assert_eq!(bounded["messagesCut"], true);
    let bounded_messages = messages(&bounded);
    assert!(bounded_messages.len() <= 1);
    if !bounded_messages.is_empty() {
        assert_eq!(bounded["kinds"]["devin"]["messagePageOnly"], true);
    }

    let mut sent = messages(&first);
    sent.extend(bounded_messages);
    let mut previous = bounded;
    for _ in 0..2 {
        request["fingerprints"]["devin"] = previous["kinds"]["devin"]["fingerprints"].clone();
        previous = serde_json::from_slice(&standalone_scan_with_fixture_clock(home.path(), &request, None)).unwrap();
        sent.extend(messages(&previous));
    }
    let key = key16("aac-msg-v1:devin:devin-session-1:streaming");
    let recovered: Vec<_> = sent.iter().filter(|msg| msg["key"] == key).collect();
    assert_eq!(recovered.len(), 1, "the reply behind the cursor must be sent once");
    assert_eq!(recovered[0]["at"], early_node * 1000);
    assert_eq!(recovered[0]["o"], 90);
    assert!(
        sent.iter()
            .any(|msg| msg["key"] == key16(&format!("aac-msg-v1:devin:devin-session-1:finished-{}", cap - 1)))
    );
    assert!(messages(&previous).is_empty(), "unchanged final page must be quiet");
}

#[test]
fn r70_upgrade_recovers_an_old_hours_only_print_once() {
    use std::time::{Duration, UNIX_EPOCH};

    let home = tempfile::tempdir().unwrap();
    let file = home
        .path()
        .join(".omp/agent/sessions/2026-11-24T10-00-00_recovery.jsonl");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let at = util::iso_ms("2026-11-24T10:00:00Z").unwrap();
    let turn = json!({"type":"message","id":"old-turn","timestamp":"2026-11-24T10:00:00Z",
        "message":{"role":"assistant","model":"fixture-model",
            "usage":{"input":17,"output":2,"cacheRead":0,"cacheWrite":0}}});
    fs::write(&file, format!("{turn}\n")).unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_millis(at as u64)))
        .unwrap();
    let mut request = json!({"kinds":["omp"], "minDateMs":at - 60_000,
        "fingerprints":{"_store":{"settledBefore":{"omp":at + 86_400_000}}}});
    let prior_scanner = std::env::var_os("AAC_TEST_PRIOR_SCANNER")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_aac-usage-scan").into());
    let old: Value = serde_json::from_slice(&standalone_scan_with(
        &prior_scanner,
        home.path(),
        &request,
        None,
        false,
    ))
    .unwrap();
    let prints = old["kinds"]["omp"]["fingerprints"].as_object().unwrap();
    assert_eq!(prints.len(), 1);
    let print = prints.values().next().unwrap();
    assert!(print["pathKey"].is_string());
    assert!(print.get("msgThrough").is_none());
    request["messages"] = json!(true);
    request["fingerprints"]["omp"] = json!(prints);
    let recovered: Value = serde_json::from_slice(&standalone_scan(home.path(), &request, None)).unwrap();
    assert_eq!(messages(&recovered).len(), 1);
    assert_eq!(messages(&recovered)[0]["i"], 17);
    request["fingerprints"]["omp"] = recovered["kinds"]["omp"]["fingerprints"].clone();
    let quiet: Value = serde_json::from_slice(&standalone_scan(home.path(), &request, None)).unwrap();
    assert!(messages(&quiet).is_empty());

    let mut legacy = prints.clone();
    legacy.values_mut().next().unwrap()["settledCheckedSlot"] = json!(at / 600_000);
    request["fingerprints"]["omp"] = json!(legacy);
    let previously_settled: Value = serde_json::from_slice(&standalone_scan(home.path(), &request, None)).unwrap();
    assert!(messages(&previously_settled).is_empty());
    request["fingerprints"]["omp"] = previously_settled["kinds"]["omp"]["fingerprints"].clone();
    let still_settled: Value = serde_json::from_slice(&standalone_scan(home.path(), &request, None)).unwrap();
    assert!(messages(&still_settled).is_empty());

    for i in 0..130 {
        let file = file.with_file_name(format!("2026-11-24T10-00-00_recovery-{i}.jsonl"));
        fs::write(&file, format!("{turn}\n")).unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_millis(at as u64)))
            .unwrap();
    }
    request["messages"] = json!(false);
    request["fingerprints"].as_object_mut().unwrap().remove("omp");
    let prior: Value = serde_json::from_slice(&standalone_scan_with(
        &prior_scanner,
        home.path(),
        &request,
        None,
        false,
    ))
    .unwrap();
    request["messages"] = json!(true);
    request["fingerprints"]["omp"] = prior["kinds"]["omp"]["fingerprints"].clone();
    let first: Value = serde_json::from_slice(&standalone_scan(home.path(), &request, None)).unwrap();
    assert_eq!(first["kinds"]["omp"]["messageRecoveryDeferred"], true);
    assert_ne!(first["kinds"]["omp"]["partial"], true);
    assert_eq!(messages(&first).len(), 128);
    request["fingerprints"]["omp"] = first["kinds"]["omp"]["fingerprints"].clone();
    let rest: Value = serde_json::from_slice(&standalone_scan(home.path(), &request, None)).unwrap();
    assert_eq!(messages(&rest).len(), 3);
    assert_ne!(rest["kinds"]["omp"]["messageRecoveryDeferred"], true);
}

#[test]
fn r70_devin_bounds_pending_keys_and_expires_them_when_the_database_is_unchanged() {
    let home = devin_home();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    let at = 1_789_771_815i64;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
             VALUES ('devin-session-1', ?1, ?2)",
            )
            .unwrap();
        for i in 0..4_200 {
            let reply = json!({"message_id":format!("pending-{i}"), "role":"assistant"});
            insert.execute(rusqlite::params![reply.to_string(), at]).unwrap();
        }
    }
    tx.commit().unwrap();
    drop(connection);

    let mut request = json!({"kinds":["devin"], "minDateMs":at * 1000, "messages":true});
    let read = |ask: &Value| serde_json::from_slice::<Value>(&standalone_scan(home.path(), ask, None)).unwrap();
    let first = read(&request);
    let print = |answer: &Value| {
        answer["kinds"]["devin"]["fingerprints"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .clone()
    };
    let pending = print(&first)["devinPendingMessages"].clone();
    let count = pending
        .as_array()
        .map(Vec::len)
        .or_else(|| pending["keys"].as_object().map(serde_json::Map::len))
        .unwrap();
    assert!((1..=4096).contains(&count), "persisted {count} unfinished replies");
    assert_eq!(first["kinds"]["devin"]["partial"], true);
    request["fingerprints"]["devin"] = first["kinds"]["devin"]["fingerprints"].clone();
    let quiet = read(&request);
    assert_eq!(quiet["kinds"]["devin"]["partial"], true);
    assert!(messages(&quiet).is_empty());
    request["fingerprints"]["devin"] = quiet["kinds"]["devin"]["fingerprints"].clone();
    let mut expiry_request = request.clone();
    expiry_request["minDateMs"] = json!(at * 1000 + 1);
    let expired = read(&expiry_request);
    assert!(print(&expired).get("devinPendingMessages").is_none());
    assert_ne!(expired["kinds"]["devin"]["partial"], true);

    let connection = Connection::open(&db).unwrap();
    connection
        .execute("DELETE FROM message_nodes WHERE created_at = ?1", [at])
        .unwrap();
    drop(connection);
    let deleted = read(&request);
    assert!(
        print(&deleted)["devinPendingMessages"]["keys"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    assert_eq!(deleted["kinds"]["devin"]["partial"], true);
}

#[test]
fn r71_metadata_dated_devin_reply_after_a_saved_cursor_is_sent() {
    let home = devin_home();
    let kinds = ["devin"];
    let first = scan(home.path(), &kinds, None, true);
    let late = json!({"message_id":"metadata-only","role":"assistant",
        "metadata":{"created_at":"2026-09-19T00:00:00.867Z","metrics":{"input_tokens":777,"output_tokens":8}}});
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let connection = Connection::open(&db).unwrap();
    connection
        .execute(
            "INSERT INTO message_nodes (session_id, chat_message, created_at)
        VALUES ('devin-session-1', ?1, NULL)",
            [late.to_string()],
        )
        .unwrap();
    drop(connection);
    let second = scan(home.path(), &kinds, Some(&first), true);
    let sent = messages(&second);
    let late_key = key16("aac-msg-v1:devin:devin-session-1:metadata-only");
    let late_count = sent.iter().filter(|m| m["key"] == late_key).count();
    assert_eq!(late_count, 1);
    assert!(messages(&scan(home.path(), &kinds, Some(&second), true)).is_empty());
    let mut legacy = first;
    let print = legacy["kinds"]["devin"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    print.as_object_mut().unwrap().remove("devinClockMs");
    print["msgThrough"] = json!(1789771814u64);
    let migrated = scan(home.path(), &kinds, Some(&legacy), true);
    assert_eq!(messages(&migrated).iter().filter(|m| m["key"] == late_key).count(), 1);
    assert!(messages(&scan(home.path(), &kinds, Some(&migrated), true)).is_empty());
}

#[test]
fn r71_missing_logs_do_not_use_recovery_slots() {
    use std::time::{Duration, UNIX_EPOCH};

    let home = tempfile::tempdir().unwrap();
    let aside = tempfile::tempdir().unwrap();
    let dir = home.path().join(".omp/agent/sessions");
    fs::create_dir_all(&dir).unwrap();
    let at = util::iso_ms("2026-11-24T10:00:00Z").unwrap();
    let turn = json!({"type":"message","id":"old-turn","timestamp":"2026-11-24T10:00:00Z",
        "message":{"role":"assistant","model":"fixture-model",
            "usage":{"input":17,"output":2,"cacheRead":0,"cacheWrite":0}}});
    let mut paths = std::collections::HashMap::new();
    for i in 0..132 {
        let path = dir.join(format!("2026-11-24T10-00-00_present-{i}.jsonl"));
        fs::write(&path, format!("{turn}\n")).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_millis(at as u64)))
            .unwrap();
        paths.insert(util::filekey("omp", &util::realpath(&path)), path);
    }
    let mut request = json!({"kinds":["omp"], "minDateMs":at - 60_000,
        "fingerprints":{"_store":{"settledBefore":{"omp":at + 86_400_000}}}});
    let read = |request: &Value| serde_json::from_slice::<Value>(&standalone_scan(home.path(), request, None)).unwrap();
    let prior = read(&request);
    request["fingerprints"]["omp"] = prior["kinds"]["omp"]["fingerprints"].clone();
    request["messages"] = json!(true);
    let selected = messages(&read(&request));
    assert_eq!(selected.len(), 128);
    for message in selected {
        let path = &paths[message["f"].as_str().unwrap()];
        fs::rename(path, aside.path().join(path.file_name().unwrap())).unwrap();
    }
    let remaining = read(&request);
    assert_eq!(messages(&remaining).len(), 4);
    assert_eq!(remaining["kinds"]["omp"]["fingerprints"].as_object().unwrap().len(), 4);
    assert_ne!(remaining["kinds"]["omp"]["partial"], true);
}

#[test]
fn r71_completed_devin_reply_omitted_by_pending_limit_is_revisited() {
    let home = devin_home();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    let early = 1_789_763_000i64;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
            VALUES ('devin-session-1', ?1, ?2)",
            )
            .unwrap();
        for i in 0..4_200 {
            let reply = json!({"message_id":format!("p-{i}"),"role":"assistant"});
            insert.execute(rusqlite::params![reply.to_string(), early]).unwrap();
        }
    }
    tx.commit().unwrap();
    let first = scan(home.path(), &["devin"], None, true);
    assert_eq!(first["kinds"]["devin"]["partial"], true);
    let pending = &first["kinds"]["devin"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()["devinPendingMessages"]["keys"];
    let (i, key) = (0..4_200)
        .map(|i| (i, key16(&format!("aac-msg-v1:devin:devin-session-1:p-{i}"))))
        .find(|(_, key)| pending.get(key.as_str()).is_none())
        .unwrap();
    let finalized = json!({"message_id":format!("p-{i}"),"role":"assistant",
        "metadata":{"metrics":{"input_tokens":919,"output_tokens":17}}});
    connection
        .execute(
            "UPDATE message_nodes SET chat_message = ?1 WHERE row_id = ?2",
            rusqlite::params![finalized.to_string(), i + 2],
        )
        .unwrap();
    drop(connection);
    let hours = scan(home.path(), &["devin"], Some(&first), false);
    assert!(messages(&hours).is_empty());
    let second = scan(home.path(), &["devin"], Some(&hours), true);
    assert_eq!(messages(&second).iter().filter(|m| m["key"] == key).count(), 1);
    assert!(messages(&scan(home.path(), &["devin"], Some(&second), true)).is_empty());
}

fn bump_mtime(path: &Path) {
    use std::time::{Duration, SystemTime};
    let current = fs::metadata(path).unwrap().modified().unwrap();
    let target = current.max(SystemTime::now()) + Duration::from_millis(200);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(target)
        .unwrap();
}

#[test]
fn r71_late_dated_devin_replies_after_saved_cursor_are_emitted_once() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    let t = 1_789_771_814i64;
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE;
             CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);
             INSERT INTO sessions VALUES ('s-late', '/home/u/proj', 'swe-2-max');",
        )
        .unwrap();
    let anchor = json!({"message_id":"anchor","role":"assistant",
        "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (1, 's-late', ?1, ?2)",
            rusqlite::params![anchor.to_string(), t],
        )
        .unwrap();
    drop(connection);
    let cutoff = (t - 86_400) * 1000;
    let first = scan_from(home.path(), &["devin"], None, true, cutoff);
    assert_eq!(messages(&first).len(), 1);
    let connection = Connection::open(&db).unwrap();
    let forward_meta = json!({"message_id":"metadata-forward","role":"assistant",
        "metadata":{"created_at":util::iso_from_ms((t + 3600) * 1000),
        "metrics":{"input_tokens":11,"output_tokens":1}}});
    let delayed_node = json!({"message_id":"delayed-node","role":"assistant",
        "metadata":{"created_at":util::iso_from_ms((t - 3600) * 1000),
        "metrics":{"input_tokens":23,"output_tokens":1}}});
    let delayed_null = json!({"message_id":"delayed-null","role":"assistant",
        "metadata":{"created_at":util::iso_from_ms((t - 3600) * 1000),
        "metrics":{"input_tokens":37,"output_tokens":1}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (2, 's-late', ?1, NULL)",
            [forward_meta.to_string()],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (3, 's-late', ?1, ?2)",
            rusqlite::params![delayed_node.to_string(), t + 3600],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (4, 's-late', ?1, NULL)",
            [delayed_null.to_string()],
        )
        .unwrap();
    drop(connection);
    bump_mtime(&db);
    let follow = scan_from(home.path(), &["devin"], Some(&first), true, cutoff);
    let sent = messages(&follow);
    for (name, expected_at) in [
        ("metadata-forward", (t + 3600) * 1000),
        ("delayed-node", (t - 3600) * 1000),
        ("delayed-null", (t - 3600) * 1000),
    ] {
        let want = key16(&format!("aac-msg-v1:devin:s-late:{name}"));
        let hits: Vec<_> = sent.iter().filter(|m| m["key"] == want).collect();
        assert_eq!(hits.len(), 1, "{name} missing from {sent:?}");
        assert_eq!(hits[0]["at"], expected_at);
    }
    let quiet = scan_from(home.path(), &["devin"], Some(&follow), true, cutoff);
    assert!(messages(&quiet).is_empty());
    let connection = Connection::open(&db).unwrap();
    let delayed_null_2 = json!({"message_id":"delayed-null-2","role":"assistant",
        "metadata":{"created_at":util::iso_from_ms((t - 7200) * 1000),
        "metrics":{"input_tokens":41,"output_tokens":1}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (5, 's-late', ?1, NULL)",
            [delayed_null_2.to_string()],
        )
        .unwrap();
    drop(connection);
    bump_mtime(&db);
    let follow2 = scan_from(home.path(), &["devin"], Some(&quiet), true, cutoff);
    let want2 = key16("aac-msg-v1:devin:s-late:delayed-null-2");
    assert_eq!(messages(&follow2).iter().filter(|m| m["key"] == want2).count(), 1);
    let quiet2 = scan_from(home.path(), &["devin"], Some(&follow2), true, cutoff);
    assert!(messages(&quiet2).is_empty());
}

#[test]
fn r71_continuous_devin_writes_advance_new_replies_and_overflow_replay() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut connection = Connection::open(&db).unwrap();
    let early = 1_789_740_000i64;
    let tx = connection.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);
         INSERT INTO sessions VALUES ('s-move', '/home/u/proj', 'fixture');",
    )
    .unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO message_nodes VALUES (?1, 's-move', ?2, ?3)")
            .unwrap();
        for i in 0..4_199i64 {
            let reply = json!({"message_id":format!("still-pending-{i}"),"role":"assistant"});
            insert
                .execute(rusqlite::params![i + 1, reply.to_string(), early])
                .unwrap();
        }
        let late_pending = json!({"message_id":"still-pending-4199","role":"assistant"});
        insert
            .execute(rusqlite::params![4_200i64, late_pending.to_string(), early + 20_002])
            .unwrap();
        for i in 0..20_001i64 {
            let reply = json!({"message_id":format!("complete-{i}"),"role":"assistant",
                "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
            insert
                .execute(rusqlite::params![10_000 + i, reply.to_string(), early + 1 + i])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    drop(connection);
    let cap = 16 * 1024 * 1024;
    let mut request = json!({"kinds":["devin"],"minDateMs":(early - 3600) * 1000,"messages":true,"cwd":false});
    let page0_bytes = standalone_scan_with_fixture_clock(home.path(), &request, Some(cap));
    assert!(page0_bytes.len() <= cap);
    let page0: Value = serde_json::from_slice(&page0_bytes).unwrap();
    assert_eq!(messages(&page0).len(), 20_000);
    assert_eq!(page0["messagesCut"], true);
    request["fingerprints"]["devin"] = page0["kinds"]["devin"]["fingerprints"].clone();

    let mut seen: std::collections::HashSet<String> = messages(&page0)
        .into_iter()
        .map(|m| m["key"].as_str().unwrap().to_owned())
        .collect();
    let target_20000 = key16("aac-msg-v1:devin:s-move:complete-20000");
    let target_omitted = key16("aac-msg-v1:devin:s-move:still-pending-4199");
    assert!(!seen.contains(&target_20000));

    for iteration in 1..=3i64 {
        let connection = Connection::open(&db).unwrap();
        if iteration == 1 {
            let finalized = json!({"message_id":"still-pending-4199","role":"assistant",
                "metadata":{"metrics":{"input_tokens":77,"output_tokens":3}}});
            connection
                .execute(
                    "UPDATE message_nodes SET chat_message = ?1 WHERE row_id = 4200",
                    [finalized.to_string()],
                )
                .unwrap();
        }
        let appended = json!({"message_id":format!("new-{iteration}"),"role":"assistant",
            "metadata":{"metrics":{"input_tokens":5,"output_tokens":1}}});
        connection
            .execute(
                "INSERT INTO message_nodes VALUES (?1, 's-move', ?2, ?3)",
                rusqlite::params![40_000 + iteration, appended.to_string(), early + 22_000 + iteration],
            )
            .unwrap();
        drop(connection);
        bump_mtime(&db);
        let bytes = standalone_scan_with_fixture_clock(home.path(), &request, Some(cap));
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let batch: std::collections::HashSet<String> = messages(&page)
            .into_iter()
            .map(|m| m["key"].as_str().unwrap().to_owned())
            .collect();
        let new_key = key16(&format!("aac-msg-v1:devin:s-move:new-{iteration}"));
        assert!(
            batch.contains(&new_key),
            "iteration {iteration} stranded new-{iteration}"
        );
        if iteration == 1 {
            assert!(batch.contains(&target_20000), "iteration 1 stranded complete-20000");
        }
        seen.extend(batch);
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
    }
    let mut quiet = false;
    for _ in 0..8 {
        let bytes = standalone_scan_with_fixture_clock(home.path(), &request, Some(cap));
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let batch = messages(&page);
        for m in &batch {
            seen.insert(m["key"].as_str().unwrap().to_owned());
        }
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
        if batch.is_empty() && page["messagesCut"] != true {
            quiet = true;
            break;
        }
    }
    assert!(
        seen.contains(&target_omitted),
        "omitted finalized reply was not recovered"
    );
    assert!(quiet, "unchanged follow-up never went quiet");
}

#[test]
fn r71_last_message_only_page_delivers_aggregate_without_replaying_messages() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let timestamp = 1_789_771_815i64;
    let model = format!("fixture-model-{}", "x".repeat(120));
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
    )
    .unwrap();
    tx.execute("INSERT INTO sessions VALUES ('s-near', '/home/u/proj', ?1)", [&model])
        .unwrap();
    for i in 0..3i64 {
        let reply = json!({"message_id":format!("near-{i}"),"role":"assistant",
            "metadata":{"metrics":{"input_tokens":9,"output_tokens":1}}});
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, 's-near', ?2, ?3)",
            rusqlite::params![91_293_841 + i, reply.to_string(), timestamp],
        )
        .unwrap();
    }
    for i in 0..80i64 {
        let session = format!("bulk-{i}");
        tx.execute(
            "INSERT INTO sessions VALUES (?1, '/home/u/proj', ?2)",
            rusqlite::params![&session, &model],
        )
        .unwrap();
        let reply = json!({"message_id":"aggregate","role":"assistant",
            "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![i + 1, &session, reply.to_string(), timestamp - 4000],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    drop(connection);

    let cutoff = (timestamp - 86_400) * 1000;
    let hours_req = json!({"kinds":["devin"],"minDateMs":cutoff,"messages":false,"cwd":false});
    let hours_bytes = standalone_scan(home.path(), &hours_req, None);
    let hours: Value = serde_json::from_slice(&hours_bytes).unwrap();
    let cap = hours_bytes.len() + 120;
    let mut prior_prints = hours["kinds"]["devin"]["fingerprints"].clone();
    let prior_print = prior_prints
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap()
        .as_object_mut()
        .unwrap();
    prior_print.remove("msgHead");
    prior_print.insert("msgThrough".into(), json!(timestamp * 1000));
    prior_print.insert("devinClockMs".into(), json!(true));

    let mut request = json!({
        "kinds":["devin"],"minDateMs":cutoff,"messages":true,"cwd":false,
        "fingerprints":{"devin":prior_prints}
    });
    let mut delivered = std::collections::HashSet::new();
    let mut pages = 0usize;
    let mut final_page = Value::Null;
    for _ in 0..7 {
        let bytes = standalone_scan(home.path(), &request, Some(cap));
        assert!(bytes.len() <= cap, "{} exceeded {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let sent = messages(&page);
        for m in &sent {
            let key = m["key"].as_str().unwrap().to_owned();
            assert!(delivered.insert(key), "replayed message on page {pages}");
        }
        pages += 1;
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
        if page["messagesCut"] != true {
            final_page = page;
            break;
        }
    }
    assert_eq!(delivered.len(), 3);
    assert_eq!(pages, 4, "expected 3 message-only pages then 1 aggregate page");
    assert_ne!(final_page["kinds"]["devin"]["messagePageOnly"], true);
    assert_eq!(final_page["rows"], hours["rows"]);
    assert_eq!(final_page["srows"].as_array().unwrap().len(), 81);
    let quiet_bytes = standalone_scan(home.path(), &request, Some(cap));
    assert!(quiet_bytes.len() <= cap);
    let quiet: Value = serde_json::from_slice(&quiet_bytes).unwrap();
    assert!(messages(&quiet).is_empty());
    assert!(quiet["rows"].as_array().unwrap().is_empty());
    assert!(quiet["srows"].as_array().unwrap().is_empty());
}

#[test]
fn r71_bounded_hours_pages_an_oversized_aggregate_within_the_cap() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let timestamp = 1_789_771_815i64;
    let model = format!("fixture-model-{}", "x".repeat(120));
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
    )
    .unwrap();
    tx.execute("INSERT INTO sessions VALUES ('s-big', '/home/u/proj', ?1)", [&model])
        .unwrap();
    for i in 0..2i64 {
        let reply = json!({"message_id":format!("big-{i}"),"role":"assistant",
            "metadata":{"metrics":{"input_tokens":9,"output_tokens":1}}});
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, 's-big', ?2, ?3)",
            rusqlite::params![50_000 + i, reply.to_string(), timestamp],
        )
        .unwrap();
    }
    for i in 0..400i64 {
        let session = format!("bulk-{i}");
        tx.execute(
            "INSERT INTO sessions VALUES (?1, '/home/u/proj', ?2)",
            rusqlite::params![&session, &model],
        )
        .unwrap();
        let reply = json!({"message_id":"aggregate","role":"assistant",
            "metadata":{"metrics":{"input_tokens":3,"output_tokens":1}}});
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![i + 1, &session, reply.to_string(), timestamp - 4000],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    drop(connection);

    let cutoff = (timestamp - 86_400) * 1000;
    let uncapped_req = json!({"kinds":["devin"],"minDateMs":cutoff,"messages":false,"cwd":false});
    let uncapped_bytes = standalone_scan(home.path(), &uncapped_req, None);
    let uncapped: Value = serde_json::from_slice(&uncapped_bytes).unwrap();
    let cap = uncapped_bytes.len() / 2;

    let mut request = uncapped_req;
    let mut seen_sessions = std::collections::HashSet::new();
    let mut row_input = 0u64;
    let mut pages = 0usize;
    let mut finished = false;
    for _ in 0..8 {
        let bytes = standalone_scan(home.path(), &request, Some(cap));
        assert!(bytes.len() <= cap, "hours page {pages} was {} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for row in page["rows"].as_array().unwrap() {
            row_input += row["i"].as_u64().unwrap();
        }
        for srow in page["srows"].as_array().unwrap() {
            let sid = srow["s"].as_str().unwrap().to_owned();
            assert!(seen_sessions.insert(sid), "duplicate session across aggregate pages");
        }
        pages += 1;
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
        if page["kinds"]["devin"]["partial"] != true {
            finished = true;
            break;
        }
    }
    assert!(finished, "aggregate paging did not complete");
    assert!(pages >= 2, "expected multiple aggregate pages");
    let expected_input: u64 = uncapped["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["i"].as_u64().unwrap())
        .sum();
    assert_eq!(row_input, expected_input);
    assert_eq!(seen_sessions.len(), 401);

    let quiet_bytes = standalone_scan(home.path(), &request, Some(cap));
    assert!(quiet_bytes.len() <= cap);
    let quiet: Value = serde_json::from_slice(&quiet_bytes).unwrap();
    assert!(quiet["rows"].as_array().unwrap().is_empty());
    assert!(quiet["srows"].as_array().unwrap().is_empty());

    let mut prior_prints = uncapped["kinds"]["devin"]["fingerprints"].clone();
    let prior_print = prior_prints
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap()
        .as_object_mut()
        .unwrap();
    prior_print.remove("msgHead");
    prior_print.insert("msgThrough".into(), json!(timestamp * 1000));
    prior_print.insert("devinClockMs".into(), json!(true));
    let mut msg_request = json!({
        "kinds":["devin"],"minDateMs":cutoff,"messages":true,"cwd":false,
        "fingerprints":{"devin":prior_prints}
    });
    let mut delivered = std::collections::HashSet::new();
    let mut msg_sessions = std::collections::HashSet::new();
    let mut msg_done = false;
    for step in 0..10 {
        let bytes = standalone_scan(home.path(), &msg_request, Some(cap));
        assert!(
            bytes.len() <= cap,
            "messages+hours page {step} was {} > {cap}",
            bytes.len()
        );
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for m in messages(&page) {
            delivered.insert(m["key"].as_str().unwrap().to_owned());
        }
        for srow in page["srows"].as_array().unwrap() {
            msg_sessions.insert(srow["s"].as_str().unwrap().to_owned());
        }
        msg_request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
        if page["messagesCut"] != true && page["kinds"]["devin"]["partial"] != true {
            msg_done = true;
            break;
        }
    }
    assert!(msg_done, "combined messages and aggregate paging did not finish");
    assert_eq!(delivered.len(), 2);
    assert_eq!(msg_sessions.len(), 401);
}

#[test]
fn r71_devin_continuation_uses_opaque_tie_breaker_without_raw_row_ids() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let second = 1_789_771_815i64;
    let private_session = "synthetic-private-session-8aacd3";
    let private_path = "/synthetic-private-parent-8aacd3/synthetic-project-8aacd3";
    let model = format!("fixture-model-{}", "x".repeat(120));
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
    )
    .unwrap();
    tx.execute(
        "INSERT INTO sessions VALUES (?1, ?2, ?3)",
        rusqlite::params![private_session, private_path, &model],
    )
    .unwrap();
    for i in 0..4i64 {
        let reply = json!({
            "message_id": format!("synthetic-raw-reply-{i}"),
            "role": "assistant",
            "content": "synthetic-reply-body-8aacd3",
            "tool_calls": [{"arguments": "synthetic-prompt-8aacd3"}],
            "metadata": {"request_id": "synthetic-raw-reply-request", "metrics": {"input_tokens": 9, "output_tokens": 1}}
        });
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![71_293_841 + i, private_session, reply.to_string(), second],
        )
        .unwrap();
    }
    for i in 0..60i64 {
        let session = format!("small-{i}");
        tx.execute(
            "INSERT INTO sessions VALUES (?1, ?2, ?3)",
            rusqlite::params![&session, private_path, &model],
        )
        .unwrap();
        let reply = json!({"message_id":"aggregate","role":"assistant",
            "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![i + 1, &session, reply.to_string(), second - 4000],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    drop(connection);

    let cutoff = (second - 86_400) * 1000;
    let hours_req = json!({"kinds":["devin"],"minDateMs":cutoff,"messages":false,"cwd":false});
    let hours_bytes = standalone_scan(home.path(), &hours_req, None);
    let hours: Value = serde_json::from_slice(&hours_bytes).unwrap();
    let cap = hours_bytes.len() + 120;
    let mut prior_prints = hours["kinds"]["devin"]["fingerprints"].clone();
    let prior_print = prior_prints
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap()
        .as_object_mut()
        .unwrap();
    prior_print.remove("msgHead");
    prior_print.insert("msgThrough".into(), json!(second * 1000));
    prior_print.insert("devinClockMs".into(), json!(true));

    let forbidden = [
        "71293841",
        "71293842",
        "71293843",
        "71293844",
        "devinNextRow",
        "synthetic-raw-reply-",
        private_session,
        private_path,
        "synthetic-prompt-8aacd3",
        "synthetic-reply-body-8aacd3",
    ];
    let mut request = json!({
        "kinds":["devin"],"minDateMs":cutoff,"messages":true,"cwd":false,
        "fingerprints":{"devin":prior_prints}
    });
    let mut delivered = std::collections::HashSet::new();
    let mut saw_opaque_tie = false;
    for _ in 0..6 {
        let bytes = standalone_scan(home.path(), &request, Some(cap));
        assert!(bytes.len() <= cap);
        let text = std::str::from_utf8(&bytes).unwrap();
        for needle in forbidden {
            assert!(!text.contains(needle), "wire output leaked {needle}");
        }
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let fp = page["kinds"]["devin"]["fingerprints"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap();
        if fp.get("msgHead").is_none() && page["messagesCut"] == true {
            let tie = fp["devinCutReplay"]["forwardKey"]
                .as_str()
                .or_else(|| fp["devinNextKey"].as_str())
                .expect("opaque continuation tie key");
            assert_eq!(tie.len(), 16);
            assert!(tie.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            saw_opaque_tie = true;
        }
        for m in messages(&page) {
            assert!(delivered.insert(m["key"].as_str().unwrap().to_owned()));
        }
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
        if page["messagesCut"] != true {
            break;
        }
    }
    assert!(saw_opaque_tie);
    assert_eq!(delivered.len(), 4);
}

#[test]
fn zcode_bounded_bytes_partial_cut_keeps_30m_lookback_before_cut() {
    let home = tempfile::tempdir().unwrap();
    let conn = zcode_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3_600_000 + 30 * 60_000;
    let t_cut = t0 + 10 * 60_000;
    let t_later = t0 + 90 * 60_000;
    zcode_insert(&conn, "s-1", t0);
    zcode_insert(&conn, "s-2", t_cut);
    zcode_insert(&conn, "s-later", t_later);
    let cap = cap_for_messages(home.path(), "zcode", None, 2);
    let page1 = bounded_scan(home.path(), "zcode", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 2, "{page1}");

    let t_before = t0 - 10 * 60_000;
    zcode_insert(&conn, "s-before-cut", t_before);
    let page2 = scan(home.path(), &["zcode"], Some(&page1), true);
    let keys2 = message_keys(&page2);
    assert!(keys2.contains(&zcode_fixture_key("s-before-cut", t_before)), "{page2}");
    assert!(keys2.contains(&zcode_fixture_key("s-later", t_later)), "{page2}");
    let page3 = scan(home.path(), &["zcode"], Some(&page2), true);
    assert!(messages(&page3).is_empty(), "{page3}");
}

#[test]
fn antigravity_bounded_bytes_partial_cut_keeps_30m_lookback_before_cut() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let t0 = hour + 1800;
    let t_cut = t0 + 600;
    let t_later = t0 + 5400;
    let conn = agy_conversation(&agy_dir(home.path()).join("conv.db"), None);
    agy_step(&conn, 1, agy_copy(Some(t0), Some(b"rec-1"), b"call-1"));
    agy_step(&conn, 2, agy_copy(Some(t_cut), Some(b"rec-2"), b"call-2"));
    agy_step(&conn, 3, agy_copy(Some(t_later), Some(b"rec-later"), b"call-later"));
    let cap = cap_for_messages(home.path(), "antigravity", None, 2);
    let page1 = bounded_scan(home.path(), "antigravity", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 2, "{page1}");

    agy_step(
        &conn,
        4,
        agy_copy(Some(t0 - 600), Some(b"rec-before-cut"), b"call-before-cut"),
    );
    let page2 = scan(home.path(), &["antigravity"], Some(&page1), true);
    let keys2 = sent_keys(&page2);
    assert!(keys2.contains(&agy_key("11:rec-before-cut")), "{page2}");
    assert!(keys2.contains(&agy_key("11:rec-later")), "{page2}");
    let page3 = scan(home.path(), &["antigravity"], Some(&page2), true);
    assert!(messages(&page3).is_empty(), "{page3}");
}

#[test]
fn devin_bounded_bytes_partial_cut_keeps_30m_lookback_before_cut() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3600 + 1800;
    let t_cut = t0 + 600;
    let t_later = t0 + 5400;
    devin_insert(&conn, 1, "m-1", t0, 100);
    devin_insert(&conn, 2, "m-2", t_cut, 110);
    devin_insert(&conn, 3, "m-later", t_later, 120);
    let cap = cap_for_messages(home.path(), "devin", None, 2);
    let page1 = bounded_scan(home.path(), "devin", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 2, "{page1}");

    devin_insert(&conn, 4, "m-before-cut", t0 - 600, 130);
    let page2 = scan(home.path(), &["devin"], Some(&page1), true);
    let keys2 = message_keys(&page2);
    assert!(
        keys2.contains(&key16("aac-msg-v1:devin:s-devin:m-before-cut")),
        "{page2}"
    );
    assert!(keys2.contains(&key16("aac-msg-v1:devin:s-devin:m-later")), "{page2}");
    let page3 = scan(home.path(), &["devin"], Some(&page2), true);
    assert!(messages(&page3).is_empty(), "{page3}");
}

#[test]
fn devin_byte_cut_during_the_first_upgrade_replay_sends_the_rest_of_it() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 10) * 3600;
    let ids = ["m-1", "m-2", "m-3", "m-4", "m-5"];
    for (row, id) in ids.iter().enumerate() {
        devin_insert(&conn, row as i64 + 1, id, t0 + row as i64 * 3600, 100 + row as u64);
    }
    let current = scan(home.path(), &["devin"], None, true);
    assert_eq!(messages(&current).len(), ids.len(), "{current}");
    let mut release_70 = current;
    for print in release_70["kinds"]["devin"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print.as_object_mut().unwrap().remove("devinClockMs");
        print["msgThrough"] = json!(t0 + 4 * 3600);
    }
    let cap = cap_for_messages(home.path(), "devin", Some(&release_70), 2);
    let first = bounded_scan(home.path(), "devin", Some(&release_70), cap);
    assert_eq!(first["messagesCut"], true, "{first}");
    assert_eq!(messages(&first).len(), 2, "{first}");
    let mut sent = message_keys(&first);
    let mut prior = first;
    for _ in 0..8 {
        let page = bounded_scan(home.path(), "devin", Some(&prior), cap);
        sent.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            break;
        }
    }
    assert_ne!(prior["messagesCut"], true, "{prior}");
    let expected: BTreeSet<String> = ids
        .iter()
        .map(|id| key16(&format!("aac-msg-v1:devin:s-devin:{id}")))
        .collect();
    assert_eq!(sent, expected);
    assert!(messages(&scan(home.path(), &["devin"], Some(&prior), true)).is_empty());
}

#[test]
fn devin_byte_cut_legacy_replay_finishes_across_timestamp_ties() {
    devin_byte_cut_replay_delivers_each_reply(true);
}

#[test]
fn devin_byte_cut_widened_replay_finishes_across_timestamp_ties() {
    devin_byte_cut_replay_delivers_each_reply(false);
}

fn devin_byte_cut_replay_delivers_each_reply(legacy: bool) {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let start = (now_ms() / 3_600_000 - 3) * 3600 + 1800;
    let offsets = [0, 60, 120, 120, 120, 120, 120, 1900, 2000, 2100, 2200, 2300];
    let mut expected = BTreeSet::new();
    for (i, offset) in offsets.into_iter().enumerate() {
        let id = format!("m-{i:02}");
        devin_insert(&conn, i as i64 + 1, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let mut prior = if legacy {
        let mut prior = scan(home.path(), &["devin"], None, true);
        let prints = prior["kinds"]["devin"]["fingerprints"].as_object_mut().unwrap();
        for print in prints.values_mut() {
            print.as_object_mut().unwrap().remove("devinClockMs");
            print["msgThrough"] = json!(start + 2300);
        }
        prior
    } else {
        scan_from(home.path(), &["devin"], None, true, (start + 2100) * 1000)
    };
    let cap = cap_for_messages(home.path(), "devin", Some(&prior), 2) + 24;
    let mut sent = BTreeSet::new();
    let mut delivered = 0;
    for _ in 0..offsets.len() {
        let page = bounded_scan(home.path(), "devin", Some(&prior), cap);
        let count = messages(&page).len();
        assert!((1..=2).contains(&count), "expected one or two replies, got {count}");
        if page["messagesCut"] == true {
            assert_eq!(count, 2, "the byte limit should fit two replies");
        }
        delivered += count;
        sent.extend(message_keys(&page));
        prior = page;
        if prior["messagesCut"] != true {
            break;
        }
    }
    assert_ne!(prior["messagesCut"], true, "replay did not finish within 12 pages");
    assert!(
        sent == expected,
        "only {} of {} replies arrived",
        sent.len(),
        expected.len()
    );
    assert_eq!(delivered, expected.len(), "the replay resent a reply");
    assert!(messages(&scan(home.path(), &["devin"], Some(&prior), true)).is_empty());
}

#[test]
fn devin_byte_cut_preserves_replies_written_between_overlap_pages() {
    devin_cut_overlap_delivers_late_replies(false);
}

#[test]
fn devin_byte_cut_preserves_overlap_after_an_intervening_usage_read() {
    devin_cut_overlap_delivers_late_replies(true);
}

fn devin_cut_overlap_delivers_late_replies(usage_only_read: bool) {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let start = (now_ms() / 3_600_000 - 6) * 3600 + 1800;
    let mut expected = BTreeSet::new();
    for (i, offset) in [0, 600, 7200, 10800].into_iter().enumerate() {
        let id = format!("m-{i}");
        devin_insert(&conn, i as i64 + 1, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let cap = cap_for_messages(home.path(), "devin", None, 2) + 24;
    let mut prior = bounded_scan(home.path(), "devin", None, cap);
    assert_eq!(prior["messagesCut"], true);
    assert_eq!(messages(&prior).len(), 2);
    let mut sent = message_keys(&prior);

    for (i, offset) in [-1000, -800, -600, -400, -200].into_iter().enumerate() {
        let id = format!("late-{i}");
        devin_insert(&conn, i as i64 + 5, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    bump_mtime(&home.path().join(".local/share/devin/cli/sessions.db"));
    if usage_only_read {
        prior = scan(home.path(), &["devin"], Some(&prior), false);
    }
    for i in 0..expected.len() {
        prior = bounded_scan(home.path(), "devin", Some(&prior), cap);
        sent.extend(message_keys(&prior));
        if i == 0 {
            assert_eq!(prior["messagesCut"], true, "the overlap should span more than one page");
        }
        if prior["messagesCut"] != true {
            break;
        }
    }
    assert_ne!(prior["messagesCut"], true, "the overlap replay did not finish");
    assert!(
        sent == expected,
        "only {} of {} replies arrived",
        sent.len(),
        expected.len()
    );
    assert!(messages(&scan(home.path(), &["devin"], Some(&prior), true)).is_empty());
}

#[test]
fn devin_byte_cut_checkpoint_resumes_in_the_prior_scanner() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let start = (now_ms() / 3_600_000 - 3) * 3600 + 1800;
    let mut expected = BTreeSet::new();
    for (i, offset) in [0, 60, 120, 120, 180].into_iter().enumerate() {
        let id = format!("m-{i}");
        devin_insert(&conn, i as i64 + 1, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let cap = cap_for_messages(home.path(), "devin", None, 2) + 24;
    let page = bounded_scan(home.path(), "devin", None, cap);
    assert_eq!(page["messagesCut"], true);
    assert_eq!(messages(&page).len(), 2);
    let prints = page["kinds"]["devin"]["fingerprints"].as_object().unwrap();
    let print = prints.values().next().unwrap();
    assert_eq!(print["msgThrough"], (start + 60 - 1800) * 1000);
    assert_eq!(print["devinClockMs"], true);
    assert!(print.get("devinNextKey").is_none());
    assert!(print.get("devinCutOverlapMs").is_none());
    assert_eq!(print["devinCutReplay"]["forwardMs"], (start + 120) * 1000);
    assert_eq!(print["devinCutReplay"]["highMs"], (start + 60) * 1000);
    assert!(print["devinCutReplay"]["forwardKey"].is_string());
    assert!(print.get("msgHead").is_none());

    let prior_scanner = std::env::var_os("AAC_TEST_PRIOR_SCANNER")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_aac-usage-scan").into());
    let request = json!({
        "kinds": ["devin"], "minDateMs": 0, "messages": true, "presence": false,
        "fingerprints": {"devin": prints},
    });
    let resumed: Value = serde_json::from_slice(&standalone_scan_with(
        &prior_scanner,
        home.path(),
        &request,
        None,
        false,
    ))
    .unwrap();
    assert_ne!(resumed["messagesCut"], true);
    assert!(messages(&resumed).len() >= 3);
    let mut sent = message_keys(&page);
    sent.extend(message_keys(&resumed));
    assert!(
        sent == expected,
        "only {} of {} replies arrived",
        sent.len(),
        expected.len()
    );
    assert!(messages(&scan(home.path(), &["devin"], Some(&resumed), true)).is_empty());
}

fn write_cursor_store(db: &Path, agent_prefix: &str, model: &str, count: usize, at_iso: &str) {
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut conn = Connection::open(db).unwrap();
    let tx = conn.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE agents (agent_id TEXT PRIMARY KEY, workspace_ref TEXT);
         CREATE TABLE runs (run_id TEXT PRIMARY KEY, agent_id TEXT, model TEXT, usage_json TEXT,
           started_at TEXT, finished_at TEXT);",
    )
    .unwrap();
    let usage = r#"{"inputTokens":7,"outputTokens":3,"cacheReadTokens":0,"cacheWriteTokens":0,"totalTokens":10}"#;
    for i in 0..count {
        let agent = format!("{agent_prefix}-agent-{i:05}");
        let run = format!("{agent_prefix}-run-{i:05}");
        tx.execute(
            "INSERT INTO agents VALUES (?1, '/home/u/proj')",
            rusqlite::params![&agent],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO runs VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            rusqlite::params![&run, &agent, model, usage, at_iso],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

fn bounded_in_process(home: &Path, request: &Value, cap: usize) -> Vec<u8> {
    let env = Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("CCS_HOME".to_string(), home.join("ccs").to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ]);
    let parsed = protocol::parse_request(request.to_string().as_bytes()).unwrap();
    protocol::scan_persistent_bounded_bytes(parsed, home, &env, cap)
}

fn merge_kind_prints(saved: &mut serde_json::Map<String, Value>, kind_answer: &Value) {
    if kind_answer["cursorSnapshot"] == "whole" {
        saved.clear();
    } else if let Some(replaced) = kind_answer["replacedFiles"].as_array() {
        for key in replaced.iter().filter_map(Value::as_str) {
            saved.remove(key);
        }
    }
    if let Some(fresh) = kind_answer["fingerprints"].as_object() {
        for (k, v) in fresh {
            saved.insert(k.clone(), v.clone());
        }
    }
}

#[test]
fn r74_cursor_single_oversized_store_pages_and_settles() {
    let home = tempfile::tempdir().unwrap();
    let db = home
        .path()
        .join(".cursor/projects/p-single/sdk-agent-store/s1/index.db");
    let at_ms = (now_ms() / 3_600_000 - 2) * 3_600_000;
    let at_iso = util::iso_from_ms(at_ms);
    let model = format!("cursor-model-{}", "x".repeat(120));
    write_cursor_store(&db, "single", &model, 400, &at_iso);

    let cutoff = at_ms - 86_400_000;
    let base_req = json!({"kinds": ["cursor"], "minDateMs": cutoff, "messages": false, "cwd": false});
    let uncapped_bytes = bounded_in_process(home.path(), &base_req, 64 * 1024 * 1024);
    let uncapped: Value = serde_json::from_slice(&uncapped_bytes).unwrap();
    let cap = uncapped_bytes.len() / 2;

    let mut request = base_req;
    let mut seen_sessions = BTreeSet::new();
    let mut row_input = 0u64;
    let mut pages = 0usize;
    let mut finished = false;
    for _ in 0..8 {
        let bytes = bounded_in_process(home.path(), &request, cap);
        assert!(bytes.len() <= cap, "page {pages} exceeded cap: {} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for row in page["rows"].as_array().unwrap() {
            row_input += row["i"].as_u64().unwrap();
        }
        for srow in page["srows"].as_array().unwrap() {
            let sid = srow["s"].as_str().unwrap().to_owned();
            assert!(
                seen_sessions.insert(sid),
                "duplicate cursor session across aggregate pages"
            );
        }
        pages += 1;
        request["fingerprints"]["cursor"] = page["kinds"]["cursor"]["fingerprints"].clone();
        if page["kinds"]["cursor"]["partial"] != true {
            finished = true;
            break;
        }
    }
    assert!(finished, "single oversized cursor store did not finish");
    assert!(pages >= 2, "expected multiple aggregate pages");
    let expected_input: u64 = uncapped["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["i"].as_u64().unwrap())
        .sum();
    assert_eq!(row_input, expected_input);
    assert_eq!(seen_sessions.len(), 400);
    let final_fp = request["fingerprints"]["cursor"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(
        final_fp["readThrough"].as_u64(),
        Some(400),
        "lost SQLite readThrough: {final_fp}"
    );
    assert!(final_fp.get("readState").is_none(), "stale readState: {final_fp}");

    let quiet_bytes = bounded_in_process(home.path(), &request, cap);
    assert!(quiet_bytes.len() <= cap);
    let quiet: Value = serde_json::from_slice(&quiet_bytes).unwrap();
    assert_ne!(
        quiet["kinds"]["cursor"]["partial"], true,
        "cursor re-entered partial paging: {quiet}"
    );
    assert!(
        quiet["rows"].as_array().unwrap().is_empty(),
        "cursor resent rows on quiet pass"
    );
    assert!(
        quiet["srows"].as_array().unwrap().is_empty(),
        "cursor resent srows on quiet pass"
    );

    let mut msg_req = json!({"kinds": ["cursor"], "minDateMs": cutoff, "messages": true, "cwd": false});
    let mut delivered_msgs = BTreeSet::new();
    let mut msg_sessions = BTreeSet::new();
    let mut msg_finished = false;
    let mut saved_prints = serde_json::Map::new();
    for step in 0..450 {
        if !saved_prints.is_empty() {
            msg_req["fingerprints"]["cursor"] = Value::Object(saved_prints.clone());
        }
        let bytes = bounded_in_process(home.path(), &msg_req, cap);
        assert!(
            bytes.len() <= cap,
            "msg step {step} exceeded cap: {} > {cap}",
            bytes.len()
        );
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for m in messages(&page) {
            delivered_msgs.insert(m["key"].as_str().unwrap().to_owned());
        }
        for srow in page["srows"].as_array().unwrap() {
            msg_sessions.insert(srow["s"].as_str().unwrap().to_owned());
        }
        merge_kind_prints(&mut saved_prints, &page["kinds"]["cursor"]);
        if page["messagesCut"] != true && page["kinds"]["cursor"]["partial"] != true {
            msg_finished = true;
            break;
        }
    }
    assert!(msg_finished, "cursor messages+aggregate paging did not finish");
    assert_eq!(delivered_msgs.len(), 400);
    assert_eq!(msg_sessions.len(), 400);
    msg_req["fingerprints"]["cursor"] = Value::Object(saved_prints);
    let quiet_msg_bytes = bounded_in_process(home.path(), &msg_req, cap);
    assert!(quiet_msg_bytes.len() <= cap);
    let quiet_msg: Value = serde_json::from_slice(&quiet_msg_bytes).unwrap();
    assert!(messages(&quiet_msg).is_empty(), "quiet cursor msg pass resent messages");
    assert!(quiet_msg["rows"].as_array().unwrap().is_empty());
    assert!(quiet_msg["srows"].as_array().unwrap().is_empty());
}

#[test]
fn r74_cursor_multiple_oversized_stores_page_and_settle() {
    cursor_multiple_oversized_stores_page_and_settle(true);
}

#[test]
fn r74_cursor_multiple_oversized_stores_settle_for_a_central_without_cursor_tombstones() {
    cursor_multiple_oversized_stores_page_and_settle(false);
}

fn cursor_multiple_oversized_stores_page_and_settle(declared: bool) {
    let home = tempfile::tempdir().unwrap();
    let at_ms = (now_ms() / 3_600_000 - 2) * 3_600_000;
    let at_iso = util::iso_from_ms(at_ms);
    let model = format!("cursor-multi-{}", "y".repeat(120));
    let db_a = home.path().join(".cursor/projects/p-a/sdk-agent-store/s1/index.db");
    let db_b = home.path().join(".cursor/projects/p-b/sdk-agent-store/s1/index.db");
    write_cursor_store(&db_a, "store-a", &model, 250, &at_iso);
    write_cursor_store(&db_b, "store-b", &model, 250, &at_iso);

    let cutoff = at_ms - 86_400_000;
    let store = json!({"cursorTombstones": declared});
    let base_req = json!({"kinds": ["cursor"], "minDateMs": cutoff, "messages": false, "cwd": false,
        "fingerprints": {"_store": store.clone()}});
    let uncapped_bytes = bounded_in_process(home.path(), &base_req, 64 * 1024 * 1024);
    let cap = uncapped_bytes.len() * 2 / 3;

    let mut saved = serde_json::Map::new();
    let mut seen_sessions = BTreeSet::new();
    let mut finished = false;
    for step in 0..8 {
        let mut req = base_req.clone();
        if !saved.is_empty() {
            req["fingerprints"]["cursor"] = Value::Object(saved.clone());
        }
        let bytes = bounded_in_process(home.path(), &req, cap);
        assert!(bytes.len() <= cap, "step {step} exceeded cap: {} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for srow in page["srows"].as_array().unwrap() {
            seen_sessions.insert(srow["s"].as_str().unwrap().to_owned());
        }
        merge_kind_prints(&mut saved, &page["kinds"]["cursor"]);
        if page["kinds"]["cursor"]["partial"] != true {
            finished = true;
            break;
        }
    }
    assert!(finished, "two oversized cursor stores never settled");
    assert_eq!(saved.len(), 2);
    assert_eq!(seen_sessions.len(), 500);

    let mut quiet_req = base_req.clone();
    quiet_req["fingerprints"]["cursor"] = Value::Object(saved.clone());
    let quiet_bytes = bounded_in_process(home.path(), &quiet_req, cap);
    assert!(quiet_bytes.len() <= cap);
    let quiet: Value = serde_json::from_slice(&quiet_bytes).unwrap();
    assert_ne!(quiet["kinds"]["cursor"]["partial"], true);
    assert!(quiet["rows"].as_array().unwrap().is_empty());
    assert!(quiet["srows"].as_array().unwrap().is_empty());

    let db_c = home.path().join(".cursor/projects/p-c/sdk-agent-store/s1/index.db");
    write_cursor_store(&db_c, "store-c", &model, 250, &at_iso);
    let mut added_settled = false;
    for step in 0..8 {
        let mut req = base_req.clone();
        req["fingerprints"]["cursor"] = Value::Object(saved.clone());
        let bytes = bounded_in_process(home.path(), &req, cap);
        assert!(bytes.len() <= cap, "add step {step} exceeded cap");
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for srow in page["srows"].as_array().unwrap() {
            seen_sessions.insert(srow["s"].as_str().unwrap().to_owned());
        }
        merge_kind_prints(&mut saved, &page["kinds"]["cursor"]);
        if page["kinds"]["cursor"]["partial"] != true {
            added_settled = true;
            break;
        }
    }
    assert!(added_settled, "adding 3rd oversized cursor store did not settle");
    assert_eq!(saved.len(), 3);
    assert_eq!(seen_sessions.len(), 750);

    let held: BTreeSet<String> = saved.keys().cloned().collect();
    fs::remove_dir_all(home.path().join(".cursor/projects/p-a")).unwrap();
    let mut deleted_settled = false;
    for step in 0..8 {
        let mut req = base_req.clone();
        req["fingerprints"]["cursor"] = Value::Object(saved.clone());
        let bytes = bounded_in_process(home.path(), &req, cap);
        assert!(bytes.len() <= cap, "delete step {step} exceeded cap");
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        merge_kind_prints(&mut saved, &page["kinds"]["cursor"]);
        if page["kinds"]["cursor"]["partial"] != true {
            deleted_settled = true;
            break;
        }
    }
    assert!(
        deleted_settled,
        "deleting 1 of 3 oversized cursor stores did not settle"
    );
    let graves = saved
        .values()
        .filter(|print| {
            print["head"]
                .as_str()
                .is_some_and(|head| head.starts_with(aac_usage::TOMBSTONE_HEAD))
        })
        .count();
    if declared {
        assert_eq!(
            saved.keys().cloned().collect::<BTreeSet<_>>(),
            held,
            "the deleted store keeps its key as a tombstone"
        );
        assert_eq!(graves, 1, "only the deleted store is a tombstone");
    } else {
        assert_eq!(saved.len(), 2, "the deleted store leaves as before");
        assert_eq!(graves, 0);
    }

    let devin_db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(devin_db.parent().unwrap()).unwrap();
    let mut devin_conn = Connection::open(&devin_db).unwrap();
    let tx = devin_conn.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
    )
    .unwrap();
    for i in 0..450i64 {
        let sid = format!("devin-bulk-{i:04}");
        tx.execute(
            "INSERT INTO sessions VALUES (?1, '/home/u/proj', ?2)",
            rusqlite::params![&sid, &model],
        )
        .unwrap();
        let reply = json!({"message_id": "agg", "role": "assistant",
            "metadata": {"metrics": {"input_tokens": 5, "output_tokens": 1}}});
        tx.execute(
            "INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![i + 1, &sid, reply.to_string(), at_ms / 1000],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    drop(devin_conn);

    let mut saved_devin = serde_json::Map::new();
    let mut devin_sessions = BTreeSet::new();
    let mut multi_kind_done = false;
    for step in 0..10 {
        let mut req = json!({
            "kinds": ["cursor", "devin"],
            "minDateMs": cutoff,
            "messages": false,
            "cwd": false,
            "fingerprints": {"_store": store.clone(), "cursor": Value::Object(saved.clone())},
        });
        if !saved_devin.is_empty() {
            req["fingerprints"]["devin"] = Value::Object(saved_devin.clone());
        }
        let bytes = bounded_in_process(home.path(), &req, cap);
        assert!(bytes.len() <= cap, "multi-kind step {step} exceeded cap");
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for srow in page["srows"].as_array().unwrap() {
            if srow["k"] == "devin" {
                devin_sessions.insert(srow["s"].as_str().unwrap().to_owned());
            }
        }
        if page["kinds"]["devin"]["state"] == "ok" {
            merge_kind_prints(&mut saved_devin, &page["kinds"]["devin"]);
        }
        if page["kinds"]["cursor"]["state"] == "ok" {
            merge_kind_prints(&mut saved, &page["kinds"]["cursor"]);
        }
        if page["truncated"] != true
            && page["kinds"]["devin"]["state"] == "ok"
            && page["kinds"]["devin"]["partial"] != true
        {
            multi_kind_done = true;
            break;
        }
    }
    assert!(multi_kind_done, "unchanged cursor starved oversized devin");
    assert_eq!(devin_sessions.len(), 450);
}

fn populate_devin_null_replies(conn: &mut Connection, count: usize, at_iso: &str) -> BTreeSet<String> {
    let tx = conn.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);
         INSERT INTO sessions VALUES ('s-null', '/home/u/proj', 'swe-2-max');",
    )
    .unwrap();
    let mut expected = BTreeSet::new();
    {
        let mut stmt = tx
            .prepare("INSERT INTO message_nodes (row_id, session_id, chat_message, created_at) VALUES (?1, 's-null', ?2, NULL)")
            .unwrap();
        for i in 0..count {
            let msg_id = format!("null-{i:05}");
            let payload = format!(
                r#"{{"message_id":"{msg_id}","role":"assistant","metadata":{{"created_at":"{at_iso}","metrics":{{"input_tokens":1,"output_tokens":1}}}}}}"#
            );
            stmt.execute(rusqlite::params![(i + 1) as i64, payload]).unwrap();
            expected.insert(key16(&format!("aac-msg-v1:devin:s-null:{msg_id}")));
        }
    }
    tx.commit().unwrap();
    expected
}

#[test]
fn r74_devin_null_sweep_does_not_rescan_on_concurrent_non_null_write() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let base_secs = (now_ms() / 3_600_000 - 2) * 3600;
    let at_iso = util::iso_from_ms(base_secs * 1000);
    let mut conn = Connection::open(&db).unwrap();
    let mut expected = populate_devin_null_replies(&mut conn, 10_005, &at_iso);
    devin_insert(&conn, 20_001, "norm-1", base_secs + 60, 10);
    expected.insert(key16("aac-msg-v1:devin:s-devin:norm-1"));

    let scan1 = scan(home.path(), &["devin"], None, true);
    assert_eq!(scan1["messagesCut"], true, "first scan should hit 10k replay budget");
    let mut delivered = message_keys(&scan1);
    assert_eq!(delivered.len(), 10_001);
    let fp1 = scan1["kinds"]["devin"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert!(fp1["devinNullMessages"]["nextKey"].is_string());
    assert!(fp1["devinNullMessages"]["sweepDigest"].is_string());

    devin_insert(&conn, 20_002, "norm-2", base_secs + 120, 11);
    expected.insert(key16("aac-msg-v1:devin:s-devin:norm-2"));
    bump_mtime(&db);

    let scan2 = scan(home.path(), &["devin"], Some(&scan1), true);
    delivered.extend(message_keys(&scan2));
    assert_eq!(delivered, expected);
    let fp2 = scan2["kinds"]["devin"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_ne!(
        scan2["messagesCut"], true,
        "concurrent non-null write scheduled an extra NULL sweep: {}",
        fp2["devinNullMessages"]
    );
    assert_ne!(
        fp2["devinNullMessages"]["rescan"], true,
        "devinNullMessages.rescan should stay false when NULL set is unchanged: {}",
        fp2["devinNullMessages"]
    );
    assert!(fp2["devinNullMessages"]["digest"].is_string());
    assert!(fp2["devinNullMessages"].get("nextKey").is_none());
    assert!(fp2["devinNullMessages"].get("sweepDigest").is_none());

    let scan3 = scan(home.path(), &["devin"], Some(&scan2), true);
    assert!(
        messages(&scan3).is_empty(),
        "unexpected extra NULL sweep emitted {} messages",
        messages(&scan3).len()
    );
}

#[test]
fn r74_devin_null_sweep_still_rescans_when_real_null_reply_arrives_mid_sweep() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let base_secs = (now_ms() / 3_600_000 - 2) * 3600;
    let at_iso = util::iso_from_ms(base_secs * 1000);
    let mut conn = Connection::open(&db).unwrap();
    let mut expected = populate_devin_null_replies(&mut conn, 10_005, &at_iso);

    let scan1 = scan(home.path(), &["devin"], None, true);
    assert_eq!(scan1["messagesCut"], true);
    let mut delivered = message_keys(&scan1);
    let fp1 = scan1["kinds"]["devin"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    let next_key = fp1["devinNullMessages"]["nextKey"].as_str().unwrap().to_owned();

    let mut late_id = String::new();
    let mut late_key = String::new();
    for attempt in 0..10_000u64 {
        let candidate_id = format!("late-null-{attempt}");
        let candidate_key = key16(&format!("aac-msg-v1:devin:s-null:{candidate_id}"));
        if candidate_key < next_key {
            late_id = candidate_id;
            late_key = candidate_key;
            break;
        }
    }
    assert!(
        !late_key.is_empty(),
        "could not find a NULL key sorting before {next_key}"
    );
    let late_payload = format!(
        r#"{{"message_id":"{late_id}","role":"assistant","metadata":{{"created_at":"{at_iso}","metrics":{{"input_tokens":2,"output_tokens":1}}}}}}"#
    );
    conn.execute(
        "INSERT INTO message_nodes (row_id, session_id, chat_message, created_at) VALUES (20001, 's-null', ?1, NULL)",
        [late_payload],
    )
    .unwrap();
    expected.insert(late_key.clone());
    bump_mtime(&db);

    let scan2 = scan(home.path(), &["devin"], Some(&scan1), true);
    delivered.extend(message_keys(&scan2));
    assert_eq!(scan2["messagesCut"], true, "digest change must schedule rescan");
    let fp2 = scan2["kinds"]["devin"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(fp2["devinNullMessages"]["rescan"], true);

    let mut prior = scan2;
    let mut finished = false;
    for _ in 0..6 {
        let page = scan(home.path(), &["devin"], Some(&prior), true);
        delivered.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            finished = true;
            break;
        }
    }
    assert!(finished, "rescan after late NULL reply did not settle");
    assert!(
        delivered.contains(&late_key),
        "missed late NULL reply inserted before nextKey"
    );
    assert_eq!(delivered, expected);
    assert!(messages(&scan(home.path(), &["devin"], Some(&prior), true)).is_empty());
}

#[test]
fn zcode_late_earlier_sorting_row_in_full_page_millisecond_is_sent() {
    let home = tempfile::tempdir().unwrap();
    let scan_page = |prior| aac_usage::with_fixture_clock(|| scan(home.path(), &["zcode"], prior, true));
    let mut conn = zcode_open(home.path());
    let t = (now_ms() / 3_600_000 - 3) * 3_600_000;
    let tx = conn.transaction().unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)")
            .unwrap();
        for i in 0..20_001i64 {
            insert.execute(params![format!("s-{i:05}"), t]).unwrap();
        }
        insert.execute(params!["s-later", t + 3_600_000]).unwrap();
    }
    tx.commit().unwrap();

    let first = scan_page(None);
    assert_eq!(first["messagesCut"], true, "{first}");
    assert_eq!(messages(&first).len(), 20_000);
    let mut delivered = message_keys(&first);

    zcode_insert(&conn, "a-late-first", t);
    let second = scan_page(Some(&first));
    delivered.extend(message_keys(&second));

    zcode_insert(&conn, "s-after", t + 7_200_000);
    let third = scan_page(Some(&second));
    delivered.extend(message_keys(&third));

    let fourth = scan_page(Some(&third));
    delivered.extend(message_keys(&fourth));

    assert!(
        delivered.contains(&zcode_fixture_key("a-late-first", t)),
        "late earlier-sorting row at cut millisecond must not be skipped"
    );
    assert!(delivered.contains(&zcode_fixture_key("s-later", t + 3_600_000)));
    assert!(delivered.contains(&zcode_fixture_key("s-after", t + 7_200_000)));
    assert_eq!(delivered.len(), 20_004);
    assert!(messages(&fourth).is_empty(), "steady state must be quiet: {fourth}");
}

#[test]
fn zcode_bounded_bytes_cut_inside_one_millisecond_converges_and_keeps_late_row() {
    let home = tempfile::tempdir().unwrap();
    let conn = zcode_open(home.path());
    let t0 = (now_ms() / 3_600_000 - 3) * 3_600_000;
    for i in 0..12i64 {
        zcode_insert(&conn, &format!("s-{i:02}"), t0);
    }
    let cap = cap_for_messages(home.path(), "zcode", None, 5);
    let first = bounded_scan(home.path(), "zcode", None, cap);
    assert_eq!(first["messagesCut"], true, "{first}");
    assert_eq!(messages(&first).len(), 5, "{first}");
    let mut delivered = message_keys(&first);

    zcode_insert(&conn, "a-late-first", t0);
    let mut prior = first;
    let mut finished = false;
    for _ in 0..6 {
        let page = bounded_scan(home.path(), "zcode", Some(&prior), cap);
        delivered.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            finished = true;
            break;
        }
    }
    assert!(finished, "same-millisecond byte-cut paging must converge: {prior}");
    assert!(delivered.contains(&zcode_fixture_key("a-late-first", t0)));
    for i in 0..12i64 {
        assert!(delivered.contains(&zcode_fixture_key(&format!("s-{i:02}"), t0)));
    }
    assert_eq!(delivered.len(), 13);
    assert!(messages(&scan(home.path(), &["zcode"], Some(&prior), true)).is_empty());
}

#[test]
fn zcode_identical_rows_split_across_same_millisecond_cut_keep_distinct_keys() {
    let home = tempfile::tempdir().unwrap();
    let mut conn = zcode_open(home.path());
    let t = (now_ms() / 3_600_000 - 3) * 3_600_000;
    let tx = conn.transaction().unwrap();
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO model_usage VALUES ('same-session', 'fixture-model', 'fixture-provider', ?1, 10, 1, 0, 0)",
            )
            .unwrap();
        for _ in 0..20_003i64 {
            insert.execute([t]).unwrap();
        }
    }
    tx.commit().unwrap();

    let first = scan(home.path(), &["zcode"], None, true);
    assert_eq!(first["messagesCut"], true);
    assert_eq!(messages(&first).len(), 20_000);
    let first_keys = message_keys(&first);
    assert_eq!(first_keys.len(), 20_000);

    let second = scan(home.path(), &["zcode"], Some(&first), true);
    let second_keys = message_keys(&second);
    assert_eq!(messages(&second).len(), 3, "{second}");
    assert_eq!(second_keys.len(), 3);
    assert!(second_keys.is_disjoint(&first_keys));

    let third = scan(home.path(), &["zcode"], Some(&second), true);
    assert!(messages(&third).is_empty(), "{third}");
}

#[test]
fn antigravity_untimed_step_crossing_hour_after_one_hour_keeps_published_key() {
    let home = tempfile::tempdir().unwrap();
    let boundary = agy_hour() - 3600;
    let dir = agy_dir(home.path());
    let conv_a = agy_conversation(&dir.join("conv-a.db"), Some(boundary - 60));
    agy_step(&conv_a, 1, agy_copy(None, None, b"shared-call"));

    let pass1 = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&pass1), vec![agy_key("7:shared-call")], "{pass1}");
    assert_eq!(messages(&pass1)[0]["at"], (boundary - 60) * 1000);

    let conv_b = agy_conversation(&dir.join("conv-b.db"), None);
    agy_step(
        &conv_b,
        1,
        agy_copy(Some(boundary + 65 * 60), Some(b"other-1"), b"other-call-1"),
    );
    let pass2 = scan(home.path(), &["antigravity"], Some(&pass1), true);

    agy_step(
        &conv_b,
        2,
        agy_copy(Some(boundary + 130 * 60), Some(b"other-2"), b"other-call-2"),
    );
    let pass3 = scan(home.path(), &["antigravity"], Some(&pass2), true);

    agy_step(
        &conv_b,
        3,
        agy_copy(Some(boundary + 131 * 60), Some(b"other-3"), b"other-call-3"),
    );
    let pass4 = scan(home.path(), &["antigravity"], Some(&pass3), true);

    agy_step(
        &conv_a,
        2,
        agy_copy(Some(boundary + 132 * 60), Some(b"step-2"), b"shared-call"),
    );
    let pass5 = scan(home.path(), &["antigravity"], Some(&pass4), true);
    let keys5 = sent_keys(&pass5);
    assert!(
        !keys5.contains(&agy_key("11:step-2")),
        "untimed step moving across hours must not switch to a second key: {pass5}"
    );
    assert!(keys5.contains(&agy_key("7:shared-call")), "{pass5}");
    assert!(
        messages(&pass5)
            .iter()
            .any(|m| m["key"] == agy_key("7:shared-call") && m["at"] == (boundary + 132 * 60) * 1000),
        "{pass5}"
    );
}

#[test]
fn cursor_untouched_copy_is_sent_after_original_prunes_shared_run() {
    let home = tempfile::tempdir().unwrap();
    let original = cursor_store_at(home.path(), "a-original", true);
    let copy = cursor_store_at(home.path(), "b-copy", true);
    let now = now_ms();
    cursor_run(&original, "shared-run", now - 2 * 3_600_000, 100);
    cursor_run(&original, "keeper-run", now - 2 * 3_600_000 + 1000, 50);
    cursor_run(&copy, "shared-run", now - 2 * 3_600_000, 160);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 2, "{first}");

    Connection::open(&original)
        .unwrap()
        .execute("DELETE FROM runs WHERE run_id = 'shared-run'", [])
        .unwrap();
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    let third = scan(home.path(), &["cursor"], Some(&second), true);
    let shared = key16("aac-msg-v1:cursor:shared-run");
    assert!(
        messages(&second)
            .iter()
            .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
        "untouched surviving copy must send once original prunes shared-run: {second}"
    );
    assert!(messages(&third).is_empty(), "{third}");
}

#[test]
fn cursor_untouched_copy_is_sent_after_original_prunes_shared_run_behind_prior_head() {
    let home = tempfile::tempdir().unwrap();
    let original = cursor_store_at(home.path(), "a-original", true);
    let copy = cursor_store_at(home.path(), "b-copy", true);
    let now = now_ms();
    cursor_run(&original, "keeper-run", now - 3 * 3_600_000, 50);
    cursor_run(&copy, "keeper-run", now - 3 * 3_600_000, 50);
    let first = scan(home.path(), &["cursor"], None, true);
    assert_eq!(messages(&first).len(), 1, "{first}");

    cursor_run(&original, "shared-run", now - 2 * 3_600_000, 100);
    cursor_run(&copy, "shared-run", now - 2 * 3_600_000, 160);
    let second = scan(home.path(), &["cursor"], Some(&first), true);
    let shared = key16("aac-msg-v1:cursor:shared-run");
    assert!(
        messages(&second)
            .iter()
            .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(100)),
        "{second}"
    );

    let orig_key = util::filekey("cursor", &original);
    let mut rewound = second.clone();
    rewound["kinds"]["cursor"]["fingerprints"][&orig_key]["msgThrough"] =
        first["kinds"]["cursor"]["fingerprints"][&orig_key]["msgThrough"].clone();
    rewound["kinds"]["cursor"]["fingerprints"][&orig_key]["msgHead"] =
        first["kinds"]["cursor"]["fingerprints"][&orig_key]["msgHead"].clone();

    Connection::open(&original)
        .unwrap()
        .execute("DELETE FROM runs WHERE run_id = 'shared-run'", [])
        .unwrap();
    let third = scan(home.path(), &["cursor"], Some(&rewound), true);
    let fourth = scan(home.path(), &["cursor"], Some(&third), true);
    assert!(
        messages(&third)
            .iter()
            .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
        "surviving copy must send when original pruned a run behind prior msgHead: {third}"
    );
    assert!(messages(&fourth).is_empty(), "{fourth}");
}

#[test]
fn antigravity_late_linked_smaller_earlier_copy_below_floor_never_takes_over_key() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour() - 3600;
    let dir = agy_dir(home.path());
    let conv_z = agy_conversation(&dir.join("z-original.db"), None);
    agy_step(&conv_z, 1, agy_copy(Some(hour + 60), Some(b"rec-z"), b"shared-call"));
    let conv_other = agy_conversation(&dir.join("m-other.db"), None);
    agy_step(
        &conv_other,
        1,
        agy_copy(Some(hour + 40 * 60), Some(b"other-1"), b"other-call-1"),
    );
    let pass1 = scan(home.path(), &["antigravity"], None, true);
    assert!(sent_keys(&pass1).contains(&agy_key("11:rec-z")), "{pass1}");

    let conv_a = agy_conversation(&dir.join("a-late-copy.db"), None);
    agy_step(&conv_a, 1, agy_copy(Some(hour + 30), Some(b"rec-a"), b"shared-call"));
    let pass2 = scan(home.path(), &["antigravity"], Some(&pass1), true);

    agy_step(
        &conv_other,
        2,
        agy_copy(Some(hour + 110 * 60), Some(b"other-2"), b"other-call-2"),
    );
    let pass3 = scan(home.path(), &["antigravity"], Some(&pass2), true);

    agy_step(
        &conv_other,
        3,
        agy_copy(Some(hour + 111 * 60), Some(b"other-3"), b"other-call-3"),
    );
    let pass4 = scan(home.path(), &["antigravity"], Some(&pass3), true);

    let mut replay = pass4.clone();
    for print in replay["kinds"]["antigravity"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print["msgThrough"] = json!(0);
        print.as_object_mut().unwrap().remove("msgHead");
    }
    let pass5 = scan(home.path(), &["antigravity"], Some(&replay), true);
    let keys5 = sent_keys(&pass5);
    assert!(
        !keys5.contains(&agy_key("11:rec-a")),
        "late-linked copy seen below floor must not take over the published key: {pass5}"
    );
    assert!(keys5.contains(&agy_key("11:rec-z")), "{pass5}");
}

#[test]
fn antigravity_pinned_group_keeps_first_key_when_intermediate_copy_is_replaced() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour() - 3600;
    let dir = agy_dir(home.path());
    let conv_z = agy_conversation(&dir.join("z-original.db"), None);
    agy_step(&conv_z, 1, agy_copy(Some(hour + 60), Some(b"rec-z"), b"shared-call"));
    let pass1 = scan(home.path(), &["antigravity"], None, true);
    assert_eq!(sent_keys(&pass1), vec![agy_key("11:rec-z")], "{pass1}");

    let conv_m_path = dir.join("m-middle.db");
    let conv_m = agy_conversation(&conv_m_path, None);
    agy_step(&conv_m, 1, agy_copy(Some(hour + 70), Some(b"rec-m"), b"shared-call"));
    drop(conv_m);
    let pass2 = scan(home.path(), &["antigravity"], Some(&pass1), true);
    assert!(
        sent_keys(&pass2).iter().all(|key| *key == agy_key("11:rec-z")),
        "{pass2}"
    );

    let conv_other = agy_conversation(&dir.join("o-other.db"), None);
    agy_step(
        &conv_other,
        1,
        agy_copy(Some(hour + 70 * 60), Some(b"other-1"), b"other-call-1"),
    );
    let pass3 = scan(home.path(), &["antigravity"], Some(&pass2), true);
    agy_step(
        &conv_other,
        2,
        agy_copy(Some(hour + 140 * 60), Some(b"other-2"), b"other-call-2"),
    );
    let pass4 = scan(home.path(), &["antigravity"], Some(&pass3), true);
    agy_step(
        &conv_other,
        3,
        agy_copy(Some(hour + 141 * 60), Some(b"other-3"), b"other-call-3"),
    );
    let pass5 = scan(home.path(), &["antigravity"], Some(&pass4), true);

    fs::remove_file(&conv_m_path).unwrap();
    let conv_a = agy_conversation(&dir.join("a-late-copy.db"), None);
    agy_step(&conv_a, 1, agy_copy(Some(hour + 50), Some(b"rec-a"), b"shared-call"));

    let mut replay = pass5.clone();
    for print in replay["kinds"]["antigravity"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print["msgThrough"] = json!(0);
        print.as_object_mut().unwrap().remove("msgHead");
    }
    let pass6 = scan(home.path(), &["antigravity"], Some(&replay), true);
    let keys6 = sent_keys(&pass6);
    assert!(
        !keys6.contains(&agy_key("11:rec-a")),
        "replacing intermediate copy must not let a smaller late copy take over the key: {pass6}"
    );
    assert!(keys6.contains(&agy_key("11:rec-z")), "{pass6}");
}

#[test]
fn antigravity_upgrade_without_ledger_seeds_recent_key_before_late_copy_takeover() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour() - 3600;
    let dir = agy_dir(home.path());
    let conv_z = agy_conversation(&dir.join("z-original.db"), None);
    agy_step(&conv_z, 1, agy_copy(Some(hour + 60), Some(b"rec-z"), b"shared-call"));
    let conv_other = agy_conversation(&dir.join("m-other.db"), None);
    agy_step(
        &conv_other,
        1,
        agy_copy(Some(hour + 40 * 60), Some(b"other-1"), b"other-call-1"),
    );
    let first = scan(home.path(), &["antigravity"], None, true);
    assert!(sent_keys(&first).contains(&agy_key("11:rec-z")), "{first}");

    let mut pre_ledger = first.clone();
    for print in pre_ledger["kinds"]["antigravity"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print.as_object_mut().unwrap().remove("msgIds");
    }

    agy_step(
        &conv_other,
        2,
        agy_copy(Some(hour + 45 * 60), Some(b"other-2"), b"other-call-2"),
    );
    let post_upgrade = scan(home.path(), &["antigravity"], Some(&pre_ledger), true);

    let conv_a = agy_conversation(&dir.join("a-late-copy.db"), None);
    agy_step(&conv_a, 1, agy_copy(Some(hour + 30), Some(b"rec-a"), b"shared-call"));
    let mut replay = post_upgrade.clone();
    for print in replay["kinds"]["antigravity"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print["msgThrough"] = json!(0);
        print.as_object_mut().unwrap().remove("msgHead");
    }
    let after = scan(home.path(), &["antigravity"], Some(&replay), true);
    let keys = sent_keys(&after);
    assert!(
        !keys.contains(&agy_key("11:rec-a")),
        "upgraded store must seed recent published key so a late copy cannot take over: {after}"
    );
    assert!(keys.contains(&agy_key("11:rec-z")), "{after}");
}

fn devin_insert_user(conn: &Connection, row_id: i64, msg_id: &str, secs: i64) {
    let msg = json!({
        "message_id": msg_id,
        "role": "user",
        "content": format!("user-turn-{row_id}"),
        "metadata": {
            "created_at": util::iso_from_ms(secs * 1000)
        }
    })
    .to_string();
    conn.execute(
        "INSERT INTO message_nodes VALUES (?1, 's-devin', ?2, ?3)",
        params![row_id, msg, secs],
    )
    .unwrap();
}

fn strip_to_r72_devin_checkpoint(answer: &Value) -> Value {
    let mut stripped = answer.clone();
    if let Some(prints) = stripped["kinds"]["devin"]["fingerprints"].as_object_mut() {
        for print in prints.values_mut() {
            if let Some(obj) = print.as_object_mut() {
                obj.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "size"
                            | "mtimeMs"
                            | "head"
                            | "tail"
                            | "walSize"
                            | "walMtimeMs"
                            | "walUnread"
                            | "sqliteMinDateMs"
                            | "newestUsageMs"
                            | "unreadableRecords"
                            | "oldestUnreadableMs"
                            | "msgThrough"
                            | "msgHead"
                            | "devinClockMs"
                            | "devinNextKey"
                            | "devinPendingMessages"
                            | "devinNullMessages"
                    )
                });
            }
        }
    }
    stripped
}

#[test]
fn r74_devin_m1_mid_page_rollback_delivers_late_replies() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let start = (now_ms() / 3_600_000 - 6) * 3600 + 1800;
    let mut expected = BTreeSet::new();
    for (i, offset) in [0, 600, 7200, 10800].into_iter().enumerate() {
        let id = format!("m-{i}");
        devin_insert(&conn, i as i64 + 1, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let cap = cap_for_messages(home.path(), "devin", None, 2) + 24;
    let page1 = bounded_scan(home.path(), "devin", None, cap);
    assert_eq!(page1["messagesCut"], true, "{page1}");
    assert_eq!(messages(&page1).len(), 2, "{page1}");
    let mut sent = message_keys(&page1);

    for (i, offset) in [-1000, -800, -600, -400, -200].into_iter().enumerate() {
        let id = format!("late-{i}");
        devin_insert(&conn, i as i64 + 5, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    bump_mtime(&home.path().join(".local/share/devin/cli/sessions.db"));

    let r72_checkpoint = strip_to_r72_devin_checkpoint(&page1);
    let resumed = scan(home.path(), &["devin"], Some(&r72_checkpoint), true);
    assert_ne!(resumed["messagesCut"], true, "{resumed}");
    sent.extend(message_keys(&resumed));
    assert_eq!(
        sent,
        expected,
        "rollback to r72 checkpoint shape lost late replies: got {} of {}",
        sent.len(),
        expected.len()
    );
    assert!(messages(&scan(home.path(), &["devin"], Some(&resumed), true)).is_empty());
}

#[test]
fn r74_devin_m1_r73_mid_page_upgrade_recovers_late_replies() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let start = (now_ms() / 3_600_000 - 6) * 3600 + 1800;
    let mut expected = BTreeSet::new();
    for (i, offset) in [0, 600, 7200, 10800].into_iter().enumerate() {
        let id = format!("m-{i}");
        devin_insert(&conn, i as i64 + 1, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    for (i, offset) in [-1000, -800, -600, -400, -200].into_iter().enumerate() {
        let id = format!("late-{i}");
        devin_insert(&conn, i as i64 + 5, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let baseline = scan(home.path(), &["devin"], None, false);
    let mut r73_prior = baseline;
    let m2_key = key16("aac-msg-v1:devin:s-devin:m-2");
    for print in r73_prior["kinds"]["devin"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        let obj = print.as_object_mut().unwrap();
        obj.remove("msgHead");
        obj.insert("msgThrough".into(), json!((start + 7200) * 1000));
        obj.insert("devinClockMs".into(), json!(true));
        obj.insert("devinNextKey".into(), json!(m2_key));
        obj.insert("devinCutOverlapMs".into(), json!((start + 600) * 1000));
    }

    let mut sent: BTreeSet<String> = ["m-0", "m-1"]
        .into_iter()
        .map(|id| key16(&format!("aac-msg-v1:devin:s-devin:{id}")))
        .collect();
    let recovered = scan(home.path(), &["devin"], Some(&r73_prior), true);
    sent.extend(message_keys(&recovered));
    assert_eq!(
        sent,
        expected,
        "upgrading an outstanding r73 byte-cut checkpoint missed late replies: got {} of {}",
        sent.len(),
        expected.len()
    );
    assert!(messages(&scan(home.path(), &["devin"], Some(&recovered), true)).is_empty());
}

enum M2StartMode {
    FirstScan,
    LegacyCheckpoint,
    WidenedWindow,
}

fn devin_m2_user_writes_between_pages(mode: M2StartMode) {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let start = (now_ms() / 3_600_000 - 3) * 3600 + 1800;
    let mut expected = BTreeSet::new();
    for i in 0..12i64 {
        let id = format!("reply-{i:02}");
        devin_insert(&conn, i + 1, &id, start + i * 75, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let mut prior: Option<Value> = match mode {
        M2StartMode::FirstScan => None,
        M2StartMode::LegacyCheckpoint => {
            let mut checkpoint = scan(home.path(), &["devin"], None, true);
            for print in checkpoint["kinds"]["devin"]["fingerprints"]
                .as_object_mut()
                .unwrap()
                .values_mut()
            {
                let obj = print.as_object_mut().unwrap();
                obj.remove("devinClockMs");
                obj.insert("msgThrough".into(), json!(start + 11 * 75));
            }
            Some(checkpoint)
        }
        M2StartMode::WidenedWindow => Some(scan_from(home.path(), &["devin"], None, true, (start + 9 * 75) * 1000)),
    };
    let cap = cap_for_messages(home.path(), "devin", prior.as_ref(), 2) + 24;
    let mut sent = BTreeSet::new();
    for step in 0..16i64 {
        let page = bounded_scan(home.path(), "devin", prior.as_ref(), cap);
        let got = messages(&page).len();
        assert!((1..=2).contains(&got), "step {step} returned {got} messages: {page}");
        sent.extend(message_keys(&page));
        prior = Some(page);
        if sent == expected {
            break;
        }
        devin_insert_user(&conn, 1000 + step, &format!("user-{step:02}"), start + 2000 + step);
        bump_mtime(&db);
    }
    assert_eq!(
        sent,
        expected,
        "user writes between pages stalled Devin replay: got {} of {}",
        sent.len(),
        expected.len()
    );
    let mut settled = false;
    for _ in 0..20 {
        let page = bounded_scan(home.path(), "devin", prior.as_ref(), cap);
        let cut = page["messagesCut"] == true;
        prior = Some(page);
        if !cut {
            settled = true;
            break;
        }
    }
    assert!(settled, "Devin did not settle once user writes stopped");
    assert!(messages(&scan(home.path(), &["devin"], prior.as_ref(), true)).is_empty());
}

#[test]
fn r74_devin_m2_user_writes_between_pages_first_scan() {
    devin_m2_user_writes_between_pages(M2StartMode::FirstScan);
}

#[test]
fn r74_devin_m2_user_writes_between_pages_legacy_checkpoint() {
    devin_m2_user_writes_between_pages(M2StartMode::LegacyCheckpoint);
}

#[test]
fn r74_devin_m2_user_writes_between_pages_widened_window() {
    devin_m2_user_writes_between_pages(M2StartMode::WidenedWindow);
}

#[test]
fn r74_devin_m2_late_reply_during_overlap_replay_triggers_followup_sweep() {
    let home = tempfile::tempdir().unwrap();
    let conn = devin_open(home.path());
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    let start = (now_ms() / 3_600_000 - 6) * 3600 + 1800;
    let mut expected = BTreeSet::new();
    for (i, offset) in [0, 600, 7200, 10800].into_iter().enumerate() {
        let id = format!("m-{i}");
        devin_insert(&conn, i as i64 + 1, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    let cap = cap_for_messages(home.path(), "devin", None, 2) + 24;
    let mut prior = bounded_scan(home.path(), "devin", None, cap);
    assert_eq!(prior["messagesCut"], true);
    let mut sent = message_keys(&prior);

    for (i, offset) in [-1000, -800, -600, -400].into_iter().enumerate() {
        let id = format!("late-{i}");
        devin_insert(&conn, i as i64 + 5, &id, start + offset, 100);
        expected.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    bump_mtime(&db);

    prior = bounded_scan(home.path(), "devin", Some(&prior), cap);
    sent.extend(message_keys(&prior));
    assert_eq!(prior["messagesCut"], true);

    prior = bounded_scan(home.path(), "devin", Some(&prior), cap);
    sent.extend(message_keys(&prior));
    assert_eq!(prior["messagesCut"], true);

    devin_insert(&conn, 20, "late-behind", start - 900, 100);
    expected.insert(key16("aac-msg-v1:devin:s-devin:late-behind"));
    bump_mtime(&db);

    let mut settled = false;
    for _ in 0..20 {
        prior = bounded_scan(home.path(), "devin", Some(&prior), cap);
        sent.extend(message_keys(&prior));
        if prior["messagesCut"] != true {
            settled = true;
            break;
        }
    }
    assert!(settled, "follow-up overlap sweep did not settle");
    assert_eq!(
        sent,
        expected,
        "late reply behind active overlap cursor was missed: got {} of {}",
        sent.len(),
        expected.len()
    );
    assert!(messages(&scan(home.path(), &["devin"], Some(&prior), true)).is_empty());
}

#[test]
fn r74_devin_m2_large_frame_delivers_new_replies_across_changing_scans() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut conn = Connection::open(&db).unwrap();
    let start = (now_ms() / 3_600_000 - 3) * 3600 + 1800;
    let model = format!("swe-2-max-{}", "m".repeat(110));
    let workdir = format!("/home/u/projects/{}", "segment/".repeat(560));
    let tx = conn.transaction().unwrap();
    tx.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);
         INSERT INTO sessions VALUES ('s-devin', '/home/u/proj', 'swe-2-max');",
    )
    .unwrap();
    {
        let mut s_stmt = tx.prepare("INSERT INTO sessions VALUES (?1, ?2, ?3)").unwrap();
        let mut m_stmt = tx.prepare("INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)").unwrap();
        for i in 0..4_000i64 {
            let sid = format!("hist-session-{i:05}");
            s_stmt.execute(params![&sid, &workdir, &model]).unwrap();
            let reply = format!(
                r#"{{"message_id":"hist-{i:05}","role":"assistant","metadata":{{"metrics":{{"input_tokens":5,"output_tokens":1}}}}}}"#
            );
            let ts = if i == 3_999 { start } else { start - 7200 };
            m_stmt.execute(params![i + 1, &sid, reply, ts]).unwrap();
        }
    }
    tx.commit().unwrap();

    let mut prior = scan(home.path(), &["devin"], None, false);
    for print in prior["kinds"]["devin"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        let obj = print.as_object_mut().unwrap();
        obj.insert("msgThrough".into(), json!(start * 1000));
        obj.insert("msgHead".into(), json!("store"));
        obj.insert("devinClockMs".into(), json!(true));
    }

    let mut new_keys = BTreeSet::new();
    for i in 0..12i64 {
        let id = format!("new-{i:02}");
        devin_insert(&conn, 40_000 + i, &id, start + (i + 1) * 75, 100);
        new_keys.insert(key16(&format!("aac-msg-v1:devin:s-devin:{id}")));
    }
    bump_mtime(&db);

    let cap = 16 * 1024 * 1024;
    let mut delivered_new = BTreeSet::new();
    for step in 0..6i64 {
        let page = bounded_scan(home.path(), "devin", Some(&prior), cap);
        assert_eq!(page["messagesCut"], true, "step {step} should hit the 16 MiB cap");
        for key in message_keys(&page) {
            if new_keys.contains(&key) {
                delivered_new.insert(key);
            }
        }
        prior = page;
        devin_insert_user(&conn, 50_000 + step, &format!("u-{step:02}"), start + 5000 + step);
        bump_mtime(&db);
    }
    assert!(
        delivered_new.len() >= 6,
        "large-frame changing scans delivered only {} of 12 new replies in 6 passes",
        delivered_new.len()
    );
}
