//! The store's text log checkpoints distinguish an append from a replacement.
use aac_usage::{discover::Env, protocol};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

const AT: i64 = 1_793_677_111_000;
const HEADER: &str = r#"{"type":"session_meta","payload":{"id":"append-fixture","model_provider":"openai"}}"#;
const MODEL: &str = r#"{"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#;

fn rollout(turns: u64, input: u64) -> String {
    let mut out = format!("{HEADER}\n{MODEL}\n");
    for turn in 1..=turns {
        let record = json!({"timestamp":"2026-11-03T03:38:31Z","type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":turn*input,"output_tokens":turn}}
        }});
        out.push_str(&format!("{record}\n"));
    }
    out
}

fn scan(home: &Path, last: Option<&Value>, settle: i64) -> Value {
    scan_at_slot(home, last, settle, 1)
}

fn scan_at_slot(home: &Path, last: Option<&Value>, settle: i64, slot: u64) -> Value {
    let mut prints = json!({"_store":{"settledBefore":{"codex":settle},"settledSlot":slot}});
    if let Some(last) = last {
        prints["codex"] = last["kinds"]["codex"]["fingerprints"].clone();
    }
    let input = json!({"kinds":["codex"],"minDateMs":0,"fingerprints":prints,"cwd":false});
    let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    protocol::scan(&request, home, &env)
}

fn print(answer: &Value) -> &Value {
    answer["kinds"]["codex"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
}

fn fixture(home: &Path) -> std::path::PathBuf {
    let path =
        home.join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-01a19f7c-b191-7a42-9bd9-c0b3dd7f3f33.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

#[test]
fn an_oversized_message_reply_keeps_its_hours_and_pages_the_remaining_messages() {
    let home = tempfile::tempdir().unwrap();
    fs::write(fixture(home.path()), rollout(300, 100)).unwrap();
    let env = Env::from([
        (
            "CCS_HOME".into(),
            home.path().join("ccs").to_string_lossy().into_owned(),
        ),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let request = |messages: bool, previous: Option<&Value>| {
        let mut fingerprints = json!({});
        if let Some(previous) = previous {
            fingerprints["codex"] = previous["kinds"]["codex"]["fingerprints"].clone();
        }
        protocol::parse_request(
            json!({"kinds":["codex"], "minDateMs":0, "messages":messages, "fingerprints":fingerprints})
                .to_string()
                .as_bytes(),
        )
        .unwrap()
    };
    let uncapped = protocol::scan_owned_bytes(request(true, None), home.path(), &env);
    let whole: Value = serde_json::from_slice(&uncapped).unwrap();
    let hours = protocol::scan_owned_bytes(request(false, None), home.path(), &env);
    let cap = hours.len() + (uncapped.len() - hours.len()) / 3;
    let hours: Value = serde_json::from_slice(&hours).unwrap();
    assert_eq!(whole["messages"].as_array().unwrap().len(), 300);
    assert!(uncapped.len() > cap);

    let mut seen = std::collections::HashSet::new();
    let mut previous = None;
    for _ in 0..8 {
        let bytes = protocol::scan_persistent_bounded_bytes(request(true, previous.as_ref()), home.path(), &env, cap);
        assert!(bytes.len() <= cap, "the hours already fit in the frame");
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        if previous.is_none() {
            assert_eq!(page["rows"], hours["rows"]);
            assert_eq!(page["srows"], hours["srows"]);
            assert_eq!(page["messagesCut"], true);
        }
        seen.extend(
            page["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["key"].as_str().unwrap().to_owned()),
        );
        if page["messagesCut"] != true {
            break;
        }
        previous = Some(page);
    }
    let expected = whole["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["key"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn grown_log_reads_only_the_suffix_and_replacements_read_from_zero() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let old = rollout(3, 100);
    fs::write(&path, &old).unwrap();
    let first = scan(home.path(), None, 0);
    assert_eq!(first["rows"][0]["i"], 300);
    fs::write(&path, rollout(4, 100)).unwrap();
    let grown = scan(home.path(), Some(&first), 0);
    assert_eq!(print(&grown)["readFrom"], old.len());
    assert_eq!(grown["rows"][0]["i"], 100);
    assert_eq!(grown["rows"][0]["n"], 1);

    let replacement = path.with_extension("replacement");
    fs::write(&replacement, rollout(5, 100)).unwrap();
    fs::rename(&replacement, &path).unwrap();
    let rotated = scan(home.path(), Some(&grown), 0);
    assert!(print(&rotated).get("readFrom").is_none());
    assert_eq!(rotated["rows"][0]["i"], 500);

    fs::write(&path, rollout(1, 250)).unwrap();
    let truncated = scan(home.path(), Some(&rotated), 0);
    assert!(print(&truncated).get("readFrom").is_none());
    assert_eq!(truncated["rows"][0]["i"], 250);

    fs::write(&path, rollout(2, 750)).unwrap();
    let rewritten = scan(home.path(), Some(&truncated), 0);
    assert!(print(&rewritten).get("readFrom").is_none());
    assert_eq!(rewritten["rows"][0]["i"], 1500);
}

#[test]
fn a_settled_log_is_checked_again_on_the_next_cadence() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    check_settled(home.path(), &path);
}

#[test]
fn a_settled_log_in_a_t3_home_is_checked_again_on_the_next_cadence() {
    let home = tempfile::tempdir().unwrap();
    let t3_home = home.path().join(".codex-t3/fixture");
    let path = fixture(&t3_home);
    let t3_sessions = t3_home.join("sessions");
    fs::rename(t3_home.join(".codex/sessions"), &t3_sessions).unwrap();
    let path = t3_sessions.join(path.strip_prefix(t3_home.join(".codex/sessions")).unwrap());
    check_settled(home.path(), &path);
}

fn check_settled(home: &Path, path: &Path) {
    fs::write(path, rollout(1, 100)).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis(AT as u64))
        .unwrap();
    let first = scan(home, None, 0);
    assert_eq!(first["rows"][0]["i"], 100);
    let cutoff = AT + 3_600_000;
    let checked = scan(home, Some(&first), cutoff);
    assert_eq!(checked["rows"], json!([]));
    assert_eq!(print(&checked)["settledCheckedSlot"], 1);

    let live = path.with_extension("saved");
    fs::rename(path, live).unwrap();
    fs::write(path, rollout(1, 300)).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis(AT as u64))
        .unwrap();
    let settled = scan(home, Some(&checked), cutoff);
    assert_eq!(settled["rows"], json!([]));
    assert_eq!(settled["kinds"]["codex"]["readFailures"], Value::Null);
    assert_eq!(print(&settled), print(&checked));
    let replaced = scan_at_slot(home, Some(&settled), cutoff, 2);
    assert_eq!(replaced["rows"][0]["i"], 300);
    assert!(print(&replaced).get("readFrom").is_none());
}

#[test]
fn settled_packed_parses_into_typed_prior_without_value_map_and_keeps_scan_parity() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let body = rollout(2, 120);
    fs::write(&path, &body).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis((AT - 10_000) as u64))
        .unwrap();

    let first = scan(home.path(), None, AT + 10_000);
    let first_prints = first["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    let packed = protocol::pack_settled(first_prints).expect("pack settled");
    let wire = json!({
        "kinds": ["codex"],
        "minDateMs": 0,
        "cwd": false,
        "fingerprints": {
            "_store": {
                "settledBefore": {"codex": AT + 10_000},
                "settledSlot": 1,
                "settledPacked": {"codex": packed}
            },
            "codex": {}
        }
    });
    let request = protocol::parse_request(wire.to_string().as_bytes()).expect("parse packed request");
    assert!(
        request.fingerprints.is_empty(),
        "settledPacked must parse into typed PriorPrint structs instead of Value maps"
    );
    let key = first_prints.keys().next().unwrap();
    assert_eq!(request.prior_print_json("codex", key).as_ref(), first_prints.get(key));

    let env = Env::from([
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let via_value = protocol::scan(&request, home.path(), &env);
    let via_bytes: Value = serde_json::from_slice(&protocol::scan_owned_bytes(request, home.path(), &env)).unwrap();
    assert_eq!(via_value, via_bytes);
    assert_eq!(via_bytes["kinds"]["codex"]["settledPacked"], true);
    assert_eq!(
        via_bytes["kinds"]["codex"]["fingerprints"][key]["settledConfirmed"],
        true
    );
}

#[test]
fn collector_drop_kind_releases_finished_kind_and_settled_packed_append_resumes() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let body = rollout(2, 120);
    fs::write(&path, &body).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis((AT - 10_000) as u64))
        .unwrap();

    let first = scan(home.path(), None, AT + 10_000);
    let first_prints = first["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    let key = first_prints.keys().next().unwrap().clone();
    let packed = protocol::pack_settled(first_prints).expect("pack settled");
    let wire = json!({
        "kinds": ["codex", "claude"],
        "minDateMs": 0,
        "cwd": false,
        "fingerprints": {
            "_store": {
                "settledBefore": {"codex": AT + 10_000},
                "settledSlot": 1,
                "settledPacked": {"codex": packed}
            },
            "codex": {},
            "claude": {"keep": {"size": 1, "mtimeMs": 1, "head": "h", "tail": "t"}}
        }
    });
    let request = protocol::parse_request(wire.to_string().as_bytes()).expect("parse request");

    // Verify Collector::drop_kind releases codex state without touching claude.
    let mut collector = aac_usage::collector::Collector::with_prior(0, 20.0, request.prior.clone());
    assert!(collector.prior_kind("codex").is_some_and(|m| !m.is_empty()));
    assert!(collector.prior_kind("claude").is_some_and(|m| !m.is_empty()));
    collector.drop_kind("codex");
    assert!(collector.prior_kind("codex").is_none());
    assert!(!collector.settled.contains_key("codex"));
    assert!(!collector.fresh.contains_key("codex"));
    assert!(
        collector
            .prior_kind("claude")
            .is_some_and(|m| m.get_str("keep").is_some())
    );

    // Grow the settledPacked file and advance settledSlot so revalidation sees the growth and
    // resumes via the block-compressed AppendBlobStore appendState.
    let grown = rollout(3, 120);
    fs::write(&path, &grown).unwrap();
    let mut grown_wire = wire.clone();
    grown_wire["fingerprints"]["_store"]["settledSlot"] = json!(2);
    let grown_req = protocol::parse_request(grown_wire.to_string().as_bytes()).expect("parse grown request");
    let env = Env::from([
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let after = protocol::scan(&grown_req, home.path(), &env);
    assert_eq!(
        after["rows"][0]["i"], 120,
        "expected append-only read of grown settledPacked file: {after}"
    );
    assert_eq!(
        after["kinds"]["codex"]["fingerprints"][&key]["readFrom"].as_u64(),
        Some(body.len() as u64)
    );
}

fn cursor_db(home: &Path, project: &str, agent: &str, runs: usize) {
    let db = home
        .join(".cursor/projects")
        .join(project)
        .join("sdk-agent-store")
        .join(agent)
        .join("index.db");
    fs::create_dir_all(db.parent().expect("cursor db parent")).expect("cursor dirs");
    let conn = rusqlite::Connection::open(&db).expect("open cursor db");
    conn.execute_batch(
        "CREATE TABLE agents (agent_id TEXT PRIMARY KEY, workspace_ref TEXT);
         CREATE TABLE runs (run_id TEXT PRIMARY KEY, agent_id TEXT, model TEXT,
           usage_json TEXT, started_at TEXT, finished_at TEXT);",
    )
    .expect("cursor schema");
    conn.execute(
        "INSERT INTO agents VALUES (?1, '/home/u/proj')",
        rusqlite::params![agent],
    )
    .expect("insert cursor agent");
    for i in 1..=runs {
        let usage = json!({
            "inputTokens": 100 + i,
            "outputTokens": 20,
            "cacheReadTokens": 0,
            "cacheWriteTokens": 0,
            "totalTokens": 120 + i,
        })
        .to_string();
        conn.execute(
            "INSERT INTO runs VALUES (?1, ?2, 'grok-4.7', ?3, '2026-11-03T03:38:31Z', '2026-11-03T03:38:32Z')",
            rusqlite::params![format!("{agent}-run-{i}"), agent, usage],
        )
        .expect("insert cursor run");
    }
}

fn devin_db(home: &Path, replies: usize) {
    let db = home.join(".local/share/devin/cli/sessions.db");
    fs::create_dir_all(db.parent().expect("devin db parent")).expect("devin dirs");
    let conn = rusqlite::Connection::open(&db).expect("open devin db");
    conn.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
           chat_message TEXT, created_at INTEGER);
         INSERT INTO sessions VALUES ('devin-sess-1', '/home/u/proj', 'swe-2-max');",
    )
    .expect("devin schema");
    for i in 1..=replies {
        let msg = json!({
            "message_id": format!("devin-msg-{i}"),
            "role": "assistant",
            "metadata": {
                "created_at": "2026-11-03T03:38:31Z",
                "generation_model": "swe-2-max",
                "request_id": format!("req-{i}"),
                "metrics": {
                    "input_tokens": 100 + i,
                    "output_tokens": 25,
                    "cache_read_tokens": 0,
                    "cache_creation_tokens": 0
                }
            }
        })
        .to_string();
        conn.execute(
            "INSERT INTO message_nodes VALUES (?1, 'devin-sess-1', ?2, 1793677111)",
            rusqlite::params![i as i64, msg],
        )
        .expect("insert devin node");
    }
}

#[test]
fn multi_kind_message_paging_keeps_cursor_and_devin_messages_across_pages() {
    let home = tempfile::tempdir().expect("temp home");
    fs::write(fixture(home.path()), rollout(300, 100)).expect("write codex rollout");
    cursor_db(home.path(), "proj-a", "agent-a", 5);
    devin_db(home.path(), 3);
    let env = Env::from([
        (
            "CCS_HOME".into(),
            home.path().join("ccs").to_string_lossy().into_owned(),
        ),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let kinds = ["codex", "cursor", "devin"];
    let build_request = |messages: bool, previous: Option<&Value>| {
        let mut fingerprints = json!({});
        if let Some(previous) = previous {
            for kind in kinds {
                fingerprints[kind] = previous["kinds"][kind]["fingerprints"].clone();
            }
        }
        protocol::parse_request(
            json!({"kinds": kinds, "minDateMs": 0, "messages": messages, "fingerprints": fingerprints})
                .to_string()
                .as_bytes(),
        )
        .expect("parse multi-kind request")
    };
    let uncapped = protocol::scan_owned_bytes(build_request(true, None), home.path(), &env);
    let whole: Value = serde_json::from_slice(&uncapped).expect("parse uncapped");
    let hours = protocol::scan_owned_bytes(build_request(false, None), home.path(), &env);
    // Cap sized so page 1 and page 2 fill with codex and omit cursor and devin entirely.
    let cap = hours.len() + (uncapped.len() - hours.len()) / 3;
    assert!(uncapped.len() > cap);

    let mut seen: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    let mut previous = None;
    let mut pages = 0usize;
    for _ in 0..10 {
        pages += 1;
        let bytes =
            protocol::scan_persistent_bounded_bytes(build_request(true, previous.as_ref()), home.path(), &env, cap);
        assert!(bytes.len() <= cap, "reply must respect byte cap");
        let page: Value = serde_json::from_slice(&bytes).expect("parse page");
        for m in page["messages"].as_array().expect("page messages") {
            seen.entry(m["k"].as_str().expect("kind").to_owned())
                .or_default()
                .insert(m["key"].as_str().expect("key").to_owned());
        }
        let cut = page["messagesCut"] == true;
        previous = Some(page);
        if !cut {
            break;
        }
    }
    assert!(pages >= 3, "expected at least 3 pages, got {pages}");
    let mut expected: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for m in whole["messages"].as_array().expect("whole messages") {
        expected
            .entry(m["k"].as_str().expect("kind").to_owned())
            .or_default()
            .insert(m["key"].as_str().expect("key").to_owned());
    }
    assert_eq!(seen.get("codex"), expected.get("codex"));
    assert_eq!(
        seen.get("cursor").map(std::collections::BTreeSet::len),
        Some(5),
        "all 5 Cursor messages must arrive across multi-kind pages"
    );
    assert_eq!(seen.get("cursor"), expected.get("cursor"));
    assert_eq!(
        seen.get("devin").map(std::collections::BTreeSet::len),
        Some(3),
        "all 3 Devin messages must arrive across multi-kind pages"
    );
    assert_eq!(seen.get("devin"), expected.get("devin"));

    // Steady state after paging completes: zero re-emitted messages and Cursor stays "same".
    let steady_bytes =
        protocol::scan_persistent_bounded_bytes(build_request(true, previous.as_ref()), home.path(), &env, cap);
    let steady: Value = serde_json::from_slice(&steady_bytes).expect("parse steady page");
    assert_eq!(steady["kinds"]["cursor"]["cursorSnapshot"], "same");
    assert!(
        steady["messages"].as_array().expect("steady messages").is_empty(),
        "steady state should emit 0 messages, got: {}",
        steady["messages"]
    );
}

#[test]
fn multi_store_cursor_message_paging_delivers_every_store_and_converges() {
    let home = tempfile::tempdir().expect("temp home");
    cursor_db(home.path(), "proj-a", "agent-a", 15);
    cursor_db(home.path(), "proj-b", "agent-b", 15);
    let env = Env::from([
        (
            "CCS_HOME".into(),
            home.path().join("ccs").to_string_lossy().into_owned(),
        ),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let build_request = |messages: bool, previous: Option<&Value>| {
        let mut fingerprints = json!({});
        if let Some(previous) = previous {
            fingerprints["cursor"] = previous["kinds"]["cursor"]["fingerprints"].clone();
        }
        protocol::parse_request(
            json!({"kinds": ["cursor"], "minDateMs": 0, "messages": messages, "fingerprints": fingerprints})
                .to_string()
                .as_bytes(),
        )
        .expect("parse cursor request")
    };
    let uncapped = protocol::scan_owned_bytes(build_request(true, None), home.path(), &env);
    let whole: Value = serde_json::from_slice(&uncapped).expect("parse whole");
    let hours = protocol::scan_owned_bytes(build_request(false, None), home.path(), &env);
    let cap = hours.len() + (uncapped.len() - hours.len()) / 3;
    assert!(uncapped.len() > cap);

    let mut seen = std::collections::BTreeSet::new();
    let mut previous = None;
    let mut finished = false;
    for _ in 0..10 {
        let bytes =
            protocol::scan_persistent_bounded_bytes(build_request(true, previous.as_ref()), home.path(), &env, cap);
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).expect("parse cursor page");
        for m in page["messages"].as_array().expect("page messages") {
            seen.insert(m["key"].as_str().expect("key").to_owned());
        }
        let cut = page["messagesCut"] == true;
        previous = Some(page);
        if !cut {
            finished = true;
            break;
        }
    }
    assert!(finished, "multi-store Cursor paging must terminate");
    let expected: std::collections::BTreeSet<String> = whole["messages"]
        .as_array()
        .expect("whole messages")
        .iter()
        .map(|m| m["key"].as_str().expect("key").to_owned())
        .collect();
    assert_eq!(seen.len(), 30);
    assert_eq!(seen, expected);

    let steady_bytes =
        protocol::scan_persistent_bounded_bytes(build_request(true, previous.as_ref()), home.path(), &env, cap);
    let steady: Value = serde_json::from_slice(&steady_bytes).expect("parse steady");
    assert_eq!(steady["kinds"]["cursor"]["cursorSnapshot"], "same");
    assert!(steady["messages"].as_array().expect("steady messages").is_empty());
}

#[test]
fn compressed_codex_rollout_retains_message_cursor_across_scans() {
    let home = tempfile::tempdir().expect("temp home");
    // Large compressed file (raw_len >> compressed_len >= 256) and tiny compressed file (compressed_len < 256 < raw_len).
    let big_raw = rollout(50, 100);
    let big_zst = zstd::bulk::compress(big_raw.as_bytes(), 3).expect("compress big rollout");
    assert!(
        big_raw.len() > big_zst.len() && big_zst.len() >= 256,
        "raw={} zst={}",
        big_raw.len(),
        big_zst.len()
    );
    let big_path = home
        .path()
        .join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-11111111-1111-1111-1111-111111111111.jsonl.zst");
    fs::create_dir_all(big_path.parent().expect("big parent")).expect("create codex dir");
    fs::write(&big_path, &big_zst).expect("write big zst");

    let tiny_raw = format!(
        "{}\n{MODEL}\n{}\n",
        r#"{"type":"session_meta","payload":{"id":"tiny-zst-fixture","model_provider":"openai"}}"#,
        json!({"timestamp":"2026-11-03T03:38:31Z","type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":42,"output_tokens":7}}
        }})
    );
    let tiny_zst = zstd::bulk::compress(tiny_raw.as_bytes(), 3).expect("compress tiny rollout");
    assert!(
        tiny_zst.len() < 256 && tiny_raw.len() > tiny_zst.len(),
        "tiny raw={} zst={}",
        tiny_raw.len(),
        tiny_zst.len()
    );
    let tiny_path = home
        .path()
        .join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-22222222-2222-2222-2222-222222222222.jsonl.zst");
    fs::write(&tiny_path, &tiny_zst).expect("write tiny zst");

    let env = Env::from([
        (
            "CCS_HOME".into(),
            home.path().join("ccs").to_string_lossy().into_owned(),
        ),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let req1 = protocol::parse_request(
        json!({"kinds": ["codex"], "minDateMs": 0, "messages": true, "fingerprints": {}})
            .to_string()
            .as_bytes(),
    )
    .expect("parse req1");
    let pass1 = protocol::scan_persistent(&req1, home.path(), &env);
    assert_eq!(pass1["messages"].as_array().expect("pass1 msgs").len(), 51);
    let prints1 = pass1["kinds"]["codex"]["fingerprints"]
        .as_object()
        .expect("pass1 prints");
    assert_eq!(prints1.len(), 2);
    for (file, print) in prints1 {
        assert!(
            print["msgThrough"].as_u64().is_some(),
            "missing msgThrough on {file}: {print}"
        );
        assert!(
            print["msgHead"].as_str().is_some(),
            "missing msgHead on {file}: {print}"
        );
    }

    let req2 = protocol::parse_request(
        json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "messages": true,
            "fingerprints": {"codex": pass1["kinds"]["codex"]["fingerprints"]}
        })
        .to_string()
        .as_bytes(),
    )
    .expect("parse req2");
    let pass2 = protocol::scan_persistent(&req2, home.path(), &env);
    assert!(
        pass2["messages"].as_array().expect("pass2 msgs").is_empty(),
        "pass2 must not re-emit .jsonl.zst messages, got {}",
        pass2["messages"].as_array().expect("pass2 msgs").len()
    );
    let prints2 = pass2["kinds"]["codex"]["fingerprints"]
        .as_object()
        .expect("pass2 prints");
    for (file, print) in prints2 {
        assert_eq!(print["msgThrough"], prints1[file]["msgThrough"]);
        assert_eq!(print["msgHead"], prints1[file]["msgHead"]);
    }
}
