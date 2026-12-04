use aac_usage::{discover::Env, protocol, util};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::{fs, path::Path};

fn scan_from(home: &Path, kinds: &[&str], prior: Option<&Value>, messages: bool, min_date_ms: i64) -> Value {
    scan_from_with_budget(home, kinds, prior, messages, min_date_ms, 60.0)
}

fn scan_from_with_budget(
    home: &Path,
    kinds: &[&str],
    prior: Option<&Value>,
    messages: bool,
    min_date_ms: i64,
    budget_seconds: f64,
) -> Value {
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
    let mut ask = protocol::parse_request(body.to_string().as_bytes()).unwrap();
    ask.budget = budget_seconds;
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

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn summary(answer: &Value, kind: &str) -> String {
    let k = &answer["kinds"][kind];
    let rows = k["rows"].as_array().map_or(0, Vec::len);
    let prints = k["fingerprints"].as_object().map_or(0, |m| m.len());
    format!(
        "status={} truncated={} cut={} rows={rows} prints={prints}",
        k["status"], answer["truncated"], answer["messagesCut"]
    )
}

fn cursor_db(home: &Path) -> std::path::PathBuf {
    home.join(".cursor/projects/project/sdk-agent-store/store/index.db")
}

fn cursor_usage(input: u64) -> String {
    json!({"inputTokens":input,"outputTokens":20,"cacheReadTokens":0,
           "cacheWriteTokens":0,"totalTokens":input + 20})
    .to_string()
}

fn cursor_store(n: i64, now: i64) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let db = cursor_db(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let mut connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
              finished_at TEXT, usage_json TEXT);",
        )
        .unwrap();
    let tx = connection.transaction().unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)")
            .unwrap();
        for i in 0..n {
            insert
                .execute(rusqlite::params![
                    format!("run-{i:06}"),
                    util::iso_from_ms(now - 15 * 86_400_000 + i * 10_000),
                    cursor_usage(10),
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    home
}

fn cursor_append(db: &Path, id: &str, at_ms: i64) {
    Connection::open(db)
        .unwrap()
        .execute(
            "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
            rusqlite::params![id, util::iso_from_ms(at_ms), cursor_usage(77)],
        )
        .unwrap();
}

#[test]
fn rv_cursor_125k_store_appended_after_first_page_completes() {
    let now = now_ms();
    let n = 125_002i64;
    let home = cursor_store(n, now);
    let db = cursor_db(home.path());
    let cutoff = now - 31 * 86_400_000;
    let mut delivered: HashSet<String> = HashSet::new();
    let mut prior: Option<Value> = None;
    let mut stalled_passes = 0;
    for pass in 1..=14 {
        let answer = scan_from(home.path(), &["cursor"], prior.as_ref(), true, cutoff);
        let sent = messages(&answer);
        let before = delivered.len();
        for m in &sent {
            delivered.insert(m["key"].as_str().unwrap().to_string());
        }
        eprintln!(
            "RV4B cursor125k pass {pass}: sent={} new={} total={} {}",
            sent.len(),
            delivered.len() - before,
            delivered.len(),
            summary(&answer, "cursor")
        );
        if pass == 1 {
            cursor_append(&db, "run-appended", now - 3_600_000);
        }
        if answer["truncated"] == true {
            stalled_passes += 1;
        } else {
            prior = Some(answer);
        }
        if delivered.len() as i64 == n + 1 {
            break;
        }
        if stalled_passes >= 3 {
            break;
        }
    }
    assert!(
        delivered.contains(&key16("aac-msg-v1:cursor:run-appended")),
        "appended run delivered"
    );
    assert_eq!(delivered.len() as i64, n + 1, "every Cursor run's message arrives");
}

#[test]
fn rv_cursor_store_changing_every_pass_then_quiet() {
    let now = now_ms();
    let n = 45_000i64;
    let home = cursor_store(n, now);
    let db = cursor_db(home.path());
    let cutoff = now - 31 * 86_400_000;
    let mut delivered: HashSet<String> = HashSet::new();
    let mut prior: Option<Value> = None;
    let mut appended = 0i64;
    for pass in 1..=12 {
        let answer = scan_from(home.path(), &["cursor"], prior.as_ref(), true, cutoff);
        let sent = messages(&answer);
        let before = delivered.len();
        for m in &sent {
            delivered.insert(m["key"].as_str().unwrap().to_string());
        }
        eprintln!(
            "RV4B cursor-busy pass {pass}: sent={} new={} total={} {}",
            sent.len(),
            delivered.len() - before,
            delivered.len(),
            summary(&answer, "cursor")
        );
        if pass <= 5 {
            appended += 1;
            cursor_append(&db, &format!("run-busy-{pass}"), now - 3_600_000 + pass * 1000);
        }
        prior = Some(answer);
        if delivered.len() as i64 == n + appended {
            break;
        }
    }
    assert_eq!(
        delivered.len() as i64,
        n + appended,
        "every run arrives once the store is quiet"
    );
}

#[test]
fn rv_zcode_event_inserted_at_cut_millisecond_between_pages_is_sent() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join(".zcode/cli/db/db.sqlite");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let t: i64 = 1_794_430_860_000;
    let mut connection = Connection::open(&db).unwrap();
    let tx = connection.transaction().unwrap();
    tx.execute_batch(
        "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
          started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
          cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
    )
    .unwrap();
    let mut total = 0usize;
    {
        let mut insert = tx
            .prepare("INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)")
            .unwrap();
        for i in 0..19_990i64 {
            insert
                .execute(rusqlite::params![format!("a-{i:05}"), t - 20_000 + i])
                .unwrap();
            total += 1;
        }
        for i in 10..30i64 {
            insert.execute(rusqlite::params![format!("t-{i:02}"), t]).unwrap();
            total += 1;
        }
    }
    tx.commit().unwrap();
    drop(connection);

    let first = scan_from(home.path(), &["zcode"], None, true, 0);
    let mut delivered: HashSet<String> = HashSet::new();
    for m in messages(&first) {
        delivered.insert(m["key"].as_str().unwrap().to_string());
    }
    eprintln!(
        "RV4B zcode page 1: sent={} {}",
        messages(&first).len(),
        summary(&first, "zcode")
    );
    assert_eq!(first["messagesCut"], true);

    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO model_usage VALUES ('t-00', 'fixture-model', 'fixture-provider', ?1, 10, 1, 0, 0)",
            [t],
        )
        .unwrap();
    total += 1;
    let mut prior = first;
    for page in 2..=5 {
        let answer = scan_from(home.path(), &["zcode"], Some(&prior), true, 0);
        let sent = messages(&answer);
        let before = delivered.len();
        for m in &sent {
            delivered.insert(m["key"].as_str().unwrap().to_string());
        }
        eprintln!(
            "RV4B zcode page {page}: sent={} new={} total={}/{total} {}",
            sent.len(),
            delivered.len() - before,
            delivered.len(),
            summary(&answer, "zcode")
        );
        let quiet = sent.is_empty();
        prior = answer;
        if quiet {
            break;
        }
    }
    let unit = format!("z:t-00|{t}|fixture-model|fixture-provider|[10, 1, 0, 0]");
    let new_key = key16(&format!("aac-msg-v1:zcode:{unit}|0"));
    eprintln!("RV4B zcode new-row key present: {}", delivered.contains(&new_key));
    assert_eq!(delivered.len(), total, "every ZCode event arrives");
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
    let reply = |id: &str, at: &str, input: u64| {
        json!({"message_id": id, "role": "assistant",
            "metadata": {"created_at": at, "generation_model": "swe-2-max", "request_id": format!("r-{id}"),
                         "metrics": {"input_tokens": input, "output_tokens": 40,
                                     "cache_read_tokens": 50000, "cache_creation_tokens": null}}})
        .to_string()
    };
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (0, 'devin-session-1', 'node-0', NULL, ?1, 1789764503, NULL)",
            [reply("m-0", "2026-09-18T20:48:23.537068954Z", 300)],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO message_nodes VALUES (1, 'devin-session-1', 'node-1', NULL, ?1, 1789771814, NULL)",
            [reply("m-1", "2026-09-18T22:48:23.537068954Z", 1000)],
        )
        .unwrap();
    home
}

#[test]
fn rv_devin_window_widened_during_hours_only_pass() {
    let home = devin_home();
    let narrow = scan_from(home.path(), &["devin"], None, true, 1_789_768_000_000);
    assert_eq!(messages(&narrow).len(), 1, "{narrow}");
    let hours_only = scan_from(home.path(), &["devin"], Some(&narrow), false, 0);
    let widened = scan_from(home.path(), &["devin"], Some(&hours_only), true, 0);
    let sent = messages(&widened);
    let got = sent
        .iter()
        .any(|m| m["key"] == key16("aac-msg-v1:devin:devin-session-1:m-0").as_str());
    eprintln!(
        "RV4B devin widen via hours-only: m-0 sent={got} ({} messages)",
        sent.len()
    );
    assert!(got, "the earlier reply the widened window covers arrives");
}

#[test]
fn rv_devin_window_widened_on_messages_pass() {
    let home = devin_home();
    let narrow = scan_from(home.path(), &["devin"], None, true, 1_789_768_000_000);
    assert_eq!(messages(&narrow).len(), 1, "{narrow}");
    let widened = scan_from(home.path(), &["devin"], Some(&narrow), true, 0);
    let sent = messages(&widened);
    let got = sent
        .iter()
        .any(|m| m["key"] == key16("aac-msg-v1:devin:devin-session-1:m-0").as_str());
    eprintln!("RV4B devin widen direct: m-0 sent={got} ({} messages)", sent.len());
    assert!(got, "the earlier reply the widened window covers arrives");
}

#[test]
fn rv_cursor_125k_store_busy_then_quiet_server_faithful() {
    let now = now_ms();
    let n = 125_002i64;
    let home = cursor_store(n, now);
    let db = cursor_db(home.path());
    let cutoff = now - 31 * 86_400_000;
    let mut delivered: HashSet<String> = HashSet::new();
    let mut prior: Option<Value> = None;
    let mut appended = 0i64;
    let mut truncated_passes = 0;
    for pass in 1..=16i64 {
        let answer = scan_from(home.path(), &["cursor"], prior.as_ref(), true, cutoff);
        let sent = messages(&answer);
        let before = delivered.len();
        for m in &sent {
            delivered.insert(m["key"].as_str().unwrap().to_string());
        }
        if answer["truncated"] == true {
            truncated_passes += 1;
        }
        eprintln!(
            "RV4B cursor125k-busy pass {pass}: sent={} new={} total={} {}",
            sent.len(),
            delivered.len() - before,
            delivered.len(),
            summary(&answer, "cursor")
        );
        if pass <= 6 {
            appended += 1;
            cursor_append(&db, &format!("run-busy-{pass}"), now - 3_600_000 + pass * 1000);
        }
        prior = Some(answer);
        if delivered.len() as i64 == n + appended {
            break;
        }
    }
    eprintln!("RV4B cursor125k-busy truncated passes: {truncated_passes}");
    assert_eq!(
        delivered.len() as i64,
        n + appended,
        "every run arrives once the store is quiet"
    );
    assert_eq!(
        truncated_passes, 0,
        "no Cursor pass is truncated below the 250,000-row limit"
    );
}

#[test]
fn rv_cursor_125k_store_after_refused_write_and_drain_completes() {
    let now = now_ms();
    let n = 125_002i64;
    let home = cursor_store(n, now);
    let db = cursor_db(home.path());
    let cutoff = now - 31 * 86_400_000;
    let first = scan_from(home.path(), &["cursor"], None, true, cutoff);
    assert_eq!(first["truncated"], false);
    let mut sealed = first.clone();
    for print in sealed["kinds"]["cursor"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        let through = print["readThrough"].as_u64().unwrap();
        let tail = print["tail"].clone();
        print["msgThrough"] = json!(through + 1);
        print["msgHead"] = tail;
    }

    cursor_append(&db, "run-refused-append", now - 3_600_000);
    let refused_scan = scan_from(home.path(), &["cursor"], Some(&sealed), true, cutoff);
    assert_eq!(refused_scan["truncated"], false);
    let mut refused = refused_scan.clone();
    let old_prints = &sealed["kinds"]["cursor"]["fingerprints"];
    for (key, print) in refused["kinds"]["cursor"]["fingerprints"]
        .as_object_mut()
        .unwrap()
        .iter_mut()
    {
        print["msgThrough"] = old_prints[key.as_str()]["msgThrough"].clone();
        print["msgHead"] = old_prints[key.as_str()]["msgHead"].clone();
    }

    let drained = scan_from(home.path(), &["cursor"], Some(&refused), true, cutoff);
    assert_eq!(drained["truncated"], false);
    let drained_msgs = messages(&drained);
    assert_eq!(drained_msgs.len(), 1, "{drained}");
    assert_eq!(
        drained_msgs[0]["key"],
        key16("aac-msg-v1:cursor:run-refused-append").as_str()
    );
    let drained_print = drained["kinds"]["cursor"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(drained_print["msgThrough"].as_u64(), Some((n + 2) as u64));
    assert_eq!(drained_print["msgHead"], drained_print["tail"]);

    let next = scan_from(home.path(), &["cursor"], Some(&drained), true, cutoff);
    assert_eq!(next["truncated"], false);
    assert!(messages(&next).is_empty(), "{next}");
}

#[test]
fn rv_cursor_over_250k_store_pages_without_truncation() {
    let now = now_ms();
    let n = 250_005i64;
    let home = tempfile::tempdir().unwrap();
    let db = cursor_db(home.path());
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    {
        let mut connection = Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
                  finished_at TEXT, usage_json TEXT);",
            )
            .unwrap();
        let tx = connection.transaction().unwrap();
        {
            let mut insert = tx
                .prepare("INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)")
                .unwrap();
            for i in 0..n {
                insert
                    .execute(rusqlite::params![
                        format!("run-{i:06}"),
                        util::iso_from_ms(now - 15 * 86_400_000 + i * 1_000),
                        cursor_usage(10),
                    ])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
    }
    let cutoff = now - 31 * 86_400_000;

    const OVER_250K_SCAN_BUDGET_SECONDS: f64 = 600.0;
    let pass1 = scan_from_with_budget(
        home.path(),
        &["cursor"],
        None,
        true,
        cutoff,
        OVER_250K_SCAN_BUDGET_SECONDS,
    );
    assert_eq!(
        pass1["truncated"],
        false,
        "over-250k store must not truncate: {}",
        summary(&pass1, "cursor")
    );
    assert_eq!(pass1["messagesCut"], true);
    let sent1 = messages(&pass1);
    assert_eq!(sent1.len(), 20_000);
    let input1: u64 = pass1["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["i"].as_u64().unwrap_or(0))
        .sum();
    assert_eq!(input1, (n as u64) * 10);
    let print1 = pass1["kinds"]["cursor"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(print1["msgThrough"].as_u64(), Some(20_001));

    cursor_append(&db, "run-after-250k", now - 3_600_000);
    let pass2 = scan_from_with_budget(
        home.path(),
        &["cursor"],
        Some(&pass1),
        true,
        cutoff,
        OVER_250K_SCAN_BUDGET_SECONDS,
    );
    assert_eq!(pass2["truncated"], false, "appended over-250k store must not truncate");
    assert_eq!(pass2["messagesCut"], true);
    let sent2 = messages(&pass2);
    assert_eq!(sent2.len(), 20_000);
    let input2: u64 = pass2["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["i"].as_u64().unwrap_or(0))
        .sum();
    assert_eq!(input2, (n as u64) * 10 + 77);
    let print2 = pass2["kinds"]["cursor"]["fingerprints"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(print2["msgThrough"].as_u64(), Some(40_001));

    let pass3 = scan_from_with_budget(
        home.path(),
        &["cursor"],
        Some(&pass2),
        true,
        cutoff,
        OVER_250K_SCAN_BUDGET_SECONDS,
    );
    assert_eq!(pass3["truncated"], false);
    let sent3 = messages(&pass3);
    assert_eq!(sent3.len(), 20_000);
    let mut delivered: HashSet<String> = HashSet::new();
    for m in sent1.iter().chain(&sent2).chain(&sent3) {
        delivered.insert(m["key"].as_str().unwrap().to_string());
    }
    assert_eq!(delivered.len(), 60_000);
}
