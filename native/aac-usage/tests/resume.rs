//! DESIGN 16.1: a compressed Codex log that is one zstd frame of several GB is read across calls,
//! each resuming at the decoded line offset the last one reached, with nothing counted twice.
//! The cuts come from a test-only line budget, so they fall at fixed points.

use aac_usage::discover::Env;
use aac_usage::protocol::{self, Request};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SESSION: &str = "01a19f7c-b191-7a42-9bd9-c0b3dd7f3f33";
const NAME: &str = "rollout-2026-11-03T03-38-31-01a19f7c-b191-7a42-9bd9-c0b3dd7f3f33.jsonl.zst";

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn request() -> Request {
    request_deadline(60_000)
}

fn request_deadline(deadline_ms: u64) -> Request {
    protocol::parse_request(
        json!({"kinds": ["codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": deadline_ms})
            .to_string()
            .as_bytes(),
    )
    .unwrap()
}

/// One Codex session: its header, then `turns` token counts (cumulative), each after a filler line
/// of `filler` bytes standing in for the conversation, ten seconds apart.
fn lines(turns: u64, filler: usize, model: &str) -> impl Iterator<Item = String> + '_ {
    let head = vec![
        json!({"timestamp": "2026-11-03T03:38:31Z", "type": "session_meta",
               "payload": {"id": SESSION, "model_provider": "openai", "cwd": "/home/u/proj"}})
        .to_string(),
        json!({"timestamp": "2026-11-03T03:38:31Z", "type": "turn_context", "payload": {"model": model}}).to_string(),
    ];
    let pad = "x".repeat(filler);
    head.into_iter().chain((1..=turns).flat_map(move |turn| {
        let at = 1_793_677_111_000i64 + (turn as i64) * 10_000;
        let stamp = chrono_like(at);
        [
            json!({"timestamp": stamp, "type": "response_item", "payload": {"type": "message", "content": pad}})
                .to_string(),
            json!({"timestamp": stamp, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": turn * 1000, "cached_input_tokens": turn * 900,
                                      "output_tokens": turn * 10, "reasoning_output_tokens": 0},
                "last_token_usage": {"input_tokens": 1000, "cached_input_tokens": 900,
                                     "output_tokens": 10, "reasoning_output_tokens": 0}}}})
            .to_string(),
        ]
    }))
}

/// ISO 8601 UTC with milliseconds, without a date crate.
fn chrono_like(epoch_ms: i64) -> String {
    let secs = epoch_ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        epoch_ms.rem_euclid(1000)
    )
}

/// A single-frame zstd log, as Codex writes them; `pledged` puts the decoded size in its header.
fn write_log(home: &Path, turns: u64, filler: usize, model: &str, pledged: bool) -> (PathBuf, u64) {
    let path = home.join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let decoded: u64 = lines(turns, filler, model).map(|l| l.len() as u64 + 1).sum();
    let mut encoder = zstd::stream::write::Encoder::new(fs::File::create(&path).unwrap(), 1).unwrap();
    if pledged {
        encoder.set_pledged_src_size(Some(decoded)).unwrap();
    }
    for line in lines(turns, filler, model) {
        encoder.write_all(line.as_bytes()).unwrap();
        encoder.write_all(b"\n").unwrap();
    }
    encoder.finish().unwrap();
    (path, decoded)
}

#[derive(Default, Debug, PartialEq)]
struct Totals {
    hours: BTreeMap<(String, String), [u64; 5]>,
    sessions: [u64; 5],
}

fn add(totals: &mut Totals, answer: &Value) {
    for row in answer["rows"].as_array().unwrap() {
        let cell = totals
            .hours
            .entry((row["h"].as_str().unwrap().into(), row["m"].as_str().unwrap().into()))
            .or_default();
        for (i, key) in ["i", "o", "cr", "cw", "n"].iter().enumerate() {
            cell[i] += row[*key].as_u64().unwrap();
        }
    }
    for row in answer["srows"].as_array().unwrap() {
        for (i, key) in ["i", "o", "cr", "cw", "n"].iter().enumerate() {
            totals.sessions[i] += row[*key].as_u64().unwrap();
        }
    }
}

struct Calls {
    totals: Totals,
    calls: usize,
    unfinished: Vec<Value>,
    prints: Map<String, Value>,
}

/// Call the scanner until the log is read to its end, merging as the server does: an answer whose
/// print has `readFrom` adds to the file's rows, any other replaces them.
fn read_in_calls(home: &Path, line_budget: Option<u64>, budget: f64, mut prints: Map<String, Value>) -> Calls {
    let mut totals = Totals::default();
    let mut unfinished = Vec::new();
    for calls in 1..=100_000 {
        let mut ask = request();
        ask.fingerprints = json!({ "codex": prints }).as_object().unwrap().clone();
        ask.line_budget = line_budget;
        ask.budget = budget;
        let answer = protocol::scan(&ask, home, &env(home));
        // The saved place carries no identifier: the raw session id never leaves the computer.
        assert!(!answer.to_string().contains(SESSION));
        let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
        for (key, print) in &fresh {
            match print.get("readFrom").and_then(Value::as_u64) {
                Some(from) => assert_eq!(
                    prints.get(key).and_then(|p| p["readThrough"].as_u64()),
                    Some(from),
                    "a resumed answer starts where the last one stopped"
                ),
                None => totals = Totals::default(),
            }
            prints.insert(key.clone(), print.clone());
        }
        add(&mut totals, &answer);
        if let Some(list) = answer["kinds"]["codex"]["unfinished"].as_array() {
            unfinished.extend(list.iter().cloned());
        }
        if !fresh.is_empty() && fresh.values().all(|p| p.get("readThrough").is_none()) {
            return Calls {
                totals,
                calls,
                unfinished,
                prints,
            };
        }
    }
    panic!("the log was never read to its end");
}

#[test]
fn a_resumed_archive_prepares_one_private_seekable_copy() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = Env::from([
        ("HOME".to_string(), home.path().to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned()),
    ]);
    let (_, decoded) = write_log(home.path(), 120, 16_000, "gpt-6.1-sol", true);
    let mut ask = request();
    ask.line_budget = Some(25);
    let first = protocol::scan_persistent(&ask, home.path(), &env);
    let first_prints = &first["kinds"]["codex"]["fingerprints"];
    ask.fingerprints = json!({"codex":first_prints}).as_object().unwrap().clone();
    let second = protocol::scan_persistent(&ask, home.path(), &env);
    let prints = second["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    let print = prints.values().next().unwrap();
    let from = print["readFrom"].as_u64().expect("resume");
    let through = print["readThrough"].as_u64().expect("still partial");
    assert!(through > from && through < decoded);
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    let copies: Vec<_> = fs::read_dir(cache)
        .expect("decoded archive")
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(copies.len(), 1);
    let saved = fs::metadata(&copies[0]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(saved.permissions().mode() & 0o777, 0o600);
    }
    let identity = aac_usage::fsx::identity(&copies[0]).expect("cache file identity");
    assert!(saved.len() >= decoded);

    ask.fingerprints = json!({"codex":prints}).as_object().unwrap().clone();
    let third = protocol::scan_persistent(&ask, home.path(), &env);
    let prints = third["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    let print = prints.values().next().unwrap();
    assert_eq!(print["readFrom"], through);
    assert!(print["readThrough"].as_u64().unwrap() > through);
    assert_eq!(
        aac_usage::fsx::identity(&copies[0]),
        Some(identity),
        "the archive was decoded again"
    );
}

#[test]
fn decoded_copy_is_removed_after_a_warm_read_finishes() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    write_log(home.path(), 120, 16_000, "gpt-6.1-sol", true);
    let mut prints = Map::new();
    let mut totals = Totals::default();
    for _ in 0..2 {
        assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    }

    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    assert_ne!(saved_through(&prints) % 32, 0);
    assert!(persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, None).0);
    assert_eq!(totals.sessions[4], 120);
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 0, "completed copy remains");
}

#[test]
fn deleted_archive_loses_its_decoded_copy_without_another_resume() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let (source, _) = write_log(home.path(), 120, 16_000, "gpt-6.1-sol", true);
    let mut prints = Map::new();
    let mut totals = Totals::default();
    for _ in 0..2 {
        assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    }

    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    fs::remove_file(source).unwrap();
    let mut ask = protocol::parse_request(br#"{"kinds":["claude"],"minDateMs":1790000000000}"#).unwrap();
    ask.line_budget = Some(0);
    protocol::scan_persistent(&ask, home.path(), &env);
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 0, "deleted archive copy remains");
}

#[test]
fn a_corrupted_archive_invents_no_usage_and_reports_partial() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = Env::from([
        ("HOME".to_string(), home.path().to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned()),
    ]);
    let (path, _) = write_log(home.path(), 120, 16_000, "gpt-6.1-sol", true);
    let mut ask = request();
    ask.line_budget = Some(25);
    let first = protocol::scan_persistent(&ask, home.path(), &env);
    ask.fingerprints = json!({"codex": &first["kinds"]["codex"]["fingerprints"]})
        .as_object()
        .unwrap()
        .clone();
    // The resumed scan prepares the seekable decoded copy of the good archive.
    let second = protocol::scan_persistent(&ask, home.path(), &env);
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1, "copy prepared");

    // The archive is destroyed in place, keeping its size and mtime so the saved resume
    // point is still offered. The next resumed scan must refuse it honestly: no rows
    // invented from the stale copy, the kind reports partial, the copy is dropped.
    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    let len = fs::metadata(&path).unwrap().len() as usize;
    let garbage: Vec<u8> = b"not a zstd archive at all, just damaged bytes"
        .iter()
        .cycle()
        .take(len)
        .cloned()
        .collect();
    fs::write(&path, garbage).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    ask.fingerprints = json!({"codex": &second["kinds"]["codex"]["fingerprints"]})
        .as_object()
        .unwrap()
        .clone();
    let third = protocol::scan_persistent(&ask, home.path(), &env);
    let mut totals = Totals::default();
    add(&mut totals, &third);
    assert_eq!(totals, Totals::default(), "no usage invented: {third}");
    assert_eq!(third["kinds"]["codex"]["partial"], true, "{third}");
    // The rewrite changed the print's head/tail, so no resume is offered and the decoded
    // cache is never consulted on this path: the stale copy stays on disk, unserved,
    // until the cache's eight-entry eviction reaches it. Reuse is impossible without a
    // whole-archive fingerprint match (the unit tests in read/decoded.rs cover the
    // resume-offered path, where the copy is dropped and rebuilt).
}

/// `lines` with a caller-chosen starting instant, so two logs can differ only in their
/// timestamps (same decoded byte lengths, different usage hours).
fn lines_at(base_ms: i64, turns: u64, filler: usize, model: &str) -> Vec<String> {
    let mut out = vec![
        json!({"timestamp": chrono_like(base_ms), "type": "session_meta",
               "payload": {"id": SESSION, "model_provider": "openai", "cwd": "/home/u/proj"}})
        .to_string(),
        json!({"timestamp": chrono_like(base_ms), "type": "turn_context", "payload": {"model": model}}).to_string(),
    ];
    let pad = "x".repeat(filler);
    for turn in 1..=turns {
        let stamp = chrono_like(base_ms + (turn as i64) * 10_000);
        out.push(
            json!({"timestamp": stamp, "type": "response_item", "payload": {"type": "message", "content": pad}})
                .to_string(),
        );
        out.push(
            json!({"timestamp": stamp, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": turn * 1000, "cached_input_tokens": turn * 900,
                                      "output_tokens": turn * 10, "reasoning_output_tokens": 0},
                "last_token_usage": {"input_tokens": 1000, "cached_input_tokens": 900,
                                     "output_tokens": 10, "reasoning_output_tokens": 0}}}})
            .to_string(),
        );
    }
    out
}

/// One zstd skippable frame: magic, little-endian size, payload. Decoders skip it, so it
/// pads an archive's edges without adding decoded bytes.
fn skippable(fill: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + fill.len());
    frame.extend_from_slice(&0x184d_2a50u32.to_le_bytes());
    frame.extend_from_slice(&(fill.len() as u32).to_le_bytes());
    frame.extend_from_slice(fill);
    frame
}

/// An archive whose first and last bytes never reach the inner log frame: the resume
/// print's 256-byte head/tail samples and the decoded copy's old 64 KiB edge samples are
/// identical whatever the inner frame holds. Total size is fixed by padding.
fn sandwiched_log(decoded: &[u8]) -> Vec<u8> {
    let inner = zstd::bulk::compress(decoded, 1).unwrap();
    const SLOT: usize = 65_536;
    assert!(inner.len() + 8 <= SLOT, "inner frame fits its slot");
    let mut archive = skippable(&vec![0u8; 70_000]);
    archive.extend_from_slice(&inner);
    archive.extend_from_slice(&skippable(&vec![0u8; SLOT - inner.len() - 8]));
    archive.extend_from_slice(&skippable(&vec![0u8; 70_000]));
    archive
}

/// REVIEW-r20 R20-3 end to end: an archive rewritten after the saved offset, between its
/// unchanged edges and at the same size and mtime, is offered a resume by the print gate;
/// the decoded copy must then be rebuilt from the new bytes, never served stale. Only a
/// hash of every compressed byte can tell the two archives apart. (A rewrite of the
/// already-read prefix is the next test: that one must restart instead.)
#[test]
fn an_interior_rewrite_resumes_from_current_bytes_not_the_saved_copy() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = Env::from([
        ("HOME".to_string(), home.path().to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned()),
    ]);
    let joined = |lines: &[String]| -> Vec<u8> {
        lines
            .iter()
            .flat_map(|line| [line.as_bytes(), b"\n".as_slice()])
            .flatten()
            .copied()
            .collect()
    };
    // Archive B agrees with A for its first 60 turns (well past the saved offset) and
    // moves the rest two hours later: the saved parser state stays valid, the copy does not.
    let a_lines = lines_at(1_793_677_111_000, 120, 16_000, "gpt-6.1-sol");
    let later = lines_at(1_793_677_111_000 + 2 * 3_600_000, 120, 16_000, "gpt-6.1-sol");
    let mut b_lines = a_lines.clone();
    for turn in 61..=120usize {
        let first = 2 + 2 * (turn - 1);
        b_lines[first] = later[first].clone();
        b_lines[first + 1] = later[first + 1].clone();
    }
    let decoded_a = joined(&a_lines);
    let decoded_b = joined(&b_lines);
    assert_eq!(decoded_a.len(), decoded_b.len());
    let archive_a = sandwiched_log(&decoded_a);
    let archive_b = sandwiched_log(&decoded_b);
    assert_eq!(archive_a.len(), archive_b.len());
    assert_eq!(&archive_a[..256], &archive_b[..256], "same print head");
    assert_eq!(
        &archive_a[archive_a.len() - 256..],
        &archive_b[archive_b.len() - 256..],
        "same print tail"
    );

    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &archive_a).unwrap();

    let mut prints: Map<String, Value> = Map::new();
    let mut totals = Totals::default();
    let step = |prints: &mut Map<String, Value>, totals: &mut Totals| -> bool {
        let mut ask = request();
        ask.fingerprints = json!({ "codex": prints.clone() }).as_object().unwrap().clone();
        ask.line_budget = Some(25);
        let answer = protocol::scan_persistent(&ask, home.path(), &env);
        assert!(!answer.to_string().contains(SESSION));
        let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
        for (key, print) in &fresh {
            match print.get("readFrom").and_then(Value::as_u64) {
                Some(from) => assert_eq!(
                    prints.get(key).and_then(|p| p["readThrough"].as_u64()),
                    Some(from),
                    "a resumed answer starts where the last one stopped"
                ),
                None => *totals = Totals::default(),
            }
            prints.insert(key.clone(), print.clone());
        }
        add(totals, &answer);
        !fresh.is_empty() && fresh.values().all(|p| p.get("readThrough").is_none())
    };

    // Two part-reads of archive A: the second prepares the seekable decoded copy.
    assert!(!step(&mut prints, &mut totals));
    assert!(!step(&mut prints, &mut totals));
    let counted_before = totals.sessions[4];
    assert!(
        counted_before > 0 && counted_before < 60,
        "the rewrite is after the saved offset"
    );
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1, "copy prepared");

    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, &archive_b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();

    for _ in 0..100 {
        if step(&mut prints, &mut totals) {
            break;
        }
    }
    assert_eq!(totals.sessions[4], 120, "every turn counted once: {totals:?}");
    let b_hour: u64 = totals
        .hours
        .iter()
        .filter(|((hour, _), _)| hour == "2026-11-03 05:00")
        .map(|(_, cell)| cell[4])
        .sum();
    assert_eq!(
        b_hour, 60,
        "turns after the rewrite come from the new archive, not the saved copy: {totals:?}"
    );
}

/// REVIEW-aac-agent16 Medium 1: the same interior rewrite, but the new archive's turn
/// context names a different model. The saved parser state (model, cumulative totals)
/// describes the old bytes, so a resume must be refused and the file read fresh: every
/// row then belongs to the new model. Serving the rebuilt copy with the old state would
/// attribute the resumed turns to the old model.
#[test]
fn an_interior_rewrite_of_the_model_restarts_with_a_clean_parser_state() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = Env::from([
        ("HOME".to_string(), home.path().to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned()),
    ]);
    let joined = |model: &str| -> Vec<u8> {
        lines_at(1_793_677_111_000, 120, 16_000, model)
            .iter()
            .flat_map(|line| [line.as_bytes(), b"\n".as_slice()])
            .flatten()
            .copied()
            .collect()
    };
    let archive_a = sandwiched_log(&joined("gpt-6.1-sol"));
    let archive_b = sandwiched_log(&joined("gpt-6.2-sol"));
    assert_eq!(archive_a.len(), archive_b.len());
    assert_eq!(&archive_a[..256], &archive_b[..256], "same print head");
    assert_eq!(
        &archive_a[archive_a.len() - 256..],
        &archive_b[archive_b.len() - 256..],
        "same print tail"
    );

    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &archive_a).unwrap();

    let mut prints: Map<String, Value> = Map::new();
    let mut totals = Totals::default();
    let step = |prints: &mut Map<String, Value>, totals: &mut Totals| -> bool {
        let mut ask = request();
        ask.fingerprints = json!({ "codex": prints.clone() }).as_object().unwrap().clone();
        ask.line_budget = Some(25);
        let answer = protocol::scan_persistent(&ask, home.path(), &env);
        let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
        for (key, print) in &fresh {
            match print.get("readFrom").and_then(Value::as_u64) {
                Some(from) => assert_eq!(
                    prints.get(key).and_then(|p| p["readThrough"].as_u64()),
                    Some(from),
                    "a resumed answer starts where the last one stopped"
                ),
                None => *totals = Totals::default(),
            }
            prints.insert(key.clone(), print.clone());
        }
        add(totals, &answer);
        !fresh.is_empty() && fresh.values().all(|p| p.get("readThrough").is_none())
    };

    assert!(!step(&mut prints, &mut totals));
    assert!(!step(&mut prints, &mut totals));
    assert!(totals.sessions[4] > 0 && totals.sessions[4] < 120);
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1, "copy prepared");

    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, &archive_b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();

    for _ in 0..100 {
        if step(&mut prints, &mut totals) {
            break;
        }
    }
    assert_eq!(totals.sessions[4], 120, "every turn counted once: {totals:?}");
    assert!(
        totals.hours.keys().all(|(_, model)| model == "gpt-6.2-sol"),
        "a changed archive restarts clean, so no row keeps the old model: {totals:?}"
    );
}

/// Medium 1 on the streaming path (no scan index, so no decoded copy): the discarded
/// prefix is hashed as it passes, and a rewrite of the already-read model line refuses
/// the saved state there too.
#[test]
fn a_streamed_resume_also_refuses_a_rewritten_prefix() {
    let home = tempfile::tempdir().unwrap();
    let joined = |model: &str| -> Vec<u8> {
        lines_at(1_793_677_111_000, 120, 16_000, model)
            .iter()
            .flat_map(|line| [line.as_bytes(), b"\n".as_slice()])
            .flatten()
            .copied()
            .collect()
    };
    let archive_a = sandwiched_log(&joined("gpt-6.1-sol"));
    let archive_b = sandwiched_log(&joined("gpt-6.2-sol"));
    assert_eq!(archive_a.len(), archive_b.len());

    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &archive_a).unwrap();

    let mut prints: Map<String, Value> = Map::new();
    let mut totals = Totals::default();
    let step = |prints: &mut Map<String, Value>, totals: &mut Totals| -> bool {
        let mut ask = request();
        ask.fingerprints = json!({ "codex": prints.clone() }).as_object().unwrap().clone();
        ask.line_budget = Some(25);
        let answer = protocol::scan(&ask, home.path(), &env(home.path()));
        let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
        for (key, print) in &fresh {
            match print.get("readFrom").and_then(Value::as_u64) {
                Some(from) => assert_eq!(
                    prints.get(key).and_then(|p| p["readThrough"].as_u64()),
                    Some(from),
                    "a resumed answer starts where the last one stopped"
                ),
                None => *totals = Totals::default(),
            }
            prints.insert(key.clone(), print.clone());
        }
        add(totals, &answer);
        !fresh.is_empty() && fresh.values().all(|p| p.get("readThrough").is_none())
    };

    assert!(!step(&mut prints, &mut totals));
    assert!(!step(&mut prints, &mut totals));
    assert!(totals.sessions[4] > 0 && totals.sessions[4] < 120);

    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, &archive_b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();

    for _ in 0..100 {
        if step(&mut prints, &mut totals) {
            break;
        }
    }
    assert_eq!(totals.sessions[4], 120, "every turn counted once: {totals:?}");
    assert!(
        totals.hours.keys().all(|(_, model)| model == "gpt-6.2-sol"),
        "a streamed resume also restarts clean on a rewritten prefix: {totals:?}"
    );
}

/// `sandwiched_log` written to a file with a 1 GiB skippable tail instead of a vector.
fn write_giant_sandwiched(path: &Path, decoded: &[u8]) {
    let inner = zstd::bulk::compress(decoded, 1).unwrap();
    const SLOT: usize = 65_536;
    assert!(inner.len() + 8 <= SLOT, "inner frame fits its slot");
    let mut file = fs::File::create(path).unwrap();
    file.write_all(&skippable(&vec![0u8; 70_000])).unwrap();
    file.write_all(&inner).unwrap();
    file.write_all(&skippable(&vec![0u8; SLOT - inner.len() - 8])).unwrap();
    file.write_all(&0x184d_2a50u32.to_le_bytes()).unwrap();
    file.write_all(&(1u32 << 30).to_le_bytes()).unwrap();
    let zeros = [0u8; 1 << 20];
    for _ in 0..1024 {
        file.write_all(&zeros).unwrap();
    }
}

/// One persistent scan step at a caller-chosen deadline, merging as the server does.
fn persistent_step(
    home: &Path,
    env: &Env,
    prints: &mut Map<String, Value>,
    totals: &mut Totals,
    deadline_ms: u64,
    line_budget: Option<u64>,
) -> (bool, Duration) {
    let mut ask = request_deadline(deadline_ms);
    ask.fingerprints = json!({ "codex": prints.clone() }).as_object().unwrap().clone();
    ask.line_budget = line_budget;
    let start = Instant::now();
    let answer = protocol::scan_persistent(&ask, home, env);
    let elapsed = start.elapsed();
    assert_ne!(answer["stalled"], true, "scan stalled: {answer}");
    let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
    for (key, print) in &fresh {
        match print.get("readFrom").and_then(Value::as_u64) {
            Some(from) => assert_eq!(
                prints.get(key).and_then(|p| p["readThrough"].as_u64()),
                Some(from),
                "a resumed answer starts where the last one stopped"
            ),
            None => *totals = Totals::default(),
        }
        prints.insert(key.clone(), print.clone());
    }
    add(totals, &answer);
    let done = !fresh.is_empty() && fresh.values().all(|p| p.get("readThrough").is_none());
    (done, elapsed)
}

fn saved_through(prints: &Map<String, Value>) -> u64 {
    prints
        .values()
        .next()
        .and_then(|print| print["readThrough"].as_u64())
        .unwrap_or_else(|| panic!("checkpoint in {prints:?}"))
}

fn persistent_env(home: &Path, ccs: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned()),
    ])
}

/// REVIEW-aac-codex-decoded Finding 2: a resumed scan of a 1 GiB archive at the shortest
/// supported deadline must stop inside that deadline and still make progress. Cache
/// work that runs to its own 1 s allowance and then extends the collector deadline
/// overshoots `deadlineMs` by up to a second (and trips the binary watchdog).
#[test]
fn a_giant_archive_resume_stops_inside_a_one_second_deadline() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let decoded: Vec<u8> = lines_at(1_793_677_111_000, 120, 16_000, "gpt-6.1-sol")
        .iter()
        .flat_map(|line| [line.as_bytes(), b"\n".as_slice()])
        .flatten()
        .copied()
        .collect();
    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_giant_sandwiched(&path, &decoded);

    let mut prints = Map::new();
    let mut totals = Totals::default();
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    let before = saved_through(&prints);
    let counted = totals.sessions[4];

    let (done, elapsed) = persistent_step(home.path(), &env, &mut prints, &mut totals, 1_000, None);
    assert!(
        elapsed <= Duration::from_millis(1_250),
        "a 1000 ms scan must stop at its deadline, took {elapsed:?}"
    );
    assert!(
        done || saved_through(&prints) > before,
        "the resumed scan made progress"
    );
    assert!(totals.sessions[4] > counted, "new turns were counted: {totals:?}");
}

/// A single-frame log whose filler barely compresses, so decoding or hashing the whole
/// archive takes seconds in a debug build: `turns` x 32 KiB of pseudo-random filler.
fn write_big_single_frame(path: &Path, turns: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut encoder = zstd::stream::write::Encoder::new(fs::File::create(path).unwrap(), 1).unwrap();
    let base_ms = 1_793_677_111_000i64;
    for line in [
        json!({"timestamp": chrono_like(base_ms), "type": "session_meta",
               "payload": {"id": SESSION, "model_provider": "openai", "cwd": "/home/u/proj"}})
        .to_string(),
        json!({"timestamp": chrono_like(base_ms), "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
            .to_string(),
    ] {
        encoder.write_all(line.as_bytes()).unwrap();
        encoder.write_all(b"\n").unwrap();
    }
    let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/";
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for turn in 1..=turns {
        let stamp = chrono_like(base_ms + (turn as i64) * 10_000);
        let filler: String = (0..32_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                alphabet[((state >> 11) % 64) as usize] as char
            })
            .collect();
        for line in [
            json!({"timestamp": stamp, "type": "response_item", "payload": {"type": "message", "content": filler}})
                .to_string(),
            json!({"timestamp": stamp, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": turn * 1000, "cached_input_tokens": turn * 900,
                                      "output_tokens": turn * 10, "reasoning_output_tokens": 0},
                "last_token_usage": {"input_tokens": 1000, "cached_input_tokens": 900,
                                     "output_tokens": 10, "reasoning_output_tokens": 0}}}})
            .to_string(),
        ] {
            encoder.write_all(line.as_bytes()).unwrap();
            encoder.write_all(b"\n").unwrap();
        }
    }
    encoder.finish().unwrap();
}

/// Finding 2 on an ordinary single-frame log at 2000 ms: whole-archive cache work on
/// the resume must stay inside the scan's own deadline (leaving streaming the rest),
/// not run a full allowance first and push the collector deadline out by that much.
#[test]
fn a_big_single_frame_resume_stops_inside_a_two_second_deadline() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    write_big_single_frame(&path, 2_000);

    let mut prints = Map::new();
    let mut totals = Totals::default();
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    let before = saved_through(&prints);
    let counted = totals.sessions[4];

    let (done, elapsed) = persistent_step(home.path(), &env, &mut prints, &mut totals, 2_000, None);
    assert!(
        elapsed <= Duration::from_millis(2_250),
        "a 2000 ms scan must stop at its deadline, took {elapsed:?}"
    );
    assert!(
        done || saved_through(&prints) > before,
        "the resumed scan made progress"
    );
    assert!(totals.sessions[4] > counted, "new turns were counted: {totals:?}");
}

#[test]
fn a_single_frame_log_is_read_across_calls_without_counting_twice() {
    let home = tempfile::tempdir().unwrap();
    let (_, decoded) = write_log(home.path(), 600, 2_000, "gpt-6.1-sol", true);
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    assert_eq!(whole.calls, 1);
    assert_eq!(whole.totals.sessions[4], 600);

    let parts = read_in_calls(home.path(), Some(97), 60.0, Map::new());
    assert!(parts.calls > 10, "cut into many calls: {}", parts.calls);
    assert_eq!(parts.totals, whole.totals);

    // While part-read, the log is named by its time and session key, never its conversation id
    // (FIX-ROUND-BIG 18), with how far it got.
    let first = &parts.unfinished[0];
    assert_eq!(first["name"], aac_usage::util::display_name(Path::new(NAME)));
    assert!(!first["name"].as_str().unwrap().contains("01a19f7c"));
    assert_eq!(first["decodedBytes"], decoded);
    assert_eq!(first["reason"], "deadline");
    let throughs: Vec<u64> = parts
        .unfinished
        .iter()
        .map(|u| u["readThroughBytes"].as_u64().unwrap())
        .collect();
    assert!(throughs.windows(2).all(|w| w[0] < w[1]), "each call reads further");
    assert!(!parts.unfinished.iter().any(|u| u.to_string().contains(SESSION)));
}

#[test]
fn a_plain_log_resumes_by_seeking() {
    let home = tempfile::tempdir().unwrap();
    let path = home
        .path()
        .join(".codex/sessions/2026/11/03")
        .join(NAME.trim_end_matches(".zst"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = lines(300, 500, "gpt-6.1-sol").map(|l| l + "\n").collect();
    fs::write(&path, text).unwrap();
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    let parts = read_in_calls(home.path(), Some(41), 60.0, Map::new());
    // The whole file, pinned: `i`/`o`/`cr`/`cw`/`n` over 300 turns of 500 filler bytes, in the two hours
    // the log spans. Both sides of the comparison below come from this one reader, so without these a
    // reader that halved an uncompressed log's tokens would agree with itself and stay green.
    assert_eq!(whole.totals.sessions, [30_000, 3_000, 270_000, 0, 300]);
    assert_eq!(whole.totals.hours.len(), 2, "{:?}", whole.totals.hours);
    for (hour, cell) in [
        ("2026-11-03 03:00", [12_800, 1_280, 115_200, 0, 128]),
        ("2026-11-03 04:00", [17_200, 1_720, 154_800, 0, 172]),
    ] {
        let key = (hour.to_string(), "gpt-6.1-sol".to_string());
        assert_eq!(whole.totals.hours.get(&key), Some(&cell), "{hour}");
    }
    assert!(parts.calls > 10);
    assert_eq!(parts.totals, whole.totals);
}

#[test]
fn a_log_that_changed_after_a_partial_read_is_read_again_whole() {
    let home = tempfile::tempdir().unwrap();
    write_log(home.path(), 200, 1_000, "gpt-6.1-sol", true);
    let mut ask = request();
    ask.line_budget = Some(50);
    let answer = protocol::scan(&ask, home.path(), &env(home.path()));
    let prints = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
    assert!(prints.values().any(|p| p.get("readThrough").is_some()));
    // Rewritten (a different model, so a different size and head): the old place means nothing.
    write_log(home.path(), 210, 1_000, "gpt-6.2-sol", true);
    let mut again = request();
    again.fingerprints = json!({ "codex": prints }).as_object().unwrap().clone();
    let answer = protocol::scan(&again, home.path(), &env(home.path()));
    let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    assert!(
        fresh
            .values()
            .all(|p| p.get("readFrom").is_none() && p.get("readThrough").is_none())
    );
    assert!(
        answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["m"] == "gpt-6.2-sol")
    );
}

#[test]
fn a_saved_place_past_the_end_reads_the_log_whole() {
    let home = tempfile::tempdir().unwrap();
    write_log(home.path(), 100, 500, "gpt-6.1-sol", true);
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    // A print that matches the file but claims a place past its decoded end.
    let mut prints = whole.prints.clone();
    for print in prints.values_mut() {
        print["readThrough"] = json!(1u64 << 40);
        print["readState"] = json!({});
    }
    let again = read_in_calls(home.path(), None, 60.0, prints);
    // Pinned whole-file totals (100 turns), so the comparison below is not the reader agreeing with itself.
    assert_eq!(whole.totals.sessions, [10_000, 1_000, 90_000, 0, 100]);
    let hour = ("2026-11-03 03:00".to_string(), "gpt-6.1-sol".to_string());
    assert_eq!(whole.totals.hours.get(&hour), Some(&[10_000, 1_000, 90_000, 0, 100]));
    assert_eq!(again.totals, whole.totals);
}

#[test]
fn a_saved_place_for_another_session_reads_the_log_whole() {
    let home = tempfile::tempdir().unwrap();
    write_log(home.path(), 120, 500, "gpt-6.1-sol", true);
    let mut ask = request();
    ask.line_budget = Some(60);
    let answer = protocol::scan(&ask, home.path(), &env(home.path()));
    let mut prints = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
    for print in prints.values_mut() {
        assert!(print["readState"]["sessionDigest"].is_string());
        print["readState"]["sessionDigest"] = json!("0000000000000000");
    }
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    let again = read_in_calls(home.path(), None, 60.0, prints);
    // Pinned whole-file totals (120 turns), so the comparison below is not the reader agreeing with itself.
    assert_eq!(whole.totals.sessions, [12_000, 1_200, 108_000, 0, 120]);
    let hour = ("2026-11-03 03:00".to_string(), "gpt-6.1-sol".to_string());
    assert_eq!(whole.totals.hours.get(&hour), Some(&[12_000, 1_200, 108_000, 0, 120]));
    assert_eq!(again.calls, 1);
    assert_eq!(again.totals, whole.totals);
}

#[test]
fn display_names_drop_conversation_ids() {
    // FIX-ROUND-BIG 18: a rollout is named by its time and the contract's session key; any other
    // log by a digest of its name. No part of a file name past what is checked ever leaves.
    let id = &NAME["rollout-2026-11-03T03-38-31-".len()..NAME.len() - ".jsonl.zst".len()];
    let key = aac_usage::util::session_key("codex", Some(id)).unwrap();
    assert_eq!(
        aac_usage::util::display_name(Path::new(NAME)),
        format!("rollout-2026-11-03T03-38-31-{key}.jsonl.zst")
    );
    for (name, extension) in [
        (
            "2026-09-26T05-39-12-615Z_01a0dc39-8667-7224-b0cb-6f3aaeabc153.jsonl",
            ".jsonl",
        ),
        // Astra M11: a retained, renamed rollout whose id is not a UUID.
        ("rollout-2026-11-11T12-00-00-private-session-handle.jsonl", ".jsonl"),
        ("rollout-\u{e9}\u{e9}-2026.jsonl.zst", ".jsonl.zst"),
    ] {
        let shown = aac_usage::util::display_name(Path::new(name));
        let digest = shown
            .strip_prefix("log-")
            .and_then(|rest| rest.strip_suffix(extension))
            .unwrap_or_else(|| panic!("{shown}"));
        assert!(
            digest.len() == 12 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
            "{shown}"
        );
    }
}

/// The unbounded frame the ignored gigabyte test covers, at a size a normal run can afford: one frame
/// of ~100 MB decoded, past any buffer the reader would otherwise hold. It must still be read to its end in
/// one call -- a size cap anywhere on the streaming path shows up here as lost turns.
#[test]
fn a_single_large_frame_is_read_to_its_end_without_a_size_cap() {
    let home = tempfile::tempdir().unwrap();
    let (path, decoded) = write_log(home.path(), 1_000, 100_000, "gpt-6.1-sol", false);
    assert!(decoded > 80_000_000, "decoded {decoded}");
    assert!(fs::metadata(&path).unwrap().len() < 50_000_000);
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    assert_eq!(whole.calls, 1, "one pass over one frame");
    assert_eq!(whole.totals.sessions[4], 1_000, "every turn in the frame is counted");
    assert!(whole.unfinished.is_empty(), "the frame is finished, not left part-read");
}

/// Several GB decoded in one frame: read whole with no size cap, then cut every 4,001 lines so each
/// call decodes and discards up to 3 GB before reading on. `cargo test --release -- --ignored`
/// (Nas1: 1.7 s whole, 15 calls in 3.4 s cut).
#[test]
#[ignore]
fn a_multi_gigabyte_single_frame_log_is_read_to_its_end() {
    let home = tempfile::tempdir().unwrap();
    // 30,000 turns of 100 KB filler: about 3 GB decoded, a few MB on disk.
    let (path, decoded) = write_log(home.path(), 30_000, 100_000, "gpt-6.1-sol", false);
    assert!(decoded > 3_000_000_000, "decoded {decoded}");
    assert!(fs::metadata(&path).unwrap().len() < 200_000_000);
    // Read whole, with no size cap.
    let started = std::time::Instant::now();
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    assert_eq!(whole.totals.sessions[4], 30_000);
    assert_eq!(whole.totals.sessions[0], 30_000 * 100);
    eprintln!(
        "whole: {} call(s), {:.1} s, {decoded} bytes decoded",
        whole.calls,
        started.elapsed().as_secs_f64()
    );
    // Cut every 4,001 lines: each call decodes and discards a prefix of up to 3 GB, then reads on.
    let started = std::time::Instant::now();
    let parts = read_in_calls(home.path(), Some(4_001), 60.0, Map::new());
    assert!(parts.calls > 10);
    assert_eq!(parts.totals, whole.totals);
    let deepest = parts
        .unfinished
        .iter()
        .filter_map(|u| u["readThroughBytes"].as_u64())
        .max()
        .unwrap();
    assert!(deepest > 2_500_000_000, "resumed past 2.5 GB: {deepest}");
    eprintln!(
        "resumed: {} calls, {:.1} s, deepest place {deepest}",
        parts.calls,
        started.elapsed().as_secs_f64()
    );
}

static LARGE_DEADLINE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Write a realistic ~223 MB decoded / ~45-55 MB compressed single-frame Codex archive
/// (55,000 turns of semi-random ASCII filler, under the 256 MiB decoded-cache cap).
#[cfg(not(debug_assertions))]
fn write_223mb_fixture(path: &Path) -> u64 {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut encoder = zstd::stream::write::Encoder::new(fs::File::create(path).unwrap(), 1).unwrap();
    let base_ms = 1_793_677_111_000i64;
    let mut decoded = 0u64;
    let head = [
        json!({"timestamp": chrono_like(base_ms), "type": "session_meta",
               "payload": {"id": SESSION, "model_provider": "openai", "cwd": "/home/u/proj"}})
        .to_string(),
        json!({"timestamp": chrono_like(base_ms), "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
            .to_string(),
    ];
    for line in head {
        encoder.write_all(line.as_bytes()).unwrap();
        encoder.write_all(b"\n").unwrap();
        decoded += line.len() as u64 + 1;
    }
    // 2 MiB pseudo-random ASCII ring buffer so slices compress realistically (~4:1)
    // without spending seconds generating per-byte RNG output in debug builds.
    let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/";
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut ring = vec![0u8; 2 * 1024 * 1024];
    for chunk in ring.as_chunks_mut::<8>().0 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        for (j, byte) in chunk.iter_mut().enumerate() {
            *byte = alphabet[((state >> (j * 8)) & 63) as usize];
        }
    }
    let mask = ring.len() - 4096;
    let mut line_buf = Vec::with_capacity(4096);
    for turn in 1..=55_000u64 {
        let stamp = chrono_like(base_ms + (turn as i64) * 10_000);
        let pos = ((turn as usize).wrapping_mul(1009)) & mask;
        let pad = std::str::from_utf8(&ring[pos..pos + 3600]).unwrap();
        line_buf.clear();
        write!(
            &mut line_buf,
            "{{\"timestamp\":\"{stamp}\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"content\":\"{pad}\"}}}}\n\
             {{\"timestamp\":\"{stamp}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\
             \"total_token_usage\":{{\"input_tokens\":{},\"cached_input_tokens\":{},\"output_tokens\":{},\"reasoning_output_tokens\":0}},\
             \"last_token_usage\":{{\"input_tokens\":1000,\"cached_input_tokens\":900,\"output_tokens\":10,\"reasoning_output_tokens\":0}}}}}}}}\n",
            turn * 1000,
            turn * 900,
            turn * 10
        )
        .unwrap();
        encoder.write_all(&line_buf).unwrap();
        decoded += line_buf.len() as u64;
    }
    encoder.finish().unwrap();
    decoded
}

/// Drive a persistent scan at `deadline_ms` until EOF, asserting every scan stops inside
/// its deadline, never stalls, and strictly advances `readThrough` (no zero-progress livelock).
#[cfg(not(debug_assertions))]
fn drive_to_eof(fixture: &Path, deadline_ms: u64, cache_enabled: bool) -> (Totals, usize, Duration) {
    let home = tempfile::tempdir().unwrap();
    let log_path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(log_path.parent().unwrap()).unwrap();
    fs::hard_link(fixture, &log_path).unwrap();
    let ccs = home.path().join("test-ccs");
    if cache_enabled {
        fs::create_dir(&ccs).unwrap();
    } else {
        fs::write(&ccs, b"not a directory").unwrap();
    }
    let env = persistent_env(home.path(), &ccs);
    let mut prints = Map::new();
    let mut totals = Totals::default();
    let started = Instant::now();
    for scan in 1..=200 {
        let prev = prints
            .values()
            .next()
            .and_then(|p| p["readThrough"].as_u64())
            .unwrap_or(0);
        let (done, elapsed) = persistent_step(home.path(), &env, &mut prints, &mut totals, deadline_ms, None);
        assert!(
            elapsed <= Duration::from_millis(deadline_ms + 500),
            "scan {scan} overshot deadlineMs={deadline_ms}: {elapsed:?}"
        );
        if done {
            return (totals, scan, started.elapsed());
        }
        let next = prints
            .values()
            .next()
            .and_then(|p| p["readThrough"].as_u64())
            .unwrap_or(0);
        assert!(
            next > prev,
            "scan {scan} made zero progress at deadlineMs={deadline_ms} (stalled at offset {prev}, elapsed {elapsed:?})"
        );
    }
    panic!("fixture did not finish within 200 scans at deadlineMs={deadline_ms}");
}

/// REVIEW-aac-codex-decoded-3: a 223 MB decoded single-frame archive must make progress on
/// every scan at deadlineMs 1000 and 2000, finish cleanly, and match a plain read's hour totals.
#[cfg(not(debug_assertions))]
#[test]
fn a_223mb_archive_finishes_at_1000ms_and_2000ms_matching_clean_read() {
    let _guard = LARGE_DEADLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let work = tempfile::tempdir().unwrap();
    let fixture = work.path().join("fixture-223mb.jsonl.zst");
    let decoded = write_223mb_fixture(&fixture);
    assert!(
        decoded > 210_000_000 && decoded < 256 * 1024 * 1024,
        "decoded={decoded}"
    );

    let (clean, _, _) = drive_to_eof(&fixture, 60_000, false);
    assert_eq!(clean.sessions[4], 55_000);

    for deadline_ms in [1_000, 2_000] {
        let (totals, scans, elapsed) = drive_to_eof(&fixture, deadline_ms, true);
        assert_eq!(
            totals, clean,
            "223 MB totals mismatch at deadlineMs={deadline_ms} ({scans} scans, {elapsed:?})"
        );
    }

    // Force a deep checkpoint (>150 MB) and verify warm O(1) resume completes the tail quickly
    // even on fast CPUs where an unbudgeted scan 1 might finish in one pass.
    let home = tempfile::tempdir().unwrap();
    let log_path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(log_path.parent().unwrap()).unwrap();
    fs::hard_link(&fixture, &log_path).unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let mut prints = Map::new();
    let mut totals = Totals::default();
    // Cut at 80,000 lines (~40,000 turns, ~162 MB decoded).
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(80_000)).0);
    let deep_skip = saved_through(&prints);
    assert!(deep_skip > 150_000_000, "deep checkpoint at {deep_skip}");
    // Scan 2 prepares the decoded copy and advances 1,000 lines (emitting archiveBind).
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(1_000)).0);
    let after_prepare = saved_through(&prints);
    assert!(after_prepare > deep_skip);
    // Scan 3 uses warm O(1) seek at >160 MB inside deadlineMs=1000 and must advance cleanly.
    let mut scan = 2;
    loop {
        scan += 1;
        let prev = saved_through(&prints);
        let (done, elapsed) = persistent_step(home.path(), &env, &mut prints, &mut totals, 1_000, None);
        assert!(
            elapsed <= Duration::from_millis(1_500),
            "deep warm resume scan {scan} overshot 1000 ms: {elapsed:?}"
        );
        if done {
            break;
        }
        let next = saved_through(&prints);
        assert!(
            next > prev,
            "deep warm resume scan {scan} stalled at {prev} ({elapsed:?})"
        );
        assert!(scan < 50, "deep warm resume took too many scans");
    }
    assert_eq!(totals, clean, "deep warm resume totals match clean read");
}

/// REVIEW-aac-codex-decoded-3: a 1 GiB archive (223 MB decoded + 1 GiB sparse skippable tail)
/// must make progress on every scan at deadlineMs 1000 and 2000, never repeatedly stall
/// re-preparing a cold cache, and match a plain read's hour totals.
#[cfg(not(debug_assertions))]
#[test]
fn a_1gib_archive_finishes_at_1000ms_and_2000ms_matching_clean_read() {
    let _guard = LARGE_DEADLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let work = tempfile::tempdir().unwrap();
    let fixture = work.path().join("fixture-1gib.jsonl.zst");
    let decoded = write_223mb_fixture(&fixture);
    assert!(
        decoded > 210_000_000 && decoded < 256 * 1024 * 1024,
        "decoded={decoded}"
    );
    let base_len = fs::metadata(&fixture).unwrap().len();
    {
        let mut f = fs::OpenOptions::new().append(true).open(&fixture).unwrap();
        f.write_all(&0x184d_2a50u32.to_le_bytes()).unwrap();
        f.write_all(&(1u32 << 30).to_le_bytes()).unwrap();
        f.set_len(base_len + 8 + (1u64 << 30)).unwrap();
    }
    assert!(fs::metadata(&fixture).unwrap().len() > 1u64 << 30);

    let (clean, _, _) = drive_to_eof(&fixture, 60_000, false);
    assert_eq!(clean.sessions[4], 55_000);

    for deadline_ms in [1_000, 2_000] {
        let (totals, scans, elapsed) = drive_to_eof(&fixture, deadline_ms, true);
        assert_eq!(
            totals, clean,
            "1 GiB totals mismatch at deadlineMs={deadline_ms} ({scans} scans, {elapsed:?})"
        );
    }
}

/// Warm decoded-copy resume reads only the new part past `readThrough` (never re-hashing
/// the entire decoded prefix), and still detects a middle rewrite after warm O(1) reuse.
#[test]
fn a_warm_copy_resumes_in_place_and_still_detects_middle_rewrite() {
    // The large tests also take the midstate path; the probe below counts this test's own.
    let _guard = LARGE_DEADLINE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let joined = |model: &str| -> Vec<u8> {
        lines_at(1_793_677_111_000, 120, 16_000, model)
            .iter()
            .flat_map(|line| [line.as_bytes(), b"\n".as_slice()])
            .flatten()
            .copied()
            .collect()
    };
    let archive_a = sandwiched_log(&joined("gpt-6.1-sol"));
    let archive_b = sandwiched_log(&joined("gpt-6.2-sol"));
    assert_eq!(archive_a.len(), archive_b.len());

    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &archive_a).unwrap();

    let mut prints = Map::new();
    let mut totals = Totals::default();
    // Scan 1: cold streaming cut. Scan 2: prepares .bin copy. Scan 3: warm O(1) seek reuse.
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    let copy_path = fs::read_dir(&cache).unwrap().next().unwrap().unwrap().path();
    let copy_id = aac_usage::fsx::identity(&copy_path).expect("copy identity");
    let through_2 = saved_through(&prints);
    assert_ne!(through_2 % 32, 0, "the midstate needs tail bytes back from the copy");

    let warm_before = aac_usage::read::warm_midstate_resumes();
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0);
    let through_3 = saved_through(&prints);
    assert!(through_3 > through_2);
    assert_eq!(aac_usage::fsx::identity(&copy_path), Some(copy_id), "warm copy reused");
    assert!(
        aac_usage::read::warm_midstate_resumes() > warm_before,
        "the warm resume continued from the saved midstate and the copy's tail bytes"
    );

    // A tampered `readThrough` keeping the previous scan's `archiveBind` must be rejected
    // and restart cleanly from 0 instead of seeking past unverified bytes.
    let mut tampered = prints.clone();
    for print in tampered.values_mut() {
        print["readThrough"] = json!(through_3 + 128);
    }
    let mut tampered_totals = Totals::default();
    let (tampered_done, _) = persistent_step(home.path(), &env, &mut tampered, &mut tampered_totals, 60_000, None);
    assert!(tampered_done, "tampered checkpoint restarted cleanly to EOF");
    assert_eq!(
        tampered_totals.sessions[4], 120,
        "all 120 turns counted after tamper restart"
    );

    // Now rewrite the middle in place (same inode, size, mtime, 64 KiB head and tail).
    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, &archive_b).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();

    for _ in 0..100 {
        if persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(25)).0 {
            break;
        }
    }
    assert_eq!(totals.sessions[4], 120, "all turns counted once after middle rewrite");
    assert!(
        totals.hours.keys().all(|(_, model)| model == "gpt-6.2-sol"),
        "middle rewrite after warm O(1) reuse must restart cleanly: {totals:?}"
    );
}

/// Resume after an append reads only the newly appended bytes (plain .jsonl append resume
/// via `readFrom`, and compressed .jsonl.zst second-frame append invalidates stale copy).
#[test]
fn resume_after_append_reads_only_the_new_part() {
    // Part 1: plain .jsonl append resumes at the previous byte length and emits only the new turns.
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let plain_path = home
        .path()
        .join(".codex/sessions/2026/11/03")
        .join(NAME.trim_end_matches(".zst"));
    fs::create_dir_all(plain_path.parent().unwrap()).unwrap();

    let all_lines = lines_at(1_793_677_111_000, 120, 500, "gpt-6.1-sol");
    let split = 2 + 2 * 60; // header + first 60 turns
    let first_half: String = all_lines[..split].iter().map(|l| format!("{l}\n")).collect();
    let second_half: String = all_lines[split..].iter().map(|l| format!("{l}\n")).collect();
    fs::write(&plain_path, &first_half).unwrap();
    let old_len = first_half.len() as u64;

    let mut ask = request();
    ask.fingerprints = json!({ "_store": { "settledBefore": { "codex": 0 }, "settledSlot": 1 } })
        .as_object()
        .unwrap()
        .clone();
    let first_ans = protocol::scan_persistent(&ask, home.path(), &env);
    let first_prints = first_ans["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
    let mut totals = Totals::default();
    add(&mut totals, &first_ans);
    assert_eq!(totals.sessions[4], 60);

    // Append the second 60 turns.
    fs::OpenOptions::new()
        .append(true)
        .open(&plain_path)
        .unwrap()
        .write_all(second_half.as_bytes())
        .unwrap();
    ask.fingerprints = json!({
        "_store": { "settledBefore": { "codex": 0 }, "settledSlot": 1 },
        "codex": first_prints
    })
    .as_object()
    .unwrap()
    .clone();
    let second_ans = protocol::scan_persistent(&ask, home.path(), &env);
    let second_prints = second_ans["kinds"]["codex"]["fingerprints"].as_object().unwrap();
    let print = second_prints.values().next().unwrap();
    assert_eq!(
        print["readFrom"].as_u64(),
        Some(old_len),
        "plain append resumes at previous length: {print}"
    );
    let mut delta = Totals::default();
    add(&mut delta, &second_ans);
    assert_eq!(delta.sessions[4], 60, "append scan reads only the 60 new turns");
    add(&mut totals, &second_ans);

    let clean = read_in_calls(home.path(), None, 60.0, Map::new());
    assert_eq!(totals, clean.totals, "appended totals match clean read");

    // Part 2: compressed .jsonl.zst with a second zstd frame appended invalidates the warm
    // copy and counts every turn once without skipping or double-counting.
    let zhome = tempfile::tempdir().unwrap();
    let zccs = zhome.path().join("test-ccs");
    fs::create_dir(&zccs).unwrap();
    let zenv = persistent_env(zhome.path(), &zccs);
    let zpath = zhome.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(zpath.parent().unwrap()).unwrap();
    let frame1 = zstd::bulk::compress(first_half.as_bytes(), 1).unwrap();
    let frame2 = zstd::bulk::compress(second_half.as_bytes(), 1).unwrap();
    fs::write(&zpath, &frame1).unwrap();

    let mut zprints = Map::new();
    let mut ztotals = Totals::default();
    assert!(!persistent_step(zhome.path(), &zenv, &mut zprints, &mut ztotals, 60_000, Some(25)).0);
    assert!(!persistent_step(zhome.path(), &zenv, &mut zprints, &mut ztotals, 60_000, Some(25)).0);
    assert_eq!(
        fs::read_dir(zccs.join("analytics-scan-index-v1-decoded"))
            .unwrap()
            .count(),
        1,
        "warm copy prepared for frame 1"
    );

    fs::OpenOptions::new()
        .append(true)
        .open(&zpath)
        .unwrap()
        .write_all(&frame2)
        .unwrap();
    for _ in 0..100 {
        if persistent_step(zhome.path(), &zenv, &mut zprints, &mut ztotals, 60_000, Some(25)).0 {
            break;
        }
    }
    assert_eq!(ztotals, clean.totals, "appended zstd archive totals match clean read");
}
