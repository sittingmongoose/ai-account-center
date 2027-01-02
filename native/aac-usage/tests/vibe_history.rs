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
            core_input("a-1", 1_795_169_040_000, 1000, 200, 400),
            action_result("a-1", 1000, 200, 400),
            core_input("a-2", 1_795_174_860_000, 3000, 500, 0),
            json!({"type": "projection_delta", "payload": {"event": {"kind": "model_completed"}}}),
        ],
    );
    let answer = protocol::scan(&request(), h, &env(h));
    assert_eq!(answer["kinds"]["vibe"]["state"], "ok");
    let vibe = rows(&answer, "vibe");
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

fn home_with_session(root: &Path, id: &str, model: &str) {
    let folder = root.join("logs/session/unified").join(id);
    fs::create_dir_all(folder.join("journal")).unwrap();
    write(
        &folder.join("meta.json"),
        &json!({"config": {"active_model": model}}).to_string(),
    );
    journal(
        &folder.join("journal/0000000000000001.jsonl"),
        &[core_input("a-1", 1_795_169_040_000, 100, 10, 0)],
    );
}

#[test]
fn two_vibe_homes_with_one_session_each_are_both_counted_and_only_one_says_its_account() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    home_with_session(
        &h.join(".vibe"),
        "aaaaaaaa-0000-0000-0000-000000000001",
        "mistral-large-4-0",
    );
    let second = h.join(".vibe-work");
    home_with_session(&second, "bbbbbbbb-0000-0000-0000-000000000002", "zai-glm-5-3");
    write(
        &second.join("whoami_cache.json"),
        &json!({"k1": {"format": 1, "stored_at_timestamp": 1, "payload": {"plan_type": "pro", "customer_id": "cust-123"}}})
            .to_string(),
    );
    let answer = protocol::scan(&request(), h, &env(h));
    let vibe = rows(&answer, "vibe");
    let models: Vec<&str> = vibe.iter().filter_map(|row| row["m"].as_str()).collect();
    let sources = answer["discovery"]["kinds"]["vibe"]["roots"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!("RESULT two vibe homes: rows {models:?} sources {sources:?}");
    assert_eq!(vibe.len(), 2, "one row per home: {vibe:?}");
    assert!(
        models.contains(&"mistral-large-4-0") && models.contains(&"zai-glm-5-3"),
        "{models:?}"
    );
    let accounts: Vec<&Value> = sources.iter().filter_map(|root| root.get("account")).collect();
    assert_eq!(accounts, vec![&json!("cust-123")], "{sources:?}");
}

#[cfg(unix)]
#[test]
fn a_look_alike_home_is_no_source_and_a_link_to_a_home_counts_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    home_with_session(
        &h.join(".vibe"),
        "aaaaaaaa-0000-0000-0000-000000000001",
        "mistral-large-4-0",
    );
    fs::create_dir_all(h.join(".vibe-look/logs/session/unified")).unwrap();
    std::os::unix::fs::symlink(h.join(".vibe"), h.join(".vibe-linked")).unwrap();
    let answer = protocol::scan(&request(), h, &env(h));
    let vibe = rows(&answer, "vibe");
    let sources = answer["discovery"]["kinds"]["vibe"]["roots"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!(
        "RESULT a look-alike and a link: rows {} sources {sources:?}",
        vibe.len()
    );
    assert_eq!(vibe.len(), 1, "{vibe:?}");
    assert_eq!(sources.len(), 1, "{sources:?}");
    assert_eq!(sources[0]["state"], "ok", "{sources:?}");
}

fn seeded(seed: u64) -> impl FnMut() -> u64 {
    let mut state = seed | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    }
}

fn account_of(answer: &Value) -> Option<String> {
    answer["discovery"]["kinds"]["vibe"]["roots"]
        .as_array()?
        .iter()
        .find_map(|root| root.get("account")?.as_str().map(str::to_string))
}

fn one_session_home(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(name);
    home_with_session(&root, "cccccccc-0000-0000-0000-000000000003", "mistral-large-4-0");
    (home, root)
}

#[test]
fn a_whoami_file_says_an_account_only_for_a_named_customer_at_the_shape_it_keeps() {
    let held = |payload: Value| json!({ "k1": { "format": 1, "payload": payload } }).to_string();
    let cases: Vec<(&str, String, Option<&str>)> = vec![
        (
            "a string customer",
            held(json!({"customer_id": "cust-7f3a"})),
            Some("cust-7f3a"),
        ),
        ("a number customer", held(json!({"customer_id": 42})), None),
        ("a null customer", held(json!({"customer_id": null})), None),
        ("a list customer", held(json!({"customer_id": ["cust-7f3a"]})), None),
        (
            "an object customer",
            held(json!({"customer_id": {"id": "cust-7f3a"}})),
            None,
        ),
        ("an empty customer", held(json!({"customer_id": ""})), None),
        ("a payload that is text", held(json!("cust-7f3a")), None),
        (
            "a customer one level too deep",
            held(json!({"payload": {"customer_id": "cust-7f3a"}})),
            None,
        ),
        (
            "a customer beside the payload",
            json!({"k1": {"customer_id": "cust-7f3a", "payload": {}}}).to_string(),
            None,
        ),
        (
            "a list at the top",
            json!([{"payload": {"customer_id": "cust-7f3a"}}]).to_string(),
            None,
        ),
        (
            "a broken file",
            "{\"k1\": {\"payload\": {\"customer_id\": \"cust".to_string(),
            None,
        ),
        ("an empty file", String::new(), None),
    ];
    for (name, text, expected) in cases {
        let (home, root) = one_session_home(".vibe");
        write(&root.join("whoami_cache.json"), &text);
        let answer = protocol::scan(&request(), home.path(), &env(home.path()));
        assert_eq!(rows(&answer, "vibe").len(), 1, "{name}: one row {answer}");
        assert_eq!(account_of(&answer).as_deref(), expected, "{name}: {answer}");
    }
}

#[test]
fn random_whoami_text_says_an_account_only_when_it_plants_one_the_shape_keeps() {
    let mut draw = seeded(0x5eed_1a5e_0000_0001);
    let mut planted_strings = 0;
    for case in 0..24 {
        let (home, root) = one_session_home(".vibe");
        let kinds = ["customer_id", "customerId", "payload", "plan", "id"];
        let mut entry = serde_json::Map::new();
        for _ in 0..(draw() % 4 + 1) {
            let key = kinds[(draw() % kinds.len() as u64) as usize];
            entry.insert(key.to_string(), json!(format!("text-{}", draw() % 97)));
        }
        let value = match draw() % 6 {
            0 => json!("cust-random"),
            1 => json!(draw() % 1_000),
            2 => Value::Null,
            3 => json!([format!("cust-{}", draw() % 13)]),
            4 => json!({"customer_id": "cust-nested"}),
            _ => json!(""),
        };
        let at_payload = !draw().is_multiple_of(4);
        if at_payload {
            entry.insert("payload".to_string(), json!({ "customer_id": value.clone() }));
        } else {
            entry.insert("customer_id".to_string(), value.clone());
        }
        let expected = match (&value, at_payload) {
            (Value::String(text), true) if !text.is_empty() => {
                planted_strings += 1;
                Some(text.clone())
            }
            _ => None,
        };
        let mut cache = serde_json::Map::new();
        cache.insert(format!("k{}", draw() % 7), Value::Object(entry));
        write(&root.join("whoami_cache.json"), &Value::Object(cache).to_string());
        let answer = protocol::scan(&request(), home.path(), &env(home.path()));
        assert_eq!(rows(&answer, "vibe").len(), 1, "case {case}: one row {answer}");
        assert_eq!(account_of(&answer), expected, "case {case}: {answer}");
    }
    assert!(planted_strings > 0, "the seed has to plant a few real customers");
}

#[test]
fn a_whoami_file_too_large_to_read_is_no_account_and_no_loss() {
    let (home, root) = one_session_home(".vibe");
    let mut big = String::from("{\"k1\": {\"payload\": {\"customer_id\": \"cust-early\"}}, \"pad\": \"");
    big.push_str(&"x".repeat(2 << 20));
    big.push_str("\"}");
    write(&root.join("whoami_cache.json"), &big);
    let answer = protocol::scan(&request(), home.path(), &env(home.path()));
    assert_eq!(rows(&answer, "vibe").len(), 1, "{answer}");
    assert_eq!(account_of(&answer), None, "{answer}");
}
