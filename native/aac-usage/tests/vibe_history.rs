//! Mistral Vibe's analytics rows: a session's `journal` `core_input` records carry the usage and the
//! time, and the session's `meta.json` names the model that answered. Synthetic homes only; never
//! the real `~/.vibe`.
use aac_usage::discover::Env;
use aac_usage::protocol::{self, Request};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn request() -> Request {
    protocol::parse_request(
        json!({
            "kinds": ["vibe"],
            "minDateMs": 1_700_000_000_000u64,
            "deadlineMs": 60_000
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn session(home: &Path, id: &str, model: Option<&str>) {
    let folder = home.join(".vibe/logs/session/unified").join(id);
    fs::create_dir_all(folder.join("journal")).unwrap();
    if let Some(model) = model {
        write(
            &folder.join("meta.json"),
            &json!({
                "session_id": id,
                "start_time": "2026-11-20T10:00:00Z",
                "environment": {"working_directory": "/home/u/work"},
                "config": {"active_model": model, "model_name": model},
            })
            .to_string(),
        );
    }
}

/// One answered call as Vibe's journal feeds it back to the core: usage plus the instant.
fn core_input(action: &str, at_ms: i64, input: u64, output: u64, cached: u64) -> Value {
    json!({
        "type": "core_input",
        "sequence": 1,
        "payload": {"input": {
            "command": {
                "action_id": action,
                "type": "generate",
                "result": {"usage": {
                    "input_tokens": input,
                    "output_tokens": output,
                    "cached_input_tokens": cached,
                    "cache_write_tokens": 0,
                    "reasoning_tokens": 0,
                    "total_tokens": input + output,
                }},
            },
            "determinism": {"random_seed": 0, "time_unix_ms": at_ms},
            "input_id": "in-1",
            "protocol_version": 1,
        }},
    })
}

/// The same call as the journal writes its result: no time, and never counted twice.
fn action_result(action: &str, input: u64, output: u64, cached: u64) -> Value {
    json!({
        "type": "action_result",
        "sequence": 1,
        "payload": {"action_id": action, "state": "ok", "result": {
            "action_id": action,
            "type": "generate",
            "result": {"usage": {
                "input_tokens": input,
                "output_tokens": output,
                "cached_input_tokens": cached,
                "cache_write_tokens": 0,
                "reasoning_tokens": 0,
                "total_tokens": input + output,
            }},
        }},
    })
}

fn journal(path: &Path, records: &[Value]) {
    let body = records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    write(path, &(body + "\n"));
}

fn rows<'a>(answer: &'a Value, kind: &str) -> Vec<&'a Value> {
    answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["k"].as_str() == Some(kind))
        .collect()
}

#[test]
fn fed_back_calls_are_rows_with_the_sessions_model_and_mistral_as_provider() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    session(
        h,
        "11111111-2222-3333-4444-555555555555",
        Some("deepseek-v4-1-flash-1017"),
    );
    journal(
        &h.join(".vibe/logs/session/unified/11111111-2222-3333-4444-555555555555/journal/0000000000000001.jsonl"),
        &[
            // 2026-11-20T10:04:00Z
            core_input("a-1", 1_795_169_040_000, 1000, 200, 400),
            action_result("a-1", 1000, 200, 400),
            // 2026-11-20T11:41:00Z
            core_input("a-2", 1_795_174_860_000, 3000, 500, 0),
            json!({"type": "projection_delta", "payload": {"event": {"kind": "model_completed"}}}),
        ],
    );
    let answer = protocol::scan(&request(), h, &env(h));
    assert_eq!(answer["kinds"]["vibe"]["state"], "ok");
    let vibe = rows(&answer, "vibe");
    // Two calls: the journal's own result records are the same calls, never a second row.
    assert_eq!(vibe.len(), 2, "one row per fed-back call: {vibe:?}");
    assert!(
        vibe.iter().all(|row| row["p"] == "mistral"),
        "a Vibe session spends Mistral's API: {vibe:?}"
    );
    assert!(
        vibe.iter().all(|row| row["m"] == "deepseek-v4-1-flash-1017"),
        "the model is the session's own: {vibe:?}"
    );
    let first = vibe
        .iter()
        .find(|row| row["h"] == "2026-11-20 10:00")
        .expect("the first call's hour");
    // input_tokens counts the cached ones: the cache read is counted once, as cache read.
    assert_eq!(first["i"], 600);
    assert_eq!(first["o"], 200);
    assert_eq!(first["cr"], 400);
    assert_eq!(first["cw"], 0);
    let second = vibe
        .iter()
        .find(|row| row["h"] == "2026-11-20 11:00")
        .expect("the second call's hour");
    assert_eq!(second["i"], 3000);
    assert_eq!(second["o"], 500);
}

#[test]
fn every_model_a_session_reports_is_its_own_rows() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    session(h, "aaaaaaaa-0000-0000-0000-000000000001", Some("mistral-large-4-0"));
    session(h, "aaaaaaaa-0000-0000-0000-000000000002", Some("zai-glm-5-3"));
    // A session whose model is only written as `model_name`.
    session(h, "aaaaaaaa-0000-0000-0000-000000000003", None);
    write(
        &h.join(".vibe/logs/session/unified/aaaaaaaa-0000-0000-0000-000000000003/meta.json"),
        &json!({"config": {"model_name": "mistral-medium-latest"}}).to_string(),
    );
    journal(
        &h.join(".vibe/logs/session/unified/aaaaaaaa-0000-0000-0000-000000000001/journal/0000000000000001.jsonl"),
        &[core_input("a-1", 1_795_169_040_000, 100, 10, 0)],
    );
    journal(
        &h.join(".vibe/logs/session/unified/aaaaaaaa-0000-0000-0000-000000000002/journal/0000000000000001.jsonl"),
        &[core_input("a-1", 1_795_169_040_000, 200, 20, 0)],
    );
    journal(
        &h.join(".vibe/logs/session/unified/aaaaaaaa-0000-0000-0000-000000000003/journal/0000000000000001.jsonl"),
        &[core_input("a-1", 1_795_169_040_000, 300, 30, 0)],
    );
    let answer = protocol::scan(&request(), h, &env(h));
    let vibe = rows(&answer, "vibe");
    let models: Vec<&str> = vibe.iter().filter_map(|row| row["m"].as_str()).collect();
    assert!(models.contains(&"mistral-large-4-0"), "{models:?}");
    assert!(models.contains(&"zai-glm-5-3"), "{models:?}");
    assert!(models.contains(&"mistral-medium-latest"), "{models:?}");
}

#[test]
fn a_session_without_a_model_is_left_unread_rather_than_guessed() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    session(h, "bbbbbbbb-0000-0000-0000-000000000001", None);
    journal(
        &h.join(".vibe/logs/session/unified/bbbbbbbb-0000-0000-0000-000000000001/journal/0000000000000001.jsonl"),
        &[core_input("a-1", 1_795_169_040_000, 100, 10, 0)],
    );
    let answer = protocol::scan(&request(), h, &env(h));
    assert_eq!(answer["kinds"]["vibe"]["state"], "ok");
    assert!(rows(&answer, "vibe").is_empty(), "no model, no row: {}", answer["rows"]);
}

#[test]
fn a_computer_without_vibe_reports_it_not_installed() {
    let home = tempfile::tempdir().unwrap();
    let answer = protocol::scan(&request(), home.path(), &env(home.path()));
    assert_eq!(answer["kinds"]["vibe"]["state"], "not_installed");
    assert!(rows(&answer, "vibe").is_empty());
}

#[test]
fn vibe_home_names_the_folder_vibe_writes_into() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let h = home.path();
    let elsewhere = other.path().join("vibe-home");
    let folder = elsewhere.join("logs/session/unified/cccccccc-0000-0000-0000-000000000001");
    fs::create_dir_all(folder.join("journal")).unwrap();
    write(
        &folder.join("meta.json"),
        &json!({"config": {"active_model": "zai-glm-5-3"}}).to_string(),
    );
    journal(
        &folder.join("journal/0000000000000001.jsonl"),
        &[core_input("a-1", 1_795_169_040_000, 700, 70, 0)],
    );
    let with_env = Env::from([
        ("HOME".to_string(), h.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("VIBE_HOME".to_string(), elsewhere.to_string_lossy().into_owned()),
    ]);
    let answer = protocol::scan(&request(), h, &with_env);
    let vibe = rows(&answer, "vibe");
    assert_eq!(vibe.len(), 1, "{vibe:?}");
    assert_eq!(vibe[0]["m"], "zai-glm-5-3");
}
