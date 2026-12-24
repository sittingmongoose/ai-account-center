use aac_usage::{discover::Env, fsx, protocol};
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

const SLOT_MS: i64 = 600_000;
const NOW: i64 = 1_795_212_000_000;
const OLD: i64 = NOW - 5 * 86_400_000;

fn without_recorded(answer: &Value) -> Value {
    let mut clean = answer.clone();
    if let Some(prints) = clean["kinds"]["claude"]["fingerprints"].as_object_mut() {
        for print in prints.values_mut() {
            if let Some(recorded) = print.as_object_mut().unwrap().remove("recorded") {
                assert_eq!(recorded, true);
                assert!(print.get("size").is_some_and(|size| size != 0), "{print}");
            }
        }
    }
    clean
}

fn scan(home: &Path, ccs: Option<&Path>, previous: Option<&Value>, slot: i64) -> Value {
    let cutoff = NOW - 3 * 86_400_000;
    let mut prints = json!({"_store": {"settledBefore": {"claude": cutoff}, "settledSlot": slot}});
    if let Some(previous) = previous {
        prints["claude"] = previous["kinds"]["claude"]["fingerprints"].clone();
    }
    let input = json!({"kinds":["claude"],"minDateMs":0,"fingerprints":prints,"cwd":false});
    let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
    match ccs {
        Some(ccs) => {
            let env: Env = [("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned())]
                .into_iter()
                .collect();
            let mut answer = protocol::scan_persistent(&request, home, &env);
            assert_eq!(answer["reader"]["tombstones"], true, "{}", answer["reader"]);
            answer["reader"].as_object_mut().unwrap().remove("tombstones");
            answer
        }
        None => {
            let answer = protocol::scan(&request, home, &Env::default());
            assert_eq!(answer["reader"]["tombstones"], Value::Null, "{}", answer["reader"]);
            answer
        }
    }
}

fn assistant(timestamp: &str, id: &str, input: u64, session: &str) -> Value {
    json!({
        "type": "assistant",
        "timestamp": timestamp,
        "sessionId": session,
        "cwd": "/home/fixture/work",
        "message": {
            "id": id,
            "type": "message",
            "role": "assistant",
            "model": "claude-sonnet-5",
            "usage": {"input_tokens": input, "output_tokens": 2,
                      "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}
        }
    })
}

fn transcript(path: &Path, session: &str, lines: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = OpenOptions::new().create_new(true).write(true).open(path).unwrap();
    for line in 0..lines {
        let stamp = aac_usage::util::iso_from_ms(OLD - (line as i64) * 3_600_000);
        writeln!(
            file,
            "{}",
            assistant(&stamp, &format!("msg_{session}_{line}"), 100 + line, session)
        )
        .unwrap();
    }
    file.set_modified(UNIX_EPOCH + Duration::from_millis(OLD as u64))
        .unwrap();
}

fn transcript_path(home: &Path, project: u64, session: u64) -> std::path::PathBuf {
    home.join(format!(
        ".claude/projects/-home-fixture-work-{project}/session-{project}-{session}.jsonl"
    ))
}

fn put_back_modified_time(folder: &Path, when: std::time::SystemTime) {
    #[cfg(unix)]
    fs::File::open(folder).unwrap().set_modified(when).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES};
        let directory = OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(folder)
            .unwrap();
        directory.set_modified(when).unwrap();
    }
}

fn fixture(home: &Path) {
    for project in 0..4 {
        for session in 0..2 {
            transcript(
                &transcript_path(home, project, session),
                &format!("p{project}s{session}"),
                2,
            );
        }
    }
    settle();
}

fn total_input(answer: &Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["i"].as_u64())
        .sum()
}

fn without_tombstones(answer: &Value) -> (u64, Value) {
    let mut rest = answer.clone();
    let prints = rest["kinds"]["claude"]["fingerprints"].as_object_mut().unwrap();
    let graves: Vec<String> = prints
        .iter()
        .filter(|(_, print)| {
            print["head"]
                .as_str()
                .is_some_and(|head| head.starts_with("aac-gone-v1:"))
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in &graves {
        prints.remove(key);
    }
    let mut kept = 0;
    for list in ["rows", "srows"] {
        let rows = rest[list].as_array_mut().unwrap();
        rows.retain(|row| {
            let grave = graves.iter().any(|key| row["f"] == key.as_str());
            if grave && list == "rows" {
                kept += row["i"].as_u64().unwrap();
            }
            !grave
        });
    }
    let named: Vec<Value> = rest["srows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["s"].clone())
        .collect();
    if let Some(sessions) = rest["sessions"].as_object_mut() {
        sessions.retain(|key, _| named.iter().any(|name| name == key.as_str()));
    }
    (kept, rest)
}

fn seals(ccs: &Path) -> Value {
    let path = ccs.join("analytics-sealed-folders-v1");
    serde_json::from_slice(&fs::read(&path).unwrap_or_default()).unwrap_or(Value::Null)
}

fn sealed_folders(ccs: &Path) -> usize {
    seals(ccs)["folders"].as_object().map_or(0, |folders| folders.len())
}

fn settle() {
    aac_usage::advance_fixture_clock(Duration::from_secs(5));
}

#[test]
fn a_sealed_folder_is_not_listed_again_and_the_answers_match() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let mut sealed: Option<Value> = None;
    let mut plain: Option<Value> = None;
    let mut listing_pass = 0;
    for pass in 0..2 {
        fsx::reset_listings();
        let sealed_answer = scan(home.path(), Some(ccs.path()), sealed.as_ref(), NOW / SLOT_MS);
        let listings = fsx::listings();
        let plain_answer = scan(home.path(), None, plain.as_ref(), NOW / SLOT_MS);
        assert_eq!(
            serde_json::to_vec(&without_recorded(&sealed_answer)).unwrap(),
            serde_json::to_vec(&plain_answer).unwrap(),
            "pass {pass}: the sealed answer is byte for byte the same"
        );
        if pass == 0 {
            assert_eq!(total_input(&sealed_answer), 8 * (100 + 101));
        } else {
            assert_eq!(total_input(&sealed_answer), 0);
            assert_eq!(sealed_folders(ccs.path()), 4, "every settled folder is sealed");
            listing_pass = listings;
        }
        sealed = Some(sealed_answer);
        plain = Some(plain_answer);
    }

    fsx::reset_listings();
    sealed = Some(scan(home.path(), Some(ccs.path()), sealed.as_ref(), NOW / SLOT_MS));
    let settled_listings = fsx::listings();
    assert_eq!(
        settled_listings + 4,
        listing_pass,
        "the four sealed folders are not listed again ({settled_listings} against {listing_pass})"
    );
    let sealed_answer = sealed.unwrap();
    let plain_answer = scan(home.path(), None, plain.as_ref(), NOW / SLOT_MS);
    assert_eq!(
        without_recorded(&sealed_answer),
        plain_answer,
        "the sealed answers still match"
    );
    assert_eq!(total_input(&sealed_answer), 0);
}

#[test]
fn an_appended_settled_log_reopens_its_folder_on_the_next_slot() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let slot = NOW / SLOT_MS;
    let mut sealed = scan(home.path(), Some(ccs.path()), None, slot);
    let mut plain = scan(home.path(), None, None, slot);
    assert_eq!(without_recorded(&sealed), plain);
    for pass in 0..2 {
        sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
        plain = scan(home.path(), None, Some(&plain), slot);
        assert_eq!(
            without_recorded(&sealed),
            plain,
            "pass {pass}: sealing changes no answer"
        );
        assert_eq!(total_input(&sealed), 0);
    }
    assert_eq!(sealed_folders(ccs.path()), 4);

    let path = transcript_path(home.path(), 1, 0);
    let stamp = aac_usage::util::iso_from_ms(OLD + 3_600_000);
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(file, "{}", assistant(&stamp, "msg_resumed_99", 4400, "p1s0")).unwrap();
    drop(file);

    sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
    plain = scan(home.path(), None, Some(&plain), slot);
    assert_eq!(without_recorded(&sealed), plain);
    assert_eq!(total_input(&sealed), 0);

    sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot + 1);
    plain = scan(home.path(), None, Some(&plain), slot + 1);
    assert_eq!(
        without_recorded(&sealed),
        plain,
        "the appended hour is counted, sealed or not"
    );
    assert_eq!(total_input(&sealed), 4_400, "only the appended response is new");
}

#[test]
fn a_new_file_in_a_sealed_folder_is_found() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let slot = NOW / SLOT_MS;
    let mut sealed = scan(home.path(), Some(ccs.path()), None, slot);
    let mut plain = scan(home.path(), None, None, slot);
    for _ in 0..2 {
        sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
        plain = scan(home.path(), None, Some(&plain), slot);
        assert_eq!(without_recorded(&sealed), plain);
        assert_eq!(total_input(&sealed), 0);
    }
    assert_eq!(sealed_folders(ccs.path()), 4);

    transcript(&transcript_path(home.path(), 2, 2), "newcomer", 1);
    sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
    plain = scan(home.path(), None, Some(&plain), slot);
    assert_eq!(without_recorded(&sealed), plain);
    assert_eq!(total_input(&sealed), 100);
}

#[test]
fn a_new_file_in_a_sealed_folder_whose_modified_time_is_put_back_is_found() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let slot = NOW / SLOT_MS;
    let mut sealed = scan(home.path(), Some(ccs.path()), None, slot);
    let mut plain = scan(home.path(), None, None, slot);
    for _ in 0..2 {
        sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
        plain = scan(home.path(), None, Some(&plain), slot);
        assert_eq!(without_recorded(&sealed), plain);
        assert_eq!(total_input(&sealed), 0);
    }
    assert_eq!(sealed_folders(ccs.path()), 4);

    let folder = home.path().join(".claude/projects/-home-fixture-work-2");
    let before = fs::metadata(&folder).unwrap().modified().unwrap();
    transcript(&transcript_path(home.path(), 2, 2), "newcomer", 1);
    put_back_modified_time(&folder, before);
    assert_eq!(fs::metadata(&folder).unwrap().modified().unwrap(), before);

    sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
    plain = scan(home.path(), None, Some(&plain), slot);
    assert_eq!(
        without_recorded(&sealed),
        plain,
        "a new log in a sealed folder whose modified time was put back"
    );
    assert_eq!(total_input(&sealed), 100, "the new log is read");
}

#[test]
fn a_saved_file_of_another_version_is_left_unread_and_the_folders_are_listed_afresh() {
    let _clock = aac_usage::fixture_clock();
    let slot = NOW / SLOT_MS;
    for saved in [
        json!({"version":1,"folders":{"k":{"slot":1,"dev":1,"ino":2,"mtimeNs":3,"size":4,"seq":1,"files":"a\n"}}}),
        json!({"version":3,"folders":{"k":{"slot":1,"dev":1,"ino":2,"changeNs":3,"seq":1,"files":"a\n"}}}),
    ] {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        fixture(home.path());
        fs::write(
            ccs.path().join("analytics-sealed-folders-v1"),
            serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        let answer = scan(home.path(), Some(ccs.path()), None, slot);
        assert_eq!(
            total_input(&answer),
            8 * (100 + 101),
            "saved version {} sealed a folder",
            saved["version"]
        );
    }
}

#[test]
fn a_sealed_folder_that_is_removed_or_replaced_is_walked_again() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let slot = NOW / SLOT_MS;
    let mut sealed = scan(home.path(), Some(ccs.path()), None, slot);
    let mut plain = scan(home.path(), None, None, slot);
    for _ in 0..2 {
        sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
        plain = scan(home.path(), None, Some(&plain), slot);
    }
    assert_eq!(sealed_folders(ccs.path()), 4);

    fsx::reset_listings();
    sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
    let settled_listings = fsx::listings();
    fs::remove_file(transcript_path(home.path(), 0, 1)).unwrap();
    settle();
    fsx::reset_listings();
    sealed = scan(home.path(), Some(ccs.path()), Some(&sealed), slot);
    let changed_listings = fsx::listings();
    plain = scan(home.path(), None, Some(&plain), slot);
    let (kept, rest) = without_tombstones(&without_recorded(&sealed));
    assert_eq!(
        rest, plain,
        "a removal reads and answers as before, beside its tombstone"
    );
    assert_eq!(total_input(&rest), 0);
    assert_eq!(kept, 201, "the removed transcript's usage is kept by its tombstone");
    assert_eq!(
        changed_listings,
        settled_listings + 1,
        "only the changed folder is listed again ({changed_listings} against {settled_listings})"
    );
    let files: Vec<String> = seals(ccs.path())["folders"]
        .as_object()
        .unwrap()
        .values()
        .map(|folder| folder["files"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        files.iter().any(|files| files == "session-0-0.jsonl\n"),
        "the folder that changed is sealed with the log that is left: {files:?}"
    );
}

#[test]
fn sealed_folders_stay_sealed_when_messages_are_requested() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let slot = NOW / SLOT_MS;
    let cutoff = NOW - 3 * 86_400_000;
    let scan_msgs = |previous: Option<&Value>| {
        let mut prints = json!({"_store": {"settledBefore": {"claude": cutoff}, "settledSlot": slot}});
        if let Some(previous) = previous {
            prints["claude"] = previous["kinds"]["claude"]["fingerprints"].clone();
        }
        let input = json!({"kinds":["claude"],"minDateMs":0,"messages":true,"fingerprints":prints,"cwd":false});
        let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
        let env: Env = [("CCS_HOME".to_string(), ccs.path().to_string_lossy().into_owned())]
            .into_iter()
            .collect();
        protocol::scan_persistent(&request, home.path(), &env)
    };

    let seeded = scan(home.path(), Some(ccs.path()), None, slot);
    let pass1 = scan_msgs(Some(&seeded));
    assert_eq!(
        sealed_folders(ccs.path()),
        4,
        "settled folders must seal with messages=true"
    );
    assert!(
        pass1["messages"].as_array().unwrap().is_empty(),
        "settled pre-R66 files must not emit live messages"
    );

    fsx::reset_listings();
    let pass2 = scan_msgs(Some(&pass1));
    let sealed_listings = fsx::listings();
    assert!(pass2["messages"].as_array().unwrap().is_empty());
    assert_eq!(total_input(&pass2), 0);

    let unsealed_ccs = tempfile::tempdir().unwrap();
    fsx::reset_listings();
    let _ = scan(home.path(), Some(unsealed_ccs.path()), Some(&seeded), slot);
    let listing_pass = fsx::listings();
    assert!(
        listing_pass >= sealed_listings + 4,
        "sealed folders must skip directory listing with messages=true ({sealed_listings} vs {listing_pass})"
    );
}

#[test]
fn a_lost_recorded_mark_re_reads_once_without_sealing_and_then_seals_the_same_four_folders() {
    let _clock = aac_usage::fixture_clock();
    let home = tempfile::tempdir().unwrap();
    let ccs = tempfile::tempdir().unwrap();
    fixture(home.path());

    let slot = NOW / SLOT_MS;
    let seeded = scan(home.path(), Some(ccs.path()), None, slot);
    let plain0 = scan(home.path(), None, None, slot);
    assert_eq!(without_recorded(&seeded), plain0);
    assert_eq!(total_input(&seeded), 8 * (100 + 101));

    let lost = without_recorded(&seeded);
    let recovered = scan(home.path(), Some(ccs.path()), Some(&lost), slot);
    assert_eq!(total_input(&recovered), 0);
    assert_eq!(
        sealed_folders(ccs.path()),
        0,
        "lost recorded mark must not seal wrongly"
    );
    assert_eq!(recovered["discovery"]["kinds"]["claude"]["counts"]["filesRead"], 8);
    let prints = recovered["kinds"]["claude"]["fingerprints"]
        .as_object()
        .expect("fingerprints");
    assert_eq!(prints.len(), 8);
    assert!(prints.values().all(|print| print["recorded"] == true));

    let settled = scan(home.path(), Some(ccs.path()), Some(&recovered), slot);
    let plain1 = scan(home.path(), None, Some(&plain0), slot);
    assert_eq!(total_input(&settled), 0);
    assert_eq!(sealed_folders(ccs.path()), 4, "next pass seals the same four folders");
    assert_eq!(without_recorded(&settled), plain1);
}

#[test]
fn sealed_folders_backfill_records_for_all_sealing_tools_and_skip_recorded_neighbors() {
    let _clock = aac_usage::fixture_clock();
    let slot = NOW / SLOT_MS;
    let cutoff = NOW - 3 * 86_400_000;
    let min_date = NOW - 31 * 86_400_000;
    let age = |path: &Path| {
        OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_millis(OLD as u64))
            .unwrap();
    };
    let scan_kind = |kind: &str, home: &Path, ccs: &Path, previous: Option<&Value>| {
        let mut prints = json!({"_store": {"settledBefore": {kind: cutoff}, "settledSlot": slot}});
        if let Some(previous) = previous {
            prints[kind] = previous["kinds"][kind]["fingerprints"].clone();
        }
        let input = json!({
            "kinds": [kind],
            "minDateMs": min_date,
            "messages": false,
            "cwd": false,
            "fingerprints": prints,
        });
        let request = protocol::parse_request(input.to_string().as_bytes()).unwrap();
        let env: Env = [("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
        protocol::scan_persistent(&request, home, &env)
    };
    let rec_files = |kind: &str, ccs: &Path| {
        let dir = ccs.join("analytics-records-v1").join(aac_usage::kind_folder(kind));
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".rec"))
            .count()
    };

    for kind in ["claude", "codex", "omp", "muse"] {
        let home = tempfile::tempdir().unwrap();
        let ccs = tempfile::tempdir().unwrap();
        let mut folder0_path_keys = Vec::new();
        for folder in 0..2u64 {
            for item in 0..2u64 {
                let path = match kind {
                    "claude" => {
                        let p = transcript_path(home.path(), folder, item);
                        transcript(&p, &format!("c{folder}s{item}"), 1);
                        p
                    }
                    "codex" => {
                        let day = 10 + folder;
                        let id = format!("00000000-0000-4000-8000-{folder:04}{item:08}");
                        let dir = home.path().join(format!(".codex/sessions/2026/11/{day:02}"));
                        fs::create_dir_all(&dir).unwrap();
                        let p = dir.join(format!("rollout-2026-11-{day:02}T00-00-00-{id}.jsonl"));
                        let stamp = aac_usage::util::iso_from_ms(OLD);
                        let lines = [
                            json!({"timestamp": stamp, "type": "session_meta",
                                "payload": {"id": id, "model_provider": "openai", "cwd": "/home/u/p"}}),
                            json!({"timestamp": stamp, "type": "turn_context",
                                "payload": {"model": "gpt-6.1-sol"}}),
                            json!({"timestamp": stamp, "type": "event_msg",
                                "payload": {"type": "token_count", "info": {
                                    "total_token_usage": {"input_tokens": 100 + item, "cached_input_tokens": 0, "output_tokens": 1},
                                    "last_token_usage": {"input_tokens": 100 + item, "cached_input_tokens": 0, "output_tokens": 1}}}}),
                        ];
                        let body: String = lines.iter().map(|line| line.to_string() + "\n").collect();
                        fs::write(&p, body).unwrap();
                        age(&p);
                        p
                    }
                    "omp" => {
                        let dir = home.path().join(format!(".omp/agent/sessions/proj-{folder}"));
                        fs::create_dir_all(&dir).unwrap();
                        let p = dir.join(format!("2026-11-10T00-00-00_s{folder}_{item}.jsonl"));
                        let line = json!({
                            "type": "message",
                            "id": format!("om-{folder}-{item}"),
                            "timestamp": OLD,
                            "message": {
                                "role": "assistant",
                                "model": "fixture-model",
                                "usage": {"input": 100 + item, "output": 1, "cacheRead": 0, "cacheWrite": 0}
                            }
                        })
                        .to_string()
                            + "\n";
                        fs::write(&p, line).unwrap();
                        age(&p);
                        p
                    }
                    "muse" => {
                        let dir = home
                            .path()
                            .join(format!(".local/share/muse/sessions/group-{folder}-{item}"));
                        fs::create_dir_all(&dir).unwrap();
                        let p = dir.join("session.jsonl");
                        let line = json!({
                            "recorded_at": OLD,
                            "payload": {"event": {
                                "kind": "model_completed",
                                "model": "fixture-model",
                                "usage": {
                                    "input_tokens": 100 + folder * 10 + item,
                                    "output_tokens": 1,
                                    "cache_read_tokens": 0,
                                    "cache_write_tokens": 0
                                }
                            }}
                        })
                        .to_string()
                            + "\n";
                        fs::write(&p, line).unwrap();
                        age(&p);
                        p
                    }
                    _ => unreachable!(),
                };
                if folder == 0 {
                    folder0_path_keys.push(aac_usage::util::filekey(kind, &aac_usage::util::realpath(&path)));
                }
            }
        }

        settle();
        let pass0 = scan_kind(kind, home.path(), ccs.path(), None);
        assert_eq!(rec_files(kind, ccs.path()), 4, "{kind}: initial records");
        let folder0_keys: Vec<String> = pass0["kinds"][kind]["fingerprints"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, p)| {
                folder0_path_keys
                    .iter()
                    .any(|pk| k.as_str() == pk || p.get("pathKey").and_then(Value::as_str) == Some(pk.as_str()))
            })
            .map(|(k, _)| k.clone())
            .collect();
        assert_eq!(folder0_keys.len(), 2, "{kind}: expected 2 keys in folder 0");
        let total_sealed = if kind == "muse" { 4 } else { 2 };
        let opened_for_f0 = if kind == "muse" { 2 } else { 1 };
        let pass1 = scan_kind(kind, home.path(), ccs.path(), Some(&pass0));
        assert_eq!(
            sealed_folders(ccs.path()),
            total_sealed,
            "{kind}: all old folders sealed"
        );

        fsx::reset_listings();
        let steady = scan_kind(kind, home.path(), ccs.path(), Some(&pass1));
        let settled_listings = fsx::listings();
        assert_eq!(total_input(&steady), 0, "{kind}: steady emits no rows");

        let mut unrecorded_prior = steady.clone();
        let kind_dir = ccs
            .path()
            .join("analytics-records-v1")
            .join(aac_usage::kind_folder(kind));
        for key in &folder0_keys {
            let print = unrecorded_prior["kinds"][kind]["fingerprints"][key]
                .as_object_mut()
                .unwrap_or_else(|| panic!("{kind}: missing key {key}"));
            assert_eq!(print.remove("recorded"), Some(json!(true)));
            let rec = kind_dir.join(format!("{key}.rec"));
            fs::remove_file(&rec).unwrap();
        }
        assert_eq!(rec_files(kind, ccs.path()), 2);
        assert_eq!(sealed_folders(ccs.path()), total_sealed);

        fsx::reset_listings();
        let upgraded = scan_kind(kind, home.path(), ccs.path(), Some(&unrecorded_prior));
        let upgrade_listings = fsx::listings();
        assert_eq!(total_input(&upgraded), 0, "{kind}: backfill is evidence-only");
        assert_eq!(
            rec_files(kind, ccs.path()),
            4,
            "{kind}: sealed unrecorded folder must backfill every .rec"
        );
        for key in &folder0_keys {
            assert_eq!(
                upgraded["kinds"][kind]["fingerprints"][key]["recorded"], true,
                "{kind}: backfilled file {key} must be marked recorded"
            );
        }
        assert_eq!(
            upgrade_listings,
            settled_listings + opened_for_f0,
            "{kind}: only the unrecorded sealed folder may be opened; recorded neighbor stays sealed ({upgrade_listings} vs {settled_listings})"
        );
        assert_eq!(
            sealed_folders(ccs.path()),
            total_sealed - opened_for_f0,
            "{kind}: recorded neighbor folder remains sealed"
        );

        let resealed = scan_kind(kind, home.path(), ccs.path(), Some(&upgraded));
        assert_eq!(total_input(&resealed), 0);
        assert_eq!(
            sealed_folders(ccs.path()),
            total_sealed,
            "{kind}: backfilled folder seals again on the next steady pass"
        );

        fsx::reset_listings();
        let final_steady = scan_kind(kind, home.path(), ccs.path(), Some(&resealed));
        let final_listings = fsx::listings();
        assert_eq!(total_input(&final_steady), 0);
        assert_eq!(
            final_listings, settled_listings,
            "{kind}: steady pass after re-sealing skips both folders without opening them"
        );
    }
}
