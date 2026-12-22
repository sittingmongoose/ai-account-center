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

#[test]
fn a_sealed_folder_is_not_listed_again_and_the_answers_match() {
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
fn a_sealed_folder_that_is_removed_or_replaced_is_walked_again() {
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
