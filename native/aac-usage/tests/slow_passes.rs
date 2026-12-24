use aac_usage::discover::Env;
use aac_usage::protocol;
use aac_usage::{fsx, util};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn age(path: &Path, ms: i64) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_millis(ms as u64))
        .unwrap();
}

fn env_for(ccs: &Path) -> Env {
    Env::from([("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned())])
}

fn request(kinds: &[&str], min_date_ms: i64, prior: &Value, messages: bool, deadline_ms: u64) -> protocol::Request {
    protocol::parse_request(
        json!({
            "kinds": kinds,
            "minDateMs": min_date_ms,
            "fingerprints": prior,
            "messages": messages,
            "cwd": false,
            "deadlineMs": deadline_ms,
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

fn persistent(home: &Path, ccs: &Path, kinds: &[&str], min_date_ms: i64, prior: &Value, messages: bool) -> Value {
    let request = request(kinds, min_date_ms, prior, messages, 60_000);
    protocol::scan_persistent(&request, home, &env_for(ccs))
}

fn plain(home: &Path, kinds: &[&str], min_date_ms: i64, prior: &Value, messages: bool) -> Value {
    let request = request(kinds, min_date_ms, prior, messages, 60_000);
    protocol::scan(&request, home, &Env::new())
}

fn codex_log_at(session: &str, input: u64, at: i64) -> String {
    let stamp = util::iso_from_ms(at);
    [
        json!({"timestamp": stamp, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/p"}}),
        json!({"timestamp": stamp, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": stamp, "type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "output_tokens": 10},
            "last_token_usage": {"input_tokens": input, "output_tokens": 10}}}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

fn codex_log(session: &str, input: u64) -> String {
    codex_log_at(session, input, 1_793_000_000_000)
}

fn omp_event(at: i64, input: u64) -> String {
    json!({
        "type": "message",
        "id": format!("m-{at}-{input}"),
        "timestamp": at,
        "message": {
            "role": "assistant",
            "model": "fixture-model",
            "provider": "fixture-provider",
            "usage": {"input": input, "output": 10, "cacheRead": 0, "cacheWrite": 0}
        }
    })
    .to_string()
        + "\n"
}

fn write_omp_file(home: &Path, relative: &str, name: &str, at: i64, input: u64, mtime_ms: i64) -> PathBuf {
    let dir = home.join("PM-Experiments").join(relative);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, omp_event(at, input)).unwrap();
    age(&path, mtime_ms);
    path
}

fn row_files(answer: &Value) -> Vec<String> {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["f"].as_str().map(str::to_owned))
        .collect()
}

fn row_sessions(answer: &Value) -> Vec<String> {
    answer["srows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["s"].as_str().map(str::to_owned))
        .collect()
}

fn file_key(kind: &str, path: &Path) -> String {
    util::filekey(kind, &util::realpath(path))
}

fn stored_sessions(ccs: &Path) -> Vec<String> {
    let saved: Value =
        serde_json::from_slice(&fs::read(ccs.join("analytics-scan-index-v1/index.json")).unwrap()).unwrap();
    let mut sessions: Vec<String> = saved["codexLogs"]["logs"]
        .as_object()
        .unwrap()
        .iter()
        .filter_map(|(_, entry)| entry["n"].as_str().map(str::to_owned))
        .collect();
    sessions.sort();
    sessions
}

#[test]
fn a_second_pass_opens_no_unchanged_old_packed_codex_logs() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let old_mtime = real_now - 40 * DAY_MS;
        let min_date = real_now - 31 * DAY_MS;
        let sessions = ["session-aaa", "session-bbb", "session-ccc"];
        let mut paths = Vec::new();
        for (index, session) in sessions.iter().enumerate() {
            let path = home.path().join(format!(
                ".codex/sessions/2026/09/{:02}/rollout-2026-09-{:02}T00-00-00-{session}.jsonl.zst",
                1 + index,
                1 + index
            ));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let body = zstd::bulk::compress(codex_log(session, 100 + index as u64).as_bytes(), 1).unwrap();
            fs::write(&path, body).unwrap();
            age(&path, old_mtime);
            paths.push(path);
        }
        let first = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(first["rows"].as_array().unwrap().len(), 0, "{first}");
        let prior = json!({"codex": first["kinds"]["codex"]["fingerprints"].clone()});
        let index_path = ccs.path().join("analytics-scan-index-v1/index.json");
        let saved: Value = serde_json::from_slice(&fs::read(&index_path).unwrap()).unwrap();
        assert_eq!(
            saved["codexLogs"]["logs"].as_object().unwrap().len(),
            sessions.len(),
            "{saved}"
        );
        let opened = Arc::new(AtomicUsize::new(0));
        for path in &paths {
            let opened = opened.clone();
            aac_usage::read::codex::seam::after_next_peek(path, move || {
                opened.fetch_add(1, Ordering::SeqCst);
            });
        }
        let second = persistent(home.path(), ccs.path(), &["codex"], min_date, &prior, false);
        assert_eq!(opened.load(Ordering::SeqCst), 0, "unchanged old logs were opened again");
        assert_eq!(second["rows"].as_array().unwrap().len(), 0, "{second}");
    });
}

#[test]
fn changed_replaced_and_returning_codex_logs_use_the_new_session() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let path = home
            .path()
            .join(".codex/sessions/2026/09/01/rollout-2026-09-01T00-00-00-session-aaa.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, codex_log("session-aaa", 100)).unwrap();
        age(&path, real_now - 40 * DAY_MS);
        let old = persistent(
            home.path(),
            ccs.path(),
            &["codex"],
            real_now - 31 * DAY_MS,
            &json!({}),
            false,
        );
        assert_eq!(old["rows"].as_array().unwrap().len(), 0, "{old}");
        assert_eq!(stored_sessions(ccs.path()), vec!["session-aaa"]);

        let old_size = fs::metadata(&path).unwrap().len();
        fs::write(&path, codex_log("session-bbb", 100)).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), old_size, "same size rewrite");
        age(&path, real_now);
        let changed = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(
            row_sessions(&changed),
            vec![util::session_key("codex", Some("session-bbb")).unwrap()],
            "{changed}"
        );
        assert_eq!(stored_sessions(ccs.path()), vec!["session-bbb"]);

        let replacement = path.with_extension("replacement");
        fs::write(&replacement, codex_log("session-ccc", 100)).unwrap();
        assert_eq!(fs::metadata(&replacement).unwrap().len(), old_size);
        age(&replacement, real_now + 1_000);
        fs::rename(&replacement, &path).unwrap();
        let replaced = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(
            row_sessions(&replaced),
            vec![util::session_key("codex", Some("session-ccc")).unwrap()],
            "{replaced}"
        );

        fs::remove_file(&path).unwrap();
        let gone = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert!(row_sessions(&gone).is_empty(), "{gone}");
        fs::write(&path, codex_log("session-ddd", 100)).unwrap();
        age(&path, real_now + 2_000);
        let returned = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(
            row_sessions(&returned),
            vec![util::session_key("codex", Some("session-ddd")).unwrap()],
            "{returned}"
        );
    });
}

#[test]
fn packed_and_moved_codex_logs_are_peeked_at_the_new_path() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let min_date = real_now - 31 * DAY_MS;
        let old = home
            .path()
            .join(".codex/sessions/2026/09/01/rollout-2026-09-01T00-00-00-packed-one.jsonl");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, codex_log("session-aaa", 100)).unwrap();
        age(&old, real_now - 40 * DAY_MS);
        let first = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(first["rows"].as_array().unwrap().len(), 0, "{first}");
        assert_eq!(stored_sessions(ccs.path()), vec!["session-aaa"]);

        let packed = old.with_extension("jsonl.zst");
        fs::write(
            &packed,
            zstd::bulk::compress(codex_log("session-aaa", 100).as_bytes(), 1).unwrap(),
        )
        .unwrap();
        age(&packed, real_now - 40 * DAY_MS);
        fs::remove_file(&old).unwrap();
        let peeked = Arc::new(AtomicUsize::new(0));
        {
            let peeked = peeked.clone();
            aac_usage::read::codex::seam::after_next_peek(&packed, move || {
                peeked.fetch_add(1, Ordering::SeqCst);
            });
        }
        let second = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(peeked.load(Ordering::SeqCst), 1, "{second}");
        assert_eq!(second["rows"].as_array().unwrap().len(), 0, "{second}");

        let moved = packed.with_file_name("rollout-2026-09-02T00-00-00-packed-two.jsonl.zst");
        fs::rename(&packed, &moved).unwrap();
        let peeked = Arc::new(AtomicUsize::new(0));
        {
            let peeked = peeked.clone();
            aac_usage::read::codex::seam::after_next_peek(&moved, move || {
                peeked.fetch_add(1, Ordering::SeqCst);
            });
        }
        let third = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(peeked.load(Ordering::SeqCst), 1, "{third}");
        assert_eq!(third["rows"].as_array().unwrap().len(), 0, "{third}");
    });
}

#[cfg(unix)]
#[test]
fn different_codex_session_at_a_known_stamp_is_still_read() {
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let path = home
            .path()
            .join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-session-aaa.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, codex_log_at("session-aaa", 100, real_now - 2 * DAY_MS)).unwrap();
        age(&path, real_now);
        let first = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(
            row_sessions(&first),
            vec![util::session_key("codex", Some("session-aaa")).unwrap()],
            "{first}"
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let blocked = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert!(row_sessions(&blocked).is_empty(), "{blocked}");
        assert_ne!(blocked["kinds"]["codex"]["partial"], false, "{blocked}");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(&path, codex_log_at("session-bbb", 100, real_now - 2 * DAY_MS)).unwrap();
        age(&path, real_now);
        let healed = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(
            row_sessions(&healed),
            vec![util::session_key("codex", Some("session-bbb")).unwrap()],
            "{healed}"
        );
    });
}

#[test]
fn old_future_and_damaged_codex_indexes_never_supply_a_session_id() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let path = home
            .path()
            .join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-session-aaa.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, codex_log("session-aaa", 100)).unwrap();
        age(&path, real_now);
        let index = ccs.path().join("analytics-scan-index-v1/index.json");
        fs::create_dir_all(index.parent().unwrap()).unwrap();
        let expected = vec![util::session_key("codex", Some("session-aaa")).unwrap()];

        fs::write(
            &index,
            json!({"version": 1, "home": home.path(), "pending": [], "listings": {}, "used": [],
                   "found": {}, "failed": {}})
            .to_string(),
        )
        .unwrap();
        let old = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(row_sessions(&old), expected, "old index: {old}");

        fs::write(&index, b"{damaged").unwrap();
        let damaged = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(row_sessions(&damaged), expected, "damaged index: {damaged}");

        let mut saved: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
        let key = saved["codexLogs"]["logs"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        saved["codexLogs"]["logs"][&key]["n"] = json!("session-evil");
        fs::write(&index, saved.to_string()).unwrap();
        let tampered = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(row_sessions(&tampered), expected, "tampered entry: {tampered}");

        let mut future = saved.clone();
        future["codexLogs"]["v"] = json!(2);
        future["codexLogs"]["logs"][&key]["n"] = json!("session-future");
        future["codexLogs"]["logs"][&key]["k"] = json!("0".repeat(32));
        fs::write(&index, future.to_string()).unwrap();
        let future_answer = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(row_sessions(&future_answer), expected, "future book: {future_answer}");

        let mut future_index = saved.clone();
        future_index["version"] = json!(2);
        fs::write(&index, future_index.to_string()).unwrap();
        let future_version = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert_eq!(
            row_sessions(&future_version),
            expected,
            "future index: {future_version}"
        );
    });
}

#[test]
fn cached_scan_answers_match_plain_scan_rows_and_messages() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let at = real_now - DAY_MS;
        let old = home
            .path()
            .join(".codex/sessions/2026/09/01/rollout-2026-09-01T00-00-00-session-old.jsonl");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, codex_log("session-old", 50)).unwrap();
        age(&old, real_now - 40 * DAY_MS);
        let recent = home
            .path()
            .join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-session-new.jsonl");
        fs::create_dir_all(recent.parent().unwrap()).unwrap();
        fs::write(&recent, codex_log_at("session-new", 120, real_now - 2 * DAY_MS)).unwrap();
        age(&recent, real_now);
        let first_omp = write_omp_file(
            home.path(),
            "lab/project-a/code",
            "2026-11-20T10-00-00_a.jsonl",
            at,
            100,
            at,
        );
        let sessions_root = write_omp_file(home.path(), "lab/sessions", "2026-11-20T10-00-00_b.jsonl", at, 200, at);
        let nested_marker = write_omp_file(
            home.path(),
            "lab/sessions/inner",
            "2026-11-20T10-00-00_c.jsonl",
            at,
            300,
            at,
        );
        let sandbox = write_omp_file(home.path(), "lab/sandboxed", "2026-11-20T10-00-00_d.jsonl", at, 400, at);
        fs::write(sandbox.parent().unwrap().join(".aac-synthetic"), "").unwrap();
        let skipped = write_omp_file(
            home.path(),
            "lab/node_modules/hidden",
            "2026-11-20T10-00-00_e.jsonl",
            at,
            500,
            at,
        );
        let deep = write_omp_file(
            home.path(),
            "lab/one/two/three/four/five",
            "2026-11-20T10-00-00_f.jsonl",
            at,
            600,
            at,
        );
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let min_date = real_now - 5 * DAY_MS;
        let answer_plain = plain(home.path(), &["codex", "omp"], min_date, &json!({}), true);
        fsx::reset_listings();
        let answer_first = persistent(home.path(), ccs.path(), &["codex", "omp"], min_date, &json!({}), true);
        let first_listings = fsx::listings();
        fsx::reset_listings();
        let answer_second = persistent(home.path(), ccs.path(), &["codex", "omp"], min_date, &json!({}), true);
        let second_listings = fsx::listings();
        assert!(
            second_listings < first_listings,
            "cached pass did not list fewer folders: first {first_listings}, second {second_listings}"
        );
        for key in ["rows", "srows", "messages"] {
            assert_eq!(answer_first[key], answer_plain[key], "first {key} differ");
            assert_eq!(answer_second[key], answer_plain[key], "second {key} differ");
        }
        let files = row_files(&answer_plain);
        for path in [&first_omp, &sessions_root, &nested_marker, &deep] {
            assert!(
                files.contains(&file_key("omp", path)),
                "missing {} in {files:?}",
                path.display()
            );
        }
        assert!(!files.contains(&file_key("omp", &sandbox)), "sandbox entered");
        assert!(!files.contains(&file_key("omp", &skipped)), "skipped folder entered");
    });
}

#[test]
fn omp_deep_new_moved_and_renamed_folders_are_found_after_a_change() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let at = real_now - 3_600_000;
        let mut chain = home.path().join("PM-Experiments");
        for level in 1..=12 {
            chain = chain.join(format!("level{level}"));
        }
        fs::create_dir_all(&chain).unwrap();
        let empty_sessions = chain.join("sessions");
        fs::create_dir_all(&empty_sessions).unwrap();
        let moved_parent = home.path().join("PM-Experiments/old");
        fs::create_dir_all(&moved_parent).unwrap();
        let moved = write_omp_file(home.path(), "old/alpha", "2026-11-20T10-00-00_m.jsonl", at, 100, at);
        let old_key = file_key("omp", &moved);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert!(row_files(&first).contains(&file_key("omp", &moved)), "{first}");

        let deep_file = chain.join("2026-11-20T10-00-00_deep.jsonl");
        fs::write(&deep_file, omp_event(at, 200)).unwrap();
        age(&deep_file, at);
        let special_file = empty_sessions.join("2026-11-20T10-00-00_special.jsonl");
        fs::write(&special_file, omp_event(at, 300)).unwrap();
        age(&special_file, at);
        let moved_to = home.path().join("PM-Experiments/old/beta");
        fs::rename(moved.parent().unwrap(), &moved_to).unwrap();
        let moved_file = moved_to.join("2026-11-20T10-00-00_m.jsonl");
        let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let plain_answer = plain(home.path(), &["omp"], 0, &json!({}), false);
        let files = row_files(&second);
        for path in [&deep_file, &special_file, &moved_file] {
            assert!(
                files.contains(&file_key("omp", path)),
                "missing {} in {files:?}",
                path.display()
            );
        }
        assert!(!files.contains(&old_key), "old path stayed");
        assert_eq!(second["rows"], plain_answer["rows"], "cached rows differ from plain");
        assert_eq!(second["messages"], plain_answer["messages"]);
    });
}

#[cfg(unix)]
#[test]
fn omp_unreadable_folder_is_retried_on_the_next_pass() {
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let at = real_now - 3_600_000;
        let file = write_omp_file(home.path(), "lab/locked", "2026-11-20T10-00-00_l.jsonl", at, 100, at);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert!(row_files(&first).contains(&file_key("omp", &file)), "{first}");
        let locked = file.parent().unwrap().to_path_buf();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let blocked = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert_eq!(blocked["kinds"]["omp"]["partial"], true, "{blocked}");
        assert!(
            blocked["kinds"]["omp"]["unreadableFolders"].as_u64().unwrap_or(0) >= 1,
            "{blocked}"
        );
        assert!(!row_files(&blocked).contains(&file_key("omp", &file)), "{blocked}");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let healed = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert!(row_files(&healed).contains(&file_key("omp", &file)), "{healed}");
        assert_ne!(healed["kinds"]["omp"]["partial"], true, "{healed}");
    });
}

#[cfg(unix)]
#[test]
fn omp_finds_folders_behind_a_linked_base_after_a_change() {
    use std::os::unix::fs::symlink;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let at = real_now - 3_600_000;
        let base = outside.path().join("PM-Experiments");
        let first_file = base.join("lab/behind/2026-11-20T10-00-00_a.jsonl");
        fs::create_dir_all(first_file.parent().unwrap()).unwrap();
        fs::write(&first_file, omp_event(at, 100)).unwrap();
        age(&first_file, at);
        symlink(&base, home.path().join("PM-Experiments")).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert!(row_files(&first).contains(&file_key("omp", &first_file)), "{first}");
        let later_file = base.join("lab/new/2026-11-20T10-00-00_b.jsonl");
        fs::create_dir_all(later_file.parent().unwrap()).unwrap();
        fs::write(&later_file, omp_event(at, 200)).unwrap();
        age(&later_file, at);
        let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let files = row_files(&second);
        assert!(files.contains(&file_key("omp", &first_file)), "{files:?}");
        assert!(files.contains(&file_key("omp", &later_file)), "{files:?}");
    });
}

#[test]
fn omp_discovery_lists_unchanged_folders_only_once() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let base = home.path().join("PM-Experiments");
        let mut cursor = base.clone();
        for level in 0..12 {
            cursor = cursor.join(format!("empty{level}"));
            fs::create_dir_all(&cursor).unwrap();
        }
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        fsx::reset_listings();
        let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let first_listings = fsx::listings();
        fsx::reset_listings();
        let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let second_listings = fsx::listings();
        assert_eq!(first["kinds"]["omp"]["state"], "not_installed", "{first}");
        assert_eq!(second["kinds"]["omp"]["state"], "not_installed", "{second}");
        assert!(
            first_listings >= 13,
            "the first pass did not list the empty tree: {first_listings}"
        );
        assert!(
            first_listings - second_listings >= 13,
            "unchanged folders were listed again: first {first_listings}, second {second_listings}"
        );
    });
}

#[cfg(target_os = "linux")]
#[test]
fn omp_discovery_does_not_open_unchanged_folders() {
    use std::ffi::CString;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let base = home.path().join("PM-Experiments");
        fs::create_dir_all(&base).unwrap();
        let mut dirs = vec![base.clone()];
        let mut cursor = base;
        for level in 0..12 {
            cursor = cursor.join(format!("empty{level}"));
            fs::create_dir_all(&cursor).unwrap();
            dirs.push(cursor.clone());
        }
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(fd >= 0);
        for dir in &dirs {
            let name = CString::new(dir.to_str().unwrap()).unwrap();
            assert!(unsafe { libc::inotify_add_watch(fd, name.as_ptr(), libc::IN_OPEN) } >= 0);
        }
        let drain = || {
            let mut opens = 0usize;
            let mut buf = [0u8; 4096];
            loop {
                let read = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if read <= 0 {
                    return opens;
                }
                let mut offset = 0usize;
                let size = std::mem::size_of::<libc::inotify_event>();
                while offset + size <= read as usize {
                    let event = unsafe { (buf.as_ptr().add(offset) as *const libc::inotify_event).read_unaligned() };
                    if event.mask & libc::IN_OPEN != 0 {
                        opens += 1;
                    }
                    offset += size + event.len as usize;
                }
            }
        };
        let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert_eq!(first["kinds"]["omp"]["state"], "not_installed", "{first}");
        let first_opens = drain();
        let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let second_opens = drain();
        unsafe { libc::close(fd) };
        assert_eq!(second["kinds"]["omp"]["state"], "not_installed", "{second}");
        assert!(first_opens >= 13, "first pass opened {first_opens} folders");
        assert_eq!(
            second_opens, 0,
            "unchanged folders were opened again: {second_opens} directory opens"
        );
    });
}

#[test]
fn omp_time_limit_resumes_from_its_frontier() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let real_now = now_ms();
        let at = real_now - 3_600_000;
        let early = home.path().join("PM-Experiments/aaa");
        fs::create_dir_all(&early).unwrap();
        let deep_file = write_omp_file(home.path(), "zzz/lab", "2026-11-20T10-00-00_z.jsonl", at, 100, at);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let hook_path = early.clone();
        aac_usage::read::omp::seam::after_next_folder(&hook_path, move |_| {
            aac_usage::advance_fixture_clock(Duration::from_secs(1));
        });
        let request = request(&["omp"], 0, &json!({}), false, 1_000);
        let first = protocol::scan_persistent(&request, home.path(), &env_for(ccs.path()));
        assert_eq!(first["kinds"]["omp"]["partial"], true, "{first}");
        assert!(first["kinds"]["omp"]["searchLimit"].is_object(), "{first}");
        assert!(!row_files(&first).contains(&file_key("omp", &deep_file)), "{first}");
        let new_file = write_omp_file(home.path(), "aaa/new", "2026-11-20T10-00-00_n.jsonl", at, 200, at);
        let second = protocol::scan_persistent(&request, home.path(), &env_for(ccs.path()));
        assert_ne!(second["kinds"]["omp"]["partial"], true, "{second}");
        let files = row_files(&second);
        assert!(files.contains(&file_key("omp", &deep_file)), "{second}");
        assert!(files.contains(&file_key("omp", &new_file)), "{second}");
    });
}
