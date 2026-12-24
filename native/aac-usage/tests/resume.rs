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

fn chrono_like(epoch_ms: i64) -> String {
    let secs = epoch_ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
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

fn read_in_calls(home: &Path, line_budget: Option<u64>, budget: f64, mut prints: Map<String, Value>) -> Calls {
    let mut totals = Totals::default();
    let mut unfinished = Vec::new();
    for calls in 1..=100_000 {
        let mut ask = request();
        ask.fingerprints = json!({ "codex": prints }).as_object().unwrap().clone();
        ask.line_budget = line_budget;
        ask.budget = budget;
        let answer = protocol::scan(&ask, home, &env(home));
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
    let second = protocol::scan_persistent(&ask, home.path(), &env);
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1, "copy prepared");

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
}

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

fn skippable(fill: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + fill.len());
    frame.extend_from_slice(&0x184d_2a50u32.to_le_bytes());
    frame.extend_from_slice(&(fill.len() as u32).to_le_bytes());
    frame.extend_from_slice(fill);
    frame
}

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
    file.sync_all().unwrap();
}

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

fn persistent_step_at_chunk_clock(
    home: &Path,
    env: &Env,
    prints: &mut Map<String, Value>,
    totals: &mut Totals,
    deadline_ms: u64,
) -> (bool, usize) {
    let after_deadline = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let counter = after_deadline.clone();
    let done = aac_usage::with_fixture_clock(|| {
        aac_usage::read::seam::with_chunk_hook(
            move |chunk| match chunk {
                aac_usage::read::seam::Chunk::Before(_) => {
                    aac_usage::advance_fixture_clock(Duration::from_millis(10));
                }
                aac_usage::read::seam::Chunk::Read(deadline) => {
                    if aac_usage::fixture_clock_now() >= deadline {
                        counter.set(counter.get() + 1);
                    }
                }
            },
            || persistent_step(home, env, prints, totals, deadline_ms, None).0,
        )
    });
    (done, after_deadline.get())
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

    let (done, after_deadline) = persistent_step_at_chunk_clock(home.path(), &env, &mut prints, &mut totals, 1_000);
    let cache = ccs.join("analytics-scan-index-v1-decoded");
    assert!(!cache.exists(), "a giant resume must bypass decoded-copy preparation");
    assert!(
        !done,
        "the 1000 ms deadline cuts the giant resume before the archive ends"
    );
    assert_eq!(
        after_deadline, 0,
        "no chunk is read after the deadline, read {after_deadline}"
    );
    assert!(
        saved_through(&prints) > before,
        "the resumed scan moved the saved position"
    );
    assert!(totals.sessions[4] > counted, "new turns were counted: {totals:?}");
}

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

    let (done, after_deadline) = persistent_step_at_chunk_clock(home.path(), &env, &mut prints, &mut totals, 2_000);
    assert!(!done, "the 2000 ms deadline cuts the resume before the frame ends");
    assert_eq!(
        after_deadline, 0,
        "no chunk is read after the deadline, read {after_deadline}"
    );
    assert!(
        saved_through(&prints) > before,
        "the resumed scan moved the saved position"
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

fn plain_resume_rechecks_a_same_stamp_interior_model(messages: bool, current_message_cursor: bool, legacy_cut: bool) {
    let home = tempfile::tempdir().unwrap();
    let root = aac_usage::util::realpath(home.path());
    let path = root
        .join(".codex/sessions/2026/11/03")
        .join(NAME.trim_end_matches(".zst"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut records: Vec<_> = lines(300, 500, "gpt-6.1-sol").collect();
    let model_turn = |model| json!({"type":"turn_context","payload":{"model":model}}).to_string();
    let interior = 14;
    records.insert(interior, model_turn("gpt-6.1-sol"));
    let original = records.join("\n") + "\n";
    fs::write(&path, &original).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .sync_all()
        .unwrap();
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let mut ask = request();
    ask.messages = messages;
    ask.line_budget = Some(41);
    let fixture_env = env(&root);
    let cut = protocol::scan(&ask, &root, &fixture_env);
    let mut prints = cut["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
    let print = prints.values_mut().next().expect("cut checkpoint");
    let offset: usize = records[..interior].iter().map(|record| record.len() + 1).sum();
    assert!(offset > 256 && offset + records[interior].len() < print["readThrough"].as_u64().unwrap() as usize);
    if legacy_cut {
        let state = print["readState"].as_object_mut().expect("cut read state");
        assert!(
            state
                .remove("prefixHash")
                .and_then(|hash| hash.as_str().map(str::to_owned))
                .is_some()
        );
    }

    records[interior] = model_turn("gpt-6.2-sol");
    let edited = records.join("\n") + "\n";
    assert_eq!(original.len(), edited.len());
    assert_eq!(original[..256], edited[..256]);
    assert_eq!(original[original.len() - 256..], edited[edited.len() - 256..]);
    fs::write(&path, &edited).unwrap();
    let edited_file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    edited_file.set_modified(mtime).unwrap();
    edited_file.sync_all().unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), mtime);
    assert!(fs::read_to_string(&path).unwrap().contains("gpt-6.2-sol"));

    if current_message_cursor {
        let message_cut = protocol::scan(&ask, &root, &fixture_env);
        let current = message_cut["kinds"]["codex"]["fingerprints"].as_object().unwrap();
        for (key, saved) in &mut prints {
            let fresh = &current[key];
            assert_eq!(saved["readThrough"], fresh["readThrough"]);
            assert_ne!(saved["msgHead"], fresh["msgHead"]);
            saved["msgThrough"] = fresh["msgThrough"].clone();
            saved["msgHead"] = fresh["msgHead"].clone();
        }
    }
    ask.line_budget = None;
    ask.fingerprints = json!({"codex": prints}).as_object().unwrap().clone();
    let repaired = protocol::scan(&ask, &root, &fixture_env);
    ask.fingerprints.clear();
    let cold = protocol::scan(&ask, &root, &fixture_env);
    let mut repaired_totals = Totals::default();
    let mut cold_totals = Totals::default();
    add(&mut repaired_totals, &repaired);
    add(&mut cold_totals, &cold);
    let cold_models: Vec<String> = cold_totals.hours.keys().map(|(_, model)| model.clone()).collect();
    let repaired_models: Vec<String> = repaired_totals.hours.keys().map(|(_, model)| model.clone()).collect();
    assert!(
        cold_models.iter().any(|model| model == "gpt-6.2-sol"),
        "cold models {cold_models:?}, repaired models {repaired_models:?}, state {:?}, truncated {:?}",
        cold["kinds"]["codex"]["state"],
        cold["truncated"]
    );
    assert_eq!(
        repaired_totals, cold_totals,
        "a same-stamp interior edit must rebuild the counted session"
    );
    assert!(
        repaired["kinds"]["codex"]["fingerprints"]
            .as_object()
            .unwrap()
            .values()
            .all(|print| print.is_object() && print["readFrom"].is_null())
    );
}

#[test]
fn a_plain_resume_rechecks_an_interior_model_without_messages() {
    plain_resume_rechecks_a_same_stamp_interior_model(false, false, false);
}

#[test]
fn a_plain_resume_rechecks_an_interior_model_with_messages() {
    plain_resume_rechecks_a_same_stamp_interior_model(true, false, false);
}

#[test]
fn a_plain_resume_rechecks_usage_even_with_an_already_current_message_cursor() {
    plain_resume_rechecks_a_same_stamp_interior_model(true, true, false);
}

#[test]
fn a_release_78_plain_codex_cut_without_a_prefix_rebuilds_after_an_interior_edit() {
    plain_resume_rechecks_a_same_stamp_interior_model(false, false, true);
}

#[test]
fn a_plain_resume_rebuilds_a_stale_message_cursor_at_the_usage_end() {
    let home = tempfile::tempdir().unwrap();
    let path = home
        .path()
        .join(".codex/sessions/2026/11/03")
        .join(NAME.trim_end_matches(".zst"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut fixture_env = env(home.path());
    fixture_env.insert(
        "CCS_HOME".into(),
        home.path().join("ccs").to_string_lossy().into_owned(),
    );
    let scan = |line_budget, fingerprints: Map<String, Value>| {
        let mut ask = request();
        ask.messages = true;
        ask.line_budget = line_budget;
        ask.fingerprints = fingerprints;
        protocol::scan(&ask, home.path(), &fixture_env)
    };
    let cut = |model| {
        let mut records: Vec<_> = lines(16, 500, "gpt-6.1-sol").collect();
        records.insert(6, json!({"type":"turn_context","payload":{"model":model}}).to_string());
        fs::write(&path, records.join("\n") + "\n").unwrap();
        scan(Some(11), Map::new())["kinds"]["codex"]["fingerprints"]
            .as_object()
            .unwrap()
            .clone()
    };
    let older = cut("gpt-6.1-sol");
    let mut current = cut("gpt-6.2-sol");
    let (key, usage) = current.iter_mut().next().unwrap();
    let key = key.clone();
    let old = &older[&key];
    let end = usage["readThrough"].as_u64().unwrap();
    assert_eq!(old["msgThrough"], json!(end));
    assert_eq!(usage["msgThrough"], json!(end));
    assert_eq!(old["msgHead"][0], json!(end));
    assert_eq!(usage["msgHead"][0], json!(end));
    assert_eq!(usage["msgHead"][1], usage["readState"]["prefixHash"]);
    assert_ne!(old["msgHead"][1], usage["msgHead"][1]);

    let meta = fs::metadata(&path).unwrap();
    let ((dev, ino), ctime) = aac_usage::fsx::identity_and_change_stamp(&path, &meta).unwrap();
    let size = meta.len();
    let mtime = aac_usage::util::mtime_ns(&meta);
    let head = usage["head"].as_str().unwrap();
    let tail = usage["tail"].as_str().unwrap();
    let digest = old["msgHead"][1].as_str().unwrap();
    let midstate = old["msgHead"][2].as_str().unwrap();
    let bind = aac_usage::util::sha256_hex(
        format!(
            "aac-plain-codex-bind-v1:{dev:x}:{ino:x}:{size}:{mtime}:{ctime}:{head}:{tail}:{end}:{digest}:{midstate}"
        )
        .as_bytes(),
    );
    usage["msgHead"] = json!([end, digest, midstate, bind]);

    let repaired = scan(None, json!({"codex": current}).as_object().unwrap().clone());
    let cold = scan(None, Map::new());
    let messages = cold["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 16);
    assert_eq!(
        repaired["messages"].as_array().unwrap().len(),
        messages.len(),
        "a stale message cursor must re-emit messages from before the saved offset"
    );
    assert_eq!(repaired["messages"], cold["messages"]);
    let refreshed = &repaired["kinds"]["codex"]["fingerprints"][&key];
    assert!(refreshed["readFrom"].is_null());
    assert_eq!(refreshed["msgThrough"], json!(size));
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
    let mut prints = whole.prints.clone();
    for print in prints.values_mut() {
        print["readThrough"] = json!(1u64 << 40);
        print["readState"] = json!({});
    }
    let again = read_in_calls(home.path(), None, 60.0, prints);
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
    assert_eq!(whole.totals.sessions, [12_000, 1_200, 108_000, 0, 120]);
    let hour = ("2026-11-03 03:00".to_string(), "gpt-6.1-sol".to_string());
    assert_eq!(whole.totals.hours.get(&hour), Some(&[12_000, 1_200, 108_000, 0, 120]));
    assert_eq!(again.calls, 1);
    assert_eq!(again.totals, whole.totals);
}

#[test]
fn display_names_drop_conversation_ids() {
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

#[test]
#[ignore]
fn a_multi_gigabyte_single_frame_log_is_read_to_its_end() {
    let home = tempfile::tempdir().unwrap();
    let (path, decoded) = write_log(home.path(), 30_000, 100_000, "gpt-6.1-sol", false);
    assert!(decoded > 3_000_000_000, "decoded {decoded}");
    assert!(fs::metadata(&path).unwrap().len() < 200_000_000);
    let started = std::time::Instant::now();
    let whole = read_in_calls(home.path(), None, 60.0, Map::new());
    assert_eq!(whole.totals.sessions[4], 30_000);
    assert_eq!(whole.totals.sessions[0], 30_000 * 100);
    eprintln!(
        "whole: {} call(s), {:.1} s, {decoded} bytes decoded",
        whole.calls,
        started.elapsed().as_secs_f64()
    );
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

#[cfg(not(debug_assertions))]
fn drive_to_eof(
    fixture: &Path,
    deadline_ms: u64,
    cache_enabled: bool,
    stall_budget: Duration,
) -> (Totals, usize, Duration) {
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
    let mut stalled_for = Duration::ZERO;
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
        if next > prev {
            continue;
        }
        stalled_for += elapsed;
        assert!(
            stalled_for <= stall_budget,
            "scan {scan} made zero progress at deadlineMs={deadline_ms} (stalled at offset {prev}, \
             {stalled_for:?} of zero-progress time in total, past the {stall_budget:?} budget \
             scaled from this host's clean read, elapsed {elapsed:?})"
        );
    }
    panic!("fixture did not finish within 200 scans at deadlineMs={deadline_ms}");
}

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

    let (clean, _, clean_elapsed) = drive_to_eof(&fixture, 60_000, false, Duration::from_secs(300));
    let stall_budget = (clean_elapsed * 3).max(Duration::from_secs(15));
    assert_eq!(clean.sessions[4], 55_000);

    for deadline_ms in [1_000, 2_000] {
        let (totals, scans, elapsed) = drive_to_eof(&fixture, deadline_ms, true, stall_budget);
        assert_eq!(
            totals, clean,
            "223 MB totals mismatch at deadlineMs={deadline_ms} ({scans} scans, {elapsed:?})"
        );
    }

    let home = tempfile::tempdir().unwrap();
    let log_path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(log_path.parent().unwrap()).unwrap();
    fs::hard_link(&fixture, &log_path).unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = persistent_env(home.path(), &ccs);
    let mut prints = Map::new();
    let mut totals = Totals::default();
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(80_000)).0);
    let deep_skip = saved_through(&prints);
    assert!(deep_skip > 150_000_000, "deep checkpoint at {deep_skip}");
    assert!(!persistent_step(home.path(), &env, &mut prints, &mut totals, 60_000, Some(1_000)).0);
    let after_prepare = saved_through(&prints);
    assert!(after_prepare > deep_skip);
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

    let (clean, _, clean_elapsed) = drive_to_eof(&fixture, 60_000, false, Duration::from_secs(300));
    let stall_budget = (clean_elapsed * 3).max(Duration::from_secs(15));
    assert_eq!(clean.sessions[4], 55_000);

    for deadline_ms in [1_000, 2_000] {
        let (totals, scans, elapsed) = drive_to_eof(&fixture, deadline_ms, true, stall_budget);
        assert_eq!(
            totals, clean,
            "1 GiB totals mismatch at deadlineMs={deadline_ms} ({scans} scans, {elapsed:?})"
        );
    }
}

#[test]
fn a_warm_copy_resumes_in_place_and_still_detects_middle_rewrite() {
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

#[test]
fn resume_after_append_reads_only_the_new_part() {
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
    let split = 2 + 2 * 60;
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

fn decoded_copies(ccs: &Path) -> usize {
    fs::read_dir(ccs.join("analytics-scan-index-v1-decoded"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "bin"))
                .count()
        })
        .unwrap_or(0)
}

fn copies_left_after(change: impl FnOnce(&Path, &Path)) -> usize {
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
    assert_eq!(decoded_copies(&ccs), 1, "copy prepared");
    change(home.path(), &source);
    for _ in 0..2 {
        let mut ask = request();
        ask.fingerprints = json!({ "codex": prints.clone() }).as_object().unwrap().clone();
        let answer = protocol::scan_persistent(&ask, home.path(), &env);
        for (key, print) in answer["kinds"]["codex"]["fingerprints"].as_object().unwrap() {
            prints.insert(key.clone(), print.clone());
        }
    }
    decoded_copies(&ccs)
}

fn keep_mtime(path: &Path, write: impl FnOnce(&mut fs::File)) {
    let stamp = fs::metadata(path).unwrap().modified().unwrap();
    let mut file = fs::OpenOptions::new().write(true).open(path).unwrap();
    write(&mut file);
    file.set_modified(stamp).unwrap();
}

#[test]
fn a_copy_is_removed_when_its_archive_header_is_damaged_in_place() {
    let left = copies_left_after(|_, source| {
        keep_mtime(source, |file| file.write_all(&[0x5a; 32]).unwrap());
    });
    assert_eq!(left, 0);
}

#[test]
fn a_copy_is_removed_when_its_archive_is_half_truncated() {
    let left = copies_left_after(|_, source| {
        let len = fs::metadata(source).unwrap().len();
        keep_mtime(source, |file| file.set_len(len / 2).unwrap());
    });
    assert_eq!(left, 0);
}

#[test]
fn a_copy_is_removed_when_its_archive_is_emptied() {
    let left = copies_left_after(|_, source| {
        keep_mtime(source, |file| file.set_len(0).unwrap());
    });
    assert_eq!(left, 0);
}

#[cfg(unix)]
#[test]
fn unix_permissions_a_copy_is_removed_when_its_archive_can_no_longer_be_read() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let probe = tempfile::tempdir().unwrap();
    if fs::metadata(probe.path()).unwrap().uid() == 0 {
        return;
    }
    let left = copies_left_after(|_, source| {
        fs::set_permissions(source, fs::Permissions::from_mode(0o000)).unwrap();
    });
    assert_eq!(left, 0);
}

#[test]
fn a_copy_is_removed_when_a_longer_plain_copy_of_the_conversation_is_read() {
    let left = copies_left_after(|_, source| {
        let plain = source.with_extension("");
        let mut out = fs::File::create(plain).unwrap();
        for line in lines(121, 16_000, "gpt-6.1-sol") {
            writeln!(out, "{line}").unwrap();
        }
    });
    assert_eq!(left, 0);
}

#[test]
fn a_copy_is_removed_when_its_archive_is_replaced_by_another_session() {
    let left = copies_left_after(|home, source| {
        let other = home.join("other.jsonl.zst");
        let mut encoder = zstd::stream::write::Encoder::new(fs::File::create(&other).unwrap(), 1).unwrap();
        for line in lines(3, 64, "gpt-6.1-sol") {
            let line = line.replace(SESSION, "11111111-2222-4333-8444-555555555555");
            encoder.write_all(line.as_bytes()).unwrap();
            encoder.write_all(b"\n").unwrap();
        }
        encoder.finish().unwrap();
        let bytes = fs::read(&other).unwrap();
        keep_mtime(source, |file| {
            file.set_len(0).unwrap();
            file.write_all(&bytes).unwrap();
        });
        fs::remove_file(other).unwrap();
    });
    assert_eq!(left, 0);
}
