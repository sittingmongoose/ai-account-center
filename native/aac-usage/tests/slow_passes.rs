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

fn persistent_within(home: &Path, ccs: &Path, kinds: &[&str], min_date_ms: i64, deadline_ms: u64) -> Value {
    let request = request(kinds, min_date_ms, &json!({}), false, deadline_ms);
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

fn file_key(kind: &str, path: &Path) -> String {
    util::filekey(kind, &util::realpath(path))
}

fn index_dir(ccs: &Path) -> PathBuf {
    ccs.join("analytics-scan-index-v1")
}

fn book_file(ccs: &Path) -> PathBuf {
    for name in ["book-v2.bin", "index.json"] {
        let path = index_dir(ccs).join(name);
        if path.exists() {
            return path;
        }
    }
    panic!("the scanner saved no book under {}", index_dir(ccs).display());
}

fn book_bytes(ccs: &Path) -> u64 {
    fs::metadata(book_file(ccs)).unwrap().len()
}

fn packed_log(home: &Path, day: usize, session: &str, mtime_ms: i64) -> PathBuf {
    let path = home.join(format!(
        ".codex/sessions/2026/09/{day:02}/rollout-2026-09-{day:02}T00-00-00-{session}.jsonl.zst"
    ));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let body = zstd::bulk::compress(codex_log(session, 100).as_bytes(), 1).unwrap();
    fs::write(&path, body).unwrap();
    age(&path, mtime_ms);
    path
}

fn count_peeks(paths: &[PathBuf]) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    for path in paths {
        let count = count.clone();
        aac_usage::read::codex::seam::after_next_peek(path, move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
    }
    count
}

#[test]
fn a_second_pass_opens_no_unchanged_old_packed_codex_logs() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let old = now_ms() - 40 * DAY_MS;
        let min_date = now_ms() - 31 * DAY_MS;
        let sessions = ["session-aaa", "session-bbb", "session-ccc"];
        let paths: Vec<PathBuf> = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| packed_log(home.path(), index + 1, session, old))
            .collect();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let first = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(first["rows"].as_array().unwrap().len(), 0, "{first}");
        let opened = count_peeks(&paths);
        let second = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(opened.load(Ordering::SeqCst), 0, "unchanged old logs were opened again");
        assert_eq!(second["rows"].as_array().unwrap().len(), 0, "{second}");
    });
}

#[test]
fn changed_replaced_and_returning_codex_logs_use_the_new_session() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let old = now_ms() - 40 * DAY_MS;
        let min_date = 0;
        let path = home
            .path()
            .join(".codex/sessions/2026/09/01/rollout-2026-09-01T00-00-00-session-aaa.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, codex_log("session-aaa", 100)).unwrap();
        age(&path, old);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let marks = |answer: &Value| -> Vec<String> {
            answer["srows"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row["s"].as_str().map(str::to_owned))
                .collect()
        };
        let first = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(marks(&first).len(), 1, "{first}");
        let same_size = codex_log("session-bbb", 100);
        assert_eq!(same_size.len(), codex_log("session-aaa", 100).len());
        fs::write(&path, &same_size).unwrap();
        age(&path, old);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let rewritten = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let plain_rewritten = plain(home.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(marks(&rewritten), marks(&plain_rewritten), "{rewritten}");
        assert_ne!(
            marks(&rewritten),
            marks(&first),
            "the replaced log kept its old session"
        );
        fs::remove_file(&path).unwrap();
        let returned = codex_log("session-ccc", 100);
        fs::write(&path, &returned).unwrap();
        age(&path, old);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let again = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let plain_again = plain(home.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(marks(&again), marks(&plain_again), "{again}");
        assert_ne!(
            marks(&again),
            marks(&rewritten),
            "the new file at the old path kept the previous session"
        );
    });
}

#[test]
fn packed_and_moved_codex_logs_are_peeked_at_the_new_path() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let old = now_ms() - 40 * DAY_MS;
        let min_date = 0;
        let path = home
            .path()
            .join(".codex/sessions/2026/09/01/rollout-2026-09-01T00-00-00-session-aaa.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, codex_log("session-aaa", 100)).unwrap();
        age(&path, old);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let marks = |answer: &Value| -> Vec<String> {
            answer["srows"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row["s"].as_str().map(str::to_owned))
                .collect()
        };
        let before = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(marks(&before).len(), 1, "{before}");
        let packed = path.with_file_name("rollout-2026-09-01T00-00-00-session-aaa.jsonl.zst");
        let body = zstd::bulk::compress(codex_log("session-zzz", 100).as_bytes(), 1).unwrap();
        fs::write(&packed, body).unwrap();
        age(&packed, old);
        fs::remove_file(&path).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let after = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let plain_after = plain(home.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(after["rows"], plain_after["rows"], "{after}");
        assert_eq!(marks(&after), marks(&plain_after), "{after}");
        assert_ne!(marks(&after), marks(&before), "the moved log kept its old session");
    });
}

#[test]
fn a_header_read_within_the_settle_margin_is_read_again() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let min_date = now_ms() - 31 * DAY_MS;
        let path = home
            .path()
            .join(".codex/sessions/2026/11/03/rollout-2026-11-03T03-38-31-u.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, codex_log("s-u", 100)).unwrap();
        age(&path, now_ms() - 40 * DAY_MS);
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let second = count_peeks(std::slice::from_ref(&path));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(
            second.load(Ordering::SeqCst),
            1,
            "a header read within the 50 ms settle margin was kept"
        );
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let third = count_peeks(std::slice::from_ref(&path));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(third.load(Ordering::SeqCst), 0, "a settled header was not kept");
    });
}

#[test]
fn entries_of_deleted_logs_leave_the_book() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let min_date = now_ms() - 31 * DAY_MS;
        let old = now_ms() - 40 * DAY_MS;
        let dir = home.path().join(".codex/sessions/2026/09/01");
        fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for index in 0..120 {
            let path = dir.join(format!("rollout-2026-09-01T00-00-00-session-{index:03}.jsonl.zst"));
            let body = zstd::bulk::compress(codex_log(&format!("session-{index:03}"), 100).as_bytes(), 1).unwrap();
            fs::write(&path, body).unwrap();
            age(&path, old);
            paths.push(path);
        }
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let full = book_bytes(ccs.path());
        for path in paths.iter().take(110) {
            fs::remove_file(path).unwrap();
        }
        let kept = paths.last().unwrap().clone();
        let body = zstd::bulk::compress(codex_log("session-new", 100).as_bytes(), 1).unwrap();
        fs::write(dir.join("rollout-2026-09-01T00-00-00-session-new.jsonl.zst"), body).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let opened = count_peeks(std::slice::from_ref(&kept));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let shrunk = book_bytes(ccs.path());
        assert_eq!(opened.load(Ordering::SeqCst), 0, "a live log was read again");
        assert!(
            shrunk * 2 < full,
            "the book kept the entries of deleted logs: {full} -> {shrunk} bytes"
        );
    });
}

#[test]
fn a_capped_book_keeps_the_newest_logs_and_says_so() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let min_date = now_ms() - 31 * DAY_MS;
        let old = now_ms() - 40 * DAY_MS;
        let dir = home.path().join(".codex/sessions/2026/09/01");
        fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for index in 0..8 {
            let path = dir.join(format!(
                "rollout-2026-09-01T00-00-00-{name}.jsonl",
                name = (b'a' + index) as char
            ));
            fs::write(&path, codex_log(&format!("session-{}", (b'a' + index) as char), 100)).unwrap();
            age(&path, old);
            paths.push(path);
            std::thread::sleep(Duration::from_millis(3));
        }
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let full = book_bytes(ccs.path());
        let newest = dir.join("rollout-2026-09-01T00-00-00-z.jsonl");
        fs::write(&newest, codex_log("session-z", 100)).unwrap();
        age(&newest, old);
        std::thread::sleep(Duration::from_millis(3));
        let cap = full - 150;
        aac_usage::book_seam::book_cap(cap);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let capped = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let written = book_bytes(ccs.path());
        aac_usage::book_seam::book_cap(0);
        assert_eq!(
            capped["kinds"]["codex"]["bookTrimmed"].as_bool(),
            Some(true),
            "the capped book did not say so above {full} bytes: {capped}"
        );
        assert!(written <= cap, "the capped book wrote {written} bytes over {cap}");
        let oldest = paths.first().unwrap().clone();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let newest_peeks = count_peeks(std::slice::from_ref(&newest));
        let oldest_peeks = count_peeks(std::slice::from_ref(&oldest));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(
            newest_peeks.load(Ordering::SeqCst),
            0,
            "the newest log was dropped from a full book"
        );
        assert_eq!(
            oldest_peeks.load(Ordering::SeqCst),
            1,
            "the oldest log was kept in a full book"
        );
    });
}

#[test]
fn a_damaged_or_foreign_book_is_set_aside_and_read_afresh() {
    aac_usage::with_fixture_clock(|| {
        let old = now_ms() - 40 * DAY_MS;
        let min_date = 0;
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = ["s-a", "s-b"]
            .iter()
            .enumerate()
            .map(|(index, session)| packed_log(home.path(), index + 1, session, old))
            .collect();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        let expected = row_files(&plain(home.path(), &["codex"], min_date, &json!({}), false));
        assert_eq!(expected.len(), paths.len());
        let saved = fs::read(book_file(ccs.path())).unwrap();
        fs::write(book_file(ccs.path()), b"damaged, not a book").unwrap();
        let repaired = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(row_files(&repaired), expected, "{repaired}");
        assert!(
            index_dir(ccs.path()).join("book-v2.bin.stale").exists()
                || index_dir(ccs.path()).join("index.json.stale").exists(),
            "the damaged book was not set aside"
        );
        fs::write(book_file(ccs.path()), &saved).unwrap();
        let _ = fs::remove_file(index_dir(ccs.path()).join("book-v2.bin.stale"));
        let mut nudged = saved.clone();
        let at = book_folders_at(&nudged) + 16;
        nudged[at] ^= 1;
        fs::write(book_file(ccs.path()), &nudged).unwrap();
        let nudge_pass = persistent(home.path(), ccs.path(), &["codex"], min_date, &json!({}), false);
        assert_eq!(row_files(&nudge_pass), expected, "{nudge_pass}");
        assert!(
            set_aside(ccs.path()),
            "a book with one changed byte inside its body was read as sound"
        );
        let other_home = tempfile::tempdir().unwrap();
        let other_ccs = tempfile::tempdir().unwrap();
        fs::create_dir_all(index_dir(other_ccs.path())).unwrap();
        fs::write(book_file(ccs.path()), &saved).unwrap();
        fs::write(index_dir(other_ccs.path()).join("book-v2.bin"), &saved).unwrap();
        packed_log(other_home.path(), 3, "s-c", old);
        let foreign = persistent(
            other_home.path(),
            other_ccs.path(),
            &["codex"],
            min_date,
            &json!({}),
            false,
        );
        assert_eq!(
            row_files(&foreign).len(),
            1,
            "a book of another home answered: {foreign}"
        );
    });
}

#[test]
fn a_folder_that_lost_its_last_log_stops_being_a_session_root() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let at = now_ms() - 3_600_000;
        let file = write_omp_file(home.path(), "lab/work", "2026-11-20T10-00-00_a.jsonl", at, 100, at);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert_eq!(row_files(&first), vec![file_key("omp", &file)], "{first}");
        fs::remove_file(&file).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let expected = row_files(&plain(home.path(), &["omp"], 0, &json!({}), false));
        assert_eq!(row_files(&second), expected, "a folder kept a root it no longer holds");
        assert!(expected.is_empty(), "{expected:?}");
    });
}

#[test]
fn a_stopped_search_goes_on_and_finishes() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let at = now_ms() - 3_600_000;
        let mut files = Vec::new();
        for index in 0..12 {
            files.push(write_omp_file(
                home.path(),
                &format!("lab-{index:02}/work"),
                "2026-11-20T10-00-00_a.jsonl",
                at,
                100 + index,
                at,
            ));
        }
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let stop_at = |index: usize| {
            let hook = home.path().join(format!("PM-Experiments/lab-{index:02}/work"));
            aac_usage::read::omp::seam::after_next_folder(&hook, move |_| {
                aac_usage::advance_fixture_clock(Duration::from_secs(1));
            });
        };
        let mut counts = Vec::new();
        for index in [1usize, 4, 7, 10] {
            stop_at(index);
            let answer = persistent_within(home.path(), ccs.path(), &["omp"], 0, 1_000);
            let limit = &answer["kinds"]["omp"]["searchLimit"];
            assert!(limit.is_object(), "pass over lab-{index:02} was not stopped: {answer}");
            counts.push(limit["found"].as_u64().unwrap_or(0));
        }
        let mut sorted = counts.clone();
        sorted.sort_unstable();
        assert_eq!(
            counts, sorted,
            "a stopped pass did not get further than the one before: {counts:?}"
        );
        let last = persistent_within(home.path(), ccs.path(), &["omp"], 0, 60_000);
        assert!(
            last["kinds"]["omp"]["searchLimit"].is_null(),
            "the search never finished: {last}"
        );
        let rows = row_files(&last);
        assert_eq!(rows.len(), files.len(), "{rows:?}");
        for file in &files {
            assert!(rows.contains(&file_key("omp", file)), "{file:?} missing");
        }
    });
}

#[test]
fn a_folder_that_became_a_sandbox_is_not_searched() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let at = now_ms() - 3_600_000;
        write_omp_file(home.path(), "aaa/run/inner", "2026-11-20T10-00-00_i.jsonl", at, 100, at);
        write_omp_file(
            home.path(),
            "zzz/c1/c2/c3/c4/c5",
            "2026-11-20T10-00-00_z.jsonl",
            at,
            100,
            at,
        );
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let hook = home.path().join("PM-Experiments/zzz/c1/c2/c3");
        aac_usage::read::omp::seam::after_next_folder(&hook, move |_| {
            aac_usage::advance_fixture_clock(Duration::from_secs(1));
        });
        let first = persistent_within(home.path(), ccs.path(), &["omp"], 0, 1_000);
        assert!(first["kinds"]["omp"]["searchLimit"].is_object(), "{first}");
        fs::write(home.path().join("PM-Experiments/aaa/run/.aac-synthetic"), "").unwrap();
        let extra = write_omp_file(
            home.path(),
            "aaa/run/inner",
            "2026-11-20T10-00-00_j.jsonl",
            at,
            9999,
            at,
        );
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let cached = row_files(&second).contains(&file_key("omp", &extra));
        let fresh = row_files(&plain(home.path(), &["omp"], 0, &json!({}), false)).contains(&file_key("omp", &extra));
        assert_eq!(cached, fresh, "a child of a new sandbox was counted");
        assert!(!cached, "the sandbox was searched: {second}");
    });
}

#[test]
fn omp_lists_an_unchanged_folder_only_once() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let mut deep = String::from("t0");
        for level in 1..12 {
            deep.push_str(&format!("/t{level}"));
        }
        fs::create_dir_all(home.path().join("PM-Experiments").join(&deep)).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        fsx::reset_listings();
        persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let first = fsx::listings();
        fsx::reset_listings();
        persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let second = fsx::listings();
        assert!(first >= 13, "the first pass listed {first} folders");
        assert!(second <= 2, "the second pass listed {second} folders again");
    });
}

#[cfg(unix)]
#[test]
fn an_unreadable_folder_is_retried_on_the_next_pass() {
    use std::os::unix::fs::PermissionsExt;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let at = now_ms() - 3_600_000;
        let file = write_omp_file(home.path(), "locked/work", "2026-11-20T10-00-00_a.jsonl", at, 100, at);
        let folder = home.path().join("PM-Experiments/locked");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let blocked = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let recovered = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert!(!row_files(&blocked).contains(&file_key("omp", &file)), "{blocked}");
        assert!(row_files(&recovered).contains(&file_key("omp", &file)), "{recovered}");
    });
}

#[test]
fn cached_answers_match_plain_answers() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let at = now_ms() - 3_600_000;
        let min_date = now_ms() - 31 * DAY_MS;
        let old = now_ms() - 40 * DAY_MS;
        packed_log(home.path(), 1, "s-1", old);
        let log = home
            .path()
            .join(".codex/sessions/2026/12/01/rollout-2026-12-01T00-00-00-s-2.jsonl");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, codex_log_at("s-2", 500, now_ms() - 3_600_000)).unwrap();
        write_omp_file(home.path(), "lab/work", "2026-12-01T10-00-00_a.jsonl", at, 700, at);
        write_omp_file(
            home.path(),
            "sandboxed/work",
            "2026-12-01T10-00-00_b.jsonl",
            at,
            800,
            at,
        );
        fs::write(home.path().join("PM-Experiments/sandboxed/.aac-synthetic"), "").unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let cached = persistent(home.path(), ccs.path(), &["codex", "omp"], min_date, &json!({}), true);
        let fresh = plain(home.path(), &["codex", "omp"], min_date, &json!({}), true);
        assert_eq!(cached["rows"], fresh["rows"], "rows differ");
        assert_eq!(cached["srows"], fresh["srows"], "session rows differ");
        assert_eq!(cached["messages"], fresh["messages"], "messages differ");
        assert!(
            !row_files(&cached).contains(&file_key(
                "omp",
                &home
                    .path()
                    .join("PM-Experiments/sandboxed/work/2026-12-01T10-00-00_b.jsonl")
            )),
            "a sandbox was searched: {cached}"
        );
    });
}

#[cfg(unix)]
#[test]
fn a_folder_replaced_by_a_link_is_never_followed() {
    use std::os::unix::fs::symlink;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let at = now_ms() - 3_600_000;
        write_omp_file(home.path(), "lab/work", "2026-11-20T10-00-00_a.jsonl", at, 100, at);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        let lab = home.path().join("PM-Experiments/lab");
        fs::rename(&lab, outside.path().join("moved")).unwrap();
        let hidden = outside.path().join("moved/work/2026-11-20T10-00-00_z.jsonl");
        fs::write(&hidden, omp_event(at, 9999)).unwrap();
        symlink(outside.path().join("moved"), &lab).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let answer = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
        assert!(
            !row_files(&answer).contains(&file_key("omp", &hidden)),
            "a replaced folder was followed: {answer}"
        );
    });
}

fn book_folders(ccs: &Path) -> u32 {
    let bytes = fs::read(index_dir(ccs).join("book-v2.bin")).unwrap();
    let magic = b"aac-usage-book-v2\n";
    assert!(bytes.starts_with(magic), "no book");
    let at = magic.len();
    let name = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let at = at + 4 + name + 12;
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn book_logs(ccs: &Path) -> u32 {
    let bytes = fs::read(index_dir(ccs).join("book-v2.bin")).unwrap();
    let magic = b"aac-usage-book-v2\n";
    assert!(bytes.starts_with(magic), "no book");
    let mut at = magic.len();
    let name = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    at += 4 + name + 12;
    let folders = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    at += 4;
    for _ in 0..folders {
        at += 16 + 8 + 4 + 1 + 1;
        let named = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        at += 4 + named;
    }
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn book_folders_at(bytes: &[u8]) -> usize {
    const MAGIC: usize = "aac-usage-book-v2\n".len();
    let named = u32::from_le_bytes(bytes[MAGIC..MAGIC + 4].try_into().unwrap()) as usize;
    MAGIC + 4 + named + 16
}

fn unreadable_note(answer: &Value) -> u64 {
    answer["kinds"]["codex"]["unreadableFolders"].as_u64().unwrap_or(0)
}

fn book_stamp(ccs: &Path) -> (u64, u64, i128) {
    fsx::folder_change_stamp(&book_file(ccs), fsx::Links::Follow)
        .expect("the book answers")
        .expect("the book has settled")
}

fn set_aside(ccs: &Path) -> bool {
    index_dir(ccs).join("book-v2.bin.stale").exists()
}

#[test]
fn a_cut_pass_keeps_the_logs_it_did_not_reach() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let old = now_ms() - 2 * DAY_MS;
        let mut first = None;
        for day in 1..=20 {
            for slot in 0..10 {
                let path = packed_log(home.path(), day, &format!("019a-cut-{day:02}-{slot:02}"), old);
                first.get_or_insert(path);
            }
        }
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        let kept = book_logs(ccs.path());
        assert_eq!(kept, 200, "the first pass did not save the logs it read");
        let hook = first.expect("a packed log");
        let grown = zstd::bulk::compress(codex_log("019a-cut-01-00", 200).as_bytes(), 1).unwrap();
        fs::write(&hook, grown).unwrap();
        age(&hook, old);
        aac_usage::read::codex::seam::after_next_peek(&hook, || {
            aac_usage::advance_fixture_clock(Duration::from_secs(3_600));
        });
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let cut = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        let after = book_logs(ccs.path());
        println!(
            "RULE cut pass: truncated={} logs in the book {kept} then {after}",
            cut["truncated"]
        );
        assert_eq!(cut["truncated"].as_bool(), Some(true), "the pass was not cut: {cut}");
        assert_eq!(after, 200, "the cut pass dropped logs it never read");
    });
}

#[test]
fn the_omp_tree_leaves_the_book_when_the_experiments_folder_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    for n in 0..6 {
        write_omp_file(
            home.path(),
            &format!("run-{n}/codex"),
            "2026-11-20T10-00-00_a.jsonl",
            1_793_000_000_000,
            100,
            now_ms() - 2 * DAY_MS,
        );
    }
    let first = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
    assert!(!first["rows"].as_array().unwrap().is_empty());
    let full = book_folders(ccs.path());
    fs::remove_dir_all(home.path().join("PM-Experiments")).unwrap();
    let second = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
    let after = book_folders(ccs.path());
    println!(
        "RULE omp tree: state={} rows={} folders {full} then {after}",
        second["kinds"]["omp"]["state"],
        second["rows"].as_array().unwrap().len()
    );
    assert!(second["rows"].as_array().unwrap().is_empty(), "{second}");
    assert!(after < full, "the omp tree stayed in the book: {full} then {after}");
    assert!(!set_aside(ccs.path()));
}

#[test]
fn folders_not_searched_are_reported_on_the_answer() {
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    let mut deep = String::from("run");
    for n in 0..12 {
        deep.push_str(&format!("/level-{n:02}"));
    }
    let dir = home.path().join("PM-Experiments").join(&deep);
    fs::create_dir_all(dir.join("inner")).unwrap();
    write_omp_file(
        home.path(),
        &format!("{deep}/codex"),
        "2026-11-20T10-00-00_a.jsonl",
        1_793_000_000_000,
        100,
        now_ms() - 2 * DAY_MS,
    );
    let answer = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
    println!(
        "RULE deep tree: truncated={} discoveryTruncated={}",
        answer["truncated"], answer["discoveryTruncated"]
    );
    assert_eq!(
        answer["discoveryTruncated"].as_bool(),
        Some(true),
        "folders left unsearched went unmentioned"
    );
}

fn checkout_above_a_kind_folder(depth_below_repo: usize) {
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    let repo = home.path().join("PM-Experiments/run/example-repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let mut at = repo.clone();
    for n in 0..depth_below_repo {
        at = at.join(format!("level-{n}"));
    }
    let kind = at.join("codex");
    fs::create_dir_all(&kind).unwrap();
    let log = kind.join("rollout-a.jsonl");
    fs::write(&log, codex_log("019a-repo", 100)).unwrap();
    age(&log, now_ms() - 2 * DAY_MS);
    let answer = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
    println!(
        "RULE checkout above: rows={} files={}",
        answer["rows"].as_array().unwrap().len(),
        row_files(&answer).join(",")
    );
    assert!(
        row_files(&answer).is_empty(),
        "usage under a checkout supplied rows: {:?}",
        row_files(&answer)
    );
}

#[test]
fn a_checkout_above_a_kind_folder_keeps_its_usage_out_of_the_result() {
    checkout_above_a_kind_folder(0);
}

#[test]
fn a_book_of_another_home_is_set_aside_and_the_home_is_listed_afresh() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    let log = first.path().join(".codex/sessions/2026/09/01/rollout-a.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(&log, codex_log("019a-first", 100)).unwrap();
    age(&log, now_ms() - 2 * DAY_MS);
    persistent(first.path(), ccs.path(), &["codex"], 0, &json!({}), false);
    let other = second.path().join(".codex/sessions/2026/09/01/rollout-b.jsonl");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, codex_log("019a-second", 200)).unwrap();
    age(&other, now_ms() - 2 * DAY_MS);
    let answer = persistent(second.path(), ccs.path(), &["codex"], 0, &json!({}), false);
    println!(
        "RULE other home: rows={} set aside={}",
        answer["rows"].as_array().unwrap().len(),
        set_aside(ccs.path())
    );
    assert!(!answer["rows"].as_array().unwrap().is_empty());
    assert!(
        set_aside(ccs.path()),
        "the book of another home was read as this home's"
    );
}

#[test]
fn a_damaged_book_is_set_aside_and_the_home_is_listed_afresh() {
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    let log = home.path().join(".codex/sessions/2026/09/01/rollout-a.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(&log, codex_log("019a-a", 100)).unwrap();
    age(&log, now_ms() - 2 * DAY_MS);
    persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
    let path = index_dir(ccs.path()).join("book-v2.bin");
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 24;
    bytes[last] ^= 0x40;
    fs::write(&path, &bytes).unwrap();
    let answer = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
    println!(
        "RULE damaged book: rows={} set aside={}",
        answer["rows"].as_array().unwrap().len(),
        set_aside(ccs.path())
    );
    assert_eq!(answer["rows"].as_array().unwrap().len(), 1);
    assert!(set_aside(ccs.path()), "a damaged book was used as if it were whole");
}

#[test]
fn a_capped_book_drops_the_omp_tree_and_stays_inside_its_cap() {
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    for n in 0..40 {
        write_omp_file(
            home.path(),
            &format!("run-{n:02}/codex"),
            "2026-11-20T10-00-00_a.jsonl",
            1_793_000_000_000,
            100,
            now_ms() - 2 * DAY_MS,
        );
    }
    let full = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
    assert!(!full["rows"].as_array().unwrap().is_empty());
    let cap = book_bytes(ccs.path()) / 2;
    assert!(cap > 64, "the fixture book is small: {cap}");
    aac_usage::book_seam::book_cap(cap);
    let capped = persistent(home.path(), ccs.path(), &["omp"], 0, &json!({}), false);
    aac_usage::book_seam::book_cap(0);
    let saved = fs::metadata(index_dir(ccs.path()).join("book-v2.bin"))
        .map(|meta| meta.len())
        .unwrap_or(0);
    println!(
        "RULE cap: bookTrimmed={} saved={saved} cap={cap}",
        capped["kinds"]["omp"]["bookTrimmed"]
    );
    assert_eq!(
        capped["kinds"]["omp"]["bookTrimmed"].as_bool(),
        Some(true),
        "the capped book did not say so"
    );
    assert!(
        saved > 0 && saved <= cap,
        "the capped book did not fit: {saved} of {cap}"
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_folder_leaves_the_book_alone_once_it_is_written() {
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(unsafe { libc::geteuid() }, 0);
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let locked = home.path().join(".codex/sessions/2026/09/01");
        fs::create_dir_all(&locked).unwrap();
        let open = home.path().join(".codex/sessions/2026/09/02");
        fs::create_dir_all(&open).unwrap();
        let keep = open.join("rollout-2026-09-02T00-00-00-019a-open.jsonl");
        fs::write(&keep, codex_log("019a-open", 100)).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let first = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        assert!(
            unreadable_note(&first) >= 1,
            "the first pass did not say the folder failed: {first}"
        );
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let settled = book_stamp(ccs.path());
        println!(
            "DIAG permission before third: bytes={} stamp={settled:?}",
            book_bytes(ccs.path())
        );
        let third = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let quiet = book_stamp(ccs.path());
        assert!(
            unreadable_note(&third) >= 1,
            "the note left when nothing was written: {third}"
        );
        assert_eq!(quiet, settled, "a pass that learned nothing wrote the book");
        assert_eq!(row_files(&third).len(), 1, "the readable log left the answer: {third}");
        fs::write(
            open.join("rollout-2026-09-03T00-00-00-019a-later.jsonl"),
            codex_log("019a-later", 100),
        )
        .unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let grown = book_stamp(ccs.path());
        println!(
            "DIAG permission after the new log: bytes={} stamp={grown:?}",
            book_bytes(ccs.path())
        );
        assert_ne!(grown, quiet, "a new log in another folder wrote nothing");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let repaired = book_stamp(ccs.path());
        println!(
            "DIAG permission after the repair: bytes={} stamp={repaired:?}",
            book_bytes(ccs.path())
        );
        assert_ne!(repaired, grown, "a folder that became readable wrote nothing");
    });
}

#[test]
fn a_folder_with_an_entry_that_does_not_answer_leaves_the_book_alone() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let quiet = home.path().join(".codex/sessions/2026/09/01");
        fs::create_dir_all(&quiet).unwrap();
        let silent = quiet.join("rollout-2026-09-01T00-00-00-019a-silent.jsonl");
        fs::write(&silent, codex_log("019a-silent", 100)).unwrap();
        fsx::avoid(&silent);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let second = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let settled = book_stamp(ccs.path());
        println!(
            "DIAG permission before third: bytes={} stamp={settled:?}",
            book_bytes(ccs.path())
        );
        let third = persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let quiet_again = book_stamp(ccs.path());
        println!(
            "DIAG avoided: settled={settled:?} third={quiet_again:?} bytes={} answer={}",
            book_bytes(ccs.path()),
            unreadable_note(&third)
        );
        assert!(unreadable_note(&second) >= 1, "{second}");
        assert!(
            unreadable_note(&third) >= 1,
            "the note left when nothing was written: {third}"
        );
        assert_eq!(quiet_again, settled, "a pass that learned nothing wrote the book");
        let other = home.path().join(".codex/sessions/2026/09/02");
        fs::create_dir_all(&other).unwrap();
        fs::write(
            other.join("rollout-2026-09-02T00-00-00-019a-other.jsonl"),
            codex_log("019a-other", 100),
        )
        .unwrap();
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        persistent(home.path(), ccs.path(), &["codex"], 0, &json!({}), false);
        aac_usage::advance_fixture_clock(Duration::from_secs(5));
        let grown = book_stamp(ccs.path());
        fsx::reset_avoided();
        assert_ne!(grown, quiet_again, "a new log in another folder wrote nothing");
    });
}
