use aac_usage::discover::Env;
use aac_usage::protocol::{self, Request};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const SECRET: &str = "MARKER-THAT-MUST-NOT-LEAVE";
const AGENT: &str = "agent-7f3c1d2e";
const AT: &str = "2026-11-11T21:33:15.765Z";

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn request(kinds: &[&str], presence: bool) -> Request {
    protocol::parse_request(
        json!({"kinds": kinds, "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000, "presence": presence,
               "messages": true})
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

fn scan_with_prior(home: &Path, kinds: &[&str], prior: &Value) -> Value {
    let mut fingerprints = serde_json::Map::new();
    for kind in kinds {
        fingerprints.insert(kind.to_string(), prior["kinds"][kind]["fingerprints"].clone());
    }
    let ask = protocol::parse_request(
        json!({"kinds": kinds, "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "messages": true, "fingerprints": fingerprints})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    protocol::scan(&ask, home, &env(home))
}

fn claude_line(id: &str, session: &str) -> String {
    json!({"type": "assistant", "timestamp": AT, "sessionId": session, "cwd": "/home/u/proj",
        "requestId": format!("r-{id}"),
        "message": {"id": id, "model": "claude-opus-5-5", "usage": {"input_tokens": 10, "output_tokens": 1}}})
    .to_string()
        + "\n"
}

fn cursor_store(home: &Path, project: &str) -> PathBuf {
    let db = home
        .join(".cursor/projects")
        .join(project)
        .join("sdk-agent-store/a1b2c3/index.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    db
}

fn cursor_fixture(db: &Path) -> Connection {
    let connection = Connection::open(db).unwrap();
    connection
        .execute_batch(&format!(
            "CREATE TABLE agents (agent_id TEXT PRIMARY KEY, workspace_ref TEXT, status TEXT, name TEXT,
               metadata_json TEXT, created_at TEXT, updated_at TEXT);
             CREATE TABLE runs (run_id TEXT PRIMARY KEY, request_id TEXT, agent_id TEXT, turn_number INTEGER,
               status TEXT, model TEXT, model_params_json TEXT, usage_json TEXT, usage_ref TEXT, error_code TEXT,
               created_at TEXT, started_at TEXT, finished_at TEXT, cancelled_at TEXT, expired_at TEXT);
             CREATE TABLE run_events (run_id TEXT, payload TEXT);
             INSERT INTO agents VALUES ('{AGENT}', '/home/u/worktrees/t3-1', 'idle', '{SECRET}-name',
               '{{\"blobEncryptionKey\":\"{SECRET}-key\"}}', '{AT}', '{AT}');
             INSERT INTO run_events VALUES ('run-1', '{SECRET}-event');"
        ))
        .unwrap();
    let run = |id: &str, status: &str, usage: Option<&str>| {
        connection
            .execute(
                "INSERT INTO runs (run_id, request_id, agent_id, turn_number, status, model, usage_json,
                   created_at, started_at, finished_at) VALUES (?1, ?2, ?3, 1, ?4, 'grok-4.7', ?5, ?6, ?6, ?7)",
                rusqlite::params![
                    id,
                    format!("req-{id}"),
                    AGENT,
                    status,
                    usage,
                    AT,
                    if usage.is_some() { Some(AT) } else { None }
                ],
            )
            .unwrap();
    };
    run(
        "run-1",
        "finished",
        Some(
            r#"{"inputTokens":1000,"outputTokens":50,"cacheReadTokens":800,"cacheWriteTokens":100,"totalTokens":1050,"reasoningTokens":20}"#,
        ),
    );
    run(
        "run-2",
        "finished",
        Some(
            r#"{"inputTokens":200,"outputTokens":30,"cacheReadTokens":500,"cacheWriteTokens":0,"totalTokens":730,"reasoningTokens":0}"#,
        ),
    );
    run(
        "run-3",
        "finished",
        Some(r#"{"inputTokens":10,"outputTokens":5,"cacheReadTokens":1,"cacheWriteTokens":0,"totalTokens":999}"#),
    );
    run("run-4", "running", None);
    run("run-5", "finished", Some("{not json"));
    connection
}

fn t3_fixture(home: &Path) {
    let db = home.join(".t3/userdata/statev2.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(&format!(
            "CREATE TABLE orchestration_v2_projection_provider_threads (provider_thread_id TEXT PRIMARY KEY,
               thread_id TEXT, owner_node_id TEXT, provider TEXT, provider_session_id TEXT, status TEXT,
               first_run_ordinal INTEGER, last_run_ordinal INTEGER, updated_at TEXT, payload_json TEXT,
               driver TEXT, provider_instance_id TEXT);
             INSERT INTO orchestration_v2_projection_provider_threads VALUES ('pt-1', 'thread-cursor-1', 'n', 'cursor',
               's', 'idle', 1, 2, '{AT}', '{{\"goal\":\"{SECRET}-goal\",\"nativeThreadRef\":{{\"nativeId\":\"{AGENT}\"}}}}',
               'cursor', 'cursor-instance-1');
             INSERT INTO orchestration_v2_projection_provider_threads VALUES ('pt-2', 'thread-codex-1', 'n', 'codex',
               's', 'idle', 1, 2, '{AT}', '{{\"nativeThreadRef\":{{\"nativeId\":\"{AGENT}\"}}}}', 'codex', 'codex-1');"
        ))
        .unwrap();
}

fn sums(answer: &Value, kind: &str) -> [u64; 5] {
    let mut out = [0; 5];
    for row in answer["rows"].as_array().unwrap().iter().filter(|r| r["k"] == kind) {
        for (i, key) in ["i", "o", "cr", "cw", "n"].iter().enumerate() {
            out[i] += row[*key].as_u64().unwrap();
        }
    }
    out
}

#[test]
fn cursor_runs_are_read_by_their_own_token_convention_and_joined_to_t3() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let _store = cursor_fixture(&cursor_store(h, "home-u-worktrees-t3-1"));
    t3_fixture(h);
    let answer = protocol::scan(&request(&["cursor"], true), h, &env(h));
    assert_eq!(sums(&answer, "cursor"), [100 + 200, 50 + 30, 800 + 500, 100, 2]);
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok");
    assert_eq!(answer["kinds"]["cursor"]["unreadableRecords"], 2);
    assert_eq!(answer["kinds"]["cursor"]["partial"], true);
    let key = aac_usage::util::session_key("cursor", Some(AGENT)).unwrap();
    let evidence = &answer["sessions"][&key];
    assert_eq!(evidence["t3"]["threadId"], "thread-cursor-1");
    assert_eq!(evidence["t3"]["providerInstanceId"], "cursor-instance-1");
    assert_eq!(evidence["t3"]["identitySource"], "t3_native_ref");
    assert_eq!(evidence["cwd"]["identitySource"], "inferred_cwd");
    let messages = answer["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    let expected = aac_usage::util::sha256_hex(b"aac-msg-v1:cursor:run-1")[..16].to_string();
    assert!(messages.iter().any(|m| m["key"] == expected.as_str()));
    assert!(answer["discovery"]["tools"].get("cursor").is_none());
    let text = answer.to_string();
    for forbidden in [SECRET, AGENT, "run-1", "req-run-1"] {
        assert!(!text.contains(forbidden), "{forbidden} left the reader");
    }
}

#[test]
fn a_cursor_store_with_rows_only_in_its_write_ahead_log_is_read() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = cursor_store(h, "p");
    let connection = cursor_fixture(&db);
    connection
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    connection
        .execute(
            "INSERT INTO runs (run_id, agent_id, status, model, usage_json, started_at, finished_at)
             VALUES ('run-wal', ?1, 'finished', 'kimi-k3', ?2, ?3, ?3)",
            rusqlite::params![
                AGENT,
                r#"{"inputTokens":7,"outputTokens":3,"cacheReadTokens":0,"cacheWriteTokens":0,"totalTokens":10}"#,
                AT
            ],
        )
        .unwrap();
    assert!(fs::metadata(format!("{}-wal", db.display())).unwrap().len() > 0);
    let answer = protocol::scan(&request(&["cursor"], false), h, &env(h));
    assert!(answer["rows"].as_array().unwrap().iter().any(|r| r["m"] == "kimi-k3"));
    assert!(answer["kinds"]["cursor"].get("walUnread").is_none());
    drop(connection);
}

#[test]
fn cursor_without_a_run_store_is_left_to_presence() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let empty = cursor_store(h, "empty");
    Connection::open(&empty)
        .unwrap()
        .execute_batch("CREATE TABLE other (x)")
        .unwrap();
    let answer = protocol::scan(&request(&["cursor"], false), h, &env(h));
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok");
    assert_eq!(sums(&answer, "cursor"), [0; 5]);
    let other = tempfile::tempdir().unwrap();
    let o = other.path();
    let chat = o.join(".cursor/chats/x/store.db");
    fs::create_dir_all(chat.parent().unwrap()).unwrap();
    fs::write(&chat, "").unwrap();
    let answer = protocol::scan(&request(&["cursor"], true), o, &env(o));
    assert_eq!(answer["kinds"]["cursor"]["state"], "not_installed");
    assert_eq!(
        answer["discovery"]["tools"]["cursor"]["cause"],
        "no_local_usage_records"
    );
}

#[test]
fn cursor_token_conventions() {
    use aac_usage::read::cursor::tokens;
    assert_eq!(tokens(1000, 50, 800, 100, Some(1050)), Some([100, 50, 800, 100]));
    assert_eq!(tokens(200, 30, 500, 0, Some(730)), Some([200, 30, 500, 0]));
    assert_eq!(tokens(10, 5, 0, 0, Some(15)), Some([10, 5, 0, 0]));
    assert_eq!(tokens(10, 5, 1, 0, Some(999)), None);
    assert_eq!(tokens(10, 5, 20, 0, Some(15)), None);
    assert_eq!(tokens(10, 5, 0, 0, None), Some([10, 5, 0, 0]));
    assert_eq!(tokens(10, 5, 2, 0, None), None);
}

fn devin_fixture(home: &Path) -> PathBuf {
    let db = home.join(".local/share/devin/cli/sessions.db");
    devin_fixture_at(&db);
    db
}

fn devin_fixture_at(db: &Path) {
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = Connection::open(db).unwrap();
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
    let reply = |row: i64, id: &str, input: u64, read: u64| {
        let message = json!({"message_id": id, "role": "assistant", "content": format!("{SECRET} reply text"),
            "metadata": {"created_at": "2026-09-18T22:48:23.537068954Z", "generation_model": "swe-2-max",
                         "request_id": format!("r-{id}"),
                         "metrics": {"input_tokens": input, "output_tokens": 40, "cache_read_tokens": read,
                                     "cache_creation_tokens": null}}});
        connection
            .execute(
                "INSERT INTO message_nodes VALUES (?1, 'devin-session-1', ?2, NULL, ?3, 1789771814, NULL)",
                rusqlite::params![row, format!("node-{row}"), message.to_string()],
            )
            .unwrap();
    };
    reply(1, "m-1", 1000, 50_000);
    reply(2, "m-2", 500, 60_000);
    reply(3, "m-1", 1000, 50_000);
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (4, 'devin-session-1', 'node-4', NULL, ?1, 1789771814, NULL)",
            [json!({"message_id": "u-1", "role": "user", "content": SECRET}).to_string()],
        )
        .unwrap();
}

#[test]
fn devin_replies_count_once_each_and_no_text_leaves() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    devin_fixture(h);
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(answer["kinds"]["devin"]["state"], "ok");
    assert_eq!(sums(&answer, "devin"), [1500, 80, 110_000, 0, 2]);
    assert!(answer["rows"].as_array().unwrap().iter().all(|r| r["m"] == "swe-2-max"));
    let key = aac_usage::util::session_key("devin", Some("devin-session-1")).unwrap();
    assert!(
        answer["sessions"][&key]["cwd"]["path"]
            .as_str()
            .unwrap()
            .ends_with("proj")
    );
    let text = answer.to_string();
    assert!(!text.contains(SECRET));
    assert!(!text.contains("devin-session-1"));
    let empty = tempfile::tempdir().unwrap();
    let answer = protocol::scan(&request(&["devin"], false), empty.path(), &env(empty.path()));
    assert_eq!(answer["kinds"]["devin"]["state"], "not_installed");
}

#[test]
fn devin_message_keys_carry_the_session() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = devin_fixture(h);
    let connection = Connection::open(&db).unwrap();
    connection
        .execute(
            "INSERT INTO sessions (id, working_directory, model) VALUES ('devin-session-2', '/home/u/two', 'swe-2-max');",
            [],
        )
        .unwrap();
    let message = json!({"message_id": "m-1", "role": "assistant", "content": "",
        "metadata": {"created_at": AT, "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": 10, "output_tokens": 5, "cache_read_tokens": 0,
                                 "cache_creation_tokens": 0}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (10, 'devin-session-2', 'node-10', NULL, ?1, 1789771814, NULL)",
            [message.to_string()],
        )
        .unwrap();
    drop(connection);
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    let messages = answer["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "{answer}");
    let key = |session: &str, id: &str| {
        aac_usage::util::sha256_hex(format!("aac-msg-v1:devin:{session}:{id}").as_bytes())[..16].to_string()
    };
    for (session, id) in [
        ("devin-session-1", "m-1"),
        ("devin-session-1", "m-2"),
        ("devin-session-2", "m-1"),
    ] {
        assert!(
            messages.iter().any(|m| m["key"] == key(session, id).as_str()),
            "{session}/{id} missing from {messages:?}"
        );
    }
}

#[test]
fn devin_reads_a_windows_profile_database() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let local = h.join("AppData/Local");
    devin_fixture_at(&local.join("devin/cli/sessions.db"));
    let env = Env::from([
        ("HOME".to_string(), h.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("LOCALAPPDATA".to_string(), local.to_string_lossy().into_owned()),
    ]);
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env);
    assert_eq!(answer["kinds"]["devin"]["state"], "ok", "{answer}");
    assert_eq!(sums(&answer, "devin"), [1500, 80, 110_000, 0, 2]);
}

#[test]
fn a_message_cap_pages_the_rest_of_a_file_across_scans() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let log = h.join(".claude/projects/project/one.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let mut text = String::new();
    for index in 0..20_050 {
        text.push_str(&claude_line(&format!("m-{index}"), "s1"));
    }
    fs::write(&log, text).unwrap();
    let first = protocol::scan(&request(&["claude"], false), h, &env(h));
    assert_eq!(
        first["messages"].as_array().unwrap().len(),
        20_000,
        "{}",
        first["messagesCut"]
    );
    assert_eq!(first["messagesCut"], true);
    let second = scan_with_prior(h, &["claude"], &first);
    let messages = second["messages"].as_array().unwrap();
    assert_eq!(
        messages.len(),
        50,
        "first prints: {}",
        first["kinds"]["claude"]["fingerprints"]
    );
    assert_ne!(second["messagesCut"], true);
    let first_keys: Vec<&Value> = first["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["key"])
        .collect();
    assert!(messages.iter().all(|m| !first_keys.contains(&&m["key"])));
}

#[test]
fn cursor_reads_a_configured_extra_home() {
    let home = tempfile::tempdir().unwrap();
    let extra = tempfile::tempdir().unwrap();
    let db = cursor_store(extra.path(), "project-extra");
    cursor_fixture(&db);
    let mut ask = request(&["cursor"], false);
    ask.extra_roots
        .insert("cursor".to_string(), json!([extra.path().to_string_lossy()]));
    let answer = protocol::scan(&ask, home.path(), &env(home.path()));
    assert_eq!(answer["kinds"]["cursor"]["state"], "ok", "{answer}");
    assert_eq!(sums(&answer, "cursor"), [300, 80, 1300, 100, 2]);
    let roots = answer["discovery"]["kinds"]["cursor"]["roots"].as_array().unwrap();
    assert!(roots.iter().any(|root| root["origin"] == "extra"), "{roots:?}");
}

#[test]
fn devin_unreadable_replies_count_only_inside_the_requested_window() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = devin_fixture(h);
    let connection = Connection::open(db).unwrap();
    let message = json!({"message_id": "m-unreadable", "role": "assistant", "content": "",
        "metadata": {"created_at": AT, "generation_model": "swe-2-max",
                     "metrics": {"input_tokens": null, "output_tokens": 0}}});
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (5, 'devin-session-1', 'node-5', NULL, ?1, 1789771814, NULL)",
            [message.to_string()],
        )
        .unwrap();
    drop(connection);

    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(answer["kinds"]["devin"]["unreadableRecords"], 1);
    assert_eq!(sums(&answer, "devin"), [1500, 80, 110_000, 0, 2]);

    ask.min_date_ms = 1_800_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(answer["kinds"]["devin"]["state"], "ok");
    assert!(answer["kinds"]["devin"].get("unreadableRecords").is_none());
    assert_eq!(sums(&answer, "devin"), [0, 0, 0, 0, 0]);
}

fn devin_reply(id: &str, metrics: Value, finish: Value, dimensions: Option<Value>) -> String {
    let mut metadata = json!({"num_tokens": 0, "is_user_input": null, "request_id": format!("r-{id}"),
        "metrics": metrics, "finish_reason": finish, "started_generation_at": AT, "created_at": AT,
        "generation_model": "swe-2-1-max", "telemetry": {"source": "assistant", "operation": "inference"}});
    if let Some(dimensions) = dimensions {
        metadata["response_dimensions"] = dimensions;
    }
    json!({"message_id": id, "role": "assistant", "content": format!("{SECRET} partial"), "tool_calls": [],
        "thinking": {"thinking": format!("{SECRET} thought"), "signature": "", "signature_type": "OpenAI"},
        "metadata": metadata})
    .to_string()
}

fn interrupted_metrics(ttft_ms: Value) -> Value {
    json!({"ttft_ms": ttft_ms, "total_time_ms": 321231, "input_tokens": null, "output_tokens": 0,
        "cache_read_tokens": null, "cache_creation_tokens": null, "context_input_tokens": null,
        "tpot_ms": 0.0, "tokens_per_sec": 0.0})
}

fn shown_usage(output: Value) -> Value {
    let metric = |uid: &str, label: &str, value: Value| {
        json!({"uid": uid, "group_title": "Token Usage", "kind": {"CumulativeMetric": {"label": label,
            "value": value, "tail": " token", "plural_tail": " tokens", "prefix": ""}}})
    };
    json!([
        {"uid": "agent_messages", "group_title": "Response Statistics", "kind": {"CumulativeMetric": {
            "label": "Agent messages", "value": 1.0, "tail": " message", "plural_tail": " messages", "prefix": ""}}},
        {"uid": "model", "group_title": "Response Statistics", "kind": {"Metric": {"label": "Model", "value": "SWE-2.1 Max"}}},
        metric("input_tokens", "Input tokens", json!(0.0)),
        metric("output_tokens", "Output tokens", output),
        metric("cached_input_tokens", "Cached input tokens", json!(0.0)),
    ])
}

fn add_devin_replies(db: &Path, replies: &[(i64, &str, String)]) {
    let connection = Connection::open(db).unwrap();
    for (row, id, message) in replies {
        connection
            .execute(
                "INSERT INTO message_nodes VALUES (?1, 'devin-session-1', ?2, NULL, ?3, 1789771814, NULL)",
                rusqlite::params![row, format!("node-{row}-{id}"), message],
            )
            .unwrap();
    }
}

#[test]
fn devin_interrupted_generations_are_read_with_the_usage_devin_recorded() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = devin_fixture(h);
    let streamed = devin_reply(
        "int-1",
        interrupted_metrics(json!(16202)),
        Value::Null,
        Some(shown_usage(json!(3647.0))),
    );
    let copied = devin_reply(
        "int-2",
        interrupted_metrics(json!(351438)),
        Value::Null,
        Some(shown_usage(json!(294.0))),
    );
    add_devin_replies(
        &db,
        &[
            (5, "int-1", streamed),
            (6, "int-2", copied.clone()),
            (7, "int-2", copied),
            (
                8,
                "int-3",
                devin_reply("int-3", interrupted_metrics(json!(11678)), Value::Null, None),
            ),
            (
                9,
                "int-4",
                devin_reply("int-4", interrupted_metrics(Value::Null), Value::Null, None),
            ),
        ],
    );
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    let devin = &answer["kinds"]["devin"];
    assert_eq!(devin["state"], "ok", "{devin}");
    assert!(devin.get("unreadableRecords").is_none(), "{devin}");
    assert!(devin.get("partial").is_none(), "{devin}");
    assert_eq!(sums(&answer, "devin"), [1500, 80 + 3647 + 294, 110_000, 0, 4]);
    let sent: Vec<(u64, u64)> = answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["k"] == "devin")
        .map(|message| (message["i"].as_u64().unwrap(), message["o"].as_u64().unwrap()))
        .collect();
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert!(sent.contains(&(0, 3647)) && sent.contains(&(0, 294)), "{sent:?}");
    assert!(!answer.to_string().contains(SECRET));
}

#[test]
fn devin_records_with_a_broken_usage_report_stay_unreadable() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = devin_fixture(h);
    let finished = devin_reply("finished", interrupted_metrics(json!(9000)), json!("end_turn"), None);
    let mut half = interrupted_metrics(json!(9000));
    half["output_tokens"] = json!(5);
    let mut unfinished = interrupted_metrics(json!(9000));
    unfinished["total_time_ms"] = Value::Null;
    add_devin_replies(
        &db,
        &[
            (5, "finished", finished),
            (6, "half", devin_reply("half", half, Value::Null, None)),
            (
                7,
                "text",
                devin_reply(
                    "text",
                    interrupted_metrics(json!(9000)),
                    Value::Null,
                    Some(shown_usage(json!("lots"))),
                ),
            ),
            (
                8,
                "negative",
                devin_reply(
                    "negative",
                    interrupted_metrics(json!(9000)),
                    Value::Null,
                    Some(shown_usage(json!(-3.0))),
                ),
            ),
            (
                9,
                "fraction",
                devin_reply(
                    "fraction",
                    interrupted_metrics(json!(9000)),
                    Value::Null,
                    Some(shown_usage(json!(2.5))),
                ),
            ),
            (
                10,
                "unfinished",
                devin_reply("unfinished", unfinished, Value::Null, Some(shown_usage(json!(40.0)))),
            ),
        ],
    );
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(
        answer["kinds"]["devin"]["unreadableRecords"], 6,
        "{}",
        answer["kinds"]["devin"]
    );
    assert_eq!(answer["kinds"]["devin"]["partial"], true);
    assert_eq!(sums(&answer, "devin"), [1500, 80, 110_000, 0, 2]);
}

fn shown_dimension(uid: &str, value: Value) -> Value {
    json!({"uid": uid, "group_title": "Token Usage", "kind": {"CumulativeMetric": {"label": uid, "value": value}}})
}

#[test]
fn devin_malformed_interrupted_reports_are_unreadable_and_the_rest_is_read() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = devin_fixture(h);
    let output = |value: Value| Some(json!([shown_dimension("output_tokens", value)]));
    let mut text_duration = interrupted_metrics(json!(9000));
    text_duration["total_time_ms"] = json!("321231");
    let cases: Vec<(&str, Value, Option<Value>)> = vec![
        ("boolean", interrupted_metrics(json!(9000)), output(json!(true))),
        ("text", interrupted_metrics(json!(9000)), output(json!("120"))),
        ("explicit-null", interrupted_metrics(json!(9000)), output(Value::Null)),
        (
            "damaged-kind",
            interrupted_metrics(json!(9000)),
            Some(json!([{"uid": "output_tokens", "kind": {"CumulativeMetric": "damaged"}}])),
        ),
        (
            "damaged-item",
            interrupted_metrics(json!(9000)),
            Some(json!([shown_dimension("output_tokens", json!(120.0)), "damaged"])),
        ),
        (
            "twice",
            interrupted_metrics(json!(9000)),
            Some(json!([
                shown_dimension("output_tokens", json!(120.0)),
                shown_dimension("output_tokens", json!(7.0))
            ])),
        ),
        (
            "not-a-list",
            interrupted_metrics(json!(9000)),
            Some(json!({"output_tokens": 120})),
        ),
        ("text-duration", text_duration, output(json!(120.0))),
    ];
    let replies: Vec<(i64, &str, String)> = cases
        .into_iter()
        .zip(5..)
        .map(|((id, metrics, dimensions), row)| (row, id, devin_reply(id, metrics, Value::Null, dimensions)))
        .collect();
    add_devin_replies(&db, &replies);
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    let devin = &answer["kinds"]["devin"];
    assert_eq!(devin["state"], "ok", "{devin}");
    assert_eq!(devin["unreadableRecords"], 8, "{devin}");
    assert_eq!(devin["partial"], true, "{devin}");
    assert!(devin.get("readFailures").is_none(), "{devin}");
    assert_eq!(sums(&answer, "devin"), [1500, 80, 110_000, 0, 2]);
}

#[test]
fn devin_interrupted_generation_counts_every_dimension_devin_recorded() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let db = devin_fixture(h);
    let shown = json!([
        shown_dimension("input_tokens", json!(53.0)),
        shown_dimension("output_tokens", json!(120.0)),
        shown_dimension("cached_input_tokens", json!(21.0)),
    ]);
    let only_output = json!([shown_dimension("output_tokens", json!(40))]);
    add_devin_replies(
        &db,
        &[
            (
                5,
                "shown",
                devin_reply("shown", interrupted_metrics(json!(9000)), Value::Null, Some(shown)),
            ),
            (
                6,
                "only-output",
                devin_reply(
                    "only-output",
                    interrupted_metrics(json!(9000)),
                    Value::Null,
                    Some(only_output),
                ),
            ),
        ],
    );
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    let devin = &answer["kinds"]["devin"];
    assert_eq!(devin["state"], "ok", "{devin}");
    assert!(devin.get("unreadableRecords").is_none(), "{devin}");
    assert_eq!(sums(&answer, "devin"), [1500 + 53, 80 + 120 + 40, 110_000 + 21, 0, 4]);
    let mut sent: Vec<(u64, u64, u64)> = answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["k"] == "devin" && message["i"].as_u64() != Some(1000) && message["i"].as_u64() != Some(500)
        })
        .map(|message| {
            let count = |key: &str| message[key].as_u64().unwrap_or(0);
            (count("i"), count("o"), count("cr"))
        })
        .collect();
    sent.sort();
    assert_eq!(sent, [(0, 40, 0), (53, 120, 21)]);
}

#[cfg(unix)]
fn rollout(session: &str, input: u64) -> String {
    [
        json!({"timestamp": AT, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/p"}}),
        json!({"timestamp": AT, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": AT, "type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 10},
            "last_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 10}}}}),
    ]
    .iter()
    .map(|v| v.to_string())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

#[cfg(unix)]
#[test]
fn a_log_folder_linked_out_of_home_is_read_or_reported() {
    let home = tempfile::tempdir().unwrap();
    let share = tempfile::tempdir().unwrap();
    let h = home.path();
    let archived = share.path().join("archived_sessions");
    fs::create_dir_all(&archived).unwrap();
    fs::write(
        archived.join("rollout-2026-08-29T10-00-00-aaaaaaaa-0000-0000-0000-000000000001.jsonl"),
        rollout("archived-1", 400),
    )
    .unwrap();
    fs::create_dir_all(h.join(".codex/sessions")).unwrap();
    std::os::unix::fs::symlink(&archived, h.join(".codex/archived_sessions")).unwrap();
    let mut ask = request(&["codex"], false);
    ask.min_date_ms = 1_780_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(sums(&answer, "codex")[0], 400);
    fs::remove_dir_all(&archived).unwrap();
    let answer = protocol::scan(&ask, h, &env(h));
    let roots = answer["discovery"]["kinds"]["codex"]["roots"].as_array().unwrap();
    assert!(
        roots
            .iter()
            .any(|r| r["state"] == "link_unreachable" && r["cause"] == "target_missing"),
        "{roots:?}"
    );
    assert_eq!(answer["kinds"]["codex"]["partial"], true);
    assert_eq!(sums(&answer, "codex")[0], 0);
}

#[cfg(unix)]
#[test]
fn experiment_folders_outside_pm_experiments_are_found_and_copies_count_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let live =
        h.join(".codex/sessions/2026/09/30/rollout-2026-09-30T15-07-41-bbbbbbbb-0000-0000-0000-000000000001.jsonl");
    fs::create_dir_all(live.parent().unwrap()).unwrap();
    fs::write(&live, rollout("live-1", 250)).unwrap();
    let kept = h.join("t3setup-codex-v6/retained-usage/run-1/codex/efb68f5a8d8b94d3");
    fs::create_dir_all(&kept).unwrap();
    fs::hard_link(&live, kept.join(live.file_name().unwrap())).unwrap();
    fs::write(
        kept.join("rollout-2026-09-30T16-00-00-bbbbbbbb-0000-0000-0000-000000000002.jsonl"),
        rollout("kept-only", 70),
    )
    .unwrap();
    let muse =
        h.join("t3setup-codex-v6/retained-usage/run-1/muse/a8bb139c2c98b181/01a0f37a-fed0-7a01-8ca3-437b0a1b4e0a");
    fs::create_dir_all(&muse).unwrap();
    fs::write(muse.join("session.jsonl"), "{}\n").unwrap();
    for skipped in [
        "src/some-repo/fixtures/codex",
        "work/node_modules/pkg/codex",
        "a/b/c/d/codex",
    ] {
        let dir = h.join(skipped);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("rollout-2026-09-30T17-00-00-bbbbbbbb-0000-0000-0000-000000000009.jsonl"),
            rollout("never", 999),
        )
        .unwrap();
    }
    fs::create_dir_all(h.join("src/some-repo/.git")).unwrap();
    let roots = aac_usage::discover::experiment_roots(h, std::time::Duration::from_secs(5));
    assert!(roots.limits.is_empty());
    let found = roots.found;
    assert_eq!(
        found.get("codex").cloned().unwrap_or_default(),
        vec![h.join("t3setup-codex-v6/retained-usage/run-1/codex")]
    );
    assert_eq!(
        found.get("muse").cloned().unwrap_or_default(),
        vec![h.join("t3setup-codex-v6/retained-usage/run-1/muse")]
    );
    let mut ask = request(&["codex"], false);
    ask.min_date_ms = 1_780_000_000_000;
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(sums(&answer, "codex")[0], 250 + 70);
    let origins: Vec<&str> = answer["discovery"]["kinds"]["codex"]["roots"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["origin"].as_str())
        .collect();
    assert!(origins.contains(&"experiment"));
}

#[test]
fn analytics_deep_devin_keeps_the_readable_copy_in_either_order() {
    for bad_first in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let db = devin_fixture(h);
        let conn = Connection::open(db).unwrap();
        let bad_row = if bad_first { 1 } else { 3 };
        conn.execute(
            "UPDATE message_nodes SET chat_message = json_remove(chat_message,
            '$.metadata.metrics.input_tokens') WHERE row_id = ?",
            [bad_row],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message_nodes
            SELECT 5, session_id, 'node-5', parent_node_id,
            json_set(json_remove(chat_message, '$.metadata.metrics.input_tokens'),
            '$.message_id', 'all-bad'), created_at, metadata FROM message_nodes WHERE row_id = 1",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message_nodes
            SELECT 6, session_id, 'node-6', parent_node_id, chat_message, created_at, metadata
            FROM message_nodes WHERE row_id = 5",
            [],
        )
        .unwrap();
        drop(conn);
        let mut ask = request(&["devin"], false);
        ask.min_date_ms = 1_788_000_000_000;
        let answer = protocol::scan(&ask, h, &env(h));
        assert_eq!(sums(&answer, "devin"), [1500, 80, 110_000, 0, 2]);
        assert_eq!(answer["kinds"]["devin"]["unreadableRecords"], 1);
    }
}

#[test]
fn analytics_deep_devin_unreadable_reply_ages_out_on_same_fingerprint() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let conn = Connection::open(devin_fixture(h)).unwrap();
    conn.execute(
        "UPDATE message_nodes SET chat_message =
        json_remove(chat_message, '$.metadata.metrics.input_tokens') WHERE row_id = 2",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO message_nodes
        SELECT 5, session_id, 'node-5', parent_node_id,
        json_set(chat_message,'$.message_id','recent','$.metadata.created_at',?),
        created_at, metadata FROM message_nodes WHERE row_id = 1",
        [AT],
    )
    .unwrap();
    drop(conn);
    let mut ask = request(&["devin"], false);
    ask.min_date_ms = 1_788_000_000_000;
    let first = protocol::scan(&ask, h, &env(h));
    assert_eq!(first["kinds"]["devin"]["unreadableRecords"], 1);
    ask.fingerprints
        .insert("devin".to_owned(), first["kinds"]["devin"]["fingerprints"].clone());
    ask.min_date_ms = 1_790_000_000_000;
    let next = protocol::scan(&ask, h, &env(h));
    assert!(next["kinds"]["devin"]["unreadableRecords"].is_null());
    assert_eq!(sums(&next, "devin"), [1000, 40, 50_000, 0, 1]);
}

#[test]
fn analytics_deep_cursor_dates_bound_both_bad_counters_and_malformed_json() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let conn = cursor_fixture(&cursor_store(h, "fixture"));
    conn.execute(
        "UPDATE runs SET started_at = '2026-09-18T22:48:23Z',
        finished_at = '2026-09-18T22:48:23Z' WHERE run_id IN ('run-3', 'run-5')",
        [],
    )
    .unwrap();
    conn.execute(
        r#"UPDATE runs SET usage_json = '{"outputTokens":5}' WHERE run_id = 'run-3'"#,
        [],
    )
    .unwrap();
    drop(conn);
    let mut ask = request(&["cursor"], false);
    let live = protocol::scan(&ask, h, &env(h));
    assert!(live["kinds"]["cursor"]["unreadableRecords"].is_null());
    assert_eq!(sums(&live, "cursor"), [300, 80, 1300, 100, 2]);
    ask.fingerprints
        .insert("cursor".to_owned(), live["kinds"]["cursor"]["fingerprints"].clone());
    ask.min_date_ms = 1_788_000_000_000;
    let history = protocol::scan(&ask, h, &env(h));
    assert_eq!(history["kinds"]["cursor"]["unreadableRecords"], 2);
    ask.fingerprints
        .insert("cursor".to_owned(), history["kinds"]["cursor"]["fingerprints"].clone());
    ask.min_date_ms = 1_790_000_000_000;
    let live = protocol::scan(&ask, h, &env(h));
    assert!(live["kinds"]["cursor"]["unreadableRecords"].is_null());
}

#[test]
fn undated_cursor_usage_still_counts_as_unreadable_after_the_cutoff_moves() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let conn = cursor_fixture(&cursor_store(h, "fixture"));
    conn.execute(
        "UPDATE runs SET started_at = NULL, finished_at = NULL WHERE run_id IN ('run-3', 'run-5')",
        [],
    )
    .unwrap();
    drop(conn);
    let mut ask = request(&["cursor"], false);
    let first = protocol::scan(&ask, h, &env(h));
    assert_eq!(first["kinds"]["cursor"]["unreadableRecords"], 2);
    ask.fingerprints
        .insert("cursor".to_owned(), first["kinds"]["cursor"]["fingerprints"].clone());
    ask.min_date_ms += 86_400_000;
    let later = protocol::scan(&ask, h, &env(h));
    assert_eq!(later["kinds"]["cursor"]["unreadableRecords"], 2);
    assert!(
        later["rows"].as_array().unwrap().is_empty(),
        "the fingerprint still applies"
    );
}

#[cfg(unix)]
#[test]
fn a_checkout_nested_in_an_experiment_folder_never_supplies_rows() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let candidate = h.join("lab/codex");
    fs::create_dir_all(&candidate).unwrap();
    fs::write(
        candidate.join("rollout-2026-09-30T15-00-00-cccccccc-0000-0000-0000-000000000001.jsonl"),
        rollout("real-log", 147),
    )
    .unwrap();
    let repo = candidate.join("example-repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        repo.join("rollout-2026-09-30T16-00-00-cccccccc-0000-0000-0000-000000000002.jsonl"),
        rollout("fixture-log", 900),
    )
    .unwrap();
    let roots = aac_usage::discover::experiment_roots(h, std::time::Duration::from_secs(5));
    assert_eq!(
        roots.found.get("codex").cloned().unwrap_or_default(),
        vec![candidate.clone()]
    );
    let ask = request(&["codex"], false);
    let answer = protocol::scan(&ask, h, &env(h));
    assert_eq!(
        sums(&answer, "codex")[0],
        147,
        "the checkout's fixture was read as usage"
    );
}

#[cfg(unix)]
#[test]
fn a_link_into_a_checkout_inside_an_experiment_folder_never_supplies_rows() {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let candidate = h.join("lab/codex");
    fs::create_dir_all(&candidate).unwrap();
    fs::write(
        candidate.join("rollout-2026-09-30T15-00-00-eeeeeeee-0000-0000-0000-000000000001.jsonl"),
        rollout("real-log", 147),
    )
    .unwrap();
    let repo = candidate.join("example-repo");
    let fixtures = repo.join("fixtures");
    fs::create_dir_all(fixtures.join(".git")).unwrap();
    fs::write(fixtures.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        fixtures.join("rollout-2026-09-30T16-00-00-eeeeeeee-0000-0000-0000-000000000002.jsonl"),
        rollout("fixture-log", 900),
    )
    .unwrap();
    symlink(
        fixtures.join("rollout-2026-09-30T16-00-00-eeeeeeee-0000-0000-0000-000000000002.jsonl"),
        candidate.join("rollout-2026-09-30T17-00-00-eeeeeeee-0000-0000-0000-000000000003.jsonl"),
    )
    .unwrap();
    symlink(&fixtures, candidate.join("nested-logs")).unwrap();
    let roots = aac_usage::discover::experiment_roots(h, std::time::Duration::from_secs(5));
    assert_eq!(
        roots.found.get("codex").cloned().unwrap_or_default(),
        vec![candidate.clone()]
    );
    let answer = protocol::scan(&request(&["codex"], false), h, &env(h));
    assert_eq!(
        sums(&answer, "codex")[0],
        147,
        "an alias into the nested checkout was read as usage"
    );
}
