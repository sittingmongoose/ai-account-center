//! `aac-xtask totals-list` over temporary stores.

use serde_json::{Value, json};
use std::path::Path;

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;
const MIDNIGHT: u64 = 1_754_006_400_000;
const AT: u64 = MIDNIGHT + 5 * HOUR;
const DAY_BEFORE: u64 = AT - DAY;
const FIRST: &str = "1111111111111111";
const SECOND: &str = "2222222222222222";

fn iso(at: u64) -> String {
    aac_store::usage::iso(at as i64)
}

const MODEL: &str = "gpt-5";

fn cell(at: u64, session: &str, input: u64, events: u64) -> Value {
    json!({"hour": iso(at / HOUR * HOUR), "sessionKey": session, "route": "", "modelRaw": MODEL,
        "inputTokens": input, "outputTokens": events, "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "events": events})
}

fn message(at: u64, key: u64, session: &str, input: u64) -> Value {
    json!({"at": iso(at), "key": format!("{key:016x}"), "sessionKey": session, "route": "",
        "modelRaw": MODEL, "inputTokens": input, "outputTokens": 1, "cacheCreationTokens": 0,
        "cacheReadTokens": 0})
}

fn session(key: &str, first: u64, input: u64, events: u64) -> Value {
    json!({"sessionKey": key, "first": iso(first), "last": iso(AT + 10), "parts": [
        {"route": "", "modelRaw": MODEL, "inputTokens": input, "outputTokens": events,
         "cacheCreationTokens": 0, "cacheReadTokens": 0}]})
}

fn records() -> Vec<Value> {
    vec![
        message(DAY_BEFORE, 9, FIRST, 500),
        message(AT + 1, 1, FIRST, 1_000),
        message(AT + 2, 2, FIRST, 2_345),
        message(AT + 3, 3, FIRST, 70_001),
    ]
}

fn list(cells_of_the_day: &[Value], copies: &[Value]) -> (bool, Vec<Value>, Vec<Value>, String) {
    list_with_prices(MODEL, None, cells_of_the_day, copies)
}

fn list_with_prices(
    model: &str,
    price_cache: Option<Value>,
    cells_of_the_day: &[Value],
    copies: &[Value],
) -> (bool, Vec<Value>, Vec<Value>, String) {
    let home = tempfile::tempdir().expect("home");
    if let Some(prices) = price_cache {
        let path = home
            .path()
            .join(aac_views::pricing::models_dev::CACHE_FILE_NAME);
        std::fs::write(path, prices.to_string()).expect("a price cache");
    }
    let store = home.path().join("store");
    let engine = aac_store::ops::open_engine(store.to_str().expect("utf8"), None, None)
        .expect("open the store");
    let cells = [&[cell(DAY_BEFORE, FIRST, 500, 1)], cells_of_the_day].concat();
    let sessions = [&[session(FIRST, DAY_BEFORE, 73_846, 4)], copies].concat();
    let report = json!({"schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "codex",
        "readAt": iso(AT + 2 * HOUR), "state": "ok", "complete": true,
        "coverFrom": iso(MIDNIGHT - DAY), "cells": cells, "sessions": sessions,
        "messages": records()});
    let answer = aac_store::ops::call(
        &engine,
        "activityIngest",
        &json!({"reports": [report]})
            .to_string()
            .replace(MODEL, model),
    )
    .expect("ingest");
    assert_eq!(answer["accepted"], 1, "{answer}");
    engine.close().expect("close");
    drop(engine);
    let out = home.path().join("list");
    let words = [
        "totals-list",
        "--store",
        store.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
        "--from",
        "2025-08-01",
        "--to",
        "2025-08-01",
    ]
    .map(str::to_owned);
    let ended = aac_xtask::dispatch(Path::new("."), &words);
    let lines = |name: &str| -> Vec<Value> {
        std::fs::read_to_string(out.join(name))
            .expect("a written list")
            .lines()
            .map(|line| serde_json::from_str(line).expect("json"))
            .collect()
    };
    let summary = std::fs::read_to_string(out.join("summary.txt")).expect("summary");
    (
        ended.is_ok(),
        lines("differences.jsonl"),
        lines("sessions.jsonl"),
        summary,
    )
}

fn causes(line: &Value) -> Vec<&str> {
    line["causes"]
        .as_array()
        .expect("causes")
        .iter()
        .map(|cause| cause["cause"].as_str().expect("a cause"))
        .collect()
}

#[test]
fn totals_that_equal_their_records_leave_an_empty_list() {
    let (ended_well, differences, sessions, summary) = list(&[cell(AT, FIRST, 73_346, 3)], &[]);
    assert!(ended_well, "{summary}");
    assert_eq!(differences, Vec::<Value>::new());
    assert_eq!(sessions, Vec::<Value>::new());
    assert!(
        summary.contains("Days 2025-08-01 to 2025-08-01"),
        "{summary}"
    );
    assert!(
        summary.contains("Models priced from the price cache: 0, from the built-in list: 1"),
        "{summary}"
    );
}

#[test]
fn a_model_without_a_price_is_named_until_the_price_cache_lists_it() {
    let model = "quite-unlisted-9";
    let stand_in = format!("Model without a price, at the stand-in: {model}");
    let cells = [cell(AT, FIRST, 73_346, 3)];
    let (_, _, _, summary) = list_with_prices(model, None, &cells, &[]);
    assert!(summary.contains(&stand_in), "{summary}");
    let cache = json!({"version": 1, "fetchedAt": AT, "providers": {"openai": {"models": {
        model: {"cost": {"input": 2, "output": 10, "cache_read": 0.1, "cache_write": 2.5}}}}}});
    let (_, _, _, summary) = list_with_prices(model, Some(cache), &cells, &[]);
    assert!(!summary.contains("at the stand-in"), "{summary}");
    assert!(
        summary.contains("Models priced from the price cache: 1, from the built-in list: 0"),
        "{summary}"
    );
}

#[test]
fn a_copied_session_is_listed_with_its_cause_and_as_only_a_copy() {
    let (ended_well, differences, sessions, summary) = list(
        &[cell(AT, FIRST, 73_346, 3), cell(AT, SECOND, 3_345, 2)],
        &[session(SECOND, AT, 3_345, 2)],
    );
    assert!(ended_well, "{summary}");
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert_eq!(differences[0]["session"], SECOND);
    assert_eq!(differences[0]["before"]["requests"], 2);
    assert_eq!(differences[0]["after"]["requests"], 0);
    assert_eq!(
        causes(&differences[0]),
        ["a copied session counted the same requests again"]
    );
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0]["onlyCopy"], true);
    assert!(
        summary.contains("Sessions that are only a copy: 1"),
        "{summary}"
    );
}

#[test]
fn a_difference_without_a_cause_comes_first_and_ends_the_list_with_an_error() {
    let unknown = "3333333333333333";
    let (ended_well, differences, _, summary) = list(
        &[
            cell(AT, FIRST, 73_346, 3),
            cell(AT, SECOND, 3_345, 2),
            cell(AT, unknown, 17, 1),
        ],
        &[session(SECOND, AT, 3_345, 2), session(unknown, AT, 17, 1)],
    );
    assert!(!ended_well, "{summary}");
    assert_eq!(differences.len(), 2, "{differences:?}");
    assert_eq!(differences[0]["session"], unknown);
    assert_eq!(
        causes(&differences[0])[0],
        "NO CAUSE FOUND: the sum holds requests without a record"
    );
    assert!(
        summary.contains("Differences without a cause: 1"),
        "{summary}"
    );
}
