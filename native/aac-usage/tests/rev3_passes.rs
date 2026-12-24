use aac_usage::discover::Env;
use aac_usage::{fsx, protocol, util};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn settle() {
    aac_usage::advance_fixture_clock(Duration::from_secs(5));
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
        "DIAG {label}: rows={} state={} partial={} unreadable={} optionalLimited={} searchLimit={}",
        rows(answer),
        k["state"],
        k["partial"],
        k["unreadable"],
        k["optionalSearchLimited"],
        k["searchLimit"]
    );
}

fn note(answer: &Value, kind: &str) -> String {
    let k = &answer["kinds"][kind];
    format!(
        "partial={} optionalLimited={}",
        k["partial"], k["optionalSearchLimited"]
    )
}

fn omp_log(folder: &Path, stem: &str) {
    fs::create_dir_all(folder).unwrap();
    let text = json!({"type": "message", "id": stem, "timestamp": now_ms() - 3_600_000,
        "message": {"role": "assistant", "model": "fixture-model", "provider": "fixture-provider",
        "usage": {"input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0}}})
    .to_string()
        + "\n";
    fs::write(folder.join(format!("2026-12-24T00-00-00_{stem}.jsonl")), text).unwrap();
}

fn codex_log(folder: &Path, session: &str) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let stamp = util::iso_from_ms(now_ms() - 3_600_000);
    let text = [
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
        + "\n";
    let path = folder.join(format!("rollout-2026-12-24T00-00-00-{session}.jsonl"));
    fs::write(&path, text).unwrap();
    path
}

fn book(ccs: &Path) -> PathBuf {
    ccs.join("analytics-scan-index-v1/book-v2.bin")
}

fn book_identity(ccs: &Path) -> String {
    let path = book(ccs);
    let Ok(meta) = fs::metadata(&path) else {
        return "no book".to_string();
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("ino={} mtime={}.{}", meta.ino(), meta.mtime(), meta.mtime_nsec())
    }
    #[cfg(not(unix))]
    {
        format!("mtime={:?}", meta.modified().unwrap())
    }
}

fn book_len(ccs: &Path) -> u64 {
    fs::metadata(book(ccs)).map(|m| m.len()).unwrap_or(0)
}

fn deep(levels: usize, direct: bool) -> (usize, usize) {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let mut folder = home.path().join("PM-Experiments");
        for level in 1..levels {
            folder = folder.join(format!("a{level}"));
        }
        let sessions = folder.join("sessions");
        if direct {
            omp_log(&sessions, "a");
        } else {
            omp_log(&sessions.join("-home-u-proj"), "a");
        }
        settle();
        let first = scan(home.path(), Some(ccs.path()), "omp");
        say(
            &format!("deep sessions_depth={levels} direct={direct} pass1"),
            "omp",
            &first,
        );
        settle();
        let second = scan(home.path(), Some(ccs.path()), "omp");
        say(
            &format!("deep sessions_depth={levels} direct={direct} pass2"),
            "omp",
            &second,
        );
        (rows(&first), rows(&second))
    })
}

#[test]
fn deep_neighbour_sessions_folder_at_depth_11() {
    assert_eq!(deep(11, false), (1, 1));
}

#[test]
fn deep_neighbour_log_directly_in_sessions_at_depth_12() {
    assert_eq!(deep(12, true), (1, 1));
}

#[test]
fn deep_project_folder_under_sessions_at_depth_12() {
    assert_eq!(deep(12, false), (1, 1));
}

#[test]
fn deep_project_folder_under_sessions_at_depth_13() {
    assert_eq!(deep(13, false), (1, 1));
}

fn sealed_off(checkout: bool) -> (String, String, usize) {
    let _process = aac_usage::exclusive();
    aac_usage::with_fixture_clock(|| {
        fsx::reset_avoided();
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let repo = home.path().join("repo");
        fs::create_dir_all(repo.join("data")).unwrap();
        if checkout {
            fs::create_dir_all(repo.join(".git")).unwrap();
        }
        codex_log(&home.path().join("lab/codex/sessions"), "seen");
        codex_log(&home.path().join(".codex/sessions/2026/12/24"), "own");
        fsx::avoid(&repo.join("data"));
        settle();
        let mut last = Value::Null;
        for pass in 1..=3 {
            last = scan(home.path(), Some(ccs.path()), "codex");
            say(&format!("sealedoff checkout={checkout} pass{pass}"), "codex", &last);
            settle();
        }
        let plain = scan(home.path(), None, "codex");
        say(&format!("sealedoff checkout={checkout} no-book"), "codex", &plain);
        fsx::reset_avoided();
        (note(&last, "codex"), note(&plain, "codex"), rows(&last))
    })
}

#[test]
fn checkout_neighbour_an_unanswering_folder_outside_a_checkout_is_noted_both_ways() {
    let (with_book, without, _) = sealed_off(false);
    assert_eq!(with_book, without);
}

#[test]
fn checkout_an_unanswering_folder_inside_a_checkout_does_not_limit_the_search() {
    let (with_book, without, _) = sealed_off(true);
    assert_eq!(with_book, without);
}

#[cfg(unix)]
#[test]
fn checkout_a_folder_without_permission_inside_a_checkout_does_not_limit_the_search() {
    use std::os::unix::fs::PermissionsExt;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let data = home.path().join("repo/pgdata");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(home.path().join("repo/.git")).unwrap();
        codex_log(&home.path().join("lab/codex/sessions"), "seen");
        fs::set_permissions(&data, fs::Permissions::from_mode(0o000)).unwrap();
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        settle();
        let with_book = scan(home.path(), Some(ccs.path()), "codex");
        let without = scan(home.path(), None, "codex");
        say("permission with-book", "codex", &with_book);
        say("permission no-book", "codex", &without);
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(note(&with_book, "codex"), note(&without, "codex"));
    });
}

fn large_checkout(files: usize) -> (usize, usize) {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let assets = home.path().join("aaa-repo/assets");
        fs::create_dir_all(&assets).unwrap();
        fs::create_dir_all(home.path().join("aaa-repo/.git")).unwrap();
        for index in 0..files {
            fs::write(assets.join(format!("f{index}")), "").unwrap();
        }
        codex_log(&home.path().join("zz-lab/codex/sessions"), "seen");
        settle();
        let first = scan(home.path(), Some(ccs.path()), "codex");
        say(&format!("cap files={files} pass1"), "codex", &first);
        let without = scan(home.path(), None, "codex");
        say(&format!("cap files={files} no-book"), "codex", &without);
        (rows(&first), rows(&without))
    })
}

#[test]
fn checkout_neighbour_a_small_checkout_leaves_the_first_pass_whole() {
    assert_eq!(large_checkout(100), (1, 1));
}

#[test]
fn checkout_a_large_checkout_does_not_use_up_the_first_pass() {
    assert_eq!(large_checkout(21_000), (1, 1));
}

fn quiet(label: &str, kind: &str, make: &dyn Fn(&Path)) {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        make(home.path());
        settle();
        let mut seen = Vec::new();
        let mut answers = Vec::new();
        for _ in 0..4 {
            let answer = scan(home.path(), Some(ccs.path()), kind);
            answers.push(rows(&answer));
            seen.push(book_identity(ccs.path()));
            settle();
        }
        println!(
            "DIAG quiet {label}: rows={answers:?} book_bytes={} passes={seen:?}",
            book_len(ccs.path())
        );
        assert_eq!(seen[2], seen[3], "the fourth quiet pass wrote the book again");
        assert_eq!(seen[1], seen[2], "the third quiet pass wrote the book again");
    });
}

#[test]
fn quiet_neighbour_plain_experiment_folders_leave_the_book_alone() {
    quiet("plain", "omp", &|home| {
        omp_log(&home.join("PM-Experiments/real"), "a");
        fs::create_dir_all(home.join("PM-Experiments/box/inner")).unwrap();
    });
}

#[test]
fn quiet_a_marked_sandbox_leaves_the_book_alone() {
    quiet("sandbox", "omp", &|home| {
        omp_log(&home.join("PM-Experiments/real"), "a");
        fs::create_dir_all(home.join("PM-Experiments/box/inner")).unwrap();
        fs::write(home.join("PM-Experiments/box/.aac-synthetic"), "").unwrap();
    });
}

#[test]
fn quiet_a_marked_sandbox_without_subfolders_leaves_the_book_alone() {
    quiet("sandbox-bare", "omp", &|home| {
        omp_log(&home.join("PM-Experiments/real"), "a");
        fs::create_dir_all(home.join("PM-Experiments/box")).unwrap();
        fs::write(home.join("PM-Experiments/box/SANDBOX.md"), "").unwrap();
    });
}

#[test]
fn quiet_neighbour_an_empty_rollout_beside_a_good_one_leaves_the_book_alone() {
    quiet("empty-beside", "codex", &|home| {
        let day = home.join(".codex/sessions/2026/12/01");
        codex_log(&day, "good");
        fs::write(day.join("rollout-2026-12-01T00-00-00-empty.jsonl"), "").unwrap();
    });
}

#[test]
fn quiet_an_empty_rollout_alone_in_its_day_folder_leaves_the_book_alone() {
    quiet("empty-alone", "codex", &|home| {
        codex_log(&home.join(".codex/sessions/2026/12/01"), "good");
        let day = home.join(".codex/sessions/2026/12/02");
        fs::create_dir_all(&day).unwrap();
        fs::write(day.join("rollout-2026-12-02T00-00-00-empty.jsonl"), "").unwrap();
    });
}

fn flapping(share_flaps: bool) -> (Vec<u64>, bool) {
    let _process = aac_usage::exclusive();
    aac_usage::with_fixture_clock(|| {
        fsx::reset_avoided();
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let parent = home.path().join("PM-Experiments/p/q");
        let share = parent.join("share");
        for index in 0..40 {
            fs::create_dir_all(share.join(format!("run-{index:03}/work/deeper"))).unwrap();
        }
        omp_log(&share.join("run-000/work"), "a");
        omp_log(&parent.join("other"), "b");
        settle();
        scan(home.path(), Some(ccs.path()), "omp");
        settle();
        let mut sizes = vec![book_len(ccs.path())];
        for turn in 0..4 {
            if share_flaps {
                fsx::avoid(&share);
            }
            fs::write(parent.join(format!("note-{turn}")), "x").unwrap();
            settle();
            let away = scan(home.path(), Some(ccs.path()), "omp");
            fsx::reset_avoided();
            settle();
            let back = scan(home.path(), Some(ccs.path()), "omp");
            say(&format!("flap={share_flaps} turn{turn} away"), "omp", &away);
            say(&format!("flap={share_flaps} turn{turn} back"), "omp", &back);
            sizes.push(book_len(ccs.path()));
        }
        fs::remove_dir_all(&parent).unwrap();
        settle();
        scan(home.path(), Some(ccs.path()), "omp");
        settle();
        scan(home.path(), Some(ccs.path()), "omp");
        let aside = ccs.path().join("analytics-scan-index-v1/book-v2.bin.stale").exists();
        println!("DIAG flap={share_flaps}: book bytes per turn={sizes:?} set_aside_as_damaged={aside}");
        fsx::reset_avoided();
        (sizes, aside)
    })
}

#[test]
fn orphan_neighbour_a_share_that_always_answers_keeps_the_book_steady() {
    let (sizes, aside) = flapping(false);
    assert_eq!(sizes.first(), sizes.last());
    assert!(!aside);
}

#[test]
fn orphan_a_share_that_comes_and_goes_keeps_the_book_steady_and_readable() {
    let (sizes, aside) = flapping(true);
    assert_eq!(sizes.first(), sizes.last(), "the book grew: {sizes:?}");
    assert!(!aside, "the book was set aside as damaged");
}

#[cfg(windows)]
fn odd_name(lone: bool) -> usize {
    use std::os::windows::ffi::OsStringExt;
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let unit = if lone { 0xD800 } else { 0x00E9 };
        let name = std::ffi::OsString::from_wide(&[u16::from(b'r'), unit, u16::from(b'n')]);
        omp_log(&home.path().join("PM-Experiments").join(name), "a");
        settle();
        let first = scan(home.path(), Some(ccs.path()), "omp");
        say(&format!("name lone={lone}"), "omp", &first);
        rows(&first)
    })
}

#[cfg(windows)]
#[test]
fn name_neighbour_an_accented_folder_is_read() {
    assert_eq!(odd_name(false), 1);
}

#[cfg(windows)]
#[test]
fn name_a_folder_with_an_unpaired_surrogate_is_read() {
    assert_eq!(odd_name(true), 1);
}

#[test]
fn rules_a_log_written_deep_inside_a_probed_folder_is_found() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let deep = home.path().join("lab/muse/sessions/a/b");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(home.path().join("lab2/claude/projects/p")).unwrap();
        settle();
        scan(home.path(), Some(ccs.path()), "claude");
        fs::write(
            home.path().join("lab2/claude/projects/p/s.jsonl"),
            format!(
                "{}\n",
                json!({
            "type": "assistant", "timestamp": util::iso_from_ms(now_ms() - 3_600_000), "sessionId": "s",
            "requestId": "r1", "message": {"id": "m1", "role": "assistant", "model": "claude-opus-5-6",
            "usage": {"input_tokens": 10, "output_tokens": 5}}})
            ),
        )
        .unwrap();
        settle();
        let second = scan(home.path(), Some(ccs.path()), "claude");
        say("probe pass2", "claude", &second);
        assert_eq!(rows(&second), 1);
    });
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

fn unlink_dir(link: &Path) {
    if fs::remove_file(link).is_err() {
        fs::remove_dir(link).unwrap();
    }
}

#[test]
fn rules_a_linked_experiments_folder_that_dangles_and_returns_keeps_the_book() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let away = tempfile::tempdir().unwrap();
        let one = away.path().join("one");
        let two = away.path().join("two");
        omp_log(&one.join("run"), "a");
        omp_log(&two.join("run"), "b");
        omp_log(&two.join("run2"), "c");
        link_dir(&away.path().join("one"), &two.join("inner-link"));
        let base = home.path().join("PM-Experiments");
        link_dir(&one, &base);
        codex_log(&home.path().join(".codex/sessions/2026/12/24"), "own");
        let mut got = Vec::new();
        for step in ["one", "dangling", "one-again", "two", "two-again"] {
            match step {
                "dangling" => fs::rename(&one, away.path().join("moved")).unwrap(),
                "one-again" => fs::rename(away.path().join("moved"), &one).unwrap(),
                "two" => {
                    unlink_dir(&base);
                    link_dir(&two, &base);
                }
                _ => {}
            }
            settle();
            let answer = scan(home.path(), Some(ccs.path()), "omp");
            say(&format!("link {step}"), "omp", &answer);
            got.push(rows(&answer));
        }
        assert!(!ccs.path().join("analytics-scan-index-v1/book-v2.bin.stale").exists());
        assert_eq!(got, vec![1, 0, 1, 2, 2]);
    });
}

#[test]
fn rules_a_log_folder_emptied_and_refilled_is_read_and_the_book_shrinks_back() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions");
        codex_log(&sessions.join("2026/12/01"), "keep");
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        let lean = book_len(ccs.path());
        let gone = codex_log(&sessions.join("2026/11/30"), "going");
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        fs::remove_file(&gone).unwrap();
        settle();
        scan(home.path(), Some(ccs.path()), "codex");
        let shrunk = book_len(ccs.path());
        codex_log(&sessions.join("2026/11/30"), "going");
        settle();
        let answer = scan(home.path(), Some(ccs.path()), "codex");
        say("refill", "codex", &answer);
        println!("DIAG refill: lean={lean} shrunk={shrunk}");
        assert_eq!(lean, shrunk);
        assert_eq!(rows(&answer), 2);
    });
}

#[test]
fn rules_a_session_removed_and_a_manifest_edited_in_place_are_both_learned() {
    aac_usage::with_fixture_clock(|| {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let run = home.path().join("PM-Experiments/run");
        omp_log(&run, "a");
        let boxed = home.path().join("PM-Experiments/box");
        omp_log(&boxed.join("inner"), "b");
        fs::write(boxed.join("MANIFEST.json"), "{\"trees\":{}}").unwrap();
        settle();
        let first = rows(&scan(home.path(), Some(ccs.path()), "omp"));
        settle();
        scan(home.path(), Some(ccs.path()), "omp");
        fs::write(boxed.join("MANIFEST.json"), "{\"other\":{}}").unwrap();
        settle();
        let opened = rows(&scan(home.path(), Some(ccs.path()), "omp"));
        fs::write(boxed.join("MANIFEST.json"), "{\"trees\":{}}").unwrap();
        fs::remove_file(run.join("2026-12-24T00-00-00_a.jsonl")).unwrap();
        settle();
        let closed = rows(&scan(home.path(), Some(ccs.path()), "omp"));
        println!("DIAG manifest: first={first} opened={opened} closed={closed}");
        assert_eq!((first, opened, closed), (1, 2, 0));
    });
}

#[test]
fn coarse_a_folder_added_in_the_same_timestamp_tick_is_found() {
    let Ok(volume) = std::env::var("REV_COARSE_VOLUME") else {
        println!("DIAG coarse: no coarse volume here");
        return;
    };
    for same_tick in [false, true] {
        let home = tempfile::tempdir_in(&volume).unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let base = home.path().join("PM-Experiments");
        fs::create_dir_all(&base).unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        while now_ms() % 1000 > 40 {
            std::thread::sleep(Duration::from_millis(5));
        }
        omp_log(&base.join("run-a"), "a");
        std::thread::sleep(Duration::from_millis(100));
        let first = rows(&scan(home.path(), Some(ccs.path()), "omp"));
        let used = now_ms() % 1000;
        if !same_tick {
            std::thread::sleep(Duration::from_millis(1200));
        }
        omp_log(&base.join("run-b"), "b");
        let second = rows(&scan(home.path(), Some(ccs.path()), "omp"));
        std::thread::sleep(Duration::from_millis(3000));
        let later = rows(&scan(home.path(), Some(ccs.path()), "omp"));
        let without = rows(&scan(home.path(), None, "omp"));
        println!(
            "DIAG coarse same_tick={same_tick}: first={first} second={second} three_seconds_later={later} without_book={without} ms_into_second_after_first_pass={used}"
        );
        if !same_tick {
            assert_eq!(later, 2);
        } else {
            assert_eq!(later, without);
        }
    }
}
