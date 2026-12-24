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

fn distinct_rollout(turns: u64) -> String {
    let mut out = format!("{HEADER}\n{MODEL}\n");
    for turn in 1..=turns {
        let stamp = format!(
            "2026-11-03T{:02}:{:02}:{:02}Z",
            3 + turn / 3600,
            turn / 60 % 60,
            turn % 60
        );
        let record = json!({"timestamp":stamp,"type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":turn*100,"output_tokens":turn}}
        }});
        out.push_str(&format!("{record}\n"));
    }
    out
}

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
fn a_parsed_request_settles_only_a_null_or_older_integer_usage_clock() {
    let clocks = [
        (Some(json!(null)), true),
        (Some(json!(1)), true),
        (Some(json!(-3)), true),
        (Some(json!(9)), true),
        (Some(json!(10)), false),
        (Some(json!(20)), false),
        (None, false),
        (Some(json!(5.5)), false),
        (Some(json!(1.0)), false),
        (Some(json!(1e3)), false),
        (Some(json!("1")), false),
        (Some(json!(false)), false),
        (Some(json!({})), false),
        (Some(json!([])), false),
        (Some(json!(u64::MAX)), false),
        (Some(json!(i64::MAX as u64 + 1)), false),
    ];
    let mut prints = serde_json::Map::new();
    for (n, (clock, _)) in clocks.iter().enumerate() {
        let mut print = json!({"pathKey": "p", "mtimeMs": 1});
        if let Some(clock) = clock {
            print["newestUsageMs"] = clock.clone();
        }
        prints.insert(format!("{n:064x}"), print);
    }
    let packed = protocol::pack_settled(&prints).expect("pack settled");
    let plain = json!({"kinds":["omp"],"minDateMs":0,"cwd":false,"fingerprints":{
        "_store":{"settledBefore":{"omp":10},"settledSlot":1},"omp":prints}});
    let packed = json!({"kinds":["omp"],"minDateMs":0,"cwd":false,"fingerprints":{
        "_store":{"settledBefore":{"omp":10},"settledSlot":1,"settledPacked":{"omp":packed}}}});
    let mut wrong = Vec::new();
    for (label, request) in [("plain", plain), ("packed", packed)] {
        let parsed = protocol::parse_request(request.to_string().as_bytes()).expect("parse request");
        let kind = parsed.prior.kinds.get("omp").expect("omp prints");
        for (n, (clock, settles)) in clocks.iter().enumerate() {
            let got = kind
                .get_hash(&aac_usage::prior::CompactHash::from_text(&format!("{n:064x}")))
                .map(|print| print.is_settled(10));
            if got != Some(*settles) {
                wrong.push(format!("{label} {clock:?} expected {settles} got {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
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

fn legacy_settled_slot() -> u64 {
    aac_usage::util::iso_ms("2026-12-01T18:00:00Z").expect("legacy settlement time") as u64
        / aac_usage::collector::SETTLED_CHECK_MS
}

fn unfinished_claude(answer: &Value) -> bool {
    answer["kinds"]["claude"]["partial"] == true || answer["kinds"]["claude"]["state"] == "pending"
}

fn keep_as_the_central_does(store: &mut serde_json::Map<String, Value>, answered: &Value) {
    for (key, print) in answered.as_object().into_iter().flatten() {
        if print["settledConfirmed"] != true {
            store.insert(key.clone(), print.clone());
        } else if let Some(saved) = store.get_mut(key)
            && let Some(slot) = print.get("settledCheckedSlot")
        {
            saved["settledCheckedSlot"] = slot.clone();
        }
    }
}

#[test]
fn twelve_thousand_settled_claude_files_stay_under_agent_cap_with_messages() {
    twelve_thousand_settled_claude_files(None, Index::Warm);
}

#[test]
fn twelve_thousand_settled_claude_files_stay_under_agent_cap_with_messages_after_a_cut_first_answer() {
    twelve_thousand_settled_claude_files(Some(262_144), Index::Warm);
}

#[test]
fn twelve_thousand_settled_claude_files_are_confirmed_without_a_scan_index() {
    twelve_thousand_settled_claude_files(None, Index::Lost);
}

#[test]
fn twelve_thousand_settled_claude_files_are_confirmed_in_a_new_ccs_home() {
    twelve_thousand_settled_claude_files(None, Index::NewHome);
}

#[test]
fn in_a_new_ccs_home_only_the_grown_file_sends_what_was_settled_before_messages() {
    let home = tempfile::tempdir().expect("home");
    let sessions = home.path().join(".omp/agent/sessions");
    fs::create_dir_all(&sessions).expect("sessions");
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let settled_before = now - 3 * 86_400_000;
    let turn = |input: u64, at: i64| {
        json!({"type":"message","id":format!("turn-{input}"),"timestamp":aac_usage::util::iso_from_ms(at),
            "message":{"role":"assistant","model":"gpt-6","provider":"openai",
                "usage":{"input":input,"output":1,"cacheRead":0,"cacheWrite":0}}})
        .to_string()
            + "\n"
    };
    let old = now - 10 * 86_400_000;
    let still = sessions.join("2026-11-20T10-00-00_still.jsonl");
    let grown = sessions.join("2026-11-20T10-00-00_grown.jsonl");
    for (path, input) in [(&still, 10), (&grown, 20)] {
        fs::write(path, turn(input, old)).expect("session");
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("open session")
            .set_modified(UNIX_EPOCH + Duration::from_millis(old as u64))
            .expect("old session");
    }
    let scan_in = |ccs: &Path, prints: Value| -> Value {
        let env = Env::from([
            ("CCS_HOME".into(), ccs.to_string_lossy().into_owned()),
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let request = json!({"kinds":["omp"],"minDateMs":0,"messages":true,"fingerprints":prints});
        let request = protocol::parse_request(request.to_string().as_bytes()).expect("request");
        serde_json::from_slice(&protocol::scan_persistent_owned_bytes(request, home.path(), &env)).expect("answer")
    };
    let inputs = |answer: &Value| -> Vec<u64> {
        let mut inputs: Vec<u64> = answer["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|message| message["i"].as_u64())
            .collect();
        inputs.sort_unstable();
        inputs
    };
    let slot = now as u64 / aac_usage::collector::SETTLED_CHECK_MS;
    let first_ccs = tempfile::tempdir().expect("first ccs");
    let first = scan_in(
        first_ccs.path(),
        json!({"_store":{"settledBefore":{"omp":settled_before},"settledSlot":slot}}),
    );
    assert_eq!(inputs(&first), [10, 20]);
    let mut settled = first["kinds"]["omp"]["fingerprints"]
        .as_object()
        .expect("prints")
        .clone();
    for print in settled.values_mut() {
        let fields = print.as_object_mut().expect("print");
        fields.remove("msgThrough");
        fields.remove("msgHead");
        fields.insert("settledCheckedSlot".into(), json!(legacy_settled_slot()));
        assert!(aac_usage::collector::settled_print(print, settled_before), "{print}");
    }

    let mut body = fs::read_to_string(&grown).expect("grown session");
    body.push_str(&turn(21, now - 60_000));
    fs::write(&grown, body).expect("grow");
    let new_ccs = tempfile::tempdir().expect("new ccs");
    let answer = scan_in(
        new_ccs.path(),
        json!({"_store":{
            "settledBefore":{"omp":settled_before},
            "settledSlot":slot,
            "settledPacked":{"omp":protocol::pack_settled(&settled).expect("pack")}
        }}),
    );
    assert_eq!(inputs(&answer), [20, 21], "{answer}");
    let still_file = first["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["i"] == 10))
        .and_then(|row| row["f"].as_str())
        .expect("the row of the file that stays as it was");
    assert!(
        answer["rows"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty() && rows.iter().all(|row| row["f"] != still_file)),
        "{answer}"
    );
    let still_print = &answer["kinds"]["omp"]["fingerprints"][still_file];
    assert_eq!(still_print["settledCheckedSlot"], legacy_settled_slot(), "{answer}");
    assert_eq!(still_print["recorded"], true, "{answer}");
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Index {
    Warm,
    Lost,
    NewHome,
}

struct WholeRun {
    pages: Vec<usize>,
    last: Value,
    messages: Vec<Value>,
    replaced: std::collections::BTreeSet<String>,
    store: serde_json::Map<String, Value>,
}

fn without_message_cursors(store: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    store
        .iter()
        .map(|(key, print)| {
            let mut print = print.clone();
            if let Some(fields) = print.as_object_mut() {
                fields.remove("msgThrough");
                fields.remove("msgHead");
            }
            (key.clone(), print)
        })
        .collect()
}

fn copy_folder(from: &Path, to: &Path) {
    let mut folders = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((from, to)) = folders.pop() {
        fs::create_dir_all(&to).expect("copy folder");
        for item in fs::read_dir(&from).expect("read folder").flatten() {
            let target = to.join(item.file_name());
            if item.file_type().expect("item type").is_dir() {
                folders.push((item.path(), target));
            } else {
                fs::copy(item.path(), target).expect("copy file");
            }
        }
    }
}

static REV_LIMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn twelve_thousand_settled_claude_files(first_cap: Option<usize>, index: Index) {
    use std::io::Write;

    const AGENT_BODY_CAP: usize = 8_389_552;
    const SETTLED_COUNT: usize = 12_000;
    const MAX_ANSWERS: usize = 32;
    let now_ms = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let old_ms = now_ms - 10 * 86_400_000;
    let settled_before = now_ms - 3 * 86_400_000;
    let slot = (now_ms as u64) / aac_usage::collector::SETTLED_CHECK_MS;
    let old_stamp = aac_usage::util::iso_from_ms(old_ms);
    let today_stamp = aac_usage::util::iso_from_ms(now_ms - 60_000);
    let old_time = UNIX_EPOCH + Duration::from_millis(old_ms as u64);

    let home = tempfile::tempdir().expect("temp home");
    let projects = home.path().join(".claude/projects");
    for dir_idx in 0..24usize {
        fs::create_dir_all(projects.join(format!("proj-{dir_idx:02}"))).expect("create project dir");
    }
    for i in 0..SETTLED_COUNT {
        let path = projects
            .join(format!("proj-{:02}", i % 24))
            .join(format!("sess-{i:05}.jsonl"));
        let line = json!({
            "type": "assistant",
            "timestamp": old_stamp,
            "sessionId": format!("settled-{i:05}"),
            "cwd": "/home/fixture/work",
            "message": {
                "id": format!("msg-settled-{i:05}"),
                "role": "assistant",
                "model": "claude-sonnet-5",
                "usage": {"input_tokens": 10, "output_tokens": 2, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}
            }
        })
        .to_string()
            + "\n";
        let mut file = fs::File::create(&path).expect("create settled file");
        file.write_all(line.as_bytes()).expect("write settled line");
        file.set_modified(old_time).expect("set settled mtime");
    }

    let request = |messages: bool, store: &serde_json::Map<String, Value>| {
        let (settled, recent): (serde_json::Map<String, Value>, serde_json::Map<String, Value>) = store
            .iter()
            .map(|(key, print)| (key.clone(), print.clone()))
            .partition(|(_, print)| aac_usage::collector::settled_print(print, settled_before));
        let mut req = json!({
            "kinds": ["claude"],
            "minDateMs": 0,
            "cwd": false,
            "fingerprints": {
                "_store": {
                    "settledBefore": {"claude": settled_before},
                    "settledSlot": slot,
                    "settledPacked": {"claude": protocol::pack_settled(&settled).expect("pack settled prints")}
                },
                "claude": Value::Object(recent)
            }
        });
        if messages {
            req["messages"] = json!(true);
        }
        let limit = REV_LIMIT.load(std::sync::atomic::Ordering::SeqCst);
        if limit > 0 {
            req["deadlineMs"] = json!(limit);
        }
        protocol::parse_request(req.to_string().as_bytes()).expect("parse 12k request")
    };
    let whole_run = |ccs: &Path, messages: bool, first_cap: Option<usize>, start: &serde_json::Map<String, Value>| {
        let env = Env::from([
            ("CCS_HOME".into(), ccs.to_string_lossy().into_owned()),
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let mut run = WholeRun {
            pages: Vec::new(),
            last: Value::Null,
            messages: Vec::new(),
            replaced: std::collections::BTreeSet::new(),
            store: start.clone(),
        };
        let mut first_cap = first_cap;
        for _ in 0..MAX_ANSWERS {
            let cap = first_cap.take().unwrap_or(AGENT_BODY_CAP);
            let bytes = protocol::scan_persistent_bounded_bytes(request(messages, &run.store), home.path(), &env, cap);
            assert!(
                bytes.len() <= cap,
                "messages={messages} reply {} exceeded its cap {cap}",
                bytes.len()
            );
            run.pages.push(bytes.len());
            let answer: Value = serde_json::from_slice(&bytes).expect("parse bounded reply");
            let limit = REV_LIMIT.load(std::sync::atomic::Ordering::SeqCst);
            if limit > 0 {
                let kind = &answer["kinds"]["claude"];
                println!(
                    "REV12K limit={limit} messages={messages} answer={} prints={} partial={} state={} cut={} bytes={}",
                    run.pages.len(),
                    kind["fingerprints"].as_object().map_or(0, |m| m.len()),
                    kind["partial"],
                    kind["state"],
                    answer["messagesCut"],
                    bytes.len()
                );
            }
            keep_as_the_central_does(&mut run.store, &answer["kinds"]["claude"]["fingerprints"]);
            run.messages
                .extend(answer["messages"].as_array().into_iter().flatten().cloned());
            run.replaced.extend(
                answer["kinds"]["claude"]["replacedFiles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|file| file.as_str().map(str::to_owned)),
            );
            if !unfinished_claude(&answer) && answer["messagesCut"] != true {
                run.last = answer;
                return run;
            }
        }
        panic!(
            "the messages={messages} run did not become whole within {MAX_ANSWERS} answers: {:?}",
            run.pages
        );
    };

    let setup_ccs = tempfile::tempdir().expect("setup ccs");
    let mut settled_map = whole_run(setup_ccs.path(), true, None, &serde_json::Map::new()).store;
    assert_eq!(
        settled_map.len(),
        SETTLED_COUNT,
        "the setup scan holds every settled file"
    );
    for (index, print) in settled_map.values_mut().enumerate() {
        if index % 2 == 0 {
            print["settledCheckedSlot"] = json!(slot);
        } else if let Some(fields) = print.as_object_mut() {
            fields.remove("msgThrough");
            fields.remove("msgHead");
            fields.insert("settledCheckedSlot".into(), json!(legacy_settled_slot()));
        }
    }
    assert!(
        settled_map
            .values()
            .all(|print| aac_usage::collector::settled_print(print, settled_before)),
        "every print the setup scan kept is settled"
    );

    let active_dir = projects.join("active-today");
    fs::create_dir_all(&active_dir).expect("create active dir");
    let active_line = json!({
        "type": "assistant",
        "timestamp": today_stamp,
        "sessionId": "active-session-today",
        "cwd": "/home/fixture/work",
        "message": {
            "id": "msg-active-today-1",
            "role": "assistant",
            "model": "claude-sonnet-5",
            "usage": {"input_tokens": 123, "output_tokens": 45, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}
        }
    })
    .to_string()
        + "\n";
    fs::write(active_dir.join("today-turn.jsonl"), active_line.as_bytes()).expect("write active file");

    let warmed = |name: &str| {
        let ccs = tempfile::tempdir().expect(name);
        if index != Index::NewHome {
            copy_folder(setup_ccs.path(), ccs.path());
        }
        if index == Index::Lost {
            fs::remove_dir_all(ccs.path().join("analytics-scan-index-v1")).expect("lose the scan index");
        }
        ccs
    };
    let without_ccs = warmed("messages=false ccs");
    let with_ccs = warmed("messages=true ccs");
    REV_LIMIT.store(
        std::env::var("REV_LIMIT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        std::sync::atomic::Ordering::SeqCst,
    );
    let without_msgs = whole_run(without_ccs.path(), false, first_cap, &settled_map);
    let with_msgs = whole_run(with_ccs.path(), true, first_cap, &settled_map);

    for (messages, run) in [(false, &without_msgs), (true, &with_msgs)] {
        let settled = run
            .replaced
            .iter()
            .filter(|file| settled_map.contains_key(*file))
            .count();
        assert_eq!(
            (settled, run.replaced.len()),
            (0, 1),
            "{index:?} messages={messages}: (settled files, all files) answered as changed, only the active one is"
        );
    }

    let without_bytes: usize = without_msgs.pages.iter().sum();
    let with_bytes: usize = with_msgs.pages.iter().sum();
    assert!(
        with_bytes <= without_bytes + 65_536,
        "messages=true pages {:?} ({with_bytes} B) should stay close to messages=false pages {:?} ({without_bytes} B)",
        with_msgs.pages,
        without_msgs.pages
    );
    let msgs = with_msgs.messages.clone();
    let once_confirmed = |ccs: &Path, messages: bool, run: WholeRun| {
        if index != Index::NewHome {
            return run;
        }
        let next = whole_run(ccs, messages, None, &run.store);
        assert_eq!(next.messages, Vec::<Value>::new(), "messages={messages} sent again");
        assert!(
            next.replaced.is_empty(),
            "messages={messages} answered as changed again"
        );
        assert_eq!(next.pages.len(), 1, "messages={messages} took more than one answer");
        next
    };
    let without_msgs = once_confirmed(without_ccs.path(), false, without_msgs);
    let with_msgs = once_confirmed(with_ccs.path(), true, with_msgs);
    let without_store = without_message_cursors(&without_msgs.store);
    let with_store = without_message_cursors(&with_msgs.store);
    let differing: Vec<&String> = without_store
        .keys()
        .chain(with_store.keys())
        .filter(|key| without_store.get(*key) != with_store.get(*key))
        .collect();
    let first_fields: Vec<(&String, Option<&Value>, Option<&Value>)> = differing
        .first()
        .and_then(|key| {
            Some((
                without_store.get(*key)?.as_object()?,
                with_store.get(*key)?.as_object()?,
            ))
        })
        .map(|(without, with)| {
            without
                .keys()
                .chain(with.keys())
                .filter(|field| without.get(*field) != with.get(*field))
                .map(|field| (field, without.get(field), with.get(field)))
                .collect()
        })
        .unwrap_or_default();
    assert!(
        differing.is_empty(),
        "both runs end with the same store apart from msgThrough and msgHead, which only the messages=true run advances: {} of {} prints differ, first {:?} in {first_fields:?}",
        differing.len(),
        without_store.len(),
        differing.first()
    );

    assert_eq!(with_msgs.last["kinds"]["claude"]["settledPacked"], true);
    assert_eq!(
        msgs.len(),
        1,
        "only the 1 active turn should emit a message, never settled files: got {}",
        msgs.len()
    );
    assert_eq!(msgs[0]["i"], 123);
    assert_eq!(msgs[0]["o"], 45);
    let fps = with_msgs.last["kinds"]["claude"]["fingerprints"]
        .as_object()
        .expect("fingerprints");
    let confirmed = fps.values().filter(|print| print["settledConfirmed"] == true).count();
    assert_eq!(
        confirmed, SETTLED_COUNT,
        "all 12,000 settled files must stay settledConfirmed"
    );
}

#[test]
fn half_paged_file_does_not_settle_before_messages_finish() {
    let base = json!({
        "pathKey": "k",
        "mtimeMs": 5,
        "newestUsageMs": 5,
    });
    assert!(aac_usage::collector::settled_print(&base, 10), "pre-R66 print settles");

    let mut complete = base.clone();
    complete["msgThrough"] = json!(100);
    complete["msgHead"] = json!("abcd");
    assert!(
        aac_usage::collector::settled_print(&complete, 10),
        "completed message cursor print settles"
    );

    let mut half_paged = base.clone();
    half_paged["msgThrough"] = json!(50);
    assert!(
        !aac_usage::collector::settled_print(&half_paged, 10),
        "half-paged print (msgThrough without msgHead) must not settle"
    );
    half_paged["msgHead"] = Value::Null;
    assert!(
        !aac_usage::collector::settled_print(&half_paged, 10),
        "half-paged print (msgHead: null) must not settle"
    );

    let home = tempfile::tempdir().expect("temp home");
    let path = fixture(home.path());
    let body = rollout(2, 100);
    fs::write(&path, &body).expect("write rollout");
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("open rollout")
        .set_modified(UNIX_EPOCH + Duration::from_millis((AT - 10_000) as u64))
        .expect("set mtime");

    let env = Env::from([
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let first_req = protocol::parse_request(
        json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "messages": true,
            "fingerprints": {"_store": {"settledBefore": {"codex": 0}, "settledSlot": 1}}
        })
        .to_string()
        .as_bytes(),
    )
    .expect("first req");
    let first = protocol::scan(&first_req, home.path(), &env);
    let mut fps = first["kinds"]["codex"]["fingerprints"].clone();
    let key = fps.as_object().expect("fps").keys().next().expect("key").clone();
    fps[&key]["msgThrough"] = json!(0);
    fps[&key].as_object_mut().expect("obj").remove("msgHead");

    let second_req = protocol::parse_request(
        json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "messages": true,
            "fingerprints": {
                "_store": {"settledBefore": {"codex": AT + 10_000}, "settledSlot": 1},
                "codex": fps
            }
        })
        .to_string()
        .as_bytes(),
    )
    .expect("second req");
    let second = protocol::scan(&second_req, home.path(), &env);
    assert_eq!(
        second["messages"].as_array().expect("messages").len(),
        2,
        "half-paged settled file must still deliver its remaining messages: {second}"
    );
    assert!(
        second["kinds"]["codex"]["fingerprints"][&key]["msgHead"].is_string(),
        "completed scan must seal msgHead"
    );
}

#[test]
fn messages_false_growth_preserves_a_partial_prefix_for_the_next_messages_scan() {
    let home = tempfile::tempdir().expect("temp home");
    let path = fixture(home.path());
    let turn1 = rollout(1, 100);
    fs::write(&path, &turn1).expect("write turn1");
    let env = Env::from([
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let run = |messages: bool, prior: Option<&Value>| {
        let mut prints = json!({"_store": {"settledBefore": {}, "settledSlot": 1}});
        if let Some(prior) = prior {
            prints["codex"] = prior["kinds"]["codex"]["fingerprints"].clone();
        }
        let mut req = json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "cwd": false,
            "fingerprints": prints
        });
        if messages {
            req["messages"] = json!(true);
        }
        let parsed = protocol::parse_request(req.to_string().as_bytes()).expect("parse");
        protocol::scan(&parsed, home.path(), &env)
    };

    let pass1 = run(true, None);
    assert_eq!(pass1["messages"].as_array().expect("p1").len(), 1);
    let key1 = pass1["messages"][0]["key"].as_str().expect("k1").to_owned();

    let turn2_line = format!(
        "{}\n",
        json!({"timestamp":"2026-11-03T03:39:31Z","type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":250,"output_tokens":5}}
        }})
    );
    let turn2 = format!("{turn1}{turn2_line}");
    fs::write(&path, &turn2).expect("write turn2");
    let pass2 = run(false, Some(&pass1));
    let p2_print = print(&pass2);
    assert_eq!(p2_print["msgThrough"], json!(turn1.len() as u64));
    assert!(
        p2_print["msgHead"].is_array(),
        "the previous cursor needs a verified prefix for the next message scan: {p2_print}"
    );

    let pass3 = run(true, Some(&pass2));
    let p3_msgs = pass3["messages"].as_array().expect("p3");
    assert_eq!(p3_msgs.len(), 1, "turn 2 must be delivered once after resume: {pass3}");
    assert_eq!(p3_msgs[0]["i"], json!(150));
    assert_ne!(p3_msgs[0]["key"].as_str().expect("k2"), key1);
    assert_eq!(print(&pass3)["msgThrough"], json!(turn2.len() as u64));
    assert!(print(&pass3)["msgHead"].is_string());
}

#[test]
fn unterminated_trailing_jsonl_line_delivers_message_once_when_complete() {
    let home = tempfile::tempdir().expect("temp home");
    let h = home.path();
    let ccs = tempfile::tempdir().expect("temp ccs");
    let env = Env::from([
        ("CCS_HOME".into(), ccs.path().to_string_lossy().into_owned()),
        ("HOME".into(), h.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);

    let codex_path = fixture(h);
    let codex_prefix = format!(
        "{HEADER}\n{MODEL}\n{}\n",
        json!({"timestamp":"2026-11-03T03:38:31Z","type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":10}}
        }})
    );
    let codex_turn2 = format!(
        "{}\n",
        json!({"timestamp":"2026-11-03T03:39:31Z","type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":250,"output_tokens":25}}
        }})
    );

    let claude_path = h.join(".claude/projects/p1/midwrite.jsonl");
    fs::create_dir_all(claude_path.parent().expect("claude parent")).expect("mkdir claude");
    let claude_prefix = format!(
        "{}\n",
        json!({"type":"assistant","timestamp":"2026-11-03T03:38:31Z","sessionId":"s-cl-1","cwd":"/home/u/p",
            "requestId":"req-1","message":{"id":"msg-1","model":"claude-sonnet-5",
            "usage":{"input_tokens":100,"output_tokens":10,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}})
    );
    let claude_turn2 = format!(
        "{}\n",
        json!({"type":"assistant","timestamp":"2026-11-03T03:39:31Z","sessionId":"s-cl-1","cwd":"/home/u/p",
            "requestId":"req-2","message":{"id":"msg-2","model":"claude-sonnet-5",
            "usage":{"input_tokens":150,"output_tokens":15,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}})
    );

    let omp_path = h.join(".omp/agent/sessions/2026-11-03T03-38-31_midwrite.jsonl");
    fs::create_dir_all(omp_path.parent().expect("omp parent")).expect("mkdir omp");
    let omp_prefix = format!(
        "{}\n",
        json!({"type":"message","timestamp":"2026-11-03T03:38:31Z",
            "message":{"role":"assistant","model":"gpt-6","provider":"openai",
            "usage":{"input":100,"output":10,"cacheRead":0,"cacheWrite":0}}})
    );
    let omp_turn2 = format!(
        "{}\n",
        json!({"type":"message","timestamp":"2026-11-03T03:39:31Z",
            "message":{"role":"assistant","model":"gpt-6","provider":"openai",
            "usage":{"input":150,"output":15,"cacheRead":0,"cacheWrite":0}}})
    );

    let vibe_dir = h.join(".vibe/logs/session/unified/vibe-midwrite");
    fs::create_dir_all(vibe_dir.join("journal")).expect("mkdir vibe");
    fs::write(
        vibe_dir.join("meta.json"),
        json!({
            "session_id": "vibe-midwrite",
            "start_time": "2026-11-03T03:38:31Z",
            "environment": {"working_directory": "/home/u/work"},
            "config": {"active_model": "devstral", "model_name": "devstral"}
        })
        .to_string(),
    )
    .expect("write vibe meta");
    let vibe_path = vibe_dir.join("journal/events.jsonl");
    let vibe_record = |action: &str, at_ms: i64, input: u64, output: u64| {
        format!(
            "{}\n",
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
                            "cached_input_tokens": 0,
                            "cache_write_tokens": 0,
                            "reasoning_tokens": 0,
                            "total_tokens": input + output
                        }}
                    },
                    "determinism": {"random_seed": 0, "time_unix_ms": at_ms},
                    "input_id": format!("in-{action}"),
                    "protocol_version": 1
                }}
            })
        )
    };
    let vibe_prefix = vibe_record("act-1", 1_793_677_111_000, 100, 10);
    let vibe_turn2 = vibe_record("act-2", 1_793_677_171_000, 150, 15);

    let muse_path = h.join(".local/share/muse/sessions/muse-midwrite/session.jsonl");
    fs::create_dir_all(muse_path.parent().expect("muse parent")).expect("mkdir muse");
    let muse_prefix = format!(
        "{}\n",
        json!({"recorded_at": 1_793_677_111, "payload": {"event": {"kind": "model_completed", "model": "glm-5",
            "usage": {"input_tokens": 100, "output_tokens": 10, "cache_read_tokens": 0, "cache_write_tokens": 0}}}})
    );
    let muse_turn2 = format!(
        "{}\n",
        json!({"recorded_at": 1_793_677_171, "payload": {"event": {"kind": "model_completed", "model": "glm-5",
            "usage": {"input_tokens": 150, "output_tokens": 15, "cache_read_tokens": 0, "cache_write_tokens": 0}}}})
    );

    let line1_path = h.join(".claude/projects/p1/partial-first-line.jsonl");
    let line1_full = format!(
        "{}\n",
        json!({"type":"assistant","timestamp":"2026-11-03T03:40:31Z","sessionId":"s-cl-line1","cwd":"/home/u/p",
            "requestId":"req-l1","message":{"id":"msg-l1","model":"claude-sonnet-5",
            "usage":{"input_tokens":77,"output_tokens":7,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}})
    );

    let cases: [(&str, &std::path::Path, &str, &str); 5] = [
        ("codex", &codex_path, &codex_prefix, &codex_turn2),
        ("claude", &claude_path, &claude_prefix, &claude_turn2),
        ("omp", &omp_path, &omp_prefix, &omp_turn2),
        ("vibe", &vibe_path, &vibe_prefix, &vibe_turn2),
        ("muse", &muse_path, &muse_prefix, &muse_turn2),
    ];

    for (_, path, prefix, turn2) in &cases {
        let partial = format!("{prefix}{}", &turn2[..40]);
        fs::write(path, partial.as_bytes()).expect("write pass1 partial");
    }
    fs::write(&line1_path, &line1_full.as_bytes()[..40]).expect("write partial line 1");

    let kinds = ["codex", "claude", "omp", "vibe", "muse"];
    let run_all = |prior: Option<&Value>| {
        let mut fingerprints = serde_json::Map::new();
        if let Some(prior) = prior {
            for kind in kinds {
                fingerprints.insert(kind.into(), prior["kinds"][kind]["fingerprints"].clone());
            }
        }
        let req = protocol::parse_request(
            json!({
                "kinds": kinds,
                "minDateMs": 0,
                "messages": true,
                "cwd": false,
                "fingerprints": fingerprints
            })
            .to_string()
            .as_bytes(),
        )
        .expect("parse all-kinds req");
        protocol::scan_persistent(&req, h, &env)
    };

    let pass1 = run_all(None);
    let mut pass1_keys: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for m in pass1["messages"].as_array().expect("p1 messages") {
        pass1_keys
            .entry(m["k"].as_str().expect("k").to_owned())
            .or_default()
            .push(m["key"].as_str().expect("key").to_owned());
    }
    for (kind, path, prefix, _) in &cases {
        assert_eq!(
            pass1_keys.get(*kind).map_or(0, Vec::len),
            1,
            "{kind}: pass 1 must emit Turn 1 only: {pass1_keys:?}"
        );
        let fp_map = pass1["kinds"][*kind]["fingerprints"].as_object().expect("fps");
        let fp = if *kind == "claude" {
            let key = aac_usage::util::filekey("claude", &aac_usage::util::realpath(path));
            &fp_map[&key]
        } else {
            fp_map.values().next().expect("fp")
        };
        assert_eq!(
            fp["msgThrough"].as_u64(),
            Some(prefix.len() as u64),
            "{kind}: msgThrough must stop at the last newline-terminated line ({}), not EOF: {fp}",
            prefix.len()
        );
    }
    let line1_key = aac_usage::util::filekey("claude", &aac_usage::util::realpath(&line1_path));
    assert_eq!(
        pass1["kinds"]["claude"]["fingerprints"][&line1_key]["msgThrough"].as_u64(),
        Some(0),
        "partial line 1 must leave msgThrough at 0"
    );

    for (_, path, prefix, turn2) in &cases {
        let complete = format!("{prefix}{turn2}");
        fs::write(path, complete.as_bytes()).expect("write completed file");
    }
    fs::write(&line1_path, line1_full.as_bytes()).expect("write completed line 1");

    let pass2 = run_all(Some(&pass1));
    let mut pass2_keys: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for m in pass2["messages"].as_array().expect("p2 messages") {
        pass2_keys
            .entry(m["k"].as_str().expect("k").to_owned())
            .or_default()
            .push(m["key"].as_str().expect("key").to_owned());
    }
    for (kind, path, prefix, turn2) in &cases {
        let expected_msgs = if *kind == "claude" { 2 } else { 1 };
        let got = pass2_keys.get(*kind).cloned().unwrap_or_default();
        assert_eq!(
            got.len(),
            expected_msgs,
            "{kind}: pass 2 must deliver completed Turn 2 (and Line 1 for claude), got {got:?}"
        );
        for key in &got {
            assert!(
                !pass1_keys[*kind].contains(key),
                "{kind}: Turn 1 key {key} must not be duplicated in pass 2"
            );
        }
        let events: u64 = pass2["rows"]
            .as_array()
            .expect("p2 rows")
            .iter()
            .filter(|r| r["k"] == *kind)
            .filter(|r| *kind != "claude" || r["f"] != line1_key)
            .map(|r| r["n"].as_u64().unwrap_or(0))
            .sum();
        assert_eq!(events, 2, "{kind}: hour rows must count both turns");
        let fp_map = pass2["kinds"][*kind]["fingerprints"].as_object().expect("p2 fps");
        let fp = if *kind == "claude" {
            let key = aac_usage::util::filekey("claude", &aac_usage::util::realpath(path));
            &fp_map[&key]
        } else {
            fp_map.values().next().expect("p2 fp")
        };
        assert_eq!(
            fp["msgThrough"].as_u64(),
            Some((prefix.len() + turn2.len()) as u64),
            "{kind}: msgThrough must advance to completed EOF"
        );
    }

    let pass3 = run_all(Some(&pass2));
    assert!(
        pass3["messages"].as_array().expect("p3 messages").is_empty(),
        "pass 3 must emit 0 messages after completion, got {}",
        pass3["messages"]
    );
}

#[test]
fn unreached_old_files_past_message_cap_do_not_settle_and_deliver_once() {
    use std::collections::HashSet;
    use std::io::Write as _;

    const CAP: usize = 8_389_552;
    const KINDS: [&str; 3] = ["claude", "codex", "omp"];

    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let old_ms = now - 10 * 86_400_000;
    let settled_before = now - 3 * 86_400_000;
    let slot = now as u64 / aac_usage::collector::SETTLED_CHECK_MS;

    let home = tempfile::tempdir().expect("temp home");
    let ccs = tempfile::tempdir().expect("temp ccs");
    let h = home.path();
    let write_old = |path: &Path, body: &str| {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        let mut f = fs::File::create(path).expect("create");
        f.write_all(body.as_bytes()).expect("write");
        f.set_modified(UNIX_EPOCH + Duration::from_millis(old_ms as u64))
            .expect("mtime");
    };
    let iso = aac_usage::util::iso_from_ms;

    let mut expected = 0usize;
    for f in 0..30usize {
        let mut body = String::new();
        for l in 0..700usize {
            let at = old_ms - (f as i64 * 1000) - (l as i64 * 10);
            body.push_str(
                &(json!({
                    "type": "assistant",
                    "timestamp": iso(at),
                    "sessionId": format!("s-{f}"),
                    "cwd": "/home/fixture/work",
                    "requestId": format!("req-{f}-{l}"),
                    "message": {
                        "id": format!("msg-{f}-{l}"),
                        "role": "assistant",
                        "model": "claude-sonnet-5",
                        "content": [{"type": "text", "text": "ok"}],
                        "usage": {
                            "input_tokens": 10,
                            "output_tokens": 2,
                            "cache_read_input_tokens": 0,
                            "cache_creation_input_tokens": 0
                        }
                    }
                })
                .to_string()
                    + "\n"),
            );
            expected += 1;
        }
        write_old(
            &h.join(format!(".claude/projects/proj-{:02}/sess-{f:05}.jsonl", f % 8)),
            &body,
        );
    }
    for f in 0..3usize {
        let mut body = format!(
            "{}\n{}\n",
            json!({"type": "session_meta", "payload": {"id": format!("codex-{f}"), "model_provider": "openai"}}),
            json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
        );
        for l in 1..=50usize {
            let at = old_ms - (f as i64 * 1000) + (l as i64 * 10);
            body.push_str(
                &(json!({
                    "timestamp": iso(at),
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {"total_token_usage": {"input_tokens": l * 10, "output_tokens": l}}
                    }
                })
                .to_string()
                    + "\n"),
            );
            expected += 1;
        }
        write_old(
            &h.join(format!(
                ".codex/sessions/2026/11/20/rollout-2026-11-20T03-38-31-{f:08x}-b191-7a42-9bd9-c0b3dd7f3f33.jsonl"
            )),
            &body,
        );
    }
    for f in 0..3usize {
        let mut body = String::new();
        for l in 0..50usize {
            let at = old_ms - (f as i64 * 1000) - (l as i64 * 10);
            body.push_str(
                &(json!({
                    "type": "message",
                    "timestamp": iso(at),
                    "message": {
                        "role": "assistant",
                        "model": "gpt-6",
                        "provider": "openai",
                        "content": "ok",
                        "usage": {"input": 10, "output": 2, "cacheRead": 0, "cacheWrite": 0}
                    }
                })
                .to_string()
                    + "\n"),
            );
            expected += 1;
        }
        write_old(
            &h.join(format!(".omp/agent/sessions/2026-11-20T10-00-00_f{f:05}.jsonl")),
            &body,
        );
    }

    let env = Env::from([
        ("CCS_HOME".into(), ccs.path().to_string_lossy().into_owned()),
        ("HOME".into(), h.to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);

    let mut prints = serde_json::Map::new();
    let build_req = |prints: &serde_json::Map<String, Value>| -> (Vec<u8>, usize) {
        let mut store = json!({"settledBefore": {}, "settledSlot": slot});
        let mut fps = serde_json::Map::new();
        let mut half_paged_packed = 0usize;
        for kind in KINDS {
            store["settledBefore"][kind] = json!(settled_before);
            let kind_prints = prints.get(kind).and_then(Value::as_object).cloned().unwrap_or_default();
            let mut settled = serde_json::Map::new();
            let mut open = serde_json::Map::new();
            for (key, print) in kind_prints {
                if aac_usage::collector::settled_print(&print, settled_before) {
                    if print["msgThrough"].as_u64().is_some() && !print["msgHead"].is_string() {
                        half_paged_packed += 1;
                    }
                    settled.insert(key, print);
                } else {
                    open.insert(key, print);
                }
            }
            if !settled.is_empty() {
                store["settledPacked"][kind] = json!(protocol::pack_settled(&settled).expect("pack"));
            }
            fps.insert(kind.into(), Value::Object(open));
        }
        fps.insert("_store".into(), store);
        let req = json!({
            "kinds": KINDS,
            "minDateMs": 0,
            "cwd": false,
            "messages": true,
            "fingerprints": fps
        });
        (req.to_string().into_bytes(), half_paged_packed)
    };
    let apply_answer = |prints: &mut serde_json::Map<String, Value>, answer: &Value| {
        for kind in KINDS {
            let Some(fps) = answer["kinds"][kind]["fingerprints"].as_object() else {
                continue;
            };
            let entry = prints.entry(kind.to_owned()).or_insert_with(|| json!({}));
            for (key, print) in fps {
                if print["settledConfirmed"] == true {
                    if let Some(prior) = entry.get_mut(key)
                        && let Some(slot_val) = print.get("settledCheckedSlot")
                    {
                        prior["settledCheckedSlot"] = slot_val.clone();
                    }
                    continue;
                }
                entry[key] = print.clone();
            }
        }
    };

    let scan_page = |req: &[u8]| {
        aac_usage::with_fixture_clock(|| {
            protocol::scan_persistent_bounded_bytes(protocol::parse_request(req).expect("parse"), h, &env, CAP)
        })
    };
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut dups = 0usize;
    let mut pages = 0usize;
    loop {
        pages += 1;
        assert!(
            pages <= 12,
            "paging never finished (delivered {} of {expected})",
            seen.len()
        );
        let (req, half_packed) = build_req(&prints);
        assert_eq!(half_packed, 0, "a half-paged print was packed as settled");
        let reply = scan_page(&req);
        assert!(reply.len() <= CAP, "page {pages}: reply {} > cap {CAP}", reply.len());
        let answer: Value = serde_json::from_slice(&reply).expect("decode");
        let msgs = answer["messages"].as_array().cloned().unwrap_or_default();
        for kind in KINDS {
            if let Some(fps) = answer["kinds"][kind]["fingerprints"].as_object() {
                for (key, print) in fps {
                    if print["settledConfirmed"] == true {
                        let prior = &prints[kind][key];
                        assert!(
                            !(prior["msgThrough"].as_u64().is_some() && !prior["msgHead"].is_string()),
                            "half-paged {kind} {key} confirmed settled"
                        );
                    }
                }
            }
        }
        for m in &msgs {
            let id = (
                m["k"].as_str().expect("k").to_owned(),
                m["key"].as_str().expect("key").to_owned(),
            );
            if !seen.insert(id) {
                dups += 1;
            }
        }
        apply_answer(&mut prints, &answer);
        if pages == 1 {
            for kind in KINDS {
                let unsent: Vec<&Value> = prints[kind]
                    .as_object()
                    .expect("kind prints")
                    .values()
                    .filter(|p| !p["msgHead"].is_string())
                    .collect();
                assert!(!unsent.is_empty(), "expected unsent files in {kind} after page 1 cap");
                for p in unsent {
                    assert!(
                        p["msgThrough"].as_u64().is_some(),
                        "unreached {kind} print must carry msgThrough so it does not settle: {p}"
                    );
                    assert!(
                        !aac_usage::collector::settled_print(p, settled_before),
                        "unreached {kind} print must not settle before messages send: {p}"
                    );
                }
            }
        }
        let half = KINDS
            .iter()
            .filter_map(|k| prints.get(*k).and_then(Value::as_object))
            .flat_map(|m| m.values())
            .filter(|p| !p["msgHead"].is_string())
            .count();
        if msgs.is_empty() && half == 0 {
            break;
        }
    }
    assert_eq!(dups, 0, "duplicated messages across pages");
    assert_eq!(seen.len(), expected, "every usage line delivered once");

    let (req, _) = build_req(&prints);
    let reply = scan_page(&req);
    let answer: Value = serde_json::from_slice(&reply).expect("decode steady");
    assert_eq!(answer["messages"].as_array().map_or(0, Vec::len), 0);
    assert!(reply.len() < CAP / 2);

    for kind in KINDS {
        if let Some(m) = prints.get_mut(kind).and_then(Value::as_object_mut) {
            for p in m.values_mut() {
                let obj = p.as_object_mut().expect("obj");
                obj.remove("msgThrough");
                obj.remove("msgHead");
                obj.insert("settledCheckedSlot".into(), json!(legacy_settled_slot()));
            }
        }
    }
    let (req, _) = build_req(&prints);
    let reply = scan_page(&req);
    let answer: Value = serde_json::from_slice(&reply).expect("decode r65");
    let confirmed: usize = KINDS
        .iter()
        .filter_map(|k| answer["kinds"][*k]["fingerprints"].as_object())
        .flat_map(|m| m.values())
        .filter(|p| p["settledConfirmed"] == true)
        .count();
    assert_eq!(confirmed, 36, "all 36 pre-66 settled prints must stay settledConfirmed");
    assert_eq!(answer["messages"].as_array().map_or(0, Vec::len), 0);
    assert!(reply.len() < CAP / 2);
}

#[test]
fn bounded_bytes_hours_only_fallback_keeps_old_files_unsettled_until_messages_send() {
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let old_ms = now - 10 * 86_400_000;
    let settled_before = now - 3 * 86_400_000;
    let slot = now as u64 / aac_usage::collector::SETTLED_CHECK_MS;

    let home = tempfile::tempdir().expect("temp home");
    let ccs = tempfile::tempdir().expect("temp ccs");
    let path = fixture(home.path());
    let mut body = format!("{HEADER}\n{MODEL}\n");
    for turn in 1..=5u64 {
        let iso = aac_usage::util::iso_from_ms(old_ms + (turn as i64) * 1000);
        let record = json!({
            "timestamp": iso,
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {"total_token_usage": {"input_tokens": turn * 100, "output_tokens": turn}}
            }
        });
        body.push_str(&format!("{record}\n"));
    }
    fs::write(&path, &body).expect("write rollout");
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("open rollout")
        .set_modified(UNIX_EPOCH + Duration::from_millis(old_ms as u64))
        .expect("set mtime");

    let env = Env::from([
        ("CCS_HOME".into(), ccs.path().to_string_lossy().into_owned()),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);

    let req1 = protocol::parse_request(
        json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "cwd": false,
            "messages": true,
            "fingerprints": {"_store": {"settledBefore": {"codex": 0}, "settledSlot": slot}}
        })
        .to_string()
        .as_bytes(),
    )
    .expect("req1");
    let reply1 = protocol::scan_persistent_bounded_bytes(req1, home.path(), &env, 1);
    let answer1: Value = serde_json::from_slice(&reply1).expect("answer1");
    assert!(
        answer1.get("messages").is_none(),
        "tiny cap must trigger hours-only fallback: {answer1}"
    );
    let fp1 = print(&answer1);
    let first_turn = (HEADER.len() + MODEL.len() + 2) as u64;
    assert_eq!(
        fp1["msgThrough"].as_u64(),
        Some(first_turn),
        "hours-only fallback must rewind the fresh print to its first dropped message: {fp1}"
    );
    assert!(
        fp1.get("msgHead").is_none(),
        "hours-only fallback must keep fresh print headless: {fp1}"
    );
    assert!(
        !aac_usage::collector::settled_print(fp1, settled_before),
        "hours-only fallback print must not settle before messages send: {fp1}"
    );

    let fps1 = answer1["kinds"]["codex"]["fingerprints"].as_object().expect("fps1");
    let mut settled = serde_json::Map::new();
    let mut open = serde_json::Map::new();
    for (k, p) in fps1 {
        if aac_usage::collector::settled_print(p, settled_before) {
            settled.insert(k.clone(), p.clone());
        } else {
            open.insert(k.clone(), p.clone());
        }
    }
    assert!(settled.is_empty(), "fallback print must not pack as settled");
    let req2 = protocol::parse_request(
        json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "cwd": false,
            "messages": true,
            "fingerprints": {
                "_store": {"settledBefore": {"codex": settled_before}, "settledSlot": slot},
                "codex": open
            }
        })
        .to_string()
        .as_bytes(),
    )
    .expect("req2");
    let reply2 = protocol::scan_persistent_bounded_bytes(req2, home.path(), &env, 8_389_552);
    let answer2: Value = serde_json::from_slice(&reply2).expect("answer2");
    assert_eq!(
        answer2["messages"].as_array().expect("p2 msgs").len(),
        5,
        "pass 2 must deliver all 5 messages once after fallback: {answer2}"
    );
    assert!(
        print(&answer2)["msgHead"].is_string(),
        "pass 2 must seal msgHead after delivering messages"
    );
}

fn scan_codex_messages(home: &Path, previous: Option<&Value>) -> Value {
    let mut prints = json!({"_store":{"settledBefore":{"codex":0},"settledSlot":1}});
    if let Some(previous) = previous {
        prints["codex"] = previous["kinds"]["codex"]["fingerprints"].clone();
    }
    let request = protocol::parse_request(
        json!({"kinds":["codex"], "minDateMs":0, "messages":true, "fingerprints":prints})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("CCS_HOME".into(), home.join("ccs").to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    protocol::scan(&request, home, &env)
}

fn codex_cursor_event(second: usize, input: usize, output: usize) -> String {
    let time = format!("2026-11-03T03:38:{:02}.{:03}Z", second / 1000, second % 1000);
    format!(
        "{}\n",
        json!({"timestamp":time,"type":"event_msg","payload":{
            "type":"token_count","info":{"total_token_usage":{"input_tokens":input,"output_tokens":output}}
        }})
    )
}

fn append_rollout(path: &Path, data: &str) {
    use std::io::Write;

    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(data.as_bytes())
        .unwrap();
}

#[test]
fn plain_codex_cursor_replays_a_line_split_at_the_update_21_position() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let first_turn = format!("{HEADER}\n{}", codex_cursor_event(0, 10, 1));
    let first_turn = format!("{:299}\n", first_turn.trim_end());
    assert_eq!(first_turn.len(), 300);
    let second_turn = codex_cursor_event(1000, 20, 2);
    fs::write(&path, format!("{first_turn}{}", &second_turn[..80])).unwrap();
    let mut first = scan_codex_messages(home.path(), None);
    assert_eq!(first["messages"].as_array().unwrap().len(), 1);
    let old_head = aac_usage::util::head_digest(&path, 380).unwrap();
    let fingerprint = first["kinds"]["codex"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    fingerprint["msgThrough"] = json!(380);
    fingerprint["msgHead"] = json!(old_head);

    append_rollout(&path, &second_turn[80..]);
    let next = scan_codex_messages(home.path(), Some(&first));
    let fresh = scan_codex_messages(home.path(), None);
    assert_eq!(fresh["messages"].as_array().unwrap().len(), 2);
    assert_eq!(first["messages"][0]["key"], fresh["messages"][0]["key"]);
    assert_eq!(next["messages"], json!([fresh["messages"][1]]));
    let quiet = scan_codex_messages(home.path(), Some(&next));
    assert_eq!(quiet["messages"], json!([]));
}

#[test]
fn plain_codex_cursor_replays_an_atomic_replacement_with_the_same_head() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let event = |second: u8, input: u8| {
        let payload = json!({"type":"token_count","info":{"total_token_usage":{"input_tokens":input}}});
        format!(r#"{{"timestamp":"2026-11-03T03:38:{second:02}Z","type":"event_msg","payload":{payload}}}"#)
    };
    let prefix = format!("{HEADER}\n{}", event(0, 10));
    let prefix = format!("{prefix:292}\n");
    let rollout = |second, third| {
        let body = format!("{prefix}{}\n{}", event(second, 20), event(third, 30));
        format!("{body:607}\n")
    };
    let first = rollout(1, 2);
    let second = rollout(3, 4);
    assert_eq!(first.len(), 608);
    assert_eq!(first.len(), second.len());
    let first_change = first
        .bytes()
        .zip(second.bytes())
        .position(|(left, right)| left != right);
    assert_eq!(first_change, Some(325));
    fs::write(&path, first).unwrap();
    let original = scan_codex_messages(home.path(), None);
    assert_eq!(original["messages"].as_array().unwrap().len(), 3);
    let replacement = path.with_extension("replacement");
    fs::write(&replacement, second).unwrap();
    fs::rename(replacement, &path).unwrap();

    let replay = scan_codex_messages(home.path(), Some(&original));
    let fresh = scan_codex_messages(home.path(), None);
    assert_eq!(replay["messages"], fresh["messages"]);
    assert_eq!(fresh["messages"][0]["key"], original["messages"][0]["key"]);
    assert_ne!(fresh["messages"][1]["key"], original["messages"][1]["key"]);
    assert_ne!(fresh["messages"][2]["key"], original["messages"][2]["key"]);
    let quiet = scan_codex_messages(home.path(), Some(&replay));
    assert_eq!(quiet["messages"], json!([]));

    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let fingerprint = aac_usage::util::fingerprint(&path).unwrap();
    fs::write(&path, rollout(5, 4)).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    assert_eq!(aac_usage::util::fingerprint(&path).unwrap(), fingerprint);
    let rewritten = scan_codex_messages(home.path(), Some(&quiet));
    let fresh = scan_codex_messages(home.path(), None);
    assert_eq!(rewritten["messages"], fresh["messages"]);
    assert_eq!(rewritten["messages"][0]["key"], replay["messages"][0]["key"]);
    assert_ne!(rewritten["messages"][1]["key"], replay["messages"][1]["key"]);
    assert_eq!(rewritten["messages"][2]["key"], replay["messages"][2]["key"]);
}

#[test]
fn plain_codex_cursor_advances_past_the_message_cap_as_the_log_grows() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let mut body = format!("{HEADER}\n");
    for n in 1..=20_001 {
        body.push_str(&codex_cursor_event(n, n * 10, n));
    }
    fs::write(&path, body).unwrap();
    let mut previous = scan_codex_messages(home.path(), None);
    assert_eq!(previous["messagesCut"], true);
    assert_eq!(previous["messages"].as_array().unwrap().len(), 20_000);
    let mut seen: std::collections::HashSet<Value> = previous["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["key"].clone())
        .collect();
    for n in 20_002..=20_004 {
        append_rollout(&path, &codex_cursor_event(n, n * 10, n));
        let next = scan_codex_messages(home.path(), Some(&previous));
        assert_ne!(next["messagesCut"], true);
        let messages = next["messages"].as_array().unwrap();
        assert_eq!(messages.len(), if n == 20_002 { 2 } else { 1 });
        assert!(messages.iter().all(|message| seen.insert(message["key"].clone())));
        previous = next;
    }
    assert_eq!(seen.len(), 20_004);
    let quiet = scan_codex_messages(home.path(), Some(&previous));
    assert_eq!(quiet["messages"], json!([]));
}

#[test]
fn bounded_scan_fingerprints_do_not_skip_the_later_message() {
    let home = tempfile::tempdir().unwrap();
    let file = fixture(home.path());
    let log = rollout(2, 100);
    let (earlier, later) = log.trim_end().rsplit_once('\n').unwrap();
    let earlier_at = "2026-12-01T08:00:00Z";
    let later_at = "2026-12-01T09:00:00Z";
    let original_at = "2026-11-03T03:38:31Z";
    fs::write(
        file,
        format!(
            "{}\n{}\n",
            earlier.replace(original_at, earlier_at),
            later.replace(original_at, later_at),
        ),
    )
    .unwrap();

    let start = aac_usage::util::iso_ms(earlier_at).unwrap();
    let end = aac_usage::util::iso_ms(later_at).unwrap();
    let env = Env::from([(
        "CCS_HOME".into(),
        home.path().join("ccs").to_string_lossy().into_owned(),
    )]);
    let mut input = json!({"kinds":["codex"], "minDateMs":start, "messages":true, "messagesBeforeMs":end});
    let scan = |input: &Value| {
        let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
        protocol::scan_persistent(&request, home.path(), &env)
    };

    let bounded = scan(&input);
    assert_eq!(bounded["kinds"]["codex"]["state"], "ok");
    assert_eq!(bounded["messages"].as_array().unwrap().len(), 1);
    assert_eq!(bounded["messages"][0]["at"], start);
    input.as_object_mut().unwrap().shift_remove("messagesBeforeMs");
    input["fingerprints"] = json!({"codex": bounded["kinds"]["codex"]["fingerprints"]});
    let replayed = scan(&input);
    let messages = replayed["messages"].as_array().unwrap();
    assert!(
        messages.iter().any(|message| message["at"] == end),
        "the unbounded replay skipped the 09:00 message: {messages:?}"
    );
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["key"], bounded["messages"][0]["key"]);
    assert_eq!(bounded["kinds"]["codex"]["fingerprints"], json!({}));
}

#[test]
fn bounded_scan_rejects_prior_fingerprints() {
    for fingerprints in [json!({}), json!({"_store": {"settledSlot": 1}})] {
        let input = json!({
            "kinds": ["codex"], "minDateMs": 0, "messages": true, "messagesBeforeMs": 3600000,
            "fingerprints": fingerprints,
        });
        assert_eq!(
            protocol::parse_request(input.to_string().as_bytes()).err().as_deref(),
            Some("request.fingerprints must be omitted when messagesBeforeMs is set")
        );
    }
}

#[test]
fn hours_only_fallback_keeps_the_cursor_of_a_file_whose_messages_were_already_sent() {
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let home = tempfile::tempdir().expect("temp home");
    let ccs = tempfile::tempdir().expect("temp ccs");
    let day = home.path().join(".codex/sessions/2026/12/01");
    fs::create_dir_all(&day).expect("sessions folder");
    let sent_path = day.join("rollout-2026-12-01T01-00-00-11111111-1111-7111-8111-111111111111.jsonl");
    let grown_path = day.join("rollout-2026-12-01T02-00-00-22222222-2222-7222-8222-222222222222.jsonl");
    let turn = |at: i64, input: u64| {
        let record = json!({
            "timestamp": aac_usage::util::iso_from_ms(at),
            "type": "event_msg",
            "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": input, "output_tokens": 3}}}
        });
        format!("{record}\n")
    };
    let header = |id: &str| {
        let meta = json!({"type": "session_meta", "payload": {"id": id, "model_provider": "openai"}});
        format!("{meta}\n{MODEL}\n")
    };
    let mut sent_body = header("fallback-sent");
    let mut grown_body = header("fallback-grown");
    for i in 1..=3u64 {
        sent_body.push_str(&turn(now - 7_200_000 + i as i64 * 1000, i * 100));
        grown_body.push_str(&turn(now - 5_400_000 + i as i64 * 1000, i * 200));
    }
    fs::write(&sent_path, &sent_body).expect("write sent rollout");
    fs::write(&grown_path, &grown_body).expect("write grown rollout");
    let env = Env::from([
        ("CCS_HOME".into(), ccs.path().to_string_lossy().into_owned()),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let request = |previous: Option<&Value>| {
        let mut fingerprints = json!({"_store": {"settledBefore": {"codex": 0}, "settledSlot": 1}});
        if let Some(previous) = previous {
            fingerprints["codex"] = previous["kinds"]["codex"]["fingerprints"].clone();
        }
        protocol::parse_request(
            json!({"kinds": ["codex"], "minDateMs": 0, "cwd": false, "messages": true, "fingerprints": fingerprints})
                .to_string()
                .as_bytes(),
        )
        .expect("request")
    };
    let first: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        request(None),
        home.path(),
        &env,
        8_389_552,
    ))
    .expect("first answer");
    assert_eq!(
        first["messages"].as_array().expect("first messages").len(),
        6,
        "{first}"
    );

    grown_body.push_str(&turn(now - 3_600_000, 900));
    fs::write(&grown_path, &grown_body).expect("grow rollout");
    let fallback: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        request(Some(&first)),
        home.path(),
        &env,
        1,
    ))
    .expect("fallback answer");
    assert!(fallback.get("messages").is_none(), "hours-only fallback: {fallback}");

    let after: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        request(Some(&fallback)),
        home.path(),
        &env,
        8_389_552,
    ))
    .expect("answer after the fallback");
    let sent = after["messages"].as_array().expect("messages after the fallback");
    let sent_key = aac_usage::read::codex::file_key_for("fallback-sent");
    let grown_key = aac_usage::read::codex::file_key_for("fallback-grown");
    assert!(
        !sent.iter().any(|m| m["f"] == sent_key.as_str()),
        "a file whose messages were all sent before the fallback is not sent again: {after}"
    );
    assert_eq!(sent.len(), 1, "only the grown file's new turn: {after}");
    assert_eq!(
        sent[0]["f"],
        grown_key.as_str(),
        "the one message is the grown file's: {after}"
    );
}

#[test]
fn plain_codex_bounded_bytes_partial_cut_keeps_verified_prefix() {
    let home = tempfile::tempdir().expect("temp home");
    let ccs = tempfile::tempdir().expect("temp ccs");
    let path = fixture(home.path());
    let mut body = format!("{HEADER}\n{MODEL}\n");
    for n in 1..=4usize {
        body.push_str(&codex_cursor_event(n * 1000, n * 100, n * 10));
    }
    assert!(body.len() > 600);
    fs::write(&path, &body).expect("write rollout");
    let env = Env::from([
        ("CCS_HOME".into(), ccs.path().to_string_lossy().into_owned()),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let request = |previous: Option<&Value>| {
        let mut fingerprints = json!({"_store": {"settledBefore": {"codex": 0}, "settledSlot": 1}});
        if let Some(previous) = previous {
            fingerprints["codex"] = previous["kinds"]["codex"]["fingerprints"].clone();
        }
        protocol::parse_request(
            json!({"kinds": ["codex"], "minDateMs": 0, "cwd": false, "messages": true, "fingerprints": fingerprints})
                .to_string()
                .as_bytes(),
        )
        .expect("request")
    };
    let full = protocol::scan_persistent_bounded_bytes(request(None), home.path(), &env, 8_389_552);
    let mut lo = 1usize;
    let mut hi = full.len();
    let mut pass1 = None;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let bytes = protocol::scan_persistent_bounded_bytes(request(None), home.path(), &env, mid);
        let parsed: Value = serde_json::from_slice(&bytes).expect("parse probe");
        let got = parsed["messages"].as_array().map_or(0, Vec::len);
        if got == 2 {
            pass1 = Some(parsed);
            break;
        } else if got < 2 {
            lo = mid + 1;
        } else {
            hi = mid.saturating_sub(1);
        }
    }
    let pass1 = pass1.expect("pass1");
    assert_eq!(pass1["messagesCut"], true, "{pass1}");
    let m1 = pass1["messages"].as_array().expect("m1");
    assert_eq!(m1.len(), 2, "{pass1}");
    let fp1 = print(&pass1);
    assert!(
        fp1["msgHead"].is_array(),
        "partial cut must preserve verified plain Codex prefix array: {fp1}"
    );

    let pass2: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        request(Some(&pass1)),
        home.path(),
        &env,
        8_389_552,
    ))
    .expect("pass2");
    assert_ne!(pass2["messagesCut"], true, "{pass2}");
    let m2 = pass2["messages"].as_array().expect("m2");
    assert_eq!(m2.len(), 2, "pass2 must resume without re-sending first page: {pass2}");
    let keys: std::collections::HashSet<String> = m1
        .iter()
        .chain(m2.iter())
        .map(|m| m["key"].as_str().expect("key").to_owned())
        .collect();
    assert_eq!(keys.len(), 4, "all 4 turns must arrive once");
    assert!(print(&pass2)["msgHead"].is_string(), "{pass2}");

    let pass3: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        request(Some(&pass2)),
        home.path(),
        &env,
        8_389_552,
    ))
    .expect("pass3");
    assert!(pass3["messages"].as_array().expect("m3").is_empty(), "{pass3}");
}

#[test]
fn bounded_one_shot_scan_keeps_fingerprints_empty_even_when_bounded_bytes_cuts() {
    let home = tempfile::tempdir().expect("temp home");
    let ccs = tempfile::tempdir().expect("temp ccs");
    let path = fixture(home.path());
    let t1 = "2026-12-01T08:00:00Z";
    let t2 = "2026-12-01T08:30:00Z";
    let t3 = "2026-12-01T09:00:00Z";
    let line = |iso: &str, input: u64| {
        format!(
            "{}\n",
            json!({
                "timestamp": iso,
                "type": "event_msg",
                "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": input, "output_tokens": 5}}}
            })
        )
    };
    fs::write(
        &path,
        format!("{HEADER}\n{MODEL}\n{}{}{}", line(t1, 100), line(t2, 250), line(t3, 450)),
    )
    .expect("write rollout");

    let start = aac_usage::util::iso_ms(t1).expect("start");
    let end = aac_usage::util::iso_ms(t3).expect("end");
    let env = Env::from([
        ("CCS_HOME".into(), ccs.path().to_string_lossy().into_owned()),
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    let bounded_req = || {
        protocol::parse_request(
            json!({
                "kinds": ["codex"],
                "minDateMs": start,
                "cwd": false,
                "messages": true,
                "messagesBeforeMs": end
            })
            .to_string()
            .as_bytes(),
        )
        .expect("bounded req")
    };
    let full = protocol::scan_persistent_bounded_bytes(bounded_req(), home.path(), &env, 8_389_552);
    let mut lo = 1usize;
    let mut hi = full.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let bytes = protocol::scan_persistent_bounded_bytes(bounded_req(), home.path(), &env, mid);
        let parsed: Value = serde_json::from_slice(&bytes).expect("probe");
        let got = parsed["messages"].as_array().map_or(0, Vec::len);
        if got < 1 {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let cut: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        bounded_req(),
        home.path(),
        &env,
        lo,
    ))
    .expect("cut");
    assert_eq!(cut["messagesCut"], true, "{cut}");
    assert_eq!(cut["messages"].as_array().expect("cut msgs").len(), 1, "{cut}");
    assert_eq!(cut["kinds"]["codex"]["fingerprints"], json!({}), "{cut}");

    let fallback: Value = serde_json::from_slice(&protocol::scan_persistent_bounded_bytes(
        bounded_req(),
        home.path(),
        &env,
        1,
    ))
    .expect("fallback");
    assert!(fallback.get("messages").is_none(), "{fallback}");
    assert_eq!(fallback["kinds"]["codex"]["fingerprints"], json!({}), "{fallback}");

    let unbounded = protocol::parse_request(
        json!({
            "kinds": ["codex"],
            "minDateMs": start,
            "cwd": false,
            "messages": true,
            "fingerprints": {"codex": cut["kinds"]["codex"]["fingerprints"]}
        })
        .to_string()
        .as_bytes(),
    )
    .expect("unbounded req");
    let replayed = protocol::scan_persistent(&unbounded, home.path(), &env);
    let msgs = replayed["messages"].as_array().expect("replayed msgs");
    assert_eq!(msgs.len(), 3, "{replayed}");
    assert!(msgs.iter().any(|m| m["at"] == end), "{replayed}");
}

#[test]
fn plain_codex_cursor_replays_an_in_place_rewrite_of_an_unterminated_final_event() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let event = |second: u8, input: u8| {
        let payload = json!({"type":"token_count","info":{"total_token_usage":{"input_tokens":input}}});
        format!(r#"{{"timestamp":"2026-11-03T03:38:{second:02}Z","type":"event_msg","payload":{payload}}}"#)
    };
    let prefix = format!("{HEADER}\n{}", event(0, 10));
    let prefix = format!("{prefix:292}\n{}\n", event(1, 20));
    let rollout = |final_second| format!("{prefix}{:900}", event(final_second, 30));
    let first = rollout(2);
    let second = rollout(7);
    assert_eq!(first.len(), second.len());
    assert!(!first.ends_with('\n'));
    let first_change = first
        .bytes()
        .zip(second.bytes())
        .position(|(left, right)| left != right)
        .unwrap();
    assert!(first_change > first.rfind('\n').unwrap());
    assert!(first_change > 256 && first_change < first.len() - 256);
    fs::write(&path, &first).unwrap();
    let original = scan_codex_messages(home.path(), None);
    assert_eq!(original["messages"].as_array().unwrap().len(), 3);
    let quiet = scan_codex_messages(home.path(), Some(&original));
    assert_eq!(quiet["messages"], json!([]));

    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let fingerprint = aac_usage::util::fingerprint(&path).unwrap();
    let identity = aac_usage::fsx::identity(&path).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|mut file| {
            use std::io::{Seek, SeekFrom, Write};
            file.seek(SeekFrom::Start(first_change as u64))?;
            file.write_all(&second.as_bytes()[first_change..first_change + 1])?;
            file.set_modified(mtime)
        })
        .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), second);
    assert_eq!(aac_usage::util::fingerprint(&path).unwrap(), fingerprint);
    assert_eq!(aac_usage::fsx::identity(&path).unwrap(), identity);

    let rewritten = scan_codex_messages(home.path(), Some(&quiet));
    let fresh = scan_codex_messages(home.path(), None);
    let rewritten_messages = rewritten["messages"].as_array().unwrap();
    assert_eq!(rewritten_messages.len(), 1, "{rewritten}");
    assert_eq!(rewritten_messages[0]["key"], fresh["messages"][2]["key"]);
    assert_ne!(rewritten_messages[0]["key"], original["messages"][2]["key"]);
    let settled = scan_codex_messages(home.path(), Some(&rewritten));
    assert_eq!(settled["messages"], json!([]));
}

#[test]
fn a_claude_copy_cut_inside_a_line_keeps_its_message_cursor_at_a_line_start() {
    let home = tempfile::tempdir().unwrap();
    let name = "0b6e8f8e-6d7c-4b8b-9d43-0e3f7b0d2a11.jsonl";
    let line = |id: &str| {
        format!(
            "{}\n",
            json!({"type":"assistant","timestamp":"2026-11-03T03:38:31Z","sessionId":"s-1",
                "requestId":format!("r-{id}"),
                "message":{"id":id,"model":"claude-opus-5-5","usage":{"input_tokens":100,"output_tokens":20}}})
        )
    };
    let whole = format!("{}{}{}", line("m1"), line("m2"), line("m3"));
    let boundary = line("m1").len();
    let cut = boundary + line("m2").len() / 2;
    let owner = home.path().join(".claude/projects/-home-u-a").join(name);
    let copy = home.path().join(".claude/projects/-home-u-b").join(name);
    for (path, bytes) in [(&owner, &whole[..]), (&copy, &whole[..cut])] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let request = protocol::parse_request(
        json!({"kinds":["claude"],"minDateMs":0,"messages":true,"cwd":false})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let env = Env::from([
        ("HOME".into(), home.path().to_string_lossy().into_owned()),
        (
            "CCS_HOME".into(),
            home.path().join("ccs").to_string_lossy().into_owned(),
        ),
        ("PATH".into(), String::new()),
    ]);
    let answer = protocol::scan(&request, home.path(), &env);
    assert_eq!(answer["messages"].as_array().unwrap().len(), 3, "{answer}");
    let prints = answer["kinds"]["claude"]["fingerprints"].as_object().unwrap();
    let copy_print = prints
        .values()
        .find(|print| print["size"] == cut as u64)
        .unwrap_or_else(|| panic!("copy print in {prints:?}"));
    assert_eq!(copy_print["msgThrough"], boundary as u64);
}

#[test]
fn plain_codex_skips_quiet_prefixes_and_verifies_grown_prefixes_once() {
    let home = tempfile::tempdir().expect("temp home");
    let path = fixture(home.path());
    let mut body = format!("{HEADER}\n{MODEL}\n");
    for n in 1..=800usize {
        body.push_str(&codex_cursor_event(n, n * 100, n * 5));
    }
    let initial_len = body.len() as u64;
    assert!(initial_len > 100_000);
    fs::write(&path, &body).expect("write large rollout");
    aac_usage::with_fixture_clock(|| {
        settle_fixture(&path);

        let before_p1 = aac_usage::read::plain_codex_prefix_bytes_hashed();
        let pass1 = scan_codex_messages(home.path(), None);
        let p1_hashed = aac_usage::read::plain_codex_prefix_bytes_hashed() - before_p1;
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 800);
        assert_eq!(p1_hashed, initial_len);

        let before_p2 = aac_usage::read::plain_codex_prefix_bytes_hashed();
        let pass2 = scan_codex_messages(home.path(), Some(&pass1));
        let p2_hashed = aac_usage::read::plain_codex_prefix_bytes_hashed() - before_p2;
        assert_eq!(pass2["messages"], json!([]));
        assert_eq!(p2_hashed, 0, "unchanged bound log must not re-hash its prefix");
        let p1_head = print(&pass1)["msgHead"].as_str().expect("v2 bound head");
        assert!(p1_head.starts_with("codex-message-prefix-v2:"), "{p1_head}");
        assert_eq!(p1_head.matches(':').count(), 3, "{p1_head}");

        let extra = codex_cursor_event(801, 801 * 100, 801 * 5);
        append_rollout(&path, &extra);
        settle_fixture(&path);

        let before_p3 = aac_usage::read::plain_codex_prefix_bytes_hashed();
        let pass3 = scan_codex_messages(home.path(), Some(&pass2));
        let p3_hashed = aac_usage::read::plain_codex_prefix_bytes_hashed() - before_p3;
        let p3_msgs = pass3["messages"].as_array().expect("p3 msgs");
        assert_eq!(p3_msgs.len(), 1, "{pass3}");
        assert_eq!(p3_msgs[0]["i"], json!(100));
        assert_eq!(print(&pass3)["readFrom"], json!(initial_len));
        assert_eq!(
            p3_hashed,
            initial_len + extra.len() as u64,
            "verify the old prefix once and hash only the new record after it"
        );

        let before_p4 = aac_usage::read::plain_codex_prefix_bytes_hashed();
        let pass4 = scan_codex_messages(home.path(), Some(&pass3));
        let p4_hashed = aac_usage::read::plain_codex_prefix_bytes_hashed() - before_p4;
        assert_eq!(pass4["messages"], json!([]));
        assert_eq!(p4_hashed, 0, "unchanged log after growth must stay bound");

        let mut v1_prior = pass4.clone();
        let full_bytes = fs::read(&path).expect("read full rollout");
        let v1_head = format!(
            "codex-message-prefix-sha256-v1:{}",
            aac_usage::util::sha256_hex(&full_bytes)
        );
        let fp = v1_prior["kinds"]["codex"]["fingerprints"]
            .as_object_mut()
            .expect("fps")
            .values_mut()
            .next()
            .expect("fp");
        fp["msgHead"] = json!(v1_head);
        let upgraded = scan_codex_messages(home.path(), Some(&v1_prior));
        assert_eq!(upgraded["messages"], json!([]));
        let upgraded_head = print(&upgraded)["msgHead"].as_str().expect("upgraded head");
        assert!(upgraded_head.starts_with("codex-message-prefix-v2:"), "{upgraded_head}");
        assert_eq!(upgraded_head.matches(':').count(), 3, "{upgraded_head}");
        let before_p5 = aac_usage::read::plain_codex_prefix_bytes_hashed();
        let quiet = scan_codex_messages(home.path(), Some(&upgraded));
        let p5_hashed = aac_usage::read::plain_codex_prefix_bytes_hashed() - before_p5;
        assert_eq!(quiet["messages"], json!([]));
        assert_eq!(p5_hashed, 0);
    });
}

#[test]
fn plain_codex_bound_log_still_detects_same_size_in_place_rewrite() {
    let home = tempfile::tempdir().expect("temp home");
    let path = fixture(home.path());
    let event = |second: u8, input: u8| {
        let payload = json!({"type":"token_count","info":{"total_token_usage":{"input_tokens":input}}});
        format!(r#"{{"timestamp":"2026-11-03T03:38:{second:02}Z","type":"event_msg","payload":{payload}}}"#)
    };
    let prefix = format!("{HEADER}\n{}", event(0, 10));
    let prefix = format!("{prefix:292}\n");
    let make = |second, third| {
        let body = format!("{prefix}{}\n{}", event(second, 20), event(third, 30));
        format!("{body:607}\n")
    };
    let original_body = make(3, 4);
    let rewritten_body = make(5, 4);
    assert_eq!(original_body.len(), 608);
    assert_eq!(rewritten_body.len(), 608);
    assert_eq!(
        original_body
            .bytes()
            .zip(rewritten_body.bytes())
            .position(|(a, b)| a != b),
        Some(325)
    );
    fs::write(&path, &original_body).expect("write original");
    aac_usage::with_fixture_clock(|| {
        settle_fixture(&path);

        let pass1 = scan_codex_messages(home.path(), None);
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 3);
        let head1 = print(&pass1)["msgHead"].as_str().expect("bound head");
        assert_eq!(head1.matches(':').count(), 3, "{head1}");

        let before_p2 = aac_usage::read::plain_codex_prefix_bytes_hashed();
        let pass2 = scan_codex_messages(home.path(), Some(&pass1));
        let p2_hashed = aac_usage::read::plain_codex_prefix_bytes_hashed() - before_p2;
        assert_eq!(pass2["messages"], json!([]));
        assert_eq!(p2_hashed, 0);

        let meta = fs::metadata(&path).expect("meta");
        let mtime = meta.modified().expect("mtime");
        let (_, before_stamp) =
            aac_usage::fsx::identity_and_change_stamp(&path, &meta).expect("change stamp before rewrite");
        let fp = aac_usage::util::fingerprint(&path).expect("fp");
        fs::write(&path, &rewritten_body).expect("in-place rewrite");
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open")
            .set_modified(mtime)
            .expect("restore mtime");
        assert_eq!(aac_usage::util::fingerprint(&path).expect("fp2"), fp);
        let after_meta = fs::metadata(&path).expect("meta after rewrite");
        let (_, after_stamp) =
            aac_usage::fsx::identity_and_change_stamp(&path, &after_meta).expect("change stamp after rewrite");
        assert_ne!(
            after_stamp, before_stamp,
            "the file system's change stamp did not advance for the same-size rewrite"
        );
        pin_fixture(&path);

        let pass3 = scan_codex_messages(home.path(), Some(&pass2));
        let fresh = scan_codex_messages(home.path(), None);
        assert_eq!(pass3["messages"], fresh["messages"]);
        assert_eq!(pass3["messages"][0]["key"], pass1["messages"][0]["key"]);
        assert_ne!(pass3["messages"][1]["key"], pass1["messages"][1]["key"]);
        assert_eq!(pass3["messages"][2]["key"], pass1["messages"][2]["key"]);
    });
}

fn oversized_codex_line(record_type: &str) -> String {
    let pad = "x".repeat(aac_usage::collector::MAX_LINE_BYTES + 256);
    format!(r#"{{"timestamp":"2026-11-03T03:38:31Z","type":"{record_type}","payload":{{"message":"{pad}"}}}}"#) + "\n"
}

fn rollout_with_oversized(record_type: &str) -> String {
    let lines = rollout(2, 100);
    let (first_turn, second_turn) = lines.trim_end().rsplit_once('\n').unwrap();
    format!("{first_turn}\n{}{second_turn}\n", oversized_codex_line(record_type))
}

fn input_total(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["i"].as_u64().unwrap())
        .sum()
}

#[test]
fn oversized_codex_lines_flag_usage_only_for_records_the_reader_reads() {
    for (record_type, carries) in [
        ("compacted", false),
        ("response_item", false),
        ("event_msg", true),
        ("session_meta", true),
        ("turn_context", true),
    ] {
        let home = tempfile::tempdir().unwrap();
        let path = fixture(home.path());
        fs::write(&path, rollout_with_oversized(record_type)).unwrap();
        let answer = scan(home.path(), None, 0);
        let read = &answer["kinds"]["codex"];
        assert_eq!(read["partial"] == true, carries, "{record_type}: {read}");
        assert_eq!(print(&answer)["usageSkipped"] == true, carries, "{record_type}");
        assert_eq!(
            print(&answer)["codexOversizedChecked"] == true,
            carries,
            "{record_type}"
        );
        if !carries {
            assert_eq!(input_total(&answer), 200, "{record_type}");
        }
    }
}

#[test]
fn a_codex_log_flagged_by_the_older_classifier_is_read_again_once_and_replaces_its_rows() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, rollout_with_oversized("compacted")).unwrap();
    let mut stored = scan(home.path(), None, 0);
    let key = stored["kinds"]["codex"]["fingerprints"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    stored["kinds"]["codex"]["fingerprints"][&key]["usageSkipped"] = json!(true);

    let rechecked = scan(home.path(), Some(&stored), 0);
    let read = &rechecked["kinds"]["codex"];
    assert!(read.get("partial").is_none(), "{read}");
    assert_eq!(read["replacedFiles"], json!([key]), "{read}");
    assert!(print(&rechecked).get("usageSkipped").is_none(), "{rechecked}");
    assert!(print(&rechecked).get("readFrom").is_none(), "{rechecked}");
    assert_eq!(input_total(&rechecked), 200);

    let again = scan(home.path(), Some(&rechecked), 0);
    assert!(again["kinds"]["codex"].get("partial").is_none(), "{again}");
    assert!(again["kinds"]["codex"].get("replacedFiles").is_none(), "{again}");
    assert_eq!(input_total(&again), 0);
}

#[test]
fn a_grown_codex_log_flagged_by_the_older_classifier_reads_from_the_start() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, rollout_with_oversized("compacted")).unwrap();
    let mut stored = scan(home.path(), None, 0);
    for print in stored["kinds"]["codex"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print["usageSkipped"] = json!(true);
    }
    append_rollout(&path, &codex_cursor_event(2000, 300, 3));

    let grown = scan(home.path(), Some(&stored), 0);
    assert!(grown["kinds"]["codex"].get("partial").is_none(), "{grown}");
    assert!(print(&grown).get("readFrom").is_none(), "{grown}");
    assert!(print(&grown).get("usageSkipped").is_none(), "{grown}");
    assert_eq!(input_total(&grown), 300);
}

#[test]
fn a_codex_log_flagged_by_the_current_classifier_is_not_read_again() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, rollout_with_oversized("event_msg")).unwrap();
    let first = scan(home.path(), None, 0);
    assert_eq!(print(&first)["codexOversizedChecked"], true, "{first}");

    let again = scan(home.path(), Some(&first), 0);
    let read = &again["kinds"]["codex"];
    assert_eq!(read["partial"], true, "{read}");
    assert!(read.get("replacedFiles").is_none(), "{read}");
    assert_eq!(print(&again)["usageSkipped"], true);
    assert_eq!(print(&again)["codexOversizedChecked"], true);
    assert_eq!(input_total(&again), 0);
}

fn scan_codex_lines(home: &Path, previous: Option<&Value>, messages: bool, lines: Option<u64>) -> Value {
    let mut prints = json!({"_store":{"settledBefore":{"codex":0},"settledSlot":1}});
    if let Some(previous) = previous {
        prints["codex"] = previous["kinds"]["codex"]["fingerprints"].clone();
    }
    let mut request = protocol::parse_request(
        json!({"kinds":["codex"], "minDateMs":0, "messages":messages, "cwd":false, "fingerprints":prints})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    request.line_budget = lines;
    let env = Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("CCS_HOME".into(), home.join("ccs").to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ]);
    protocol::scan(&request, home, &env)
}

fn stamp_older_classifier(answer: &mut Value) {
    for print in answer["kinds"]["codex"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        print["usageSkipped"] = json!(true);
        print.as_object_mut().unwrap().remove("codexOversizedChecked");
    }
}

fn only_key(answer: &Value) -> String {
    answer["kinds"]["codex"]["fingerprints"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone()
}

#[test]
fn a_cut_reread_of_an_unchanged_log_resumes_where_it_stopped() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let path = fixture(home.path());
        fs::write(&path, rollout(6, 100)).unwrap();
        settle_fixture(&path);
        let mut stored = scan_codex_lines(home.path(), None, true, None);
        let key = only_key(&stored);
        stamp_older_classifier(&mut stored);

        let first = scan_codex_lines(home.path(), Some(&stored), true, Some(4));
        let read = &first["kinds"]["codex"];
        assert_eq!(read["replacedFiles"], json!([key]), "{read}");
        let cut = print(&first)["readThrough"].as_u64().unwrap();
        assert_eq!(print(&first)["msgThrough"], print(&stored)["msgThrough"], "{first}");
        assert!(
            first
                .get("messages")
                .is_none_or(|m| m.as_array().is_some_and(Vec::is_empty)),
            "{first}"
        );
        assert_eq!(input_total(&first), 200);

        let second = scan_codex_lines(home.path(), Some(&first), true, Some(2));
        assert_eq!(print(&second)["readFrom"].as_u64(), Some(cut), "{second}");
        let further = print(&second)["readThrough"].as_u64().unwrap();
        assert!(further > cut, "{second}");
        assert!(second["kinds"]["codex"].get("replacedFiles").is_none(), "{second}");
        assert_eq!(input_total(&second), 200);

        let last = scan_codex_lines(home.path(), Some(&second), true, None);
        assert!(last["kinds"]["codex"].get("partial").is_none(), "{last}");
        assert_eq!(print(&last)["readFrom"].as_u64(), Some(further), "{last}");
        assert!(print(&last).get("readThrough").is_none(), "{last}");
        assert_eq!(input_total(&last), 200);
        assert!(print(&last).get("usageSkipped").is_none(), "{last}");
    });
}

#[test]
fn a_restart_from_the_start_of_an_unchanged_log_replaces_the_rows_it_held() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, rollout(6, 100)).unwrap();
    let mut held = scan_codex_lines(home.path(), None, true, Some(4));
    let key = only_key(&held);
    let cut = print(&held)["readThrough"].as_u64().unwrap();
    held["kinds"]["codex"]["fingerprints"][&key]["msgThrough"] = json!(0);
    held["kinds"]["codex"]["fingerprints"][&key]
        .as_object_mut()
        .unwrap()
        .remove("msgHead");

    let restarted = scan_codex_lines(home.path(), Some(&held), true, Some(2));
    assert!(print(&restarted).get("readFrom").is_none(), "{restarted}");
    assert!(print(&restarted)["readThrough"].as_u64().unwrap() < cut, "{restarted}");
    assert_eq!(input_total(&restarted), 0);
    assert_eq!(
        restarted["kinds"]["codex"]["replacedFiles"],
        json!([key]),
        "{restarted}"
    );
}

#[test]
fn a_resumed_cut_keeps_the_usage_skip_an_earlier_pass_found() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    let turns = rollout(5, 100);
    let lines: Vec<&str> = turns.lines().collect();
    let mut body = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == 4 {
            body.push_str(&oversized_codex_line("event_msg"));
        }
        body.push_str(line);
        body.push('\n');
    }
    fs::write(&path, body).unwrap();
    let mut stored = scan_codex_lines(home.path(), None, false, None);
    assert_eq!(print(&stored)["usageSkipped"], true, "{stored}");
    stamp_older_classifier(&mut stored);

    let before_skip = scan_codex_lines(home.path(), Some(&stored), false, Some(3));
    assert!(print(&before_skip).get("usageSkipped").is_none(), "{before_skip}");
    let over_skip = scan_codex_lines(home.path(), Some(&before_skip), false, Some(3));
    assert!(print(&over_skip)["readFrom"].as_u64().is_some(), "{over_skip}");
    assert_eq!(print(&over_skip)["usageSkipped"], true, "{over_skip}");
    let after_skip = scan_codex_lines(home.path(), Some(&over_skip), false, Some(1));
    assert!(print(&after_skip)["readFrom"].as_u64().is_some(), "{after_skip}");
    assert_eq!(print(&after_skip)["usageSkipped"], true, "{after_skip}");
    assert_eq!(print(&after_skip)["codexOversizedChecked"], true, "{after_skip}");

    let done = scan_codex_lines(home.path(), Some(&after_skip), false, None);
    assert!(print(&done).get("readThrough").is_none(), "{done}");
    assert_eq!(done["kinds"]["codex"]["partial"], true, "{done}");
    assert_eq!(print(&done)["usageSkipped"], true, "{done}");
    assert_eq!(print(&done)["codexOversizedChecked"], true, "{done}");
}

#[test]
fn a_copy_with_the_same_metadata_drops_the_older_classifier_flag_after_one_read() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, rollout_with_oversized("compacted")).unwrap();
    let mut stored = scan(home.path(), None, 0);
    stamp_older_classifier(&mut stored);
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let copy = path.with_extension("copy");
    fs::copy(&path, &copy).unwrap();
    fs::rename(&copy, &path).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();

    let reread = scan(home.path(), Some(&stored), 0);
    assert!(reread["kinds"]["codex"].get("partial").is_none(), "{reread}");
    assert!(print(&reread).get("usageSkipped").is_none(), "{reread}");
    assert_eq!(input_total(&reread), 200);

    let again = scan(home.path(), Some(&reread), 0);
    assert!(again["kinds"]["codex"].get("partial").is_none(), "{again}");
    assert_eq!(input_total(&again), 0);
}

const AGENT_FRAME_BYTES: usize = 8 * 1024 * 1024 + 1024;

fn codex_env(home: &Path) -> Env {
    Env::from([
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("CCS_HOME".into(), home.join("ccs").to_string_lossy().into_owned()),
        ("PATH".into(), String::new()),
    ])
}

fn codex_request(previous: Option<&Value>, store: bool, messages: bool, lines: Option<u64>) -> protocol::Request {
    let mut prints = if store {
        json!({"_store":{"settledBefore":{"codex":0},"settledSlot":1}})
    } else {
        json!({})
    };
    if let Some(previous) = previous {
        prints["codex"] = previous["kinds"]["codex"]["fingerprints"].clone();
    }
    let mut request = protocol::parse_request(
        json!({"kinds":["codex"], "minDateMs":0, "messages":messages, "cwd":false, "fingerprints":prints})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    request.line_budget = lines;
    request
}

fn codex_page(home: &Path, previous: Option<&Value>, lines: Option<u64>, cap: usize) -> Value {
    let bytes = protocol::scan_persistent_bounded_bytes(
        codex_request(previous, true, true, lines),
        home,
        &codex_env(home),
        cap,
    );
    assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
    serde_json::from_slice(&bytes).unwrap()
}

fn message_keys(page: &Value) -> Vec<String> {
    page["messages"]
        .as_array()
        .map(|messages| {
            messages
                .iter()
                .map(|message| message["key"].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn pass_summary(pass: usize, page: &Value) -> String {
    let print = print(page);
    format!(
        "pass {pass}: readFrom {} readThrough {} msgThrough {} messages {} messagesCut {} partial {}",
        print["readFrom"],
        print["readThrough"],
        print["msgThrough"],
        page["messages"].as_array().map_or(0, Vec::len),
        page["messagesCut"],
        page["kinds"]["codex"]["partial"],
    )
}

fn finished(page: &Value) -> bool {
    page["kinds"]["codex"].get("partial").is_none()
        && page["messagesCut"] != true
        && page["kinds"]["codex"]["fingerprints"]
            .as_object()
            .unwrap()
            .values()
            .all(|print| print.get("readThrough").is_none())
}

struct Drive {
    passes: usize,
    sent: Vec<String>,
    last: Value,
}

fn drive_codex(
    home: &Path,
    start: Option<Value>,
    lines: impl Fn(usize) -> Option<u64>,
    cap: usize,
    limit: usize,
) -> Drive {
    let mut seen = std::collections::HashSet::new();
    let mut previous = start;
    let mut sent = Vec::new();
    for pass in 1..=limit {
        let page = codex_page(home, previous.as_ref(), lines(pass), cap);
        println!("{}", pass_summary(pass, &page));
        sent.extend(message_keys(&page));
        if finished(&page) {
            return Drive {
                passes: pass,
                sent,
                last: page,
            };
        }
        let state = page["kinds"]["codex"]["fingerprints"].to_string();
        assert!(
            seen.insert(state),
            "{} repeats an earlier state",
            pass_summary(pass, &page)
        );
        previous = Some(page);
    }
    panic!("no complete read within {limit} passes")
}

fn delivered_rollout(home: &Path, turns: u64) -> (Value, Vec<String>) {
    let path = fixture(home);
    fs::write(&path, distinct_rollout(turns)).unwrap();
    settle_fixture(&path);
    let drive = drive_codex(home, None, |_| None, AGENT_FRAME_BYTES, 8);
    assert_eq!(drive.sent.len() as u64, turns);
    assert_eq!(print(&drive.last)["msgThrough"], print(&drive.last)["size"]);
    (drive.last, drive.sent)
}

fn one_message_cap(home: &Path, stored: &Value, keep: usize) -> usize {
    let quiet = protocol::scan_owned_bytes(codex_request(None, true, false, None), home, &codex_env(home));
    let message = serde_json::to_vec(&stored["messages"][0]).map_or(0, |bytes| bytes.len());
    quiet.len() + keep * (message + 1) + 400
}

#[test]
fn a_cut_legacy_reread_under_a_one_message_frame_finishes_without_sending_delivered_messages_again() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let (mut stored, _) = delivered_rollout(home.path(), 6);
        let cap = one_message_cap(home.path(), &stored, 1);
        stamp_older_classifier(&mut stored);
        let drive = drive_codex(home.path(), Some(stored), |_| Some(4), cap, 12);
        println!("passes {} cap {cap}", drive.passes);
        assert!(drive.sent.is_empty(), "{:?}", drive.sent);
        assert!(print(&drive.last).get("usageSkipped").is_none(), "{}", drive.last);
    });
}

#[test]
fn a_cut_legacy_reread_whose_first_pass_is_short_finishes_under_a_two_message_frame() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let (mut stored, _) = delivered_rollout(home.path(), 6);
        let cap = one_message_cap(home.path(), &stored, 2);
        stamp_older_classifier(&mut stored);
        let drive = drive_codex(
            home.path(),
            Some(stored),
            |pass| if pass % 2 == 1 { Some(4) } else { None },
            cap,
            12,
        );
        println!("passes {} cap {cap}", drive.passes);
        assert!(drive.sent.is_empty(), "{:?}", drive.sent);
    });
}

#[test]
fn a_cut_legacy_reread_of_a_long_log_finishes_under_the_agent_frame_and_message_cap() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let (mut stored, _) = delivered_rollout(home.path(), 45_000);
        stamp_older_classifier(&mut stored);
        let drive = drive_codex(home.path(), Some(stored), |_| Some(20_005), AGENT_FRAME_BYTES, 12);
        println!("passes {}", drive.passes);
        assert!(drive.passes <= 4, "{}", drive.passes);
        assert!(drive.sent.is_empty(), "{:?}", drive.sent.len());
    });
}

#[test]
fn a_cut_legacy_reread_of_a_print_without_a_change_stamp_checks_its_messages_and_finishes() {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, distinct_rollout(6)).unwrap();
    let meta = fs::metadata(&path).unwrap();
    let (_, stamp) = aac_usage::fsx::identity_and_change_stamp(&path, &meta).unwrap();
    aac_usage::with_fixture_clock(|| {
        aac_usage::set_fixture_unix_ns(stamp);
        let delivered = drive_codex(home.path(), None, |_| None, AGENT_FRAME_BYTES, 8);
        let mut stored = delivered.last;
        assert!(print(&stored).get("changeStamp").is_none(), "{stored}");
        stamp_older_classifier(&mut stored);
        let cap = one_message_cap(home.path(), &stored, 1);
        let first = codex_page(home.path(), Some(&stored), Some(4), cap);
        println!("{}", pass_summary(1, &first));
        aac_usage::advance_fixture_clock(Duration::from_millis(75));
        let drive = drive_codex(home.path(), Some(first.clone()), |_| Some(4), cap, 12);
        println!("passes {} cap {cap}", drive.passes + 1);
        let mut sent = message_keys(&first);
        sent.extend(drive.sent);
        let unique: std::collections::HashSet<&String> = sent.iter().collect();
        assert_eq!(unique.len(), sent.len(), "{sent:?}");
        assert!(sent.iter().all(|key| delivered.sent.contains(key)));
        assert_eq!(print(&drive.last)["msgThrough"], print(&drive.last)["size"]);
        assert!(print(&drive.last).get("changeStamp").is_some(), "{}", drive.last);
    });
}

#[test]
fn a_long_log_read_for_the_first_time_delivers_every_message_in_bounded_passes() {
    let home = tempfile::tempdir().unwrap();
    fs::write(fixture(home.path()), distinct_rollout(45_000)).unwrap();
    let drive = drive_codex(home.path(), None, |_| Some(20_005), AGENT_FRAME_BYTES, 40);
    println!("passes {}", drive.passes);
    let unique: std::collections::HashSet<&String> = drive.sent.iter().collect();
    assert_eq!(unique.len(), 45_000);
}

#[test]
fn a_cut_log_with_ample_frame_resumes_twice_and_finishes_with_every_message() {
    let home = tempfile::tempdir().unwrap();
    fs::write(fixture(home.path()), distinct_rollout(9)).unwrap();
    let drive = drive_codex(home.path(), None, |pass| (pass < 3).then_some(4), AGENT_FRAME_BYTES, 6);
    println!("passes {}", drive.passes);
    assert_eq!(drive.passes, 3);
    assert_eq!(drive.sent.len(), 9);
}

fn oversized_event_home(stamp_older: bool) -> (tempfile::TempDir, Value) {
    let home = tempfile::tempdir().unwrap();
    let path = fixture(home.path());
    fs::write(&path, rollout_with_oversized("event_msg")).unwrap();
    settle_fixture(&path);
    let mut stored = scan(home.path(), None, 0);
    assert_eq!(print(&stored)["usageSkipped"], true, "{stored}");
    assert_eq!(print(&stored)["codexOversizedChecked"], true, "{stored}");
    if stamp_older {
        stamp_older_classifier(&mut stored);
    }
    (home, stored)
}

fn scan_without_store(home: &Path, previous: &Value) -> Value {
    protocol::scan(
        &codex_request(Some(previous), false, false, None),
        home,
        &codex_env(home),
    )
}

#[test]
fn a_scan_without_the_store_keeps_an_older_classifier_flag_it_did_not_read() {
    aac_usage::with_fixture_clock(|| {
        let (home, stored) = oversized_event_home(true);
        let again = scan_without_store(home.path(), &stored);
        assert_eq!(print(&again)["usageSkipped"], true, "{again}");
        assert_eq!(again["kinds"]["codex"]["partial"], true, "{again}");
    });
}

#[test]
fn a_scan_without_the_store_keeps_a_current_classifier_flag() {
    aac_usage::with_fixture_clock(|| {
        let (home, stored) = oversized_event_home(false);
        let again = scan_without_store(home.path(), &stored);
        assert_eq!(print(&again)["usageSkipped"], true, "{again}");
        assert_eq!(print(&again)["codexOversizedChecked"], true, "{again}");
        assert_eq!(again["kinds"]["codex"]["partial"], true, "{again}");
    });
}

#[test]
fn an_older_classifier_flag_on_a_real_usage_line_is_found_again_by_the_reread() {
    aac_usage::with_fixture_clock(|| {
        let (home, stored) = oversized_event_home(true);
        let again = scan(home.path(), Some(&stored), 0);
        assert_eq!(print(&again)["usageSkipped"], true, "{again}");
        assert_eq!(print(&again)["codexOversizedChecked"], true, "{again}");
    });
}

fn rewrite_keeping_metadata(path: &Path, body: &str, new_inode: bool) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    if new_inode {
        let copy = path.with_extension("copy");
        fs::write(&copy, body).unwrap();
        fs::rename(&copy, path).unwrap();
    } else {
        fs::write(path, body).unwrap();
    }
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
}

fn pin_fixture(path: &Path) {
    let meta = fs::metadata(path).unwrap();
    let (_, stamp) = aac_usage::fsx::identity_and_change_stamp(path, &meta).unwrap();
    aac_usage::set_fixture_unix_ns(stamp);
}

fn settle_fixture(path: &Path) {
    pin_fixture(path);
    aac_usage::advance_fixture_clock(Duration::from_millis(75));
}

fn interior_edit_reread(replacement: &str, new_inode: bool, lines: Option<u64>) -> Value {
    let (home, stored) = oversized_event_home(false);
    let path = fixture(home.path());
    let body = fs::read_to_string(&path).unwrap();
    let oversized = oversized_codex_line("event_msg");
    assert_eq!(replacement.len(), oversized.len());
    let edited = body.replacen(&oversized, replacement, 1);
    assert_ne!(edited, body);
    rewrite_keeping_metadata(&path, &edited, new_inode);
    settle_fixture(&path);
    let first = scan_codex_lines(home.path(), Some(&stored), false, lines);
    if lines.is_none() {
        return first;
    }
    assert!(print(&first)["readThrough"].as_u64().is_some(), "{first}");
    assert!(print(&first).get("readFrom").is_none(), "{first}");
    scan_codex_lines(home.path(), Some(&first), false, None)
}

#[test]
fn an_interior_edit_that_removes_the_oversized_usage_line_clears_the_flag_through_a_cut_reread() {
    aac_usage::with_fixture_clock(|| {
        let done = interior_edit_reread(&oversized_codex_line("compacted"), false, Some(3));
        assert!(print(&done).get("usageSkipped").is_none(), "{done}");
        assert!(done["kinds"]["codex"].get("partial").is_none(), "{done}");
    });
}

#[test]
fn an_interior_edit_that_keeps_the_oversized_usage_line_stays_flagged_through_a_cut_reread() {
    aac_usage::with_fixture_clock(|| {
        let kept = oversized_codex_line("event_msg").replacen("xxxx", "yyyy", 1);
        let done = interior_edit_reread(&kept, false, Some(3));
        assert_eq!(print(&done)["usageSkipped"], true, "{done}");
        assert_eq!(done["kinds"]["codex"]["partial"], true, "{done}");
    });
}

#[test]
fn a_new_inode_with_equal_metadata_and_a_different_interior_is_judged_by_its_own_lines() {
    aac_usage::with_fixture_clock(|| {
        let done = interior_edit_reread(&oversized_codex_line("compacted"), true, None);
        assert!(print(&done).get("usageSkipped").is_none(), "{done}");
        assert!(done["kinds"]["codex"].get("partial").is_none(), "{done}");
    });
}
