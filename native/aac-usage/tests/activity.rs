use aac_usage::{discover::Env, protocol, util::iso_ms};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, path::Path, path::PathBuf};

const HOUR: i64 = 3_600_000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn touched(path: &Path, at: i64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(at as u64);
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn request(kinds: &[&str], prior: Option<&Value>) -> protocol::Request {
    request_with(kinds, prior, json!({}))
}

fn request_with(kinds: &[&str], prior: Option<&Value>, extra: Value) -> protocol::Request {
    let fingerprints: Value = prior
        .map(|answer| {
            let mut map = serde_json::Map::new();
            for kind in kinds {
                map.insert((*kind).to_string(), answer["kinds"][kind]["fingerprints"].clone());
            }
            Value::Object(map)
        })
        .unwrap_or_else(|| json!({}));
    let mut body = json!({
        "kinds": kinds,
        "minDateMs": 0,
        "deadlineMs": 60000,
        "presence": false,
        "fingerprints": fingerprints,
    });
    if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            body.insert(key.clone(), value.clone());
        }
    }
    protocol::parse_request(body.to_string().as_bytes()).unwrap()
}

fn scan_with(home: &Path, kinds: &[&str], prior: Option<&Value>, extra: Value) -> Value {
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
        (
            "XDG_CONFIG_HOME".into(),
            home.join("config").to_string_lossy().into_owned(),
        ),
    ]);
    protocol::scan(&request_with(kinds, prior, extra), home, &env)
}

fn scan(home: &Path, kinds: &[&str], prior: Option<&Value>) -> Value {
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
        (
            "XDG_CONFIG_HOME".into(),
            home.join("config").to_string_lossy().into_owned(),
        ),
    ]);
    protocol::scan(&request(kinds, prior), home, &env)
}

fn clock(answer: &Value, kind: &str) -> (String, Option<i64>, Option<i64>, bool) {
    let freshness = &answer["discovery"]["kinds"][kind]["freshness"];
    (
        freshness["state"].as_str().unwrap().to_string(),
        freshness["newestDataMs"].as_i64(),
        freshness["newestActivityMs"].as_i64(),
        freshness["activityComplete"].as_bool().unwrap(),
    )
}

fn current(at: i64) -> (String, Option<i64>, Option<i64>, bool) {
    ("current".into(), Some(at), Some(at), true)
}

fn omp_event(at: i64, usage: bool) -> String {
    let message = if usage {
        json!({"role":"assistant","model":"fixture-model","provider":"fixture-provider",
               "usage":{"input":100,"output":20,"cacheRead":0,"cacheWrite":0}})
    } else {
        json!({"role":"user","content":"probe without a model call"})
    };
    json!({"type":"message","timestamp":at,"message":message}).to_string() + "\n"
}

#[test]
fn omp_probe_sessions_never_date_activity() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 6 * HOUR) / 1000 * 1000;
    let real = write(
        &h.join(".omp/agent/sessions/2026-11-20T10-00-00_fixture.jsonl"),
        &omp_event(at1, true),
    );
    let first = scan(h, &["omp"], None);
    assert_eq!(clock(&first, "omp"), current(at1));

    let probe = write(
        &h.join(".omp/agent/sessions/2026-11-20T16-00-00_probe.jsonl"),
        &omp_event(now_ms() - HOUR, false),
    );
    touched(&probe, now_ms() - HOUR);
    let quiet = scan(h, &["omp"], Some(&first));
    assert_eq!(
        quiet["discovery"]["kinds"]["omp"]["counts"]["filesRead"].as_u64(),
        Some(2)
    );
    assert_eq!(clock(&quiet, "omp"), current(at1));

    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let mut text = fs::read_to_string(&real).unwrap();
    text.push_str(&omp_event(at2, true));
    fs::write(&real, text).unwrap();
    let grown = scan(h, &["omp"], Some(&quiet));
    assert_eq!(clock(&grown, "omp"), current(at2));
}

fn muse_event(at: i64, usage: bool) -> String {
    let event = if usage {
        json!({"kind":"model_completed","model":"fixture-model",
               "usage":{"input_tokens":100,"output_tokens":20,"cache_read_tokens":0,"cache_write_tokens":0}})
    } else {
        json!({"kind":"model_requested","model":"fixture-model"})
    };
    json!({"recorded_at":at,"payload":{"event":event}}).to_string() + "\n"
}

#[test]
fn muse_session_files_touched_without_a_completed_model_never_date_activity() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 6 * HOUR) / 1000 * 1000;
    let real = write(
        &h.join(".local/share/muse/sessions/session-one/session.jsonl"),
        &muse_event(at1, true),
    );
    let first = scan(h, &["muse"], None);
    assert_eq!(clock(&first, "muse"), current(at1));

    touched(&real, now_ms() - HOUR);
    let probe = write(
        &h.join(".local/share/muse/sessions/session-two/session.jsonl"),
        &muse_event(now_ms() - HOUR, false),
    );
    touched(&probe, now_ms() - HOUR);
    let quiet = scan(h, &["muse"], Some(&first));
    assert_eq!(
        quiet["discovery"]["kinds"]["muse"]["counts"]["filesRead"].as_u64(),
        Some(2)
    );
    assert_eq!(clock(&quiet, "muse"), current(at1));

    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let mut text = fs::read_to_string(&real).unwrap();
    text.push_str(&muse_event(at2, true));
    fs::write(&real, text).unwrap();
    let grown = scan(h, &["muse"], Some(&quiet));
    assert_eq!(clock(&grown, "muse"), current(at2));
}

fn zcode_db(home: &Path) -> PathBuf {
    let db = home.join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
        )
        .unwrap();
    db
}

fn zcode_row(db: &Path, at: i64, input: i64) {
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO model_usage VALUES ('session-one', 'fixture-model', 'fixture-provider', ?1, ?2, 20, 0, 0)",
            rusqlite::params![at, input],
        )
        .unwrap();
}

#[test]
fn zcode_database_touches_and_thread_records_never_date_activity() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 6 * HOUR) / 1000 * 1000;
    let db = zcode_db(h);
    zcode_row(&db, at1, 100);
    let first = scan(h, &["zcode"], None);
    assert_eq!(clock(&first, "zcode"), current(at1));

    touched(&db, now_ms() - HOUR);
    write(&h.join(".zcode/cli/db/db.sqlite-wal"), "");
    let t3 = h.join(".t3/userdata/statev2.sqlite");
    fs::create_dir_all(t3.parent().unwrap()).unwrap();
    Connection::open(&t3)
        .unwrap()
        .execute_batch(
            "CREATE TABLE orchestration_v2_projection_provider_threads (driver TEXT, provider_instance_id TEXT, updated_at TEXT);
             INSERT INTO orchestration_v2_projection_provider_threads VALUES ('zcode', 'fixture-zcode', '2026-11-20T18:31:43Z');",
        )
        .unwrap();
    write(
        &h.join(".t3/userdata/settings.json"),
        &json!({"providerInstances":{"fixture-zcode":{"driver":"acp","enabled":true,
            "config":{"command":"zcode-acp"}}}})
        .to_string(),
    );
    let quiet = scan(h, &["zcode"], Some(&first));
    assert_eq!(clock(&quiet, "zcode"), current(at1));

    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    zcode_row(&db, at2, 220);
    let grown = scan(h, &["zcode"], Some(&quiet));
    assert_eq!(clock(&grown, "zcode"), current(at2));
}

fn cursor_store(home: &Path) -> PathBuf {
    let db = home.join(".cursor/projects/project/sdk-agent-store/store/index.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
              finished_at TEXT, usage_json TEXT);",
        )
        .unwrap();
    db
}

fn cursor_run(db: &Path, stamp: &str, input: u64) {
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
            rusqlite::params![
                format!("run-{input}"),
                stamp,
                json!({"inputTokens":input,"outputTokens":20,"cacheReadTokens":0,
                       "cacheWriteTokens":0,"totalTokens":input + 20})
                .to_string()
            ],
        )
        .unwrap();
}

#[test]
fn cursor_chats_without_token_counts_never_date_activity() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (first_run, second_run) = ("2026-11-11T21:00:00Z", "2026-11-12T21:00:00Z");
    let at1 = iso_ms(first_run).unwrap();
    let at2 = iso_ms(second_run).unwrap();
    let store = cursor_store(h);
    cursor_run(&store, first_run, 100);
    let first = scan(h, &["cursor"], None);
    assert_eq!(clock(&first, "cursor"), current(at1));

    let chat = h.join(".cursor/chats/project/chat/store.db");
    fs::create_dir_all(chat.parent().unwrap()).unwrap();
    Connection::open(&chat)
        .unwrap()
        .execute_batch("CREATE TABLE blobs (id TEXT, data BLOB); CREATE TABLE meta (key TEXT, value TEXT);")
        .unwrap();
    touched(&chat, now_ms() - HOUR);
    let transcript = write(
        &h.join(".cursor/projects/project/agent-transcripts/transcript-one.jsonl"),
        "{\"role\":\"user\",\"content\":\"a chat without token counts\"}\n",
    );
    touched(&transcript, now_ms() - HOUR);
    let quiet = scan(h, &["cursor"], None);
    assert_eq!(
        quiet["discovery"]["kinds"]["cursor"]["unmeasuredFiles"].as_u64(),
        Some(1)
    );
    assert_eq!(clock(&quiet, "cursor"), current(at1));
    let inputs: u64 = quiet["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["i"].as_u64().unwrap())
        .sum();
    assert_eq!(inputs, 100);

    cursor_run(&store, second_run, 220);
    let grown = scan(h, &["cursor"], Some(&quiet));
    assert_eq!(clock(&grown, "cursor"), current(at2));
}

fn torn_omp_event(at: i64) -> String {
    format!(
        "{{\"type\":\"message\",\"timestamp\":{at},\"message\":{{\"role\":\"assistant\",\
         \"content\":[{{\"type\":\"text\",\"text\":\"a long answer cut mid-wri"
    )
}

const TORN_OMP_REST: &str = "ting\"}],\"model\":\"fixture-model\",\
    \"usage\":{\"input\":220,\"output\":30,\"cacheRead\":0,\"cacheWrite\":0}}}";

#[test]
fn an_unreadable_omp_usage_append_is_unknown_and_retained() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 6 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let log = write(
        &h.join(".omp/agent/sessions/2026-11-20T10-00-00_fixture.jsonl"),
        &omp_event(at1, true),
    );
    let first = scan(h, &["omp"], None);
    assert_eq!(clock(&first, "omp"), current(at1));

    let torn = torn_omp_event(at2);
    let mut text = fs::read_to_string(&log).unwrap();
    text.push_str(&torn);
    fs::write(&log, text).unwrap();
    let unread = scan(h, &["omp"], Some(&first));
    assert_eq!(clock(&unread, "omp"), ("unknown".into(), Some(at1), Some(at1), false));
    assert_eq!(unread["kinds"]["omp"]["unreadUsage"], true);
    assert_eq!(
        unread["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        100
    );

    let again = scan(h, &["omp"], Some(&unread));
    assert_eq!(clock(&again, "omp"), ("unknown".into(), Some(at1), Some(at1), false));
    assert_eq!(again["kinds"]["omp"]["unreadUsage"], true);
    assert!(again["rows"].as_array().unwrap().is_empty());

    let mut text = fs::read_to_string(&log).unwrap();
    text.push_str(TORN_OMP_REST);
    text.push('\n');
    fs::write(&log, text).unwrap();
    let repaired = scan(h, &["omp"], Some(&again));
    assert_eq!(clock(&repaired, "omp"), current(at2));
    assert!(repaired["kinds"]["omp"].get("unreadUsage").is_none());
    assert_eq!(
        repaired["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        320
    );
}

#[cfg(unix)]
#[test]
fn cursor_unread_wal_is_incomplete_and_retried() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (first_run, second_run) = ("2026-11-11T21:00:00Z", "2026-11-12T21:00:00Z");
    let at1 = iso_ms(first_run).unwrap();
    let at2 = iso_ms(second_run).unwrap();
    let stage = h.join("stage");
    fs::create_dir_all(&stage).unwrap();
    let source = stage.join("index.db");
    let writer = Connection::open(&source).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
             CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
               finished_at TEXT, usage_json TEXT);",
        )
        .unwrap();
    for (stamp, input) in [(first_run, 100u64), (second_run, 220)] {
        writer
            .execute(
                "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
                rusqlite::params![
                    format!("run-{input}"),
                    stamp,
                    json!({"inputTokens":input,"outputTokens":20,"cacheReadTokens":0,
                           "cacheWriteTokens":0,"totalTokens":input + 20})
                    .to_string()
                ],
            )
            .unwrap();
        if input == 100 {
            writer.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        }
    }
    let store = h.join(".cursor/projects/project/sdk-agent-store/store/index.db");
    fs::create_dir_all(store.parent().unwrap()).unwrap();
    let wal = |path: &Path| PathBuf::from(format!("{}-wal", path.display()));
    fs::copy(&source, &store).unwrap();
    fs::copy(wal(&source), wal(&store)).unwrap();
    drop(writer);
    fs::remove_dir_all(&stage).ok();

    fs::set_permissions(store.parent().unwrap(), fs::Permissions::from_mode(0o555)).unwrap();
    let blind = scan(h, &["cursor"], None);
    assert_eq!(blind["kinds"]["cursor"]["walUnread"], true);
    assert_eq!(clock(&blind, "cursor"), ("unknown".into(), Some(at1), Some(at1), false));
    assert_eq!(
        blind["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        100
    );

    fs::set_permissions(store.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
    let retried = scan(h, &["cursor"], Some(&blind));
    assert!(retried["kinds"]["cursor"].get("walUnread").is_none());
    assert_eq!(clock(&retried, "cursor"), current(at2));
    assert_eq!(
        retried["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        320
    );
}

#[test]
fn zcode_unread_wal_is_incomplete_coverage() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = 1_794_430_860_000i64;
    let db = zcode_db(h);
    let writer = Connection::open(&db).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
             INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', 1794430860000, 100, 20, 0, 0);
             PRAGMA wal_checkpoint(TRUNCATE);
             INSERT INTO model_usage VALUES ('s', 'fixture-model', 'fixture-provider', 1794517260000, 220, 30, 0, 0);",
        )
        .unwrap();
    let answer = scan_with(h, &["zcode"], None, json!({"immutableSqlite": true}));
    assert_eq!(answer["kinds"]["zcode"]["walUnread"], true);
    assert_eq!(clock(&answer, "zcode"), ("unknown".into(), Some(at1), Some(at1), false));
    drop(writer);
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

#[test]
fn an_untimed_antigravity_step_is_counted_without_a_usage_date() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = h.join(".gemini/antigravity/conversations/fixture.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    let metadata = [
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(9, &[field_number(2, 100), field_number(3, 20)].concat()),
    ]
    .concat();
    connection
        .execute("INSERT INTO steps VALUES (1, ?1)", [metadata])
        .unwrap();
    drop(connection);

    let first = scan(h, &["antigravity"], None);
    assert_eq!(
        first["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        100
    );
    assert_eq!(first["kinds"]["antigravity"]["estimatedClock"], true);
    assert_eq!(clock(&first, "antigravity"), ("unknown".into(), None, None, true));

    touched(&db, now_ms() + 50 * 60 * 1000);
    let moved = scan(h, &["antigravity"], None);
    assert_eq!(clock(&moved, "antigravity"), ("unknown".into(), None, None, true));
    assert_eq!(
        moved["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        100
    );
}

#[test]
fn an_omp_tear_inside_content_and_a_joined_record_are_both_accounted_for() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 6 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 4 * HOUR) / 1000 * 1000;
    let at3 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let log = h.join(".omp/agent/sessions/2026-11-20T10-00-00_fixture.jsonl");
    let mut bytes = omp_event(at1, true).into_bytes();
    bytes.extend_from_slice(
        format!(
            "{{\"type\":\"message\",\"timestamp\":{at2},\"message\":{{\"role\":\"assistant\",\
             \"content\":[{{\"type\":\"text\",\"text\":\"an emoji "
        )
        .as_bytes(),
    );
    bytes.extend_from_slice(&[0xF0, 0x9F]);
    bytes.extend_from_slice(
        json!({"type":"message","timestamp":at3,
               "message":{"role":"assistant","model":"fixture-model",
                          "usage":{"input":330,"output":40,"cacheRead":0,"cacheWrite":0}}})
        .to_string()
        .as_bytes(),
    );
    bytes.push(b'\n');
    write(&log, "");
    fs::write(&log, bytes).unwrap();

    let first = scan(h, &["omp"], None);
    assert_eq!(clock(&first, "omp"), ("unknown".into(), Some(at3), Some(at3), false));
    assert_eq!(first["kinds"]["omp"]["unreadUsage"], true);
    assert_eq!(
        first["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        430
    );

    let again = scan(h, &["omp"], Some(&first));
    assert_eq!(clock(&again, "omp"), ("unknown".into(), Some(at3), Some(at3), false));
    assert_eq!(again["kinds"]["omp"]["unreadUsage"], true);
    assert!(again["rows"].as_array().unwrap().is_empty());
}

#[test]
fn omp_tears_before_role_are_unread_even_with_a_joined_user_record() {
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    for (prefix, unread) in [
        (r#"{"type":"message","id":"fixture","message":{"ro"#, true),
        (r#"{"type":"message","id":"fixture","message":{"role":"ass"#, true),
        (
            r#"{"type":"message","id":"fixture","message":{"role":"user","content":"torn"#,
            false,
        ),
        (
            r#"{"type":"message","id":"fixture","message":{"role":"toolResult","content":"torn"#,
            false,
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let log = home
            .path()
            .join(".omp/agent/sessions/2026-11-20T10-00-00_fixture.jsonl");
        write(
            &log,
            &format!(
                "{}{prefix}{{\"type\":\"message\",\"message\":{{\"role\":\"user\"}}}}\n",
                omp_event(at, true),
            ),
        );
        let result = scan(home.path(), &["omp"], None);
        assert_eq!(result["kinds"]["omp"]["unreadUsage"].as_bool().unwrap_or(false), unread);
        assert_eq!(
            clock(&result, "omp"),
            (
                if unread { "unknown" } else { "current" }.into(),
                Some(at),
                Some(at),
                !unread
            ),
        );
    }
}

#[test]
fn an_estimated_antigravity_date_is_disclosed_across_unchanged_rescans() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = h.join(".gemini/antigravity/conversations/fixture.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    let timed = [
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(8, &field_number(1, 1_794_430_860)),
        field_bytes(9, &[field_number(2, 100), field_number(3, 20)].concat()),
        field_bytes(11, b"call-timed"),
    ]
    .concat();
    let untimed = [
        field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
        field_bytes(9, &[field_number(2, 220), field_number(3, 30)].concat()),
        field_bytes(11, b"call-untimed"),
    ]
    .concat();
    connection.execute("INSERT INTO steps VALUES (1, ?1)", [timed]).unwrap();
    connection
        .execute("INSERT INTO steps VALUES (2, ?1)", [untimed])
        .unwrap();
    drop(connection);
    let timed_at = 1_794_430_860_000i64;

    let first = scan(h, &["antigravity"], None);
    assert_eq!(
        first["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>(),
        320
    );
    assert_eq!(clock(&first, "antigravity"), current(timed_at));
    assert_eq!(first["kinds"]["antigravity"]["estimatedClock"], true);

    let again = scan(h, &["antigravity"], Some(&first));
    assert_eq!(clock(&again, "antigravity"), current(timed_at));
    assert_eq!(again["kinds"]["antigravity"]["estimatedClock"], true);
    assert!(again["rows"].as_array().unwrap().is_empty());
}

fn oversized_omp_line(prefix: &str, suffix: &str) -> String {
    let pad_len = aac_usage::collector::MAX_LINE_BYTES + 256;
    let mut line = String::with_capacity(prefix.len() + pad_len + suffix.len() + 1);
    line.push_str(prefix);
    for _ in 0..pad_len {
        line.push('x');
    }
    line.push_str(suffix);
    line.push('\n');
    line
}

fn omp_input_total(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["k"] == "omp")
        .map(|r| r["i"].as_u64().unwrap())
        .sum()
}

#[test]
fn oversized_omp_tool_result_leaves_the_file_complete() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_toolresult.jsonl");
    let mut content = String::new();
    content.push_str(&omp_event(at1, true));
    content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"tr1","parentId":"p1","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","toolCallId":"call-1","content":""#,
        r#""}}"#,
    ));
    content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"u1","timestamp":"2026-11-24T00:40:48Z","message":{"role":"user","content":""#,
        r#""}}"#,
    ));
    content.push_str(&oversized_omp_line(
        r#"{"type":"session","id":"s1","cwd":"/work","extra":""#,
        r#""}"#,
    ));
    content.push_str(&omp_event(at2, true));
    write(&log, &content);
    touched(&log, at2);

    let answer = scan(h, &["omp"], None);
    assert!(answer["kinds"]["omp"].get("partial").is_none(), "{answer}");
    assert_eq!(clock(&answer, "omp"), current(at2), "{answer}");
    assert_eq!(omp_input_total(&answer), 200);
    let key = aac_usage::util::filekey("omp", &log);
    let print = &answer["kinds"]["omp"]["fingerprints"][&key];
    assert!(print.get("usageSkipped").is_none(), "{print}");
}

#[test]
fn oversized_omp_assistant_line_still_flags_skipped() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_assistant.jsonl");
    let mut content = String::new();
    content.push_str(&omp_event(at, true));
    content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"a1","timestamp":"2026-11-24T00:40:47Z","message":{"role":"assistant","content":""#,
        r#"","usage":{"input":50,"output":5,"cacheRead":0,"cacheWrite":0}}}"#,
    ));
    write(&log, &content);
    touched(&log, at);

    let key = aac_usage::util::filekey("omp", &log);
    let first = scan(h, &["omp"], None);
    assert_eq!(first["kinds"]["omp"]["partial"], true, "{first}");
    assert_eq!(clock(&first, "omp"), ("unknown".into(), Some(at), Some(at), false));
    assert_eq!(first["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true);
    assert_eq!(omp_input_total(&first), 100);

    let second = scan(h, &["omp"], Some(&first));
    assert_eq!(second["kinds"]["omp"]["partial"], true, "{second}");
    assert_eq!(second["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true);
    assert_eq!(omp_input_total(&second), 0);

    for (prefix, expect_skipped) in [
        (
            r#"{"type":"message","message":{"role":"toolResult","content":"x"#,
            false,
        ),
        (r#"{"type":"message","message":{"role":"user","content":"x"#, false),
        (r#"{"type":"session","id":"1","payload":"x"#, false),
        (r#"{"type":"message","message":{"role":"assistant","content":"x"#, true),
        (
            r#"{"type":"message","message":{"content":"\"role\":\"toolResult\"","role":"assistant""#,
            true,
        ),
        (
            r#"{"type":"message","message":{"content":"\"role\":\"toolResult\" and very long..."#,
            true,
        ),
        (r#"{"type":"message","message":{"ro"#, true),
        (r#"{"type":"message","message":{"role":"ass"#, true),
        (
            r#"{"type":"message","message":{"role":"\u0061ssistant","content":"x"#,
            true,
        ),
        (r#"{"payload":"x"#, true),
    ] {
        let mut collector = aac_usage::collector::Collector::new(0, 10.0, Default::default());
        collector.pending.entry("omp".to_string()).or_default().insert(
            "k".to_string(),
            aac_usage::util::Print::plain(1, 1, "h".into(), "t".into()),
        );
        aac_usage::read::note_oversized(&mut collector, "omp", "k", prefix.as_bytes());
        let skipped = collector.pending["omp"]["k"].usage_skipped == Some(true);
        assert_eq!(skipped, expect_skipped, "prefix: {prefix}");
    }
}

#[test]
fn unchanged_omp_file_with_old_usage_skipped_rereads_once_then_settles() {
    let now = now_ms() / 1000 * 1000;
    let old = now - 5 * 24 * HOUR;
    let cutoff = now - 3 * 24 * HOUR;
    let slot = (now as u64) / aac_usage::collector::SETTLED_CHECK_MS;

    let run_with_prints = |home: &Path, omp_prints: Value| -> Value {
        let body = json!({
            "kinds": ["omp"],
            "minDateMs": 0,
            "deadlineMs": 60000,
            "presence": false,
            "fingerprints": {
                "_store": {
                    "settledBefore": {"omp": cutoff},
                    "settledSlot": slot,
                },
                "omp": omp_prints,
            }
        });
        let req = protocol::parse_request(body.to_string().as_bytes()).unwrap();
        let env = Env::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, home, &env)
    };

    let build_old_print = |path: &Path| -> (String, Value) {
        let key = aac_usage::util::filekey("omp", path);
        let mut print = aac_usage::util::fingerprint(path).unwrap();
        print.path_key = Some(key.clone());
        print.file_identity = aac_usage::fsx::identity(path).map(|(d, i)| format!("{d:x}:{i:x}"));
        print.newest_usage_ms = Some(old);
        print.usage_clock = true;
        print.usage_skipped = Some(true);
        (key, serde_json::to_value(&print).unwrap())
    };

    let tool_home = tempfile::tempdir().unwrap();
    let tool_log = tool_home
        .path()
        .join(".omp/agent/sessions/2026-11-20T00-40-00_legacy-toolresult.jsonl");
    write(
        &tool_log,
        &(omp_event(old, true)
            + &oversized_omp_line(
                r#"{"type":"message","id":"tr-old","timestamp":"2026-11-20T00:40:47Z","message":{"role":"toolResult","content":""#,
                r#""}}"#,
            )),
    );
    touched(&tool_log, old);
    let (tool_key, tool_old_print) = build_old_print(&tool_log);

    let pass1 = run_with_prints(tool_home.path(), json!({ &tool_key: tool_old_print }));
    assert_eq!(omp_input_total(&pass1), 100, "{pass1}");
    assert!(pass1["kinds"]["omp"].get("partial").is_none(), "{pass1}");
    assert_eq!(clock(&pass1, "omp"), current(old), "{pass1}");
    assert!(
        pass1["kinds"]["omp"]["fingerprints"][&tool_key]
            .get("usageSkipped")
            .is_none(),
        "{pass1}"
    );

    assert!(aac_usage::collector::settled_print(
        &pass1["kinds"]["omp"]["fingerprints"][&tool_key],
        cutoff
    ));

    let pass2 = run_with_prints(tool_home.path(), pass1["kinds"]["omp"]["fingerprints"].clone());
    assert_eq!(omp_input_total(&pass2), 0, "{pass2}");
    assert!(pass2["kinds"]["omp"].get("partial").is_none(), "{pass2}");
    assert_eq!(clock(&pass2, "omp"), current(old), "{pass2}");
    assert_eq!(
        pass2["kinds"]["omp"]["fingerprints"][&tool_key]["settledCheckedSlot"], slot,
        "{pass2}"
    );

    let asst_home = tempfile::tempdir().unwrap();
    let asst_log = asst_home
        .path()
        .join(".omp/agent/sessions/2026-11-20T00-40-00_legacy-assistant.jsonl");
    write(
        &asst_log,
        &(omp_event(old, true)
            + &oversized_omp_line(
                r#"{"type":"message","id":"asst-old","timestamp":"2026-11-20T00:40:47Z","message":{"role":"assistant","content":""#,
                r#""}}"#,
            )),
    );
    touched(&asst_log, old);
    let (asst_key, asst_old_print) = build_old_print(&asst_log);

    let a1 = run_with_prints(asst_home.path(), json!({ &asst_key: asst_old_print }));
    assert_eq!(omp_input_total(&a1), 100, "{a1}");
    assert_eq!(a1["kinds"]["omp"]["partial"], true, "{a1}");
    assert_eq!(a1["kinds"]["omp"]["fingerprints"][&asst_key]["usageSkipped"], true);

    let a2 = run_with_prints(asst_home.path(), a1["kinds"]["omp"]["fingerprints"].clone());
    assert_eq!(omp_input_total(&a2), 0, "{a2}");
    assert_eq!(a2["kinds"]["omp"]["partial"], true, "{a2}");
    assert_eq!(a2["kinds"]["omp"]["fingerprints"][&asst_key]["usageSkipped"], true);

    let a3 = run_with_prints(asst_home.path(), a2["kinds"]["omp"]["fingerprints"].clone());
    assert_eq!(omp_input_total(&a3), 0, "{a3}");
    assert_eq!(a3["kinds"]["omp"]["partial"], true, "{a3}");
    assert_eq!(a3["kinds"]["omp"]["fingerprints"][&asst_key]["usageSkipped"], true);
}

fn omp_usage_event(at: i64, id: &str, input: u64, output: u64) -> String {
    json!({
        "type": "message",
        "id": id,
        "timestamp": at,
        "message": {
            "role": "assistant",
            "model": "fixture-model",
            "provider": "fixture-provider",
            "usage": {"input": input, "output": output, "cacheRead": 0, "cacheWrite": 0}
        }
    })
    .to_string()
        + "\n"
}

fn omp_output_total(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["k"] == "omp")
        .map(|r| r["o"].as_u64().unwrap())
        .sum()
}

fn omp_file_input_total(answer: &Value, filekey: &str) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["k"] == "omp" && r["f"] == filekey)
        .map(|r| r["i"].as_u64().unwrap())
        .sum()
}

fn apply_store_prints(prior: &mut serde_json::Map<String, Value>, answer: &Value) {
    if let Some(fresh) = answer["kinds"]["omp"]["fingerprints"].as_object() {
        for (key, value) in fresh {
            let mut saved = value.clone();
            if let Some(obj) = saved.as_object_mut() {
                obj.remove("readFrom");
                if obj.get("readThrough").is_none_or(Value::is_null) {
                    obj.remove("readState");
                }
            }
            prior.insert(key.clone(), saved);
        }
    }
}

#[test]
fn m3_oversized_torn_omp_tool_result_recovers_or_stays_partial() {
    let at1 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let appended = omp_usage_event(at2, "a-joined", 700, 70);
    let torn_prefix = r#"{"type":"message","id":"tr1","parentId":"p1","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","toolCallId":"call-1","content":""#;

    let small_home = tempfile::tempdir().unwrap();
    let small_log = small_home
        .path()
        .join(".omp/agent/sessions/2026-11-24T00-40-00_torn-4k.jsonl");
    let mut small_content = omp_usage_event(at1, "a1", 100, 10);
    small_content.push_str(torn_prefix);
    small_content.push_str(&"x".repeat(4096));
    small_content.push_str(&appended);
    write(&small_log, &small_content);
    touched(&small_log, at2);
    let small_ans = scan(small_home.path(), &["omp"], None);
    assert_eq!(omp_input_total(&small_ans), 800, "{small_ans}");
    assert_eq!(omp_output_total(&small_ans), 80, "{small_ans}");
    assert!(small_ans["kinds"]["omp"].get("partial").is_none(), "{small_ans}");
    assert!(clock(&small_ans, "omp").3, "{small_ans}");

    let big_home = tempfile::tempdir().unwrap();
    let big_log = big_home
        .path()
        .join(".omp/agent/sessions/2026-11-24T00-40-00_torn-big.jsonl");
    let mut big_content = omp_usage_event(at1, "a1", 100, 10);
    big_content.push_str(torn_prefix);
    big_content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    big_content.push_str(&appended);
    write(&big_log, &big_content);
    touched(&big_log, at2);
    let big_key = aac_usage::util::filekey("omp", &big_log);

    let cold = scan(big_home.path(), &["omp"], None);
    let cold_complete = clock(&cold, "omp").3 && cold["kinds"]["omp"].get("partial").is_none();
    if cold_complete {
        assert_eq!(omp_input_total(&cold), 800, "{cold}");
        assert_eq!(omp_output_total(&cold), 80, "{cold}");
    } else {
        assert_eq!(cold["kinds"]["omp"]["partial"], true, "{cold}");
        assert_eq!(
            cold["kinds"]["omp"]["fingerprints"][&big_key]["usageSkipped"], true,
            "{cold}"
        );
    }
    assert_eq!(omp_input_total(&cold), 800, "{cold}");
    assert_eq!(omp_output_total(&cold), 80, "{cold}");

    let mut legacy_print = aac_usage::util::fingerprint(&big_log).unwrap();
    legacy_print.path_key = Some(big_key.clone());
    legacy_print.file_identity = aac_usage::fsx::identity(&big_log).map(|(d, i)| format!("{d:x}:{i:x}"));
    legacy_print.newest_usage_ms = Some(at1);
    legacy_print.usage_clock = true;
    legacy_print.usage_skipped = Some(true);
    let r72_req = protocol::parse_request(
        json!({
            "kinds": ["omp"],
            "minDateMs": 0,
            "deadlineMs": 60000,
            "presence": false,
            "fingerprints": {
                "omp": { &big_key: serde_json::to_value(&legacy_print).unwrap() }
            }
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let env = Env::from([
        ("HOME".into(), big_home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let repaired = protocol::scan(&r72_req, big_home.path(), &env);
    assert_eq!(omp_input_total(&repaired), 800, "{repaired}");
    assert_eq!(omp_output_total(&repaired), 80, "{repaired}");

    let ambig_home = tempfile::tempdir().unwrap();
    let ambig_log = ambig_home
        .path()
        .join(".omp/agent/sessions/2026-11-24T00-40-00_torn-ambig.jsonl");
    let mut ambig_content = omp_usage_event(at1, "a1", 100, 10);
    ambig_content.push_str(torn_prefix);
    ambig_content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    ambig_content.push_str(omp_usage_event(at2, "a-mid", 300, 30).trim_end());
    ambig_content.push_str(&appended);
    write(&ambig_log, &ambig_content);
    touched(&ambig_log, at2);
    let ambig_key = aac_usage::util::filekey("omp", &ambig_log);
    let ambig = scan(ambig_home.path(), &["omp"], None);
    assert_eq!(ambig["kinds"]["omp"]["partial"], true, "{ambig}");
    assert!(!clock(&ambig, "omp").3, "{ambig}");
    assert_eq!(
        ambig["kinds"]["omp"]["fingerprints"][&ambig_key]["usageSkipped"], true,
        "{ambig}"
    );
    assert_eq!(
        ambig["kinds"]["omp"]["fingerprints"][&ambig_key]["ompOversizedChecked"], true,
        "{ambig}"
    );
}

#[test]
fn m4_slow_legacy_omp_reread_resumes_and_does_not_starve_sibling() {
    let now = now_ms() / 1000 * 1000;
    let at_large = now - HOUR;
    let at_sib1 = now - 2 * HOUR;
    let at_sib2 = now - 3 * HOUR;

    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let legacy_log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_legacy-multi.jsonl");
    let mut legacy_content = omp_usage_event(at_large, "a-legacy", 100, 10);
    for idx in 0..4 {
        legacy_content.push_str(&oversized_omp_line(
            &format!(
                r#"{{"type":"message","id":"tr-{idx}","timestamp":"2026-11-24T00:40:4{idx}Z","message":{{"role":"toolResult","content":""#
            ),
            r#""}}"#,
        ));
    }
    write(&legacy_log, &legacy_content);
    touched(&legacy_log, at_large);

    let sib1_log = h.join(".omp/agent/sessions/2026-11-24T00-20-00_sibling-1.jsonl");
    write(&sib1_log, &omp_usage_event(at_sib1, "a-sib1", 700, 70));
    touched(&sib1_log, at_sib1);

    let legacy_key = aac_usage::util::filekey("omp", &legacy_log);
    let sib1_key = aac_usage::util::filekey("omp", &sib1_log);
    let mut legacy_print = aac_usage::util::fingerprint(&legacy_log).unwrap();
    legacy_print.path_key = Some(legacy_key.clone());
    legacy_print.file_identity = aac_usage::fsx::identity(&legacy_log).map(|(d, i)| format!("{d:x}:{i:x}"));
    legacy_print.newest_usage_ms = Some(at_large);
    legacy_print.usage_clock = true;
    legacy_print.usage_skipped = Some(true);

    let mut store_prints = serde_json::Map::new();
    store_prints.insert(legacy_key.clone(), serde_json::to_value(&legacy_print).unwrap());

    let run_budgeted = |prints: &serde_json::Map<String, Value>, line_budget: Option<u64>, deadline_ms: u64| -> Value {
        let mut req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": deadline_ms,
                "presence": false,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints.clone()),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        req.line_budget = line_budget;
        let env = Env::from([
            ("HOME".into(), h.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, h, &env)
    };

    let pass1 = run_budgeted(&store_prints, Some(3), 60000);
    assert_eq!(omp_file_input_total(&pass1, &sib1_key), 700, "{pass1}");
    assert!(
        pass1["kinds"]["omp"]["fingerprints"].get(&sib1_key).is_some(),
        "{pass1}"
    );
    assert_eq!(omp_file_input_total(&pass1, &legacy_key), 0, "{pass1}");
    let through1 = pass1["kinds"]["omp"]["fingerprints"][&legacy_key]["readThrough"]
        .as_u64()
        .expect("pass1 should save resumable readThrough for legacy omp file");
    assert!(through1 > 0 && through1 < legacy_print.size, "{pass1}");
    assert_eq!(
        pass1["kinds"]["omp"]["fingerprints"][&legacy_key]["usageSkipped"], true,
        "{pass1}"
    );
    assert_eq!(pass1["kinds"]["omp"]["partial"], true, "{pass1}");
    apply_store_prints(&mut store_prints, &pass1);

    let sib2_log = h.join(".omp/agent/sessions/2026-11-24T00-10-00_sibling-2.jsonl");
    write(&sib2_log, &omp_usage_event(at_sib2, "a-sib2", 50, 5));
    touched(&sib2_log, at_sib2);
    let sib2_key = aac_usage::util::filekey("omp", &sib2_log);

    let pass2 = run_budgeted(&store_prints, Some(2), 60000);
    assert_eq!(omp_file_input_total(&pass2, &sib2_key), 50, "{pass2}");
    assert!(
        pass2["kinds"]["omp"]["fingerprints"].get(&sib2_key).is_some(),
        "{pass2}"
    );
    assert_eq!(omp_file_input_total(&pass2, &legacy_key), 0, "{pass2}");
    let through2 = pass2["kinds"]["omp"]["fingerprints"][&legacy_key]["readThrough"]
        .as_u64()
        .expect("pass2 should advance resumable readThrough");
    assert!(through2 > through1 && through2 < legacy_print.size, "{pass2}");
    assert_eq!(
        pass2["kinds"]["omp"]["fingerprints"][&legacy_key]["readFrom"].as_u64(),
        Some(through1),
        "{pass2}"
    );
    apply_store_prints(&mut store_prints, &pass2);

    let pass3 = run_budgeted(&store_prints, None, 60000);
    assert_eq!(omp_file_input_total(&pass3, &legacy_key), 0, "{pass3}");
    assert_eq!(
        pass3["kinds"]["omp"]["fingerprints"][&legacy_key]["readFrom"].as_u64(),
        Some(through2),
        "{pass3}"
    );
    assert!(
        pass3["kinds"]["omp"]["fingerprints"][&legacy_key]
            .get("readThrough")
            .is_none(),
        "{pass3}"
    );
    assert!(
        pass3["kinds"]["omp"]["fingerprints"][&legacy_key]
            .get("usageSkipped")
            .is_none(),
        "{pass3}"
    );
    assert!(pass3["kinds"]["omp"].get("partial").is_none(), "{pass3}");
    assert_eq!(clock(&pass3, "omp"), current(at_large), "{pass3}");
    apply_store_prints(&mut store_prints, &pass3);

    let pass4 = run_budgeted(&store_prints, None, 60000);
    assert_eq!(omp_input_total(&pass4), 0, "{pass4}");
    assert!(pass4["kinds"]["omp"].get("partial").is_none(), "{pass4}");
    assert_eq!(clock(&pass4, "omp"), current(at_large), "{pass4}");

    let huge_home = tempfile::tempdir().unwrap();
    let hh = huge_home.path();
    let huge_log = hh.join(".omp/agent/sessions/2026-11-24T00-40-00_legacy-710m.jsonl");
    fs::create_dir_all(huge_log.parent().unwrap()).unwrap();
    {
        use std::io::Write;
        let mut writer = std::io::BufWriter::new(fs::File::create(&huge_log).unwrap());
        writer
            .write_all(omp_usage_event(at_large, "a-huge", 100, 10).as_bytes())
            .unwrap();
        let tr_line = oversized_omp_line(
            r#"{"type":"message","id":"tr-huge","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","content":""#,
            r#""}}"#,
        );
        for _ in 0..84 {
            writer.write_all(tr_line.as_bytes()).unwrap();
        }
        writer.flush().unwrap();
    }
    touched(&huge_log, at_large);

    let huge_sib = hh.join(".omp/agent/sessions/2026-11-24T00-20-00_sibling-huge.jsonl");
    write(&huge_sib, &omp_usage_event(at_sib1, "a-hsib", 700, 70));
    touched(&huge_sib, at_sib1);

    let huge_key = aac_usage::util::filekey("omp", &huge_log);
    let huge_sib_key = aac_usage::util::filekey("omp", &huge_sib);
    let mut huge_print = aac_usage::util::fingerprint(&huge_log).unwrap();
    huge_print.path_key = Some(huge_key.clone());
    huge_print.file_identity = aac_usage::fsx::identity(&huge_log).map(|(d, i)| format!("{d:x}:{i:x}"));
    huge_print.newest_usage_ms = Some(at_large);
    huge_print.usage_clock = true;
    huge_print.usage_skipped = Some(true);

    let huge_req = protocol::parse_request(
        json!({
            "kinds": ["omp"],
            "minDateMs": 0,
            "deadlineMs": 1000,
            "presence": false,
            "fingerprints": {
                "_store": {"incremental": true},
                "omp": { &huge_key: serde_json::to_value(&huge_print).unwrap() },
            }
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let huge_env = Env::from([
        ("HOME".into(), hh.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let huge_pass1 = protocol::scan(&huge_req, hh, &huge_env);
    assert_eq!(omp_file_input_total(&huge_pass1, &huge_sib_key), 700, "{huge_pass1}");
    assert!(
        huge_pass1["kinds"]["omp"]["fingerprints"].get(&huge_sib_key).is_some(),
        "{huge_pass1}"
    );
}

#[test]
fn an_appended_copy_of_the_last_omp_turn_adds_nothing_and_a_mark_of_an_older_version_is_read_whole() {
    let turn = |id: &str, at: i64, started: i64, input: u64| {
        json!({"type": "message", "id": id, "timestamp": at,
            "message": {"role": "assistant", "model": "fixture-model", "provider": "fixture-provider",
                "timestamp": started,
                "usage": {"input": input, "output": 1, "cacheRead": 0, "cacheWrite": 0}}})
        .to_string()
            + "\n"
    };
    for older in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let at = (now_ms() - 3 * HOUR) / 1000 * 1000;
        let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_copied.jsonl");
        write(
            &log,
            &(turn("a1", at, at - 5_000, 100) + &turn("a2", at + 9_000, at + 1, 60)),
        );
        let size = fs::metadata(&log).unwrap().len();
        let scan = |prints: &serde_json::Map<String, Value>| {
            let req = protocol::parse_request(
                json!({"kinds": ["omp"], "minDateMs": 0, "deadlineMs": 60000, "presence": false, "messages": false,
                    "fingerprints": {"_store": {"incremental": true}, "omp": prints}})
                .to_string()
                .as_bytes(),
            )
            .unwrap();
            let env = Env::from([
                ("HOME".into(), h.to_string_lossy().into_owned()),
                ("PATH".into(), String::new()),
            ]);
            protocol::scan(&req, h, &env)
        };
        let mut prints = serde_json::Map::new();
        let first = scan(&prints);
        assert_eq!(omp_input_total(&first), 160, "{first}");
        apply_store_prints(&mut prints, &first);
        let key = prints.keys().next().expect("the session file").clone();
        if older {
            let parser = prints[&key]["appendState"]["parser"].as_object_mut().expect("parser");
            assert!(parser.remove("ompLast").is_some());
        }
        use std::io::Write;
        fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(
                (turn("a2-copy", at + 60_000, at + 1, 60) + &turn("a3", at + 90_000, at + 70_000, 60)).as_bytes(),
            )
            .unwrap();
        let second = scan(&prints);
        let from = second["kinds"]["omp"]["fingerprints"][&key]["readFrom"].as_u64();
        if older {
            assert_eq!((from, omp_input_total(&second)), (None, 220), "{second}");
        } else {
            assert_eq!((from, omp_input_total(&second)), (Some(size), 60), "{second}");
        }
    }
}

#[test]
fn l1_hours_only_append_preserves_genuine_omp_usage_skipped() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_append-asst.jsonl");
    let mut content = omp_usage_event(at1, "a1", 100, 10);
    content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"a-big","timestamp":"2026-11-24T00:40:47Z","message":{"role":"assistant","content":""#,
        r#"","usage":{"input":900,"output":90,"cacheRead":0,"cacheWrite":0}}}"#,
    ));
    write(&log, &content);
    touched(&log, at1);
    let key = aac_usage::util::filekey("omp", &log);
    let size1 = fs::metadata(&log).unwrap().len();

    let scan_inc = |prints: serde_json::Map<String, Value>| -> Value {
        let req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": 60000,
                "presence": false,
                "messages": false,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let env = Env::from([
            ("HOME".into(), h.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, h, &env)
    };

    let mut store_prints = serde_json::Map::new();
    let first = scan_inc(store_prints.clone());
    assert_eq!(omp_input_total(&first), 100, "{first}");
    assert_eq!(first["kinds"]["omp"]["partial"], true, "{first}");
    assert!(!clock(&first, "omp").3, "{first}");
    assert_eq!(
        first["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true,
        "{first}"
    );
    assert_eq!(
        first["kinds"]["omp"]["fingerprints"][&key]["ompOversizedChecked"], true,
        "{first}"
    );
    assert!(
        first["kinds"]["omp"]["fingerprints"][&key].get("appendState").is_some(),
        "{first}"
    );
    apply_store_prints(&mut store_prints, &first);

    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new().append(true).open(&log).unwrap();
        file.write_all(omp_usage_event(at2, "a2", 60, 6).as_bytes()).unwrap();
    }
    touched(&log, at2);

    let second = scan_inc(store_prints.clone());
    assert_eq!(omp_input_total(&second), 60, "{second}");
    assert_eq!(
        second["kinds"]["omp"]["fingerprints"][&key]["readFrom"].as_u64(),
        Some(size1),
        "{second}"
    );
    assert_eq!(second["kinds"]["omp"]["partial"], true, "{second}");
    assert!(!clock(&second, "omp").3, "{second}");
    assert_eq!(
        second["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true,
        "{second}"
    );
    assert_eq!(
        second["kinds"]["omp"]["fingerprints"][&key]["ompOversizedChecked"], true,
        "{second}"
    );
    apply_store_prints(&mut store_prints, &second);

    let third = scan_inc(store_prints.clone());
    assert_eq!(omp_input_total(&third), 0, "{third}");
    assert_eq!(third["kinds"]["omp"]["partial"], true, "{third}");
    assert!(!clock(&third, "omp").3, "{third}");
    assert_eq!(
        third["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true,
        "{third}"
    );
    assert_eq!(
        third["kinds"]["omp"]["fingerprints"][&key]["ompOversizedChecked"], true,
        "{third}"
    );
    apply_store_prints(&mut store_prints, &third);

    write(
        &log,
        &(omp_usage_event(at1, "a1", 100, 10) + &omp_usage_event(at2, "a2", 60, 6)),
    );
    touched(&log, at2 + 1000);

    let fourth = scan_inc(store_prints);
    assert_eq!(omp_input_total(&fourth), 160, "{fourth}");
    assert!(
        fourth["kinds"]["omp"]["fingerprints"][&key].get("readFrom").is_none(),
        "{fourth}"
    );
    assert!(fourth["kinds"]["omp"].get("partial").is_none(), "{fourth}");
    assert!(clock(&fourth, "omp").3, "{fourth}");
    assert!(
        fourth["kinds"]["omp"]["fingerprints"][&key]
            .get("usageSkipped")
            .is_none(),
        "{fourth}"
    );
}

#[test]
fn m4_resumed_legacy_omp_repair_recovers_torn_reply_and_preserves_assistant_warning() {
    let now = now_ms() / 1000 * 1000;
    let at1 = now - 3 * HOUR;
    let at2 = now - 2 * HOUR;

    let torn_home = tempfile::tempdir().unwrap();
    let th = torn_home.path();
    let torn_log = th.join(".omp/agent/sessions/2026-11-24T00-40-00_legacy-torn-resume.jsonl");
    let mut torn_content = omp_usage_event(at1, "a-base", 100, 10);
    torn_content.push_str(
        r#"{"type":"message","id":"tr-torn","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","content":"{prefix "#,
    );
    torn_content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    torn_content.push_str(&omp_usage_event(at2, "a-hidden", 700, 70));
    torn_content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"tr-clean","timestamp":"2026-11-24T00:40:48Z","message":{"role":"toolResult","content":""#,
        r#""}}"#,
    ));
    write(&torn_log, &torn_content);
    touched(&torn_log, at2);

    let torn_key = aac_usage::util::filekey("omp", &torn_log);
    let mut torn_print = aac_usage::util::fingerprint(&torn_log).unwrap();
    torn_print.path_key = Some(torn_key.clone());
    torn_print.file_identity = aac_usage::fsx::identity(&torn_log).map(|(d, i)| format!("{d:x}:{i:x}"));
    torn_print.newest_usage_ms = Some(at1);
    torn_print.usage_clock = true;
    torn_print.usage_skipped = Some(true);

    let run_scan = |home: &Path, prints: &serde_json::Map<String, Value>, line_budget: Option<u64>| -> Value {
        let mut req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": 60000,
                "presence": false,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints.clone()),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        req.line_budget = line_budget;
        let env = Env::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, home, &env)
    };

    let mut torn_store = serde_json::Map::new();
    torn_store.insert(torn_key.clone(), serde_json::to_value(&torn_print).unwrap());

    let t1 = run_scan(th, &torn_store, Some(2));
    assert_eq!(omp_file_input_total(&t1, &torn_key), 0, "{t1}");
    let t_through = t1["kinds"]["omp"]["fingerprints"][&torn_key]["readThrough"]
        .as_u64()
        .expect("t1 should checkpoint after torn line");
    assert!(t_through > 0 && t_through < torn_print.size, "{t1}");
    assert_eq!(
        t1["kinds"]["omp"]["fingerprints"][&torn_key]["usageSkipped"], true,
        "{t1}"
    );
    apply_store_prints(&mut torn_store, &t1);

    let t2 = run_scan(th, &torn_store, None);
    assert_eq!(omp_file_input_total(&t2, &torn_key), 700, "{t2}");
    assert_eq!(
        t2["kinds"]["omp"]["fingerprints"][&torn_key]["readFrom"].as_u64(),
        Some(t_through),
        "{t2}"
    );
    assert!(
        t2["kinds"]["omp"]["fingerprints"][&torn_key]
            .get("readThrough")
            .is_none(),
        "{t2}"
    );
    assert!(
        t2["kinds"]["omp"]["fingerprints"][&torn_key]
            .get("usageSkipped")
            .is_none(),
        "{t2}"
    );
    assert!(t2["kinds"]["omp"].get("partial").is_none(), "{t2}");
    assert_eq!(clock(&t2, "omp"), current(at2), "{t2}");

    let asst_home = tempfile::tempdir().unwrap();
    let ah = asst_home.path();
    let asst_log = ah.join(".omp/agent/sessions/2026-11-24T00-40-00_legacy-asst-resume.jsonl");
    let mut asst_content = omp_usage_event(at1, "a-base", 100, 10);
    asst_content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"a-big","timestamp":"2026-11-24T00:40:47Z","message":{"role":"assistant","content":""#,
        r#""}}"#,
    ));
    asst_content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"tr-after","timestamp":"2026-11-24T00:40:48Z","message":{"role":"toolResult","content":""#,
        r#""}}"#,
    ));
    write(&asst_log, &asst_content);
    touched(&asst_log, at1);

    let asst_key = aac_usage::util::filekey("omp", &asst_log);
    let mut asst_print = aac_usage::util::fingerprint(&asst_log).unwrap();
    asst_print.path_key = Some(asst_key.clone());
    asst_print.file_identity = aac_usage::fsx::identity(&asst_log).map(|(d, i)| format!("{d:x}:{i:x}"));
    asst_print.newest_usage_ms = Some(at1);
    asst_print.usage_clock = true;
    asst_print.usage_skipped = Some(true);

    let mut asst_store = serde_json::Map::new();
    asst_store.insert(asst_key.clone(), serde_json::to_value(&asst_print).unwrap());

    let a1 = run_scan(ah, &asst_store, Some(2));
    assert_eq!(omp_file_input_total(&a1, &asst_key), 0, "{a1}");
    let a_through = a1["kinds"]["omp"]["fingerprints"][&asst_key]["readThrough"]
        .as_u64()
        .expect("a1 should checkpoint after oversized assistant line");
    assert_eq!(
        a1["kinds"]["omp"]["fingerprints"][&asst_key]["usageSkipped"], true,
        "{a1}"
    );
    assert!(
        a1["kinds"]["omp"]["fingerprints"][&asst_key]
            .get("ompOversizedChecked")
            .is_none(),
        "{a1}"
    );
    apply_store_prints(&mut asst_store, &a1);

    let a2 = run_scan(ah, &asst_store, None);
    assert_eq!(omp_file_input_total(&a2, &asst_key), 0, "{a2}");
    assert_eq!(
        a2["kinds"]["omp"]["fingerprints"][&asst_key]["readFrom"].as_u64(),
        Some(a_through),
        "{a2}"
    );
    assert!(
        a2["kinds"]["omp"]["fingerprints"][&asst_key]
            .get("readThrough")
            .is_none(),
        "{a2}"
    );
    assert_eq!(
        a2["kinds"]["omp"]["fingerprints"][&asst_key]["usageSkipped"], true,
        "{a2}"
    );
    assert_eq!(
        a2["kinds"]["omp"]["fingerprints"][&asst_key]["ompOversizedChecked"], true,
        "{a2}"
    );
    assert_eq!(a2["kinds"]["omp"]["partial"], true, "{a2}");
    apply_store_prints(&mut asst_store, &a2);

    let a3 = run_scan(ah, &asst_store, None);
    assert_eq!(omp_input_total(&a3), 0, "{a3}");
    assert_eq!(a3["kinds"]["omp"]["partial"], true, "{a3}");
    assert_eq!(
        a3["kinds"]["omp"]["fingerprints"][&asst_key]["usageSkipped"], true,
        "{a3}"
    );
}

#[test]
fn r75_omp_single_pass_legacy_repair_emits_recovered_message_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let torn_prefix = r#"{"type":"message","id":"tr1","parentId":"p1","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","toolCallId":"call-1","content":""#;
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_r75-single.jsonl");
    let mut content = omp_usage_event(at1, "a1", 100, 10);
    content.push_str(torn_prefix);
    content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    content.push_str(&omp_usage_event(at2, "a-joined", 700, 70));
    write(&log, &content);
    touched(&log, at2);
    let key = aac_usage::util::filekey("omp", &log);
    let mut legacy_print = aac_usage::util::fingerprint(&log).unwrap();
    legacy_print.path_key = Some(key.clone());
    legacy_print.file_identity = aac_usage::fsx::identity(&log).map(|(d, i)| format!("{d:x}:{i:x}"));
    legacy_print.newest_usage_ms = Some(at1);
    legacy_print.usage_clock = true;
    legacy_print.usage_skipped = Some(true);
    legacy_print.msg_through = Some(legacy_print.size);
    legacy_print.msg_head = aac_usage::util::head_digest(&log, legacy_print.size);
    let run = |prints: serde_json::Map<String, Value>| -> Value {
        let req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": 60000,
                "presence": false,
                "messages": true,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let env = Env::from([
            ("HOME".into(), h.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, h, &env)
    };
    let messages_of = |answer: &Value| -> Vec<Value> { answer["messages"].as_array().cloned().unwrap_or_default() };
    let mut store = serde_json::Map::new();
    store.insert(key.clone(), serde_json::to_value(&legacy_print).unwrap());
    let first = run(store.clone());
    assert_eq!(omp_input_total(&first), 800, "{first}");
    let first_messages = messages_of(&first);
    assert_eq!(
        first_messages.len(),
        1,
        "first messages: {first_messages:?} from {first}"
    );
    assert_eq!(first_messages[0]["i"].as_u64(), Some(700));
    assert!(
        first["kinds"]["omp"]["fingerprints"][&key]
            .get("usageSkipped")
            .is_none(),
        "{first}"
    );
    assert_eq!(
        first["kinds"]["omp"]["fingerprints"][&key]["msgThrough"].as_u64(),
        Some(legacy_print.size),
        "{first}"
    );
    apply_store_prints(&mut store, &first);
    let second = run(store);
    assert!(messages_of(&second).is_empty(), "{second}");
    assert_eq!(omp_input_total(&second), 0, "{second}");
}

#[test]
fn r75_omp_deferred_recovered_message_is_emitted_on_resume() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 4 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at3 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let torn_prefix = r#"{"type":"message","id":"tr-torn","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","content":"{prefix "#;
    let rec2 = omp_usage_event(at3, "a-rec-2", 300, 30);
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_r75-defer.jsonl");
    let mut content = omp_usage_event(at1, "a-base", 100, 10);
    content.push_str(torn_prefix);
    content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    content.push_str(&omp_usage_event(at2, "a-rec-1", 700, 70));
    content.push_str(torn_prefix);
    content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    content.push_str(&rec2);
    content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"tr-clean","timestamp":"2026-11-24T00:40:48Z","message":{"role":"toolResult","content":""#,
        r#""}}"#,
    ));
    let rec2_at = content.find(rec2.trim_end()).unwrap() as u64;
    write(&log, &content);
    touched(&log, at3);
    let key = aac_usage::util::filekey("omp", &log);
    let mut legacy_print = aac_usage::util::fingerprint(&log).unwrap();
    legacy_print.path_key = Some(key.clone());
    legacy_print.file_identity = aac_usage::fsx::identity(&log).map(|(d, i)| format!("{d:x}:{i:x}"));
    legacy_print.newest_usage_ms = Some(at1);
    legacy_print.usage_clock = true;
    legacy_print.usage_skipped = Some(true);
    legacy_print.msg_through = Some(legacy_print.size);
    legacy_print.msg_head = aac_usage::util::head_digest(&log, legacy_print.size);
    let run = |prints: &serde_json::Map<String, Value>, line_budget: Option<u64>| -> Value {
        let mut req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": 60000,
                "presence": false,
                "messages": true,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints.clone()),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        req.line_budget = line_budget;
        let env = Env::from([
            ("HOME".into(), h.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, h, &env)
    };
    let mut store = serde_json::Map::new();
    store.insert(key.clone(), serde_json::to_value(&legacy_print).unwrap());
    let p1 = run(&store, Some(2));
    assert!(
        p1["kinds"]["omp"]["fingerprints"][&key]["readThrough"]
            .as_u64()
            .is_some(),
        "{p1}"
    );
    apply_store_prints(&mut store, &p1);
    let p2 = run(&store, None);
    let p2_messages = p2["messages"].as_array().cloned().unwrap_or_default();
    let mut inputs: Vec<u64> = p2_messages.iter().map(|m| m["i"].as_u64().unwrap()).collect();
    inputs.sort_unstable();
    assert_eq!(inputs, vec![300, 700], "{p2}");
    assert_eq!(omp_file_input_total(&p2, &key), 1000, "{p2}");
    apply_store_prints(&mut store, &p2);
    let deferred = store.get_mut(&key).unwrap().as_object_mut().unwrap();
    deferred.insert("msgThrough".into(), Value::from(rec2_at));
    deferred.remove("msgHead");
    let p3 = run(&store, None);
    let p3_messages = p3["messages"].as_array().cloned().unwrap_or_default();
    let inputs: Vec<u64> = p3_messages.iter().map(|m| m["i"].as_u64().unwrap()).collect();
    assert_eq!(inputs, vec![300], "{p3}");
}

#[test]
fn r75_omp_legacy_repair_stays_pending_when_message_cap_drops_recovered_message() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at0 = (now_ms() - 5 * HOUR) / 1000 * 1000;
    let at1 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let fill_log = h.join(".omp/agent/sessions/2026-11-24T00-10-00_r75-fill.jsonl");
    let mut fill = String::with_capacity(5_000_000);
    for index in 0..aac_usage::collector::MAX_MESSAGES {
        fill.push_str(&omp_usage_event(at0, &format!("a-fill-{index}"), 1, 1));
    }
    write(&fill_log, &fill);
    touched(&fill_log, at0);
    let torn_prefix = r#"{"type":"message","id":"tr1","parentId":"p1","timestamp":"2026-11-24T00:40:47Z","message":{"role":"toolResult","toolCallId":"call-1","content":""#;
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_r75-cap.jsonl");
    let mut content = omp_usage_event(at1, "a1", 100, 10);
    content.push_str(torn_prefix);
    content.push_str(&"x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256));
    content.push_str(&omp_usage_event(at2, "a-joined", 700, 70));
    write(&log, &content);
    touched(&log, at2);
    let key = aac_usage::util::filekey("omp", &log);
    let mut legacy_print = aac_usage::util::fingerprint(&log).unwrap();
    legacy_print.path_key = Some(key.clone());
    legacy_print.file_identity = aac_usage::fsx::identity(&log).map(|(d, i)| format!("{d:x}:{i:x}"));
    legacy_print.newest_usage_ms = Some(at1);
    legacy_print.usage_clock = true;
    legacy_print.usage_skipped = Some(true);
    legacy_print.msg_through = Some(legacy_print.size);
    legacy_print.msg_head = aac_usage::util::head_digest(&log, legacy_print.size);
    let run = |prints: serde_json::Map<String, Value>| -> Value {
        let req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": 60000,
                "presence": false,
                "messages": true,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let env = Env::from([
            ("HOME".into(), h.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, h, &env)
    };
    let mut store = serde_json::Map::new();
    store.insert(key.clone(), serde_json::to_value(&legacy_print).unwrap());
    let p1 = run(store.clone());
    assert_eq!(p1["messagesCut"], true, "p1 should hit the message cap");
    assert_eq!(
        p1["messages"].as_array().map(Vec::len).unwrap_or(0),
        aac_usage::collector::MAX_MESSAGES
    );
    assert_eq!(p1["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true, "{p1:?}");
    assert!(
        p1["kinds"]["omp"]["fingerprints"][&key]
            .get("ompOversizedChecked")
            .is_none(),
        "repair must stay pending: {p1:?}"
    );
    apply_store_prints(&mut store, &p1);
    let p2 = run(store);
    let p2_messages = p2["messages"].as_array().cloned().unwrap_or_default();
    let inputs: Vec<u64> = p2_messages.iter().map(|m| m["i"].as_u64().unwrap()).collect();
    assert_eq!(inputs, vec![700], "{p2:?}");
    assert!(
        p2["kinds"]["omp"]["fingerprints"][&key].get("usageSkipped").is_none(),
        "{p2:?}"
    );
}

#[test]
fn r75_omp_multipass_recovery_survives_utf8_rolling_tail_boundary() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at1 = (now_ms() - 3 * HOUR) / 1000 * 1000;
    let at2 = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let prefix = r#"{"type":"message","id":"tr1","message":{"role":"toolResult","content":"{abc"xyz"#;
    let joined = omp_usage_event(at2, "a-hidden", 700, 70);
    let euro_count = 2_980_000usize;
    let filler = [0usize, 1, 2, 3]
        .into_iter()
        .find(|f| {
            let body = prefix.len() + euro_count * 3 + f + joined.len() - 1;
            (body - 512 * 1024 - prefix.len()) % 3 == 1
        })
        .expect("a filler that misaligns the rolling tail exists");
    let log = h.join(".omp/agent/sessions/2026-11-24T00-40-00_r75-utf8.jsonl");
    let mut content = omp_usage_event(at1, "a-base", 100, 10);
    content.push_str(prefix);
    for _ in 0..euro_count {
        content.push('€');
    }
    content.push_str(&"x".repeat(filler));
    content.push_str(&joined);
    content.push_str(&oversized_omp_line(
        r#"{"type":"message","id":"tr-clean","timestamp":"2026-11-24T00:40:48Z","message":{"role":"toolResult","content":""#,
        r#""}}"#,
    ));
    write(&log, &content);
    touched(&log, at2);
    let key = aac_usage::util::filekey("omp", &log);
    let mut legacy_print = aac_usage::util::fingerprint(&log).unwrap();
    legacy_print.path_key = Some(key.clone());
    legacy_print.file_identity = aac_usage::fsx::identity(&log).map(|(d, i)| format!("{d:x}:{i:x}"));
    legacy_print.newest_usage_ms = Some(at1);
    legacy_print.usage_clock = true;
    legacy_print.usage_skipped = Some(true);
    let run = |prints: &serde_json::Map<String, Value>, line_budget: Option<u64>| -> Value {
        let mut req = protocol::parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": 0,
                "deadlineMs": 60000,
                "presence": false,
                "fingerprints": {
                    "_store": {"incremental": true},
                    "omp": Value::Object(prints.clone()),
                }
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        req.line_budget = line_budget;
        let env = Env::from([
            ("HOME".into(), h.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        protocol::scan(&req, h, &env)
    };
    let mut store = serde_json::Map::new();
    store.insert(key.clone(), serde_json::to_value(&legacy_print).unwrap());
    let p1 = run(&store, Some(2));
    assert!(
        p1["kinds"]["omp"]["fingerprints"][&key]["readThrough"]
            .as_u64()
            .is_some(),
        "{p1}"
    );
    apply_store_prints(&mut store, &p1);
    let p2 = run(&store, None);
    assert_eq!(omp_file_input_total(&p2, &key), 700, "{p2}");
    assert_eq!(p2["kinds"]["omp"]["fingerprints"][&key]["usageSkipped"], true, "{p2}");
    assert_eq!(
        p2["kinds"]["omp"]["fingerprints"][&key]["ompOversizedChecked"], true,
        "{p2}"
    );
}

fn antigravity_steps(db: &Path, first: u64, count: u64, at_ms: i64) {
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut connection = Connection::open(db).unwrap();
    connection
        .execute_batch("CREATE TABLE IF NOT EXISTS steps (idx INTEGER, metadata BLOB)")
        .unwrap();
    let stamp = [
        field_number(1, (at_ms / 1000) as u64),
        field_number(2, (at_ms % 1000) as u64 * 1_000_000),
    ]
    .concat();
    let transaction = connection.transaction().unwrap();
    {
        let mut insert = transaction.prepare("INSERT INTO steps VALUES (?1, ?2)").unwrap();
        for n in first..first + count {
            let usage = [
                field_number(2, 100),
                field_number(3, 20),
                field_bytes(11, format!("usage-{n}").as_bytes()),
            ]
            .concat();
            let metadata = [
                field_bytes(24, &field_bytes(12, b"claude-opus-4-6")),
                field_bytes(9, &usage),
                field_bytes(8, &stamp),
            ]
            .concat();
            insert.execute((n as i64, metadata)).unwrap();
        }
    }
    transaction.commit().unwrap();
}

#[test]
fn an_antigravity_home_past_two_hundred_thousand_usage_records_reads_complete() {
    const PER_DB: u64 = 50_001;
    const DBS: u64 = 4;
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    for db in 0..DBS {
        let path = h.join(format!(".gemini/antigravity/conversations/conversation-{db}.db"));
        antigravity_steps(&path, db * PER_DB, PER_DB, at);
        touched(&path, at);
    }

    let answer = scan(h, &["antigravity"], None);
    let read = &answer["kinds"]["antigravity"];
    assert!(read.get("partial").is_none(), "{read}");
    assert_ne!(answer["truncated"], true);
    let input: u64 = answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["i"].as_u64().unwrap())
        .sum();
    assert_eq!(input, 100 * PER_DB * DBS);
    assert_eq!(clock(&answer, "antigravity"), current(at));
}

#[test]
fn an_antigravity_home_past_the_database_cap_reports_its_search_limit() {
    const DATABASE_CAP: usize = 2_000;
    let home = tempfile::tempdir().unwrap();
    let conversations = home.path().join(".gemini/antigravity/conversations");
    fs::create_dir_all(&conversations).unwrap();
    for n in 0..=DATABASE_CAP {
        fs::File::create(conversations.join(format!("conversation-{n:05}.db"))).unwrap();
    }

    let answer = scan(home.path(), &["antigravity"], None);
    let read = &answer["kinds"]["antigravity"];
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(
        read["searchLimit"],
        json!({"read": DATABASE_CAP, "found": DATABASE_CAP + 1}),
        "{read}"
    );
}

#[test]
fn an_antigravity_home_past_the_usage_record_cap_reports_its_search_limit() {
    const CANDIDATE_CAP: u64 = 600_000;
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let full = h.join(".gemini/antigravity/conversations/conversation-0.db");
    antigravity_steps(&full, 0, CANDIDATE_CAP, at);
    touched(&full, at);
    fs::File::create(h.join(".gemini/antigravity/conversations/conversation-0a.db")).unwrap();
    let over = h.join(".gemini/antigravity/conversations/conversation-1.db");
    antigravity_steps(&over, CANDIDATE_CAP, 1, at - 1000);
    touched(&over, at - 1000);

    let answer = scan(h, &["antigravity"], None);
    let read = &answer["kinds"]["antigravity"];
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(read["searchLimit"], json!({"read": 2, "found": 3}), "{read}");
}

#[test]
fn an_antigravity_folder_past_the_depth_limit_reports_its_search_limit() {
    let home = tempfile::tempdir().unwrap();
    let mut deep = home.path().join(".gemini/antigravity/conversations");
    for level in 0..=32 {
        deep = deep.join(format!("level-{level}"));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::File::create(deep.join("conversation.db")).unwrap();

    let answer = scan(home.path(), &["antigravity"], None);
    let read = &answer["kinds"]["antigravity"];
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(read["searchLimit"], json!({"read": 0, "found": null}), "{read}");
}

fn antigravity_input(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["k"] == "antigravity")
        .map(|row| row["i"].as_u64().unwrap())
        .sum()
}

#[test]
fn a_database_moved_past_the_depth_limit_holds_the_antigravity_print_and_rows() {
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    for (levels, hidden) in [(32, false), (33, true)] {
        let home = tempfile::tempdir().unwrap();
        let conversations = home.path().join(".gemini/antigravity/conversations");
        let shown = conversations.join("a.db");
        let moved = conversations.join("b.db");
        antigravity_steps(&shown, 0, 1, at);
        antigravity_steps(&moved, 1, 2, at);
        let first = scan(home.path(), &["antigravity"], None);
        assert_eq!(antigravity_input(&first), 300, "{first}");

        let deep = (0..levels).fold(conversations.clone(), |path, _| path.join("d"));
        fs::create_dir_all(&deep).unwrap();
        fs::rename(&moved, deep.join("b.db")).unwrap();
        antigravity_steps(&shown, 3, 4, at);
        let grown = scan(home.path(), &["antigravity"], Some(&first));
        let read = &grown["kinds"]["antigravity"];
        if hidden {
            assert_eq!(read["partial"], true, "{read}");
            assert_eq!(read["searchLimit"], json!({"read": 1, "found": null}), "{read}");
            assert_eq!(
                read["fingerprints"],
                json!({}),
                "a walk that missed a database must not replace the print that covers it"
            );
            assert_eq!(antigravity_input(&grown), 0, "{grown}");
            fs::rename(deep.join("b.db"), conversations.join("b.db")).unwrap();
            fs::remove_dir_all(conversations.join("d")).unwrap();
            let cleared = scan(home.path(), &["antigravity"], Some(&first));
            let read = &cleared["kinds"]["antigravity"];
            assert!(read.get("partial").is_none(), "{read}");
            assert_eq!(antigravity_input(&cleared), 700, "{cleared}");
        } else {
            assert!(read.get("partial").is_none(), "{read}");
            assert_eq!(read["fingerprints"].as_object().map(|prints| prints.len()), Some(1));
            assert_eq!(antigravity_input(&grown), 700, "{grown}");
        }
    }
}

#[test]
fn an_antigravity_home_past_the_database_cap_holds_its_print_and_rows_until_it_drops_back() {
    let at = (now_ms() - 2 * HOUR) / 1000 * 1000;
    let home = tempfile::tempdir().unwrap();
    let conversations = home.path().join(".gemini/antigravity/conversations");
    let used = conversations.join("conversation-00000.db");
    antigravity_steps(&used, 0, 1, at);
    for n in 1..2_000 {
        fs::File::create(conversations.join(format!("conversation-{n:05}.db"))).unwrap();
    }
    let first = scan(home.path(), &["antigravity"], None);
    assert!(first["kinds"]["antigravity"].get("partial").is_none(), "{first}");
    assert_eq!(antigravity_input(&first), 100, "{first}");

    let extra = conversations.join("conversation-02000.db");
    fs::File::create(&extra).unwrap();
    antigravity_steps(&used, 1, 2, at);
    let over = scan(home.path(), &["antigravity"], Some(&first));
    let read = &over["kinds"]["antigravity"];
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(read["searchLimit"], json!({"read": 2_000, "found": 2_001}), "{read}");
    assert_eq!(read["fingerprints"], json!({}), "{read}");
    assert_eq!(antigravity_input(&over), 0, "{over}");

    fs::remove_file(&extra).unwrap();
    let back = scan(home.path(), &["antigravity"], Some(&first));
    assert!(back["kinds"]["antigravity"].get("partial").is_none(), "{back}");
    assert_eq!(antigravity_input(&back), 300, "{back}");
}

#[test]
fn an_antigravity_home_past_the_folder_limit_reports_its_search_limit() {
    let home = tempfile::tempdir().unwrap();
    let conversations = home.path().join(".gemini/antigravity/conversations");
    for n in 0..=10_000 {
        fs::create_dir_all(conversations.join(format!("folder-{n:05}"))).unwrap();
    }

    let answer = scan(home.path(), &["antigravity"], None);
    let read = &answer["kinds"]["antigravity"];
    assert_eq!(read["partial"], true, "{read}");
    assert_eq!(read["searchLimit"], json!({"read": 0, "found": null}), "{read}");
}
