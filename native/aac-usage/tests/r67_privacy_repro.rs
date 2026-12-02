//! R67 deep review (usage privacy, High): a cut compressed Codex read's checkpoint carried up to
//! 31 raw decoded bytes (the prefix hasher's unprocessed tail) in `readState.prefixState`. Since
//! `readThrough` is a line boundary, those bytes were the end of the last complete line: message
//! text or tool output. The server stored them and sent them back as prior fingerprints.
//!
//! The log's third line is a user message ending in a marker, padded so the decoded bytes through
//! it end 31 bytes past a 32-byte stripe; the read is cut after that line. Neither the marker nor
//! any other decoded byte may appear in the checkpoint, and the read still finishes with every turn
//! counted once.
use aac_usage::discover::Env;
use aac_usage::protocol::{self, Request};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;

const SESSION: &str = "01a19f7c-b191-7a42-9bd9-c0b3dd7f3f33";
const NAME: &str = "rollout-2026-11-03T03-38-31-01a19f7c-b191-7a42-9bd9-c0b3dd7f3f33.jsonl.zst";
const MARKER: &str = "R67-PRIVACY-MARKER-7f3a";
const BASE_MS: i64 = 1_793_677_111_000;
const TURNS: u64 = 40;

fn env(home: &Path, ccs: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
        ("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned()),
    ])
}

fn ask(prints: &Map<String, Value>, line_budget: Option<u64>) -> Request {
    let mut request = protocol::parse_request(
        json!({"kinds": ["codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    request.fingerprints = json!({ "codex": prints }).as_object().unwrap().clone();
    request.line_budget = line_budget;
    request
}

/// ISO 8601 UTC with milliseconds, without a date crate.
fn stamp(epoch_ms: i64) -> String {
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

fn user_message(pad: usize) -> String {
    json!({"timestamp": stamp(BASE_MS), "type": "response_item", "payload": {
        "type": "message", "role": "user",
        "content": [{"type": "input_text", "text": format!("{}{MARKER}", "y".repeat(pad))}]}})
    .to_string()
}

/// The decoded log and the offset after its third line (the user message ending in the marker).
fn decoded_log() -> (Vec<u8>, u64) {
    let mut lines = vec![
        json!({"timestamp": stamp(BASE_MS), "type": "session_meta",
               "payload": {"id": SESSION, "model_provider": "openai", "cwd": "/home/u/proj"}})
        .to_string(),
        json!({"timestamp": stamp(BASE_MS), "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}).to_string(),
    ];
    let head: usize = lines.iter().map(|line| line.len() + 1).sum();
    let pad = (0..32)
        .find(|pad| (head + user_message(*pad).len() + 1) % 32 == 31)
        .expect("a pad puts 31 bytes past a stripe");
    lines.push(user_message(pad));
    let through = (head + lines[2].len() + 1) as u64;
    for turn in 1..=TURNS {
        let at = stamp(BASE_MS + (turn as i64) * 10_000);
        lines.push(
            json!({"timestamp": at, "type": "response_item", "payload": {"type": "message", "content": "z".repeat(300)}})
                .to_string(),
        );
        lines.push(
            json!({"timestamp": at, "type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": turn * 1000, "cached_input_tokens": turn * 900,
                                      "output_tokens": turn * 10, "reasoning_output_tokens": 0},
                "last_token_usage": {"input_tokens": 1000, "cached_input_tokens": 900,
                                     "output_tokens": 10, "reasoning_output_tokens": 0}}}})
            .to_string(),
        );
    }
    let decoded = lines.iter().flat_map(|line| format!("{line}\n").into_bytes()).collect();
    (decoded, through)
}

/// Every cut print: no marker in its text, and a `prefixState` (when present) that decodes to the
/// 72-byte midstate, free of every 16-byte window of the decoded log.
fn assert_no_log_bytes(prints: &Map<String, Value>, decoded: &[u8], when: &str) {
    for print in prints.values() {
        let text = print.to_string();
        assert!(!text.contains(MARKER), "{when}: marker in the print: {text}");
        let Some(state) = print["readState"]["prefixState"].as_str() else {
            continue;
        };
        let raw = STANDARD_NO_PAD.decode(state).expect("prefixState is base64");
        assert!(
            !raw.windows(MARKER.len()).any(|window| window == MARKER.as_bytes()),
            "{when}: the decoded marker is inside readState.prefixState"
        );
        assert_eq!(
            raw.len(),
            72,
            "{when}: prefixState is the bare midstate, without tail bytes"
        );
        let through = print["readThrough"].as_u64().unwrap() as usize;
        let read = &decoded[..through.min(decoded.len())];
        for start in 0..read.len().saturating_sub(15) {
            let window = &read[start..start + 16];
            assert!(
                !raw.windows(16).any(|chunk| chunk == window),
                "{when}: prefixState holds decoded log bytes from offset {start}"
            );
        }
    }
}

#[test]
fn r67_a_cut_codex_checkpoint_carries_no_decoded_log_bytes() {
    let home = tempfile::tempdir().unwrap();
    let ccs = home.path().join("test-ccs");
    fs::create_dir(&ccs).unwrap();
    let env = env(home.path(), &ccs);
    let (decoded, through_marker) = decoded_log();
    let path = home.path().join(".codex/sessions/2026/11/03").join(NAME);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, zstd::bulk::compress(&decoded, 3).unwrap()).unwrap();

    let mut prints = Map::new();
    let mut turns = 0u64;
    let mut cut_at_marker = false;
    for call in 0..200 {
        let answer = protocol::scan_persistent(&ask(&prints, Some(3)), home.path(), &env);
        let fresh = answer["kinds"]["codex"]["fingerprints"].as_object().unwrap().clone();
        assert_no_log_bytes(&fresh, &decoded, &format!("call {call}"));
        for (key, print) in &fresh {
            if print.get("readFrom").is_none() {
                turns = 0;
            }
            cut_at_marker |= print["readThrough"].as_u64() == Some(through_marker);
            prints.insert(key.clone(), print.clone());
        }
        turns += answer["srows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["n"].as_u64().unwrap())
            .sum::<u64>();
        if !fresh.is_empty() && fresh.values().all(|print| print.get("readThrough").is_none()) {
            assert!(cut_at_marker, "a call was cut right after the marker line");
            assert_eq!(turns, TURNS, "every turn counted once across the cut calls");
            return;
        }
    }
    panic!("the log was not read to its end");
}
