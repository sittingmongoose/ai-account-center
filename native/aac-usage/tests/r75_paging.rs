use aac_usage::{discover::Env, protocol, util};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, time::UNIX_EPOCH};

fn now_ms() -> i64 {
    UNIX_EPOCH.elapsed().unwrap().as_millis() as i64
}

fn key16(text: &str) -> String {
    util::sha256_hex(text.as_bytes())[..16].to_string()
}

fn env_for(home: &Path) -> Env {
    Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("CCS_HOME".into(), home.join(".ccs").to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ])
}

fn scan(home: &Path, kind: &str, prior: Option<&Value>, messages: bool) -> Value {
    let mut fingerprints = serde_json::Map::new();
    if let Some(answer) = prior {
        fingerprints.insert(kind.to_string(), answer["kinds"][kind]["fingerprints"].clone());
    }
    let body = json!({
        "kinds": [kind],
        "minDateMs": 0,
        "deadlineMs": 60000,
        "presence": false,
        "messages": messages,
        "fingerprints": fingerprints,
    });
    let ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
    protocol::scan_persistent(&ask, home, &env_for(home))
}

fn bounded_scan(home: &Path, kind: &str, prior: Option<&Value>, cap: usize) -> Value {
    let mut fingerprints = serde_json::Map::new();
    if let Some(answer) = prior {
        fingerprints.insert(kind.to_string(), answer["kinds"][kind]["fingerprints"].clone());
    }
    let body = json!({
        "kinds": [kind],
        "minDateMs": 0,
        "deadlineMs": 60000,
        "presence": false,
        "messages": true,
        "fingerprints": fingerprints,
    });
    let ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(ask, home, &env_for(home), cap)).unwrap()
}

fn cap_for_messages(home: &Path, kind: &str, prior: Option<&Value>, keep: usize) -> usize {
    let full = scan(home, kind, prior, true);
    let hours = scan(home, kind, prior, false);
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

fn messages(answer: &Value) -> Vec<Value> {
    answer["messages"].as_array().cloned().unwrap_or_default()
}

fn message_keys(answer: &Value) -> BTreeSet<String> {
    messages(answer)
        .into_iter()
        .filter_map(|m| m["key"].as_str().map(str::to_owned))
        .collect()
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

fn zcode_fixture_key(session: &str, ms: i64) -> String {
    key16(&format!(
        "aac-msg-v1:zcode:z:{session}|{ms}|fixture-model|fixture-provider|[10, 1, 0, 0]|0"
    ))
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

fn agy_conversation(path: &Path) -> Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE steps (idx INTEGER, metadata BLOB);
        CREATE TABLE trajectory_metadata_blob (data BLOB);",
    )
    .unwrap();
    conn
}

fn agy_step(conn: &Connection, idx: i64, meta: Vec<u8>) {
    conn.execute("INSERT INTO steps VALUES (?1, ?2)", params![idx, meta])
        .unwrap();
}

fn agy_key(record: &str) -> String {
    key16(&format!("aac-msg-v1:antigravity:antigravity:{record}"))
}

fn agy_hour() -> u64 {
    (UNIX_EPOCH.elapsed().unwrap().as_secs() / 3600 - 3) * 3600
}

#[test]
fn r75_h1_zcode_lookback_cut_preserves_omitted_late_messages_and_converges() {
    let home = tempfile::tempdir().unwrap();
    let conn = zcode_open(home.path());
    let t_prior = (now_ms() / 3_600_000 - 2) * 3_600_000 + 30 * 60_000;
    zcode_insert(&conn, "s-prior", t_prior);

    let initial = scan(home.path(), "zcode", None, true);
    assert_eq!(messages(&initial).len(), 1, "{initial}");

    let t1 = t_prior - 20 * 60_000;
    let t2 = t_prior - 15 * 60_000;
    let t3 = t_prior - 10 * 60_000;
    zcode_insert(&conn, "s-late-1", t1);
    zcode_insert(&conn, "s-late-2", t2);
    zcode_insert(&conn, "s-late-3", t3);

    let cap = cap_for_messages(home.path(), "zcode", Some(&initial), 1);
    let mut prior = initial;
    let mut delivered = BTreeSet::new();
    let mut settled = false;
    for pass in 0..12 {
        let page = bounded_scan(home.path(), "zcode", Some(&prior), cap);
        if pass == 0 {
            assert_eq!(page["messagesCut"], true, "{page}");
            assert_eq!(messages(&page).len(), 1, "{page}");
        }
        delivered.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            settled = true;
            break;
        }
    }
    assert!(settled, "zcode lookback cut did not converge: {prior}");
    assert!(
        delivered.contains(&zcode_fixture_key("s-late-1", t1)),
        "missing s-late-1: {delivered:?}"
    );
    assert!(
        delivered.contains(&zcode_fixture_key("s-late-2", t2)),
        "missing s-late-2: {delivered:?}"
    );
    assert!(
        delivered.contains(&zcode_fixture_key("s-late-3", t3)),
        "missing s-late-3: {delivered:?}"
    );
    let quiet = scan(home.path(), "zcode", Some(&prior), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
}

#[test]
fn r75_h1_zcode_without_rowid_lookback_cut_preserves_late_messages_and_converges() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE model_usage (session_id TEXT NOT NULL, model_id TEXT NOT NULL, provider_id TEXT NOT NULL,
          started_at INTEGER NOT NULL, input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
          cache_read_input_tokens INTEGER NOT NULL, cache_creation_input_tokens INTEGER NOT NULL,
          PRIMARY KEY (started_at, session_id)) WITHOUT ROWID;",
    )
    .unwrap();
    let t_prior = (now_ms() / 3_600_000 - 2) * 3_600_000 + 30 * 60_000;
    zcode_insert(&conn, "s-prior", t_prior);

    let initial = scan(home.path(), "zcode", None, true);
    assert_eq!(messages(&initial).len(), 1, "{initial}");

    let t1 = t_prior - 20 * 60_000;
    let t2 = t_prior - 10 * 60_000;
    zcode_insert(&conn, "s-late-1", t1);
    zcode_insert(&conn, "s-late-2", t2);

    let cap = cap_for_messages(home.path(), "zcode", Some(&initial), 1);
    let mut prior = initial;
    let mut delivered = BTreeSet::new();
    let mut settled = false;
    for _ in 0..10 {
        let page = bounded_scan(home.path(), "zcode", Some(&prior), cap);
        delivered.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            settled = true;
            break;
        }
    }
    assert!(settled, "WITHOUT ROWID zcode lookback cut did not converge: {prior}");
    assert!(delivered.contains(&zcode_fixture_key("s-late-1", t1)));
    assert!(delivered.contains(&zcode_fixture_key("s-late-2", t2)));
    let quiet = scan(home.path(), "zcode", Some(&prior), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
}

#[test]
fn r75_h1_antigravity_lookback_cut_preserves_omitted_late_messages_and_converges() {
    let home = tempfile::tempdir().unwrap();
    let hour = agy_hour();
    let t_prior = hour + 1800;
    let conv_path = home.path().join(".gemini/antigravity/conversations/conv.db");
    let conn = agy_conversation(&conv_path);
    agy_step(&conn, 1, agy_copy(Some(t_prior), Some(b"rec-prior"), b"call-prior"));

    let before = std::fs::metadata(&conv_path).unwrap();
    let initial = scan(home.path(), "antigravity", None, true);
    assert_eq!(messages(&initial).len(), 1, "{initial}");

    let t1 = t_prior - 1200;
    let t2 = t_prior - 600;
    agy_step(&conn, 2, agy_copy(Some(t1), Some(b"rec-late-1"), b"call-late-1"));
    agy_step(&conn, 3, agy_copy(Some(t2), Some(b"rec-late-2"), b"call-late-2"));

    drop(conn);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&conv_path)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();
    let after = std::fs::metadata(&conv_path).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());

    let cap = cap_for_messages(home.path(), "antigravity", Some(&initial), 1);
    let mut prior = initial;
    let mut delivered = BTreeSet::new();
    let mut settled = false;
    for pass in 0..12 {
        let page = bounded_scan(home.path(), "antigravity", Some(&prior), cap);
        if pass == 0 {
            assert_eq!(page["messagesCut"], true, "{page}");
            assert_eq!(messages(&page).len(), 1, "{page}");
        }
        delivered.extend(message_keys(&page));
        let cut = page["messagesCut"] == true;
        prior = page;
        if !cut {
            settled = true;
            break;
        }
    }
    assert!(settled, "antigravity lookback cut did not converge: {prior}");
    assert!(
        delivered.contains(&agy_key("11:rec-late-1")),
        "missing rec-late-1: {delivered:?}"
    );
    assert!(
        delivered.contains(&agy_key("11:rec-late-2")),
        "missing rec-late-2: {delivered:?}"
    );
    let quiet = scan(home.path(), "antigravity", Some(&prior), true);
    assert!(messages(&quiet).is_empty(), "{quiet}");
}

fn capped_codex_upgrade_only_replaces_files_in_the_page(tight: bool) {
    let home = tempfile::tempdir().expect("home");
    let day = home.path().join(".codex/sessions/2026/12/01");
    fs::create_dir_all(&day).expect("rollout directory");
    let mut newest_stamp = 0i128;
    for index in 0..20 {
        let id = format!("{index:08x}-7777-4777-8777-000000000077");
        let lines = [
            json!({"type":"session_meta","payload":{"id":id,"originator":"codex_cli_rs","cli_version":"1"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
            json!({"timestamp":"2026-12-01T10:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{
                "total_token_usage":{"input_tokens":100,"output_tokens":1}
            }}}),
        ];
        let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let path = day.join(format!("rollout-2026-12-01T10-00-00-{id}.jsonl"));
        fs::write(&path, body).expect("rollout");
        let meta = fs::metadata(&path).expect("rollout meta");
        let (_, stamp) = aac_usage::fsx::identity_and_change_stamp(&path, &meta).expect("rollout change stamp");
        newest_stamp = newest_stamp.max(stamp);
    }
    let scan = |prior: &serde_json::Map<String, Value>, cap| {
        let frame = json!({
            "kinds":["codex"], "minDateMs":0, "deadlineMs":10000, "presence":false, "messages":true,
            "fingerprints":{"_store":{},"codex":prior}
        });
        let ask = protocol::parse_request(frame.to_string().as_bytes()).expect("request");
        let bytes = protocol::scan_persistent_bounded_bytes(ask, home.path(), &env_for(home.path()), cap);
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).expect("reply");
        (bytes.len(), page)
    };
    aac_usage::with_fixture_clock(|| {
        aac_usage::set_fixture_unix_ns(newest_stamp);
        aac_usage::advance_fixture_clock(std::time::Duration::from_millis(75));
        let (_, cold) = scan(&serde_json::Map::new(), 16 * 1024 * 1024);
        assert_eq!(messages(&cold).len(), 20, "delivery before upgrade");
        let mut legacy = cold["kinds"]["codex"]["fingerprints"]
            .as_object()
            .expect("cold prints")
            .clone();
        for print in legacy.values_mut() {
            let parser = print["appendState"]["parser"].as_object_mut().expect("parser");
            assert!(parser.remove("prefixHash").is_some());
        }
        let (full_len, full) = scan(&legacy, 16 * 1024 * 1024);
        let full_kind = &full["kinds"]["codex"];
        let upgraded = full_kind["fingerprints"].as_object().expect("full prints");
        assert_eq!(upgraded.len(), 20);
        assert_eq!(full_kind["replacedFiles"].as_array().expect("replacements").len(), 20);
        assert!(messages(&full).is_empty());
        let (key, print) = upgraded.iter().next().expect("first print");
        let mut one_file = full.clone();
        one_file["kinds"]["codex"]["fingerprints"] = json!({key: print});
        one_file["kinds"]["codex"]["replacedFiles"] = json!([key]);
        one_file["rows"].as_array_mut().expect("rows").truncate(1);
        if let Some(rows) = one_file["srows"].as_array_mut() {
            rows.truncate(1);
        }
        if let Some(sessions) = one_file["sessions"].as_object_mut() {
            let first = sessions.keys().next().cloned();
            sessions.retain(|key, _| Some(key) == first.as_ref());
        }
        let tight_cap = serde_json::to_vec(&one_file).expect("one file").len() + 80;
        let cap = if tight { tight_cap } else { full_len / 2 };
        {
            let (_, page) = scan(&legacy, cap);
            assert_eq!(page["truncated"], true);
            let kind = &page["kinds"]["codex"];
            assert_eq!(kind["partial"], true, "no progress at cap {cap}");
            let prints = kind["fingerprints"].as_object().expect("page prints");
            assert!(!prints.is_empty() && prints.len() < upgraded.len(), "cap {cap}");
            if tight {
                assert_eq!(prints.len(), 1, "tight cap {cap}");
                assert!(
                    prints
                        .values()
                        .all(|print| print.is_object() && print["readThrough"].is_null())
                );
            }
            let replaced: BTreeSet<&str> = kind["replacedFiles"]
                .as_array()
                .expect("replacements")
                .iter()
                .map(|key| key.as_str().expect("replacement key"))
                .collect();
            assert_eq!(replaced, prints.keys().map(String::as_str).collect(), "cap {cap}");
            assert!(messages(&page).is_empty());
        }
    });
}

#[test]
fn r79_capped_codex_upgrade_only_replaces_files_in_each_page() {
    capped_codex_upgrade_only_replaces_files_in_the_page(false);
}

#[test]
fn r79_tightly_capped_codex_upgrade_delivers_a_file() {
    capped_codex_upgrade_only_replaces_files_in_the_page(true);
}
