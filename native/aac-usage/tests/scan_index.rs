use aac_usage::{discover, fsx};
use std::{fs, time::Duration};

fn settle() {
    aac_usage::advance_fixture_clock(Duration::from_secs(5));
}

#[test]
fn durable_walk_advances_and_revalidates_appends_and_removals() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for n in 0..12 {
        fs::create_dir_all(home.path().join(format!("lab-{n:02}/codex"))).unwrap();
        fs::write(home.path().join(format!("lab-{n:02}/codex/rollout-test.jsonl")), "{}\n").unwrap();
    }
    settle();
    let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 4);
    assert!(
        first.optional_limited,
        "the first bounded page cannot claim a complete walk"
    );
    let mut completed = false;
    for _ in 0..100 {
        let result = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 4);
        if !result.optional_limited {
            assert_eq!(result.found["codex"].len(), 12);
            completed = true;
            break;
        }
    }
    assert!(completed, "a new process must continue the durable frontier");
    fs::create_dir_all(home.path().join("new/claude")).unwrap();
    fs::write(home.path().join("new/claude/a.jsonl"), "{}\n").unwrap();
    fs::rename(home.path().join("lab-00"), cache.path().join("removed")).unwrap();
    let result = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert!(!result.optional_limited);
    assert_eq!(result.found["codex"].len(), 11);
    assert_eq!(result.found["claude"].len(), 1);
}

#[test]
fn build_trees_never_supply_experiment_logs() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for skip in ["target", "node_modules", ".git"] {
        let path = home.path().join(skip).join("lab/codex");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("rollout-test.jsonl"), "{}\n").unwrap();
    }
    let found = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert!(found.found.is_empty());
    assert!(!found.optional_limited);
}

#[test]
fn cached_walk_matches_cold_discovery_and_survives_a_corrupt_index() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for kind in ["codex", "claude", "omp", "muse"] {
        let root = home.path().join("lab").join(kind);
        fs::create_dir_all(&root).unwrap();
        let name = match kind {
            "codex" => "rollout-test.jsonl",
            "omp" => "time_id.jsonl",
            "muse" => "session.jsonl",
            _ => "test.jsonl",
        };
        fs::write(root.join(name), "{}\n").unwrap();
    }
    let cold = discover::experiment_roots(home.path(), Duration::from_secs(5));
    for _ in 0..2 {
        let warm = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
        assert_eq!(warm.found, cold.found);
        assert_eq!(warm.failed, cold.failed);
        assert_eq!(warm.limits, cold.limits);
        assert_eq!(warm.optional_limited, cold.optional_limited);
    }
    fs::write(cache.path().join("book-v2.bin"), b"incomplete book").unwrap();
    let recovered = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(recovered.found, cold.found);
}

#[test]
fn changed_directory_rewinds_its_partial_listing() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("zzz")).unwrap();
    #[cfg(windows)]
    let original = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
        let directory = fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(home.path())
            .unwrap();
        directory.set_modified(std::time::SystemTime::now()).unwrap();
        let stamp = directory.metadata().unwrap().modified().unwrap();
        (directory, stamp)
    };
    let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 1);
    let _ = first;
    fs::create_dir_all(home.path().join("aaa/codex")).unwrap();
    fs::write(home.path().join("aaa/codex/rollout-test.jsonl"), "{}\n").unwrap();
    #[cfg(windows)]
    {
        let (directory, stamp) = original;
        directory.set_modified(stamp).unwrap();
        assert_eq!(fs::metadata(home.path()).unwrap().modified().unwrap(), stamp);
    }
    let changed = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(changed.found["codex"], vec![home.path().join("aaa/codex")]);
    let next = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(next.found, changed.found);
}

#[cfg(unix)]
fn link_directory(target: &std::path::Path, link: &std::path::Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_directory(target: &std::path::Path, link: &std::path::Path) {
    std::os::windows::fs::symlink_dir(target, link).unwrap();
}

#[cfg(windows)]
fn junction(target: &std::path::Path, link: &std::path::Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .unwrap();
    assert!(made.success(), "a junction is there for the case");
}

#[test]
fn a_linked_folder_and_a_junction_are_not_followed_beside_a_plain_folder() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for lab in 0..2 {
        fs::create_dir_all(home.path().join(format!("lab-{lab:02}/codex"))).unwrap();
        fs::write(
            home.path().join(format!("lab-{lab:02}/codex/rollout-{lab}.jsonl")),
            "{}\n",
        )
        .unwrap();
    }
    link_directory(&home.path().join("lab-00"), &home.path().join("link-00"));
    #[cfg(windows)]
    junction(&home.path().join("lab-00"), &home.path().join("junction-00"));
    settle();
    let walk = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(
        walk.found["codex"],
        vec![home.path().join("lab-00/codex"), home.path().join("lab-01/codex")],
        "a link or a junction supplied a folder beside the plain one"
    );
}

#[cfg(unix)]
#[test]
fn unix_a_restored_folder_time_still_shows_a_new_log() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("aaa/codex")).unwrap();
    fs::write(home.path().join("aaa/codex/rollout-a.jsonl"), "{}\n").unwrap();
    let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(first.found["codex"], vec![home.path().join("aaa/codex")]);
    let before = fs::metadata(home.path()).unwrap().modified().unwrap();
    fs::create_dir_all(home.path().join("bbb/codex")).unwrap();
    fs::write(home.path().join("bbb/codex/rollout-b.jsonl"), "{}\n").unwrap();
    fs::File::open(home.path()).unwrap().set_modified(before).unwrap();
    assert_eq!(fs::metadata(home.path()).unwrap().modified().unwrap(), before);
    let second = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(
        second.found["codex"],
        vec![home.path().join("aaa/codex"), home.path().join("bbb/codex")],
        "a restored folder time hid the new log"
    );
}

#[test]
fn a_folder_changed_a_moment_ago_is_listed_again_and_a_settled_one_is_looked_at_once() {
    for (offset_ms, listed_again) in [(10i128, true), (60i128, false)] {
        let home = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join("aaa/codex")).unwrap();
        fs::write(home.path().join("aaa/codex/rollout-a.jsonl"), "{}\n").unwrap();
        let changed = fsx::raw_folder_change_ns(home.path()).unwrap();
        let listed = aac_usage::with_fixture_clock(|| {
            aac_usage::set_fixture_unix_ns(changed + offset_ms * 1_000_000);
            let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
            assert_eq!(
                first.found["codex"],
                vec![home.path().join("aaa/codex")],
                "{offset_ms} ms"
            );
            fsx::reset_listings();
            aac_usage::set_fixture_unix_ns(changed + (offset_ms + 10) * 1_000_000);
            let second = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
            assert_eq!(second.found, first.found, "{offset_ms} ms");
            fsx::listings()
        });
        if listed_again {
            assert!(
                listed > 1,
                "a change younger than the settle margin was trusted at {offset_ms} ms"
            );
        } else {
            assert_eq!(
                listed, 1,
                "a settled tree was listed again at {offset_ms} ms, not one look at its log folder"
            );
        }
    }
}

#[test]
fn an_unchanged_experiment_tree_is_listed_once_and_each_log_folder_is_looked_at_once() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    for lab in 0..12 {
        fs::create_dir_all(home.path().join(format!("lab-{lab:02}/codex"))).unwrap();
        fs::write(home.path().join(format!("lab-{lab:02}/codex/rollout-a.jsonl")), "{}\n").unwrap();
    }
    let changed = fsx::raw_folder_change_ns(home.path()).unwrap();
    let (listed_first, listed_second) = aac_usage::with_fixture_clock(|| {
        aac_usage::set_fixture_unix_ns(changed + 60_000_000);
        fsx::reset_listings();
        let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
        let listed_first = fsx::listings();
        aac_usage::set_fixture_unix_ns(changed + 70_000_000);
        fsx::reset_listings();
        let second = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
        assert_eq!(second.found, first.found);
        assert_eq!(second.found["codex"].len(), 12);
        (listed_first, fsx::listings())
    });
    assert!(listed_first > 20, "the first pass lists the tree ({listed_first})");
    assert_eq!(
        listed_second, 12,
        "an unchanged tree is listed once and each of its 12 log folders is looked at once \
         ({listed_first} against {listed_second})"
    );
}

#[test]
fn a_folder_without_a_change_time_is_listed_on_every_pass() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("aaa/codex")).unwrap();
    fs::write(home.path().join("aaa/codex/rollout-a.jsonl"), "{}\n").unwrap();
    aac_usage::book_seam::no_folder_stamps(true);
    let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(first.found["codex"], vec![home.path().join("aaa/codex")]);
    fsx::reset_listings();
    let second = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    let listings = fsx::listings();
    aac_usage::book_seam::no_folder_stamps(false);
    assert_eq!(second.found["codex"], vec![home.path().join("aaa/codex")]);
    assert!(listings > 0, "a folder without a change time was not listed again");
}

#[cfg(unix)]
#[test]
fn unix_permissions_and_symlinks_index_is_private_and_symlinked_index_falls_back_without_overwriting() {
    use std::os::unix::{fs::PermissionsExt, fs::symlink};
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert_eq!(
        fs::metadata(cache.path().join("book-v2.bin"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let linked = tempfile::tempdir().unwrap();
    let target = linked.path().join("untouched");
    fs::write(&target, "keep this").unwrap();
    symlink(&target, linked.path().join("book-v2.bin")).unwrap();
    let found = discover::experiment_roots_indexed(home.path(), linked.path(), Duration::from_secs(5), 20_000);
    assert!(!found.optional_limited);
    assert_eq!(fs::read_to_string(target).unwrap(), "keep this");
}

#[test]
fn persistent_scans_preserve_reader_resume_append_and_truncate_parity() {
    use aac_usage::{discover::Env, protocol};
    use serde_json::{Value, json};
    use std::io::Write;
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let log = home.path().join(".codex/sessions/rollout-fixture.jsonl");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let event = |input| {
        json!({"timestamp":"2026-11-01T12:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":input,"output_tokens":0}}}}).to_string() + "\n"
    };
    let head = json!({"type":"session_meta","payload":{"id":"index-parity-fixture"}}).to_string() + "\n";
    let context = json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}).to_string() + "\n";
    fs::write(&log, head.clone() + &context + &event(10) + &event(30) + &event(50)).unwrap();
    let env = Env::from([("CCS_HOME".into(), cache.path().to_string_lossy().into_owned())]);
    let mut prior = json!({"_store":{}});
    let mut total = 0;
    let mut completed = false;
    for _ in 0..10 {
        let mut request = protocol::parse_request(
            json!({"kinds":["codex"],"minDateMs":0,"fingerprints":prior,"deadlineMs":60000})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        request.line_budget = Some(3);
        let answer = protocol::scan_persistent(&request, home.path(), &env);
        let prints = &answer["kinds"]["codex"]["fingerprints"];
        if prints.as_object().unwrap().values().any(|p| p["readFrom"].is_null()) {
            total = 0;
        }
        total += answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["i"].as_u64().unwrap())
            .sum::<u64>();
        prior = json!({"codex":prints,"_store":{}});
        if prints.as_object().unwrap().values().all(|p| p["readThrough"].is_null()) {
            completed = true;
            break;
        }
    }
    assert!(completed);
    assert_eq!(total, 50);
    let request = protocol::parse_request(
        json!({"kinds":["codex"],"minDateMs":0,"fingerprints":prior,"deadlineMs":60000})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .unwrap()
        .write_all(event(70).as_bytes())
        .unwrap();
    let appended = protocol::scan_persistent(&request, home.path(), &env);
    let fresh = &appended["kinds"]["codex"]["fingerprints"];
    let delta: u64 = appended["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["i"].as_u64().unwrap())
        .sum();
    assert!(
        fresh
            .as_object()
            .unwrap()
            .values()
            .all(|p| p["readFrom"].as_u64().is_some())
    );
    assert_eq!(total + delta, 70);
    fs::write(&log, head + &context + &event(7)).unwrap();
    let request = protocol::parse_request(
        json!({"kinds":["codex"],"minDateMs":0,"fingerprints":{"codex":fresh},"deadlineMs":60000})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let replaced = protocol::scan_persistent(&request, home.path(), &env);
    assert!(
        replaced["kinds"]["codex"]["fingerprints"]
            .as_object()
            .unwrap()
            .values()
            .all(|p| p["readFrom"].is_null())
    );
    let mut cold = protocol::parse_request(
        json!({"kinds":["codex"],"minDateMs":0,"deadlineMs":60000})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    cold.fingerprints.clear();
    let cold: Value = protocol::scan(&cold, home.path(), &env);
    assert_eq!(replaced["rows"], cold["rows"]);
    assert_eq!(replaced["srows"], cold["srows"]);
    assert_eq!(replaced["rows"][0]["i"], 7);
    assert!(cache.path().join("analytics-scan-index-v1/book-v2.bin").exists());
}

#[test]
fn a_kind_named_git_checkout_never_supplies_experiment_logs() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let checkout = home.path().join("lab/codex");
    fs::create_dir_all(checkout.join(".git")).unwrap();
    fs::write(checkout.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(checkout.join("rollout-fixture.jsonl"), "{}\n").unwrap();
    let cold = discover::experiment_roots(home.path(), Duration::from_secs(5));
    assert!(cold.found.is_empty(), "the bounded walk entered a git checkout");
    let indexed = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert!(indexed.found.is_empty(), "the durable index entered a git checkout");
    assert!(!indexed.optional_limited);
}

#[cfg(unix)]
#[test]
fn unix_symlinks_a_saved_candidate_never_follows_a_replaced_parent_symlink() {
    let _clock = aac_usage::fixture_clock();
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    for lab in ["a", "b"] {
        fs::create_dir_all(home.path().join(lab).join("codex")).unwrap();
        fs::write(home.path().join(lab).join("codex/rollout-test.jsonl"), "{}\n").unwrap();
    }
    settle();
    let mut first = None;
    for _ in 0..20 {
        let answer = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 3);
        if answer.optional_limited && answer.found.get("codex").is_some_and(|p| !p.is_empty()) {
            first = Some(answer.found["codex"][0].parent().unwrap().to_owned());
            break;
        }
    }
    let lab = first.expect("a candidate is saved before the frontier completes");
    fs::rename(&lab, outside.path().join("moved")).unwrap();
    symlink(outside.path().join("moved"), &lab).unwrap();
    let answer = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert!(
        !answer
            .found
            .get("codex")
            .is_some_and(|roots| roots.iter().any(|r| r.starts_with(&lab)))
    );
}

#[test]
fn a_checkout_nested_in_an_experiment_folder_is_never_a_log_folder() {
    let home = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let repo = home.path().join("lab/codex/example-repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(repo.join("rollout-fixture.jsonl"), "{}\n").unwrap();
    let cold = discover::experiment_roots(home.path(), Duration::from_secs(5));
    assert!(
        cold.found.is_empty(),
        "the preflight entered a nested checkout: {:?}",
        cold.found
    );
    let indexed = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
    assert!(
        indexed.found.is_empty(),
        "the durable index entered a nested checkout: {:?}",
        indexed.found
    );
}

#[test]
fn a_reparse_point_is_a_link_only_when_its_tag_is_a_name_surrogate() {
    const REPARSE: u32 = 0x400;
    const DIRECTORY: u32 = 0x10;
    assert!(fsx::link_by_tag(REPARSE | DIRECTORY, 0xA000_000C));
    assert!(fsx::link_by_tag(REPARSE | DIRECTORY, 0xA000_0003));
    assert!(!fsx::link_by_tag(REPARSE | DIRECTORY, 0x9000_001A));
    assert!(!fsx::link_by_tag(DIRECTORY, 0));
    assert!(!fsx::link_by_tag(REPARSE | DIRECTORY, 0));
}

#[test]
fn a_log_written_into_a_probed_folder_is_found_on_the_next_pass_for_every_kind() {
    let _clock = aac_usage::fixture_clock();
    for kind in ["codex", "claude", "omp", "muse"] {
        let home = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let folder = home.path().join(format!("lab/{kind}"));
        fs::create_dir_all(folder.join("sessions")).unwrap();
        fs::write(folder.join("config.toml"), "x").unwrap();
        settle();
        let first = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
        assert!(
            first.found.get(kind).is_none_or(|roots| roots.is_empty()),
            "{kind} was found before it had a log: {:?}",
            first.found.get(kind)
        );
        let name = match kind {
            "codex" => "rollout-a.jsonl",
            "muse" => "session.jsonl",
            "omp" => "a_b.jsonl",
            _ => "a.jsonl",
        };
        fs::write(folder.join("sessions").join(name), "{}\n").unwrap();
        settle();
        let second = discover::experiment_roots_indexed(home.path(), cache.path(), Duration::from_secs(5), 20_000);
        let expected = vec![folder.clone()];
        assert_eq!(
            second.found.get(kind),
            Some(&expected),
            "{kind}: the log written into the probed folder was not found"
        );
    }
}
