use aac_usage::discover::Env;
use aac_usage::protocol;
use aac_usage::{fsx, util};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn scan(home: &Path, ccs: Option<&Path>, kind: &str) -> Value {
    let request = protocol::parse_request(
        json!({"kinds": [kind], "minDateMs": 0, "fingerprints": {}, "messages": false, "cwd": false, "deadlineMs": 60_000})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    match ccs {
        Some(ccs) => {
            let env = Env::from([("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned())]);
            protocol::scan_persistent(&request, home, &env)
        }
        None => protocol::scan(&request, home, &Env::new()),
    }
}

fn rows(answer: &Value) -> usize {
    answer["rows"].as_array().unwrap().len()
}

fn say(label: &str, kind: &str, answer: &Value) {
    let k = &answer["kinds"][kind];
    println!(
        "REV {label}: rows={} state={} partial={} unreadable={} optionalLimited={}",
        rows(answer),
        k["state"],
        k["partial"],
        k["unreadable"],
        k["optionalSearchLimited"]
    );
}

fn settle() {
    aac_usage::advance_fixture_clock(Duration::from_secs(5));
}

fn codex_text(session: &str) -> String {
    let stamp = util::iso_from_ms(now_ms() - 3_600_000);
    [
        json!({"timestamp": stamp, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/p"}}),
        json!({"timestamp": stamp, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": stamp, "type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": 100, "output_tokens": 10},
            "last_token_usage": {"input_tokens": 100, "output_tokens": 10}}}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

fn codex_log(folder: &Path, session: &str) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let path = folder.join(format!("rollout-2026-12-24T00-00-00-{session}.jsonl"));
    fs::write(&path, codex_text(session)).unwrap();
    path
}

fn omp_text(input: u64) -> String {
    json!({"type": "message", "id": "m1", "timestamp": now_ms() - 3_600_000,
        "message": {"role": "assistant", "model": "fixture-model", "provider": "fixture-provider",
        "usage": {"input": input, "output": 10, "cacheRead": 0, "cacheWrite": 0}}})
    .to_string()
        + "\n"
}

fn omp_log(folder: &Path) {
    fs::create_dir_all(folder).unwrap();
    fs::write(folder.join("2026-12-24T00-00-00_a.jsonl"), omp_text(100)).unwrap();
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .unwrap();
    assert!(status.success());
}

fn unlink_dir(path: &Path) {
    if fs::remove_file(path).is_err() {
        fs::remove_dir(path).unwrap();
    }
}

fn set_aside(ccs: &Path) -> bool {
    ccs.join("analytics-scan-index-v1/book-v2.bin.stale").exists()
}

#[test]
fn a_log_written_into_a_probed_folder_is_found_on_the_next_pass() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let codex = home.path().join("lab/codex");
        fs::create_dir_all(codex.join("sessions")).unwrap();
        fs::write(codex.join("config.toml"), "x").unwrap();
        settle();
        say("h1 pass1", "codex", &scan(home.path(), Some(ccs.path()), "codex"));
        codex_log(&codex.join("sessions"), "late");
        settle();
        let second = scan(home.path(), Some(ccs.path()), "codex");
        say("h1 pass2", "codex", &second);
        settle();
        let third = scan(home.path(), Some(ccs.path()), "codex");
        say("h1 pass3", "codex", &third);
        say("h1 plain", "codex", &scan(home.path(), None, "codex"));
        assert_eq!(rows(&third), 1, "the log in a probed codex folder is never found");
    });
}

#[test]
fn a_log_that_arrives_with_its_sessions_folder_is_found() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let codex = home.path().join("lab/codex");
        fs::create_dir_all(&codex).unwrap();
        fs::write(codex.join("config.toml"), "x").unwrap();
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        codex_log(&codex.join("sessions"), "late");
        settle();
        let second = scan(home.path(), Some(ccs.path()), "codex");
        say("h1n pass2", "codex", &second);
        assert_eq!(rows(&second), 1);
    });
}

#[cfg(unix)]
#[test]
fn a_repair_of_an_unreadable_sessions_folder_is_noticed() {
    use std::os::unix::fs::PermissionsExt;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let sessions = home.path().join("lab/codex/sessions");
        codex_log(&sessions, "locked");
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o000)).unwrap();
        settle();
        say("h1b locked", "codex", &scan(home.path(), Some(ccs.path()), "codex"));
        fs::set_permissions(&sessions, fs::Permissions::from_mode(0o755)).unwrap();
        settle();
        let second = scan(home.path(), Some(ccs.path()), "codex");
        say("h1b repaired", "codex", &second);
        assert_eq!(rows(&second), 1, "the repaired folder is still not read");
    });
}

fn linked_experiments(linked: bool) {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let base = home.path().join("PM-Experiments");
        if linked {
            let real = home.path().join("store").join("exp");
            fs::create_dir_all(&real).unwrap();
            link_dir(&real, &base);
        }
        omp_log(&base.join("run"));
        settle();
        let first = scan(home.path(), Some(ccs.path()), "omp");
        say(&format!("h2 linked={linked} pass1"), "omp", &first);
        settle();
        let second = scan(home.path(), Some(ccs.path()), "omp");
        say(&format!("h2 linked={linked} pass2"), "omp", &second);
        say(
            &format!("h2 linked={linked} plain"),
            "omp",
            &scan(home.path(), None, "omp"),
        );
        println!(
            "REV h2 linked={linked} book set aside as damaged: {}",
            set_aside(ccs.path())
        );
        assert_eq!(rows(&first), 1, "logs under PM-Experiments are not found");
        assert_eq!(rows(&second), 1);
        assert!(!set_aside(ccs.path()), "the scanner cannot read the book it wrote");
    });
}

#[test]
fn an_experiments_folder_that_is_a_link_is_searched() {
    linked_experiments(true);
}

#[test]
fn an_experiments_folder_that_is_plain_is_searched() {
    linked_experiments(false);
}

#[test]
fn a_linked_experiments_folder_keeps_the_book_readable() {
    for (linked, kinds) in [
        (false, ["omp", "codex"]),
        (true, ["omp", "codex"]),
        (false, ["codex", "omp"]),
        (true, ["codex", "omp"]),
    ] {
        aac_usage::with_fixture_clock(|| {
            let home = tempfile::tempdir().unwrap();
            let ccs = tempfile::tempdir().unwrap();
            let log = codex_log(&home.path().join(".codex/sessions/2026/09/01"), "kept");
            let old = UNIX_EPOCH + Duration::from_millis((now_ms() - 40 * 86_400_000) as u64);
            fs::OpenOptions::new()
                .write(true)
                .open(&log)
                .unwrap()
                .set_modified(old)
                .unwrap();
            if linked {
                let real = home.path().join("store").join("exp");
                fs::create_dir_all(&real).unwrap();
                link_dir(&real, &home.path().join("PM-Experiments"));
            } else {
                fs::create_dir_all(home.path().join("PM-Experiments")).unwrap();
            }
            settle();
            let request = protocol::parse_request(
                json!({"kinds": kinds, "minDateMs": now_ms() - 31 * 86_400_000, "fingerprints": {}, "messages": false, "cwd": false, "deadlineMs": 60_000})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
            let env = Env::from([("CCS_HOME".to_string(), ccs.path().to_string_lossy().into_owned())]);
            let mut opened = Vec::new();
            for _ in 0..3 {
                let count = Arc::new(AtomicUsize::new(0));
                let seen = count.clone();
                aac_usage::read::codex::seam::after_next_peek(&log, move || {
                    seen.fetch_add(1, Ordering::SeqCst);
                });
                let answer = protocol::scan_persistent(&request, home.path(), &env);
                let dir = ccs.path().join("analytics-scan-index-v1");
                opened.push((
                    count.load(Ordering::SeqCst),
                    answer["kinds"]["codex"]["state"].clone(),
                    dir.join("book-v2.bin.stale").exists(),
                ));
                let _ = fs::remove_file(dir.join("book-v2.bin.stale"));
                settle();
            }
            println!(
                "REV h2b linked={linked} kinds={kinds:?} per pass (header opens, codex state, book set aside) {opened:?}"
            );
        });
    }
}

#[test]
fn a_home_that_is_a_link_is_searched_with_the_book() {
    aac_usage::with_fixture_clock(|| {
        let root = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let ccs_plain = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        codex_log(&real.join("lab/codex/sessions"), "home");
        let link = root.path().join("home");
        link_dir(&real, &link);
        settle();
        let direct = scan(&real, Some(ccs_plain.path()), "codex");
        say("h3 neighbour real path", "codex", &direct);
        say("h3 linked plain", "codex", &scan(&link, None, "codex"));
        let through = scan(&link, Some(ccs.path()), "codex");
        say("h3 linked with book", "codex", &through);
        assert_eq!(rows(&direct), 1);
        assert_eq!(rows(&through), 1, "nothing is found when the home is a link");
    });
}

fn failed_entry(skip: bool) {
    let _process = aac_usage::exclusive();
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let mount = home.path().join("lab/mnt");
        codex_log(&mount.join("codex/sessions"), "mounted");
        settle();
        if skip {
            fsx::avoid(&mount);
        }
        say(
            &format!("m1 skip={skip} pass1"),
            "codex",
            &scan(home.path(), Some(ccs.path()), "codex"),
        );
        fsx::reset_avoided();
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        settle();
        let third = scan(home.path(), Some(ccs.path()), "codex");
        say(&format!("m1 skip={skip} pass3, share answers again"), "codex", &third);
        assert_eq!(
            rows(&third),
            1,
            "the folder that did not answer once is never searched again"
        );
    });
}

#[test]
fn a_folder_that_did_not_answer_once_is_searched_again() {
    failed_entry(true);
}

#[test]
fn a_folder_that_always_answered_is_not_listed_again() {
    failed_entry(false);
}

#[test]
fn folders_of_deleted_logs_leave_the_book() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions");
        codex_log(&sessions.join("keep"), "keep");
        for n in 0..200 {
            codex_log(&sessions.join(format!("gone-{n:04}")), &format!("s{n:04}"));
        }
        settle();
        let size = |ccs: &Path| {
            fs::metadata(ccs.join("analytics-scan-index-v1/book-v2.bin"))
                .unwrap()
                .len()
        };
        scan(home.path(), Some(ccs.path()), "codex");
        let full = size(ccs.path());
        for n in 0..200 {
            fs::remove_dir_all(sessions.join(format!("gone-{n:04}"))).unwrap();
        }
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        let after = size(ccs.path());
        let fresh_ccs = tempfile::tempdir().unwrap();
        scan(home.path(), Some(fresh_ccs.path()), "codex");
        let fresh = size(fresh_ccs.path());
        println!("REV l1 book bytes: 201 logs {full}, after 200 folders were deleted {after}, fresh book {fresh}");
        assert!(after < fresh + 400, "folders of deleted logs stay in the book");
    });
}

#[test]
fn the_folder_change_time_moves_for_create_rename_delete_and_a_new_subfolder() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("d");
    fs::create_dir(&dir).unwrap();
    let read = || aac_usage::fsx::raw_folder_change_ns(&dir).unwrap();
    let mut last = read();
    let mut step = |label: &str, action: &dyn Fn()| {
        std::thread::sleep(Duration::from_millis(80));
        action();
        let next = read();
        println!("REV n1 {label}: moved={}", next != last);
        assert!(next > last, "{label} did not move the change time");
        last = next;
    };
    step("create", &|| fs::write(dir.join("a"), "x").unwrap());
    step("rename", &|| fs::rename(dir.join("a"), dir.join("b")).unwrap());
    step("delete", &|| fs::remove_file(dir.join("b")).unwrap());
    step("subfolder", &|| fs::create_dir(dir.join("s")).unwrap());
}

fn repointed_experiments_folder() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let first = home.path().join("store").join("one");
        let second = home.path().join("store").join("two");
        omp_log(&first.join("run"));
        omp_log(&second.join("run"));
        fs::write(second.join("run").join("2026-12-24T00-00-00_b.jsonl"), omp_text(300)).unwrap();
        link_dir(&first, &home.path().join("PM-Experiments"));
        settle();
        let before = scan(home.path(), Some(ccs.path()), "omp");
        say("h2c first target", "omp", &before);
        unlink_dir(&home.path().join("PM-Experiments"));
        link_dir(&second, &home.path().join("PM-Experiments"));
        settle();
        let after = scan(home.path(), Some(ccs.path()), "omp");
        say("h2c other target", "omp", &after);
        assert!(
            rows(&after) > rows(&before),
            "the stamp of the old target answered for the new one"
        );
        assert!(!set_aside(ccs.path()), "the book was thrown away");
    });
}

#[test]
fn a_repointed_experiments_link_is_read_as_another_folder() {
    repointed_experiments_folder();
}

#[test]
fn a_search_root_that_is_gone_and_comes_back_is_searched_again() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        omp_log(&home.path().join("PM-Experiments/run"));
        settle();
        let first = scan(home.path(), Some(ccs.path()), "omp");
        say("h2d first", "omp", &first);
        fs::remove_dir_all(home.path().join("PM-Experiments")).unwrap();
        settle();
        let gone = scan(home.path(), Some(ccs.path()), "omp");
        say("h2d gone", "omp", &gone);
        assert!(!set_aside(ccs.path()), "the book was thrown away when the root went");
        omp_log(&home.path().join("PM-Experiments/later"));
        settle();
        let back = scan(home.path(), Some(ccs.path()), "omp");
        say("h2d back", "omp", &back);
        assert_eq!(rows(&back), 1, "a root that came back was not searched");
        assert!(
            !set_aside(ccs.path()),
            "the book was thrown away when the root came back"
        );
    });
}
