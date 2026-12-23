mod common;

use aac_store::activity::totals::{self, RecordNames, Usage};
use aac_store::engine::{Engine, LogId};
use aac_store::ops;
use common::temp_dir;
use serde_json::{Value as Json, json};

const HOUR: u64 = 3_600_000;
const DAY: u64 = 86_400_000;
const MIDNIGHT: u64 = 1_754_006_400_000;
const FIRST: &str = "1111111111111111";
const SECOND: &str = "2222222222222222";

fn iso(at: u64) -> String {
    aac_store::usage::iso(at as i64)
}

fn day(at: u64) -> u32 {
    (at / DAY) as u32
}

fn open(name: &str) -> Engine {
    ops::open_engine(temp_dir(name).to_str().unwrap(), None, None).unwrap()
}

fn cell(at: u64, session: &str, model: &str, input: u64, events: u64) -> Json {
    json!({"hour": iso(at / HOUR * HOUR), "sessionKey": session, "route": "", "modelRaw": model,
        "inputTokens": input, "outputTokens": events, "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "costUsd": 0.5, "fallbackCostUsd": 0.0, "events": events})
}

fn message(at: u64, key: &str, session: &str, model: &str, input: u64) -> Json {
    json!({"at": iso(at), "key": key, "sessionKey": session, "route": "", "modelRaw": model,
        "inputTokens": input, "outputTokens": 1, "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "costUsd": 0.25, "fallbackCostUsd": 0.0})
}

fn ingest(engine: &Engine, tool: &str, read_at: u64, cells: Vec<Json>, messages: Vec<Json>) {
    let answer = ops::call(
        engine,
        "activityIngest",
        &json!({"reports": [{"schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": tool,
            "readAt": iso(read_at), "state": "ok", "complete": true, "coverFrom": iso(MIDNIGHT - 3 * DAY),
            "cells": cells, "messages": messages}]})
        .to_string(),
    )
    .unwrap();
    assert_eq!(answer["accepted"], 1, "{answer}");
}

fn gaps(engine: &Engine, at: u64) -> Vec<totals::Gap> {
    engine
        .with_db(|db| totals::rows_unlike_records(&**db, day(at)..=day(at)))
        .unwrap()
}

#[test]
fn an_hour_equals_its_records_until_a_copied_session_adds_them_again() {
    let engine = open("totals-copied");
    let at = MIDNIGHT + 5 * HOUR;
    let own = vec![cell(at, FIRST, "gpt-6", 300, 2), cell(at, FIRST, "gpt-6-mini", 7, 1)];
    let records = vec![
        message(at + 1, "aaaaaaaaaaaaaaa1", FIRST, "gpt-6", 100),
        message(at + 2, "aaaaaaaaaaaaaaa2", FIRST, "gpt-6", 200),
        message(at + 3, "aaaaaaaaaaaaaaa3", FIRST, "gpt-6-mini", 7),
    ];
    ingest(&engine, "codex", at + 2 * HOUR, own.clone(), records.clone());
    assert_eq!(gaps(&engine, at), Vec::new());

    let mut copied = own;
    copied.push(cell(at, SECOND, "gpt-6", 300, 2));
    ingest(&engine, "codex", at + 3 * HOUR, copied, records);
    let found = gaps(&engine, at);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].recorded, None);
    let shown = found[0].shown.as_ref().unwrap();
    assert_eq!(shown.s.as_deref(), Some(SECOND));
    assert_eq!(
        Usage::of_row(shown),
        Usage {
            input: 300,
            output: 2,
            requests: 2,
            ..Default::default()
        }
    );
}

#[test]
fn a_record_whose_model_no_row_names_is_reported_by_its_name() {
    let engine = open("totals-unseen-model");
    let at = MIDNIGHT + 5 * HOUR;
    ingest(
        &engine,
        "codex",
        at + 2 * HOUR,
        vec![cell(at, FIRST, "gpt-6", 100, 1)],
        vec![message(at + 1, "aaaaaaaaaaaaaaa1", FIRST, "never-in-a-row", 100)],
    );
    let found = gaps(&engine, at);
    let models: Vec<_> = found
        .iter()
        .map(|gap| {
            (
                gap.shown.as_ref().map(|row| row.m.as_str()),
                gap.recorded.as_ref().map(|row| row.m.as_str()),
            )
        })
        .collect();
    assert_eq!(models, [(Some("gpt-6"), None), (None, Some("never-in-a-row"))]);
}

#[test]
fn the_first_session_of_a_record_is_read_from_the_ledger_after_it_was_renamed() {
    let engine = open("totals-first-session");
    let at = MIDNIGHT + 5 * HOUR;
    let rows = vec![cell(at, FIRST, "gpt-6", 300, 2)];
    let named = |session: &str, input: u64| {
        vec![
            message(at + 1, "aaaaaaaaaaaaaaa1", session, "gpt-6", input),
            message(at + 2, "aaaaaaaaaaaaaaa2", FIRST, "gpt-6", 200),
        ]
    };
    ingest(&engine, "claude", at + 2 * HOUR, rows.clone(), named(FIRST, 100));
    ingest(&engine, "claude", at + 3 * HOUR, rows.clone(), named(SECOND, 100));
    assert_eq!(gaps(&engine, at).len(), 2, "the second name took the record along");

    let names = {
        let mut logs = engine.lock_logs().unwrap();
        let ledger = logs.get(LogId::Ledger);
        RecordNames::read(&[ledger]).unwrap()
    };
    let mut renamed = Vec::new();
    engine
        .with_db(|db| {
            totals::each_source_day(&**db, day(at)..=day(at), Some(&names), |source| {
                renamed.extend(source.gaps());
                Ok(())
            })
        })
        .unwrap();
    assert_eq!(renamed, Vec::new(), "under the first name the hour equals its records");

    let records = engine
        .with_db(|db| totals::day_records(&**db, day(at), "ubuntu", "claude"))
        .unwrap();
    let told: Vec<_> = records
        .iter()
        .map(|record| {
            let filed = names.filed("ubuntu", "claude", record);
            (filed.session.unwrap(), filed.later_sessions, filed.recounted)
        })
        .collect();
    assert_eq!(
        told,
        [
            (FIRST.to_owned(), vec![SECOND.to_owned()], false),
            (FIRST.to_owned(), Vec::new(), false)
        ]
    );
}

#[test]
fn a_later_smaller_reading_is_told_apart_from_a_growing_one() {
    let engine = open("totals-later-readings");
    let at = MIDNIGHT + 5 * HOUR;
    for (pass, second, third) in [(0, 200, 200), (1, 250, 150), (2, 260, 150)] {
        ingest(
            &engine,
            "claude",
            at + (2 + pass) * HOUR,
            vec![cell(at, FIRST, "gpt-6", 100 + second + third, 3)],
            vec![
                message(at + 1, "aaaaaaaaaaaaaaa1", FIRST, "gpt-6", 100),
                message(at + 2, "aaaaaaaaaaaaaaa2", FIRST, "gpt-6", second),
                message(at + 3, "aaaaaaaaaaaaaaa3", FIRST, "gpt-6", third),
            ],
        );
    }
    let names = {
        let mut logs = engine.lock_logs().unwrap();
        RecordNames::read(&[logs.get(LogId::Ledger)]).unwrap()
    };
    let records = engine
        .with_db(|db| totals::day_records(&**db, day(at), "ubuntu", "claude"))
        .unwrap();
    let told: Vec<_> = records
        .iter()
        .map(|record| {
            let filed = names.filed("ubuntu", "claude", record);
            (record.i, filed.recounted, filed.lowered)
        })
        .collect();
    assert_eq!(told, [(100, false, false), (260, true, false), (150, true, true)]);
}

#[test]
fn records_are_complete_from_the_first_day_that_has_them_for_every_hour() {
    let engine = open("totals-complete");
    let morning = MIDNIGHT + 5 * HOUR;
    let evening = MIDNIGHT + 20 * HOUR;
    let next = MIDNIGHT + DAY + 9 * HOUR;
    let evening_record = message(evening + 1, "aaaaaaaaaaaaaaa1", FIRST, "gpt-6", 10);
    let next_record = message(next + 1, "aaaaaaaaaaaaaaa2", FIRST, "gpt-6", 20);
    ingest(
        &engine,
        "claude",
        next + HOUR,
        vec![
            cell(morning, FIRST, "gpt-6", 40, 1),
            cell(evening, FIRST, "gpt-6", 10, 1),
            cell(next, FIRST, "gpt-6", 20, 1),
        ],
        vec![evening_record.clone(), next_record.clone()],
    );
    ingest(
        &engine,
        "omp",
        next + HOUR,
        vec![cell(evening, FIRST, "gpt-6", 10, 1), cell(next, FIRST, "gpt-6", 20, 1)],
        vec![evening_record, next_record],
    );
    let from = engine.with_db(|db| totals::complete_from(&**db)).unwrap();
    let source = |tool: &str| from[&("ubuntu".to_owned(), tool.to_owned())];
    assert_eq!(source("claude"), day(next), "the morning has no record");
    assert_eq!(
        source("omp"),
        day(evening),
        "every hour of the first day has its record"
    );
}
