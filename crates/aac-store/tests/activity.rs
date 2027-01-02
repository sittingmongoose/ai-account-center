mod common;

use aac_store::activity;
use aac_store::engine::Engine;
use aac_store::ops;
use common::temp_dir;
use serde_json::{Value as Json, json};
use std::path::Path;

const H: u64 = 3_600_000;
const D: u64 = 86_400_000;
const T0: u64 = 1_754_006_400_000;
const SESSION_A: &str = "0123456789abcdef";
const SESSION_B: &str = "fedcba9876543210";

fn iso(ms: u64) -> String {
    aac_store::usage::iso(ms as i64)
}

fn open(dir: &Path) -> Engine {
    ops::open_engine(dir.to_str().unwrap(), None, None).unwrap()
}

fn call(engine: &Engine, method: &str, args: Json) -> Json {
    ops::call(engine, method, &args.to_string()).unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn cell(hour: u64, session: Option<&str>, model: &str, tokens: u64) -> Json {
    json!({
        "hour": iso(hour), "sessionKey": session, "route": "", "modelRaw": model,
        "inputTokens": tokens, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "costUsd": tokens as f64 / 1e6, "fallbackCostUsd": 0.0, "events": 1,
    })
}

fn report(
    computer: &str,
    read_at: u64,
    state: &str,
    complete: bool,
    cover_from: Option<u64>,
    cells: Vec<Json>,
) -> Json {
    json!({
        "schema": "aac.usage-report.v1", "computer": computer, "tool": "codex", "readAt": iso(read_at),
        "state": state, "complete": complete, "coverFrom": cover_from.map(iso), "cells": cells,
    })
}

fn complete(computer: &str, read_at: u64, cells: Vec<Json>) -> Json {
    let from = (read_at - 31 * D) / H * H;
    report(computer, read_at, "ok", true, Some(from), cells)
}

fn ingest(engine: &Engine, reports: Vec<Json>) -> Json {
    call(engine, "activityIngest", json!({ "reports": reports }))
}

fn dump(engine: &Engine) -> Vec<String> {
    activity::dump_cells(engine)
        .unwrap()
        .into_iter()
        .map(|(c, t, e)| format!("{c} {t} {} {:?} {} {}", e.h, e.s, e.m, e.i + e.o + e.cw + e.cr))
        .collect()
}

fn tokens_in(engine: &Engine, from: u64, to: u64) -> u64 {
    let answer = call(engine, "activityRange", json!({ "fromMs": from, "toMs": to }));
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[5].as_u64().unwrap())
        .sum()
}

#[test]
fn release_69_upgrade_preserves_coalesced_complete_activity() {
    let compressed = include_bytes!("fixtures/activity-release-69-cd316296d.json.zst");
    let decoder = zstd::stream::read::Decoder::new(compressed.as_slice()).unwrap();
    let files: std::collections::BTreeMap<String, Vec<u8>> = serde_json::from_reader(decoder).unwrap();
    let hour = 1_784_505_600_000;
    let minute = 60_000;
    for partial_first in [false, true] {
        let dir = temp_dir("act-release-69-upgrade");
        for (name, contents) in &files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
        let engine = open(&dir);
        let sources_before = activity::sources(
            &engine,
            &activity::SourcesQuery {
                from_ms: hour,
                to_ms: hour + H,
            },
        )
        .unwrap();
        assert_eq!(tokens_in(&engine, hour, hour + H), 1200);
        if partial_first {
            let partial = report("ubuntu", hour + 50 * minute, "partial", false, None, vec![]);
            assert_eq!(ingest(&engine, vec![partial])["refused"], json!([]));
        }
        let delayed = report(
            "ubuntu",
            hour + 20 * minute,
            "ok",
            true,
            Some(hour),
            vec![cell(hour, None, "gpt-6", 300)],
        );
        let result = ingest(&engine, vec![delayed]);
        assert_eq!(result["refused"], json!([]));
        assert_eq!(
            tokens_in(&engine, hour, hour + H),
            1200,
            "partial first: {partial_first}"
        );
        let source = &sources_before["sources"][0];
        assert_eq!(source["lastReadMs"], hour + 45 * minute);
        assert_eq!(source["lastCompleteMs"], hour + 45 * minute);
    }
}

#[test]
fn an_older_hour_sent_again_with_fewer_tokens_never_lowers_the_day() {
    let dir = temp_dir("act-older-hour-never-lowers");
    let hour = T0 + 42 * D;
    let minute = 60_000;
    let last = hour + 3 * H;
    let engine = open(&dir);
    ingest(
        &engine,
        vec![report(
            "ubuntu",
            hour + 45 * minute,
            "ok",
            true,
            Some(hour),
            vec![cell(hour, Some(SESSION_A), "gpt-6", 1200)],
        )],
    );
    assert_eq!(tokens_in(&engine, hour, hour + H), 1200);
    let again = ingest(
        &engine,
        vec![report(
            "ubuntu",
            last + 5 * minute,
            "ok",
            true,
            Some(last),
            vec![cell(hour, Some(SESSION_A), "gpt-6", 300)],
        )],
    );
    assert_eq!(again["refused"], json!([]));
    assert_eq!(
        tokens_in(&engine, hour, hour + H),
        1200,
        "an hour outside the span keeps the higher count"
    );
    assert_eq!(again["put"], json!(0), "{again}");
}

#[test]
fn a_second_pass_over_an_unchanged_log_writes_nothing() {
    let dir = temp_dir("act-second-pass-writes-nothing");
    let hour = T0 + 43 * D;
    let engine = open(&dir);
    let cells = vec![
        cell(hour, Some(SESSION_A), "gpt-6", 700),
        cell(hour + H, None, "gpt-6", 200),
    ];
    let first = ingest(
        &engine,
        vec![report(
            "ubuntu",
            hour + 10 * 60_000,
            "ok",
            true,
            Some(hour),
            cells.clone(),
        )],
    );
    assert_eq!(first["refused"], json!([]));
    let before = dump(&engine);
    let second = ingest(
        &engine,
        vec![report("ubuntu", hour + 10 * 60_000, "ok", true, Some(hour), cells)],
    );
    assert_eq!(second["put"], json!(0), "{second}");
    assert_eq!(second["deleted"], json!(0), "{second}");
    assert_eq!(dump(&engine), before, "the day is as it was");
}

#[test]
fn a_delayed_complete_after_a_partial_read_never_lowers_after_a_rebuild() {
    let dir = temp_dir("act-delayed-after-partial-rebuild");
    let hour = T0 + 40 * D;
    let minute = 60_000;
    {
        let engine = open(&dir);
        ingest(
            &engine,
            vec![report(
                "ubuntu",
                hour + 5 * minute,
                "ok",
                true,
                Some(hour),
                vec![cell(hour, None, "gpt-6", 200)],
            )],
        );
        ingest(
            &engine,
            vec![report(
                "ubuntu",
                hour + 45 * minute,
                "ok",
                true,
                Some(hour),
                vec![cell(hour, None, "gpt-6", 1200)],
            )],
        );
        ingest(
            &engine,
            vec![report("ubuntu", hour + 50 * minute, "partial", false, None, vec![])],
        );
        assert_eq!(tokens_in(&engine, hour, hour + H), 1200);
        engine.close().unwrap();
    }
    std::fs::remove_file(dir.join("aac.redb")).unwrap();
    let engine = open(&dir);
    assert_eq!(tokens_in(&engine, hour, hour + H), 1200);
    ingest(
        &engine,
        vec![report(
            "ubuntu",
            hour + 20 * minute,
            "ok",
            true,
            Some(hour),
            vec![cell(hour, None, "gpt-6", 300)],
        )],
    );
    assert_eq!(tokens_in(&engine, hour, hour + H), 1200);
    ingest(
        &engine,
        vec![report(
            "ubuntu",
            hour + 55 * minute,
            "ok",
            true,
            Some(hour),
            vec![cell(hour, None, "gpt-6", 300)],
        )],
    );
    assert_eq!(tokens_in(&engine, hour, hour + H), 300);
}

#[test]
fn the_same_report_twice_writes_nothing() {
    let dir = temp_dir("act-dedupe");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let r = complete(
        "ubuntu",
        read,
        vec![
            cell(read - 5 * H, Some(SESSION_A), "gpt-6", 100),
            cell(read - 4 * H, Some(SESSION_A), "gpt-6", 50),
        ],
    );
    let first = ingest(&engine, vec![r.clone()]);
    assert_eq!(first["put"], 2);
    assert!(first["events"].as_u64().unwrap() >= 1);
    let again = ingest(&engine, vec![r]);
    assert_eq!(
        (
            again["put"].as_u64(),
            again["deleted"].as_u64(),
            again["events"].as_u64()
        ),
        (Some(0), Some(0), Some(0))
    );
    assert_eq!(tokens_in(&engine, read - D, read), 150);
}

#[test]
fn a_day_named_dense_comes_back_hour_by_hour_and_the_others_as_days() {
    let dir = temp_dir("act-dense-days");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let first_day = (read - 3 * D) / D * D;
    let second_day = first_day + D;
    ingest(
        &engine,
        vec![complete(
            "ubuntu",
            read,
            vec![
                cell(first_day + 10 * H, Some(SESSION_A), "gpt-6", 100),
                cell(first_day + 12 * H, Some(SESSION_A), "gpt-6", 200),
                cell(second_day + 9 * H, Some(SESSION_A), "gpt-6", 300),
            ],
        )],
    );
    let answer = call(
        &engine,
        "activityRange",
        json!({
            "fromMs": first_day,
            "toMs": second_day + D - 1,
            "resolution": "day",
            "dayStarts": [first_day, second_day, second_day + D],
            "denseDays": [first_day],
        }),
    );
    let rows = answer["rows"].as_array().expect("rows");
    let buckets: Vec<(u64, u64)> = rows
        .iter()
        .map(|row| {
            (
                row[0].as_u64().expect("a bucket"),
                row[14].as_u64().expect("a resolution"),
            )
        })
        .collect();
    assert_eq!(
        buckets,
        vec![(first_day + 10 * H, 0), (first_day + 12 * H, 0), (second_day, 1)],
        "the dense day keeps its hours and the other day stays one row"
    );
}

#[test]
fn a_reread_replaces_and_never_adds() {
    let dir = temp_dir("act-replace");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 3 * H;
    ingest(
        &engine,
        vec![complete(
            "ubuntu",
            read,
            vec![cell(hour, Some(SESSION_A), "gpt-6", 100)],
        )],
    );
    ingest(
        &engine,
        vec![complete(
            "ubuntu",
            read + 60_000,
            vec![cell(hour, Some(SESSION_A), "gpt-6", 150)],
        )],
    );
    assert_eq!(
        tokens_in(&engine, hour, hour),
        150,
        "a re-read replaces the cell's totals"
    );
    let after = ingest(&engine, vec![complete("ubuntu", read + 120_000, vec![])]);
    assert_eq!(after["deleted"], 1);
    assert_eq!(tokens_in(&engine, hour, hour), 0);
}

#[test]
fn a_partial_read_only_raises() {
    let dir = temp_dir("act-raise");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 3 * H;
    ingest(
        &engine,
        vec![complete(
            "ubuntu",
            read,
            vec![cell(hour, Some(SESSION_A), "gpt-6", 100)],
        )],
    );
    let lower = report(
        "ubuntu",
        read + 60_000,
        "partial",
        false,
        None,
        vec![cell(hour, Some(SESSION_A), "gpt-6", 40)],
    );
    assert_eq!(ingest(&engine, vec![lower])["put"], 0);
    assert_eq!(tokens_in(&engine, hour, hour), 100);
    let higher = report(
        "ubuntu",
        read + 120_000,
        "partial",
        false,
        None,
        vec![cell(hour, Some(SESSION_A), "gpt-6", 120)],
    );
    assert_eq!(ingest(&engine, vec![higher])["put"], 1);
    assert_eq!(tokens_in(&engine, hour, hour), 120);
    let none = report("ubuntu", read + 180_000, "partial", false, None, vec![]);
    assert_eq!(ingest(&engine, vec![none])["deleted"], 0);
    assert_eq!(tokens_in(&engine, hour, hour), 120);
}

#[test]
fn settled_hours_survive_deleted_logs() {
    let dir = temp_dir("act-settle");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let old = read - 10 * D;
    ingest(
        &engine,
        vec![complete("ubuntu", read, vec![cell(old, Some(SESSION_A), "gpt-6", 100)])],
    );
    let later = ingest(&engine, vec![complete("ubuntu", read + 2 * H, vec![])]);
    assert_eq!(
        later["deleted"], 0,
        "an hour behind the 72-hour settle line is never lowered"
    );
    assert_eq!(tokens_in(&engine, old, old), 100);
    let raise = complete("ubuntu", read + 4 * H, vec![cell(old, Some(SESSION_A), "gpt-6", 900)]);
    assert_eq!(ingest(&engine, vec![raise])["put"], 0);
    assert_eq!(tokens_in(&engine, old, old), 100);
}

#[test]
fn backfill_adds_old_history_and_never_lowers() {
    let dir = temp_dir("act-backfill");
    let engine = open(&dir);
    let read = T0 + 300 * D;
    let recent = read - 2 * D;
    let ancient = read - 200 * D;
    ingest(
        &engine,
        vec![complete(
            "ubuntu",
            read,
            vec![cell(recent, Some(SESSION_A), "gpt-6", 100)],
        )],
    );
    let mut deep = report(
        "ubuntu",
        read + 60_000,
        "ok",
        true,
        Some(ancient / H * H),
        vec![
            cell(ancient, Some(SESSION_B), "gpt-5", 70),
            cell(recent, Some(SESSION_A), "gpt-6", 60),
        ],
    );
    deep["kind"] = json!("backfill");
    let first = ingest(&engine, vec![deep.clone()]);
    assert_eq!(first["put"], 1, "only the missing old hour is added");
    assert_eq!(tokens_in(&engine, ancient, ancient), 70);
    assert_eq!(tokens_in(&engine, recent, recent), 100, "a backfill never lowers");
    let again = ingest(&engine, vec![deep]);
    assert_eq!((again["put"].as_u64(), again["events"].as_u64()), (Some(0), Some(0)));
    let sources = call(
        &engine,
        "activitySources",
        json!({ "fromMs": ancient - D, "toMs": read }),
    );
    let ubuntu = &sources["computers"][0];
    assert_eq!(ubuntu["oldestMs"].as_u64(), Some(ancient));
    assert_eq!(call(&engine, "activityOldest", json!({})).as_u64(), Some(ancient));
}

#[test]
fn incomplete_backfill_with_unreadable_evidence_is_scan_history() {
    let dir = temp_dir("act-backfill-evidence");
    let engine = open(&dir);
    let read = T0 + 300 * D;
    let ancient = read - 200 * D;
    let cells = || vec![cell(ancient, Some(SESSION_B), "gpt-5", 70)];
    let mut evidenced = report("ubuntu", read + 60_000, "partial", false, None, cells());
    evidenced["kind"] = json!("backfill");
    evidenced["counts"] = json!({"unreadableRecords": 2});
    let first = ingest(&engine, vec![evidenced]);
    assert_eq!(first["readsLogged"], 1, "the evidence is scan history");
    let mut plain = report("ubuntu", read + 120_000, "partial", false, None, cells());
    plain["kind"] = json!("backfill");
    let second = ingest(&engine, vec![plain]);
    assert_eq!(
        second["readsLogged"], 0,
        "an incomplete backfill without evidence stays out"
    );
}

#[test]
fn every_change_in_the_number_of_messages_ahead_of_the_clock_is_noted() {
    let dir = temp_dir("act-future-notes");
    let engine = open(&dir);
    let read = T0 + 300 * D;
    let noted: Vec<_> = [(0, Some(5)), (1, Some(7)), (2, Some(7)), (3, None), (4, None)]
        .into_iter()
        .map(|(minute, ahead)| {
            let mut report = report("ubuntu", read + minute * 60_000, "partial", false, None, vec![]);
            report["counts"] = json!({"futureDated": ahead});
            let logged = ingest(&engine, vec![report])["readsLogged"].clone();
            let since = activity::dated_ahead_since(&engine, "ubuntu", "codex").unwrap();
            (logged, since.map(|since| (since - read) / 60_000))
        })
        .collect();
    let expected = [(1, Some(0)), (1, Some(0)), (0, Some(0)), (1, None), (0, None)];
    assert_eq!(noted, expected.map(|(logged, since)| (json!(logged), since)));
}

#[test]
fn mixed_reads_without_cells_or_stored_usage_are_read_failures() {
    let dir = temp_dir("act-mixed-empty");
    let engine = open(&dir);
    let read = T0 + 300 * D;
    let old = read - 10 * D;
    ingest(&engine, vec![complete("ubuntu", read, vec![])]);
    let mut mixed = report(
        "ubuntu",
        read + H,
        "partial",
        false,
        None,
        vec![cell(old, Some(SESSION_A), "gpt-6", 100)],
    );
    mixed["counts"] = json!({"unreadableRecords": 1});
    let receipt = ingest(&engine, vec![mixed]);
    assert_eq!(receipt["put"], 0, "the old hour adds no cells");
    assert_eq!(tokens_in(&engine, old, old), 0);
    let sources = call(
        &engine,
        "activitySources",
        json!({ "fromMs": old - D, "toMs": read + 2 * H }),
    );
    let source = &sources["sources"][0];
    assert_eq!(source["state"], "unreadable");
    assert_eq!(source["cause"], "read_failed");
    assert_eq!(source["counts"]["unreadable_records"], 1);

    let dir = temp_dir("act-mixed-retained");
    let engine = open(&dir);
    let hour = read - 5 * H;
    let cells = || vec![cell(hour, Some(SESSION_A), "gpt-6", 100)];
    ingest(&engine, vec![complete("ubuntu", read, cells())]);
    let mut replay = report("ubuntu", read + H, "partial", false, None, cells());
    replay["counts"] = json!({"unreadableRecords": 1});
    let receipt = ingest(&engine, vec![replay]);
    assert_eq!(receipt["put"], 0, "an identical replay adds nothing");
    let mut carried = report("ubuntu", read + 2 * H, "partial", false, None, vec![]);
    carried["counts"] = json!({"unreadableRecords": 1});
    carried["sameDays"] = json!([hour / D]);
    let receipt = ingest(&engine, vec![carried]);
    assert_eq!(receipt["put"], 0);
    let sources = call(
        &engine,
        "activitySources",
        json!({ "fromMs": hour - D, "toMs": read + 3 * H }),
    );
    let source = &sources["sources"][0];
    assert_eq!(source["state"], "partial");
    assert_eq!(source["counts"]["unreadable_records"], 1);
    assert_eq!(tokens_in(&engine, hour, hour), 100);
}

#[test]
fn sources_count_the_usage_events_kept_in_the_asked_range() {
    let dir = temp_dir("act-source-events");
    let engine = open(&dir);
    let read = T0 + 300 * D;
    let (early, late) = (read - 3 * D, read - 5 * H);
    let mut uncounted = cell(late, Some(SESSION_B), "gpt-6", 40);
    uncounted.as_object_mut().unwrap().remove("events");
    let mut twice = cell(early, Some(SESSION_A), "gpt-6", 100);
    twice["events"] = json!(2);
    ingest(
        &engine,
        vec![
            complete("ubuntu", read, vec![twice, cell(late, Some(SESSION_A), "gpt-6", 60)]),
            complete("mac", read, vec![cell(early, Some(SESSION_A), "gpt-6", 10), uncounted]),
            complete("nas1", read, vec![]),
        ],
    );
    let events = |from: u64, to: u64| {
        let sources = call(&engine, "activitySources", json!({ "fromMs": from, "toMs": to }));
        let mut seen: Vec<(String, Json)> = sources["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["computer"].as_str().unwrap().to_owned(), s["usageEvents"].clone()))
            .collect();
        seen.sort_by(|a, b| a.0.cmp(&b.0));
        seen
    };
    let named = |rows: [(&str, Json); 3]| rows.map(|(c, v)| (c.to_owned(), v)).to_vec();
    assert_eq!(
        events(read - 31 * D, read),
        named([("mac", Json::Null), ("nas1", json!(0)), ("ubuntu", json!(3))])
    );
    assert_eq!(
        events(early, early),
        named([("mac", json!(1)), ("nas1", json!(0)), ("ubuntu", json!(2))])
    );
    assert_eq!(
        events(early + H, late - H),
        named([("mac", json!(0)), ("nas1", json!(0)), ("ubuntu", json!(0))])
    );
    assert_eq!(
        events(late, read),
        named([("mac", Json::Null), ("nas1", json!(0)), ("ubuntu", json!(1))])
    );
}

#[test]
fn a_rebuild_from_the_logs_gives_the_same_tables() {
    let dir = temp_dir("act-replay");
    {
        let engine = open(&dir);
        let start = T0 + 40 * D;
        let mut cells = Vec::new();
        for day in 0..6u64 {
            let read = start + day * D + 12 * H;
            cells.push(cell(read - 2 * H, Some(SESSION_A), "gpt-6", 100 + day));
            cells.push(cell(read - H, Some(SESSION_B), "claude-opus-5-5", 10 * day + 1));
            ingest(
                &engine,
                vec![
                    complete("ubuntu", read, cells.clone()),
                    complete("mac", read, cells.clone()),
                ],
            );
        }
        let now = start + 9 * D;
        let maintained = call(&engine, "maintain", json!({ "nowMs": now }));
        assert!(
            !maintained["activity"]["closed"]["closed"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{maintained}"
        );
        let mut late = report(
            "nas1",
            now,
            "partial",
            false,
            None,
            vec![cell(start + 12 * H, Some(SESSION_A), "gpt-6", 999)],
        );
        late["tool"] = json!("codex");
        assert_eq!(ingest(&engine, vec![late])["put"], 1);
        let before = dump(&engine);
        let range_before = call(&engine, "activityRange", json!({ "fromMs": start, "toMs": now }));
        engine.close().unwrap();
        drop(engine);
        std::fs::remove_file(dir.join("aac.redb")).unwrap();
        let engine = open(&dir);
        assert_eq!(dump(&engine), before);
        let range_after = call(&engine, "activityRange", json!({ "fromMs": start, "toMs": now }));
        assert_eq!(range_after["rows"], range_before["rows"]);
        assert_eq!(range_after["sessions"]["total"], range_before["sessions"]["total"]);
    }
    let (ledger, _) = aac_store::log::Log::open(&dir.join("log/ledger"), "ledger", "l").unwrap();
    let mut kinds = Vec::new();
    ledger
        .read_after(None, |e| {
            if e.event_type.starts_with("activity.") {
                kinds.push(e.event_type.clone());
            }
            Ok(())
        })
        .unwrap();
    let close = kinds.iter().position(|k| k == "activity.day_closed").unwrap();
    assert!(kinds[close..].iter().any(|k| k == "activity.cells"), "{kinds:?}");
}

#[test]
fn ranges_cross_months_by_hour_and_by_day() {
    let dir = temp_dir("act-months");
    let engine = open(&dir);
    let days = [T0 + 29 * D, T0 + 45 * D, T0 + 62 * D, T0 + 101 * D];
    let read = T0 + 104 * D;
    let mut deep = report(
        "ubuntu",
        read,
        "ok",
        true,
        Some(T0),
        days.iter()
            .enumerate()
            .map(|(i, d)| cell(d + 10 * H, Some(SESSION_A), "gpt-6", (i as u64 + 1) * 10))
            .collect(),
    );
    deep["kind"] = json!("backfill");
    ingest(&engine, vec![deep]);
    assert_eq!(tokens_in(&engine, T0, read), 100);
    let starts: Vec<u64> = (0..=104).map(|i| T0 + i * D).collect();
    let by_day = call(
        &engine,
        "activityRange",
        json!({ "fromMs": T0, "toMs": read, "resolution": "day", "dayStarts": starts }),
    );
    let buckets: Vec<(u64, u64)> = by_day["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r[0].as_u64().unwrap(), r[5].as_u64().unwrap()))
        .collect();
    assert_eq!(
        buckets,
        days.iter()
            .enumerate()
            .map(|(i, d)| (*d, (i as u64 + 1) * 10))
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_unreachable_computer_is_a_gap_not_zero() {
    let dir = temp_dir("act-gaps");
    let engine = open(&dir);
    let day1 = T0 + 40 * D;
    let mac = |read: u64, cells| report("mac", read, "ok", true, Some((read - D) / H * H), cells);
    ingest(
        &engine,
        vec![mac(
            day1 + 12 * H,
            vec![cell(day1 + 9 * H, Some(SESSION_A), "gpt-6", 5)],
        )],
    );
    for d in 2..=4u64 {
        let mut down = report("mac", day1 + (d - 1) * D + 12 * H, "unreadable", false, None, vec![]);
        down["cause"] = json!("ssh_unreachable");
        let result = ingest(&engine, vec![down]);
        assert_eq!(result["put"], 0);
        if d == 3 {
            let s = call(
                &engine,
                "activitySources",
                json!({ "fromMs": day1, "toMs": day1 + 3 * D }),
            );
            assert_eq!(s["sources"][0]["state"], "unreadable");
            assert_eq!(s["sources"][0]["badSinceMs"].as_u64(), Some(day1 + D + 12 * H));
        }
    }
    ingest(
        &engine,
        vec![mac(
            day1 + 4 * D + 12 * H,
            vec![cell(day1 + 4 * D + 9 * H, Some(SESSION_A), "gpt-6", 7)],
        )],
    );
    let s = call(
        &engine,
        "activitySources",
        json!({ "fromMs": day1, "toMs": day1 + 5 * D }),
    );
    let gaps = s["computers"][0]["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    assert_eq!(gaps[0][0].as_u64(), Some(day1 + 13 * H));
    assert_eq!(gaps[0][1].as_u64(), Some(day1 + 3 * D + 12 * H));
    assert!(s["sources"][0]["badSinceMs"].is_null(), "a good read ends the outage");
    let rows = call(
        &engine,
        "activityRange",
        json!({ "fromMs": day1 + D, "toMs": day1 + 3 * D }),
    );
    assert!(rows["rows"].as_array().unwrap().is_empty());
}

fn not_whole(computer: &str, at: u64) -> Json {
    let mut row = report(computer, at, "cached", false, None, vec![]);
    row["cause"] = json!("source_limit");
    row["computerAnswered"] = json!(true);
    row
}

fn unanswered(computer: &str, at: u64) -> Json {
    let mut row = report(computer, at, "unreadable", false, None, vec![]);
    row["computerAnswered"] = json!(false);
    row
}

#[test]
fn a_source_past_six_hours_is_noted_once_a_gap_and_once_again_when_whole() {
    let dir = temp_dir("act-late-whole");
    let engine = open(&dir);
    let whole = T0 + 3 * D;
    let first = ingest(
        &engine,
        vec![complete(
            "mac",
            whole,
            vec![cell(whole - H, Some(SESSION_A), "gpt-6", 5)],
        )],
    );
    assert_eq!(first["late"], json!([]), "a whole read says nothing: {first}");
    let first_cut = whole + 5 * H + 59 * 60_000;
    let started = ingest(&engine, vec![not_whole("mac", first_cut)]);
    assert_eq!(
        started["late"],
        json!([]),
        "the first answered cut only starts the clock: {started}"
    );
    let short = ingest(&engine, vec![not_whole("mac", first_cut + 6 * H - 60_000)]);
    assert_eq!(
        short["late"],
        json!([]),
        "5 h 59 min of cutting is not more than 6 hours: {short}"
    );
    let said = ingest(&engine, vec![not_whole("mac", first_cut + 6 * H)]);
    assert_eq!(
        said["late"],
        json!([{"computer": "mac", "source": "codex", "at": first_cut + 6 * H, "since": whole,
            "state": "cached", "cause": "source_limit", "whole": false}]),
        "{said}"
    );
    for more in [7 * H, 8 * H, 9 * H] {
        let again = ingest(&engine, vec![not_whole("mac", first_cut + more)]);
        assert_eq!(again["late"], json!([]), "pass {more} says it twice: {again}");
    }
    engine.close().unwrap();
    drop(engine);
    let engine = open(&dir);
    let restarted = ingest(&engine, vec![not_whole("mac", first_cut + 10 * H)]);
    assert_eq!(restarted["late"], json!([]), "a restart says it twice: {restarted}");
    let back = ingest(
        &engine,
        vec![complete(
            "mac",
            first_cut + 11 * H,
            vec![cell(whole + 16 * H, Some(SESSION_A), "gpt-6", 7)],
        )],
    );
    assert_eq!(
        back["late"],
        json!([{"computer": "mac", "source": "codex", "at": first_cut + 11 * H, "since": whole,
            "state": "ok", "cause": null, "whole": true}]),
        "{back}"
    );
    let after = ingest(
        &engine,
        vec![complete(
            "mac",
            first_cut + 12 * H,
            vec![cell(whole + 17 * H, Some(SESSION_A), "gpt-6", 9)],
        )],
    );
    assert_eq!(after["late"], json!([]), "a second whole read says it again: {after}");
}

#[test]
fn a_computer_that_is_only_off_says_nothing_and_a_cut_is_timed_from_the_read_that_answers() {
    let dir = temp_dir("act-late-off");
    let engine = open(&dir);
    let whole = T0 + 3 * D;
    ingest(
        &engine,
        vec![complete(
            "mac",
            whole,
            vec![cell(whole - H, Some(SESSION_A), "gpt-6", 5)],
        )],
    );
    for hour in 1..=10 {
        let quiet = ingest(&engine, vec![unanswered("mac", whole + hour * H)]);
        assert_eq!(quiet["late"], json!([]), "{hour} h off speaks: {quiet}");
    }
    let back = ingest(
        &engine,
        vec![complete(
            "mac",
            whole + 10 * H,
            vec![cell(whole + 9 * H, Some(SESSION_A), "gpt-6", 6)],
        )],
    );
    assert_eq!(
        back["late"],
        json!([]),
        "a computer that comes back whole has nothing to say: {back}"
    );
    let first_cut = whole + 10 * H;
    let started = ingest(&engine, vec![not_whole("mac", first_cut)]);
    assert_eq!(started["late"], json!([]), "{started}");
    let said = ingest(&engine, vec![not_whole("mac", first_cut + 6 * H)]);
    let late = said["late"].as_array().expect("one note");
    assert_eq!(late.len(), 1, "{said}");
    assert_eq!(late[0]["since"], json!(whole + 10 * H));
    assert_eq!(late[0]["at"], json!(first_cut + 6 * H));
}

#[test]
fn a_timeout_between_two_answered_cuts_neither_starts_nor_stops_the_clock() {
    let dir = temp_dir("act-late-timeout");
    let engine = open(&dir);
    let whole = T0 + 3 * D;
    ingest(
        &engine,
        vec![complete(
            "mac",
            whole,
            vec![cell(whole - H, Some(SESSION_A), "gpt-6", 5)],
        )],
    );
    let first_cut = whole + H;
    assert_eq!(ingest(&engine, vec![not_whole("mac", first_cut)])["late"], json!([]));
    for hour in 2..=6 {
        let quiet = ingest(&engine, vec![unanswered("mac", whole + hour * H)]);
        assert_eq!(quiet["late"], json!([]), "{hour} h off speaks: {quiet}");
    }
    let said = ingest(&engine, vec![not_whole("mac", whole + 7 * H)]);
    let late = said["late"].as_array().expect("one note");
    assert_eq!(late.len(), 1, "{said}");
    assert_eq!(late[0]["since"], json!(whole));
    assert_eq!(late[0]["at"], json!(whole + 7 * H));
}

#[test]
fn a_computer_that_does_not_answer_says_nothing() {
    let dir = temp_dir("act-late-silent");
    let engine = open(&dir);
    let whole = T0 + 3 * D;
    ingest(
        &engine,
        vec![complete(
            "mac",
            whole,
            vec![cell(whole - H, Some(SESSION_A), "gpt-6", 5)],
        )],
    );
    for hour in [7, 8, 9] {
        let quiet = ingest(&engine, vec![unanswered("mac", whole + hour * H)]);
        assert_eq!(quiet["late"], json!([]), "{hour} h off speaks: {quiet}");
    }
    for quiet in ["not_installed", "installed_no_logs", "no_reader"] {
        let row = report("mac", whole + 10 * H, quiet, false, None, vec![]);
        let nothing = ingest(&engine, vec![row]);
        assert_eq!(nothing["late"], json!([]), "{quiet} speaks: {nothing}");
    }
    let first_cut = whole + 11 * H;
    let said = ingest(&engine, vec![not_whole("mac", first_cut)]);
    assert_eq!(said["late"], json!([]), "{said}");
    let said = ingest(&engine, vec![not_whole("mac", first_cut + 6 * H)]);
    let late = said["late"].as_array().expect("the notes");
    assert_eq!(late.len(), 1, "the answering computer is the one that speaks: {said}");
    assert_eq!(late[0]["since"], whole);
    assert_eq!(late[0]["state"], "cached");
}

#[test]
fn retention_is_opt_in() {
    for (days, kept) in [(None, true), (Some(90), false)] {
        let dir = temp_dir("act-retention");
        let engine = ops::open_engine_with(dir.to_str().unwrap(), None, None, days).unwrap();
        let read = T0 + 400 * D;
        let mut deep = report(
            "ubuntu",
            read,
            "partial",
            false,
            None,
            vec![
                cell(T0, Some(SESSION_A), "gpt-6", 9),
                cell(read - D, Some(SESSION_A), "gpt-6", 1),
            ],
        );
        deep["kind"] = json!("backfill");
        ingest(&engine, vec![deep]);
        call(&engine, "maintain", json!({ "nowMs": read }));
        assert_eq!(tokens_in(&engine, T0, T0) == 9, kept);
        assert_eq!(tokens_in(&engine, read - D, read), 1);
    }
}

#[test]
fn sessions_merge_in_any_order() {
    let session = |_computer: &str, tokens: u64, first: u64, last: u64| {
        json!({ "sessionKey": SESSION_A, "first": iso(first), "last": iso(last), "target": "codex",
                "parts": [{ "route": "", "modelRaw": "gpt-6", "inputTokens": tokens, "outputTokens": 0,
                            "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.5 }] })
    };
    let read = T0 + 40 * D;
    let mut a = report("ubuntu", read, "partial", false, None, vec![]);
    a["sessions"] = json!([session("ubuntu", 10, read - 9 * H, read - 2 * H)]);
    let mut b = report("mac", read, "partial", false, None, vec![]);
    b["sessions"] = json!([session("mac", 30, read - 5 * H, read - H)]);
    let mut answers = Vec::new();
    for order in [vec![a.clone(), b.clone()], vec![b, a]] {
        let dir = temp_dir("act-sessions");
        let engine = open(&dir);
        for r in order {
            ingest(&engine, vec![r]);
        }
        let range = call(&engine, "activityRange", json!({ "fromMs": read - D, "toMs": read }));
        assert_eq!(range["sessions"]["total"], 1, "a mirrored session is one session");
        answers.push(range["sessions"].clone());
    }
    assert_eq!(answers[0], answers[1]);
    let s = &answers[0]["sample"][0];
    assert_eq!(s["firstMs"].as_u64(), Some(read - 9 * H));
    assert_eq!(s["lastMs"].as_u64(), Some(read - H));
    assert_eq!(s["parts"][0]["inputTokens"], 30);
}

#[test]
fn bad_reports_are_refused_whole() {
    let dir = temp_dir("act-refuse");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let mut off_hour = cell(read - H, None, "gpt-6", 1);
    off_hour["hour"] = json!(iso(read - H + 60_000));
    let secret = cell(read - H, None, "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789", 1);
    let mut messages = report("ubuntu", read, "ok", false, None, vec![]);
    messages["messages"] = json!([{ "at": iso(read), "key": SESSION_A, "modelRaw": "gpt-6", "inputTokens": 1,
                                    "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.0 }]);
    let failed_with_cells = report(
        "ubuntu",
        read,
        "unreadable",
        false,
        None,
        vec![cell(read - H, None, "gpt-6", 1)],
    );
    let good = cell(read - 2 * H, Some(SESSION_A), "gpt-6", 3);
    let answer = ingest(
        &engine,
        vec![
            report("ubuntu", read, "ok", false, None, vec![good.clone(), off_hour]),
            report("ubuntu", read, "ok", false, None, vec![good.clone(), secret]),
            messages,
            failed_with_cells,
            json!({ "schema": "aac.usage-report.v1" }),
        ],
    );
    let codes: Vec<(u64, String)> = answer["refused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["index"].as_u64().unwrap(), r["code"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(codes.len(), 4, "{answer}");
    assert!(codes.iter().all(|(index, _)| *index != 2), "{codes:?}");
    assert_eq!(answer["messages"], 1, "{answer}");
    assert_eq!(
        tokens_in(&engine, read - D, read),
        0,
        "nothing of a refused report is stored"
    );
}

#[test]
fn a_failed_read_is_a_state_and_never_a_zero() {
    let dir = temp_dir("act-failed");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    ingest(
        &engine,
        vec![complete(
            "windows",
            read,
            vec![cell(read - H, Some(SESSION_A), "gpt-6", 8)],
        )],
    );
    let mut failed = report("windows", read + H, "scan_failed", false, None, vec![]);
    failed["cause"] = json!("timeout");
    ingest(&engine, vec![failed]);
    assert_eq!(
        tokens_in(&engine, read - D, read + H),
        8,
        "a failed read removes nothing"
    );
    let s = call(
        &engine,
        "activitySources",
        json!({ "fromMs": read - D, "toMs": read + H }),
    );
    assert_eq!(s["sources"][0]["state"], "scan_failed");
    assert_eq!(s["sources"][0]["cause"], "timeout");
    let counts = call(&engine, "activityCounts", json!({}));
    assert_eq!(counts["scans"], 2);
}

#[test]
fn a_scanner_coverage_disclosure_survives_the_store_and_moves_with_its_scan() {
    let dir = temp_dir("act-disclosure");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let measured = json!({
        "freshness": {
            "state": "unknown", "newestDataMs": read - H, "newestActivityMs": read - H,
            "activityComplete": false,
        },
        "unmeasuredFiles": 1,
    });
    let mut first = report(
        "ubuntu",
        read,
        "ok",
        false,
        None,
        vec![cell(read - H, Some(SESSION_A), "gpt-6", 100)],
    );
    first["tool"] = json!("cursor");
    first["counts"] = measured.clone();
    let answer = ingest(&engine, vec![first.clone()]);
    assert_eq!(answer["refused"], json!([]));
    let sources = call(&engine, "activitySources", json!({ "fromMs": read - D, "toMs": read }));
    let counts = &sources["sources"][0]["counts"];
    assert!(counts["unread_usage"].is_null());
    assert!(counts["estimated_clock"].is_null());
    assert_eq!(call(&engine, "activityCounts", json!({}))["scans"], json!(1));

    let mut disclosed = first.clone();
    disclosed["readAt"] = json!(iso(read + 60_000));
    disclosed["counts"]["unreadUsage"] = json!(true);
    disclosed["counts"]["estimatedClock"] = json!(true);
    let answer = ingest(&engine, vec![disclosed]);
    assert_eq!(answer["refused"], json!([]));
    assert_eq!(
        tokens_in(&engine, read - D, read),
        100,
        "an incomplete coverage never discards the measured usage"
    );
    let sources = call(&engine, "activitySources", json!({ "fromMs": read - D, "toMs": read }));
    let counts = &sources["sources"][0]["counts"];
    assert_eq!(counts["unread_usage"], json!(true));
    assert_eq!(counts["estimated_clock"], json!(true));
    assert_eq!(counts["freshness"]["newestDataMs"], json!(read - H));
    assert_eq!(sources["sources"][0]["lastReadMs"], json!(read + 60_000));
    assert_eq!(
        call(&engine, "activityCounts", json!({}))["scans"],
        json!(2),
        "the disclosure is part of the read's own history"
    );
}

#[test]
fn the_retired_codex_cache_is_imported_once_with_cached_input_taken_out() {
    let dir = temp_dir("act-legacy");
    let engine = open(&dir);
    let file = dir.join("codex-native-usage-v1.json");
    let at = |h: u64| iso(T0 + h * H);
    let body = json!({
        "version": 1, "includeCliproxySessions": false, "generatedAt": 1,
        "files": {
            "/gone/rollout-a.jsonl": { "path": "/gone/rollout-a.jsonl", "size": 1, "mtimeMs": 1, "entries": [
                { "inputTokens": 1000, "outputTokens": 50, "cacheCreationTokens": 0, "cacheReadTokens": 900, "model": "gpt-5.6-sol",
                  "sessionId": "019a-raw-session-a", "timestamp": at(3), "projectPath": "/private/project", "version": "0.1", "target": "codex" },
                { "inputTokens": 400, "outputTokens": 10, "cacheCreationTokens": 0, "cacheReadTokens": 300, "model": "gpt-5.6-sol",
                  "sessionId": "019a-raw-session-a", "timestamp": at(3), "projectPath": "/private/project", "version": "0.1", "target": "codex" }
            ]},
            "/gone/rollout-b.jsonl": { "path": "/gone/rollout-b.jsonl", "size": 1, "mtimeMs": 1, "entries": [
                { "inputTokens": 70, "outputTokens": 7, "cacheCreationTokens": 0, "cacheReadTokens": 0, "model": "gpt-6-astra",
                  "sessionId": "019a-raw-session-b", "timestamp": at(30), "projectPath": "/private/other", "version": "0.1", "target": "codex" }
            ]}
        }
    });
    std::fs::write(&file, body.to_string()).unwrap();
    let args = json!({ "path": file.to_str().unwrap(), "computer": "ubuntu" });
    let first = call(&engine, "activityImportCodexV1", args.clone());
    assert_eq!(first["imported"], true, "{first}");
    assert_eq!(first["records"], 3);
    let range = call(&engine, "activityRange", json!({ "fromMs": T0, "toMs": T0 + 2 * D }));
    let rows: Vec<(u64, u64, u64)> = range["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r[0].as_u64().unwrap(), r[5].as_u64().unwrap(), r[8].as_u64().unwrap()))
        .collect();
    assert_eq!(rows, vec![(T0 + 3 * H, 200, 1200), (T0 + 30 * H, 70, 0)]);
    let flags: Vec<u64> = range["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[13].as_u64().unwrap())
        .collect();
    assert_eq!(flags, vec![1, 1]);
    assert_eq!(range["rows"][0][6], 60);
    assert_eq!(
        range["quality"],
        json!([{ "tool": "codex", "flags": ["outputIncludesReasoningTwice"], "fromMs": T0 + 3 * H, "toMs": T0 + 31 * H }])
    );
    for s in range["sessions"]["sample"].as_array().unwrap() {
        assert_eq!(s["quality"], json!(["outputIncludesReasoningTwice"]));
    }
    assert!(
        range["rows"][0][10].is_null(),
        "no cost is invented; the server prices it"
    );
    assert_eq!(range["sessions"]["total"], 2);
    let dump = format!("{:?}", activity::dump_cells(&engine).unwrap());
    assert!(!dump.contains("raw-session") && !dump.contains("/private"));
    let sources = call(&engine, "activitySources", json!({ "fromMs": T0, "toMs": T0 + 2 * D }));
    assert_eq!(first["files"], 2);
    let counts = call(&engine, "activityCounts", json!({}));
    assert_eq!(counts["scans"], 1);
    assert!(
        sources["sources"][0]["oldestMs"].as_u64() == Some(T0 + 3 * H),
        "{sources}"
    );
    let again = call(&engine, "activityImportCodexV1", args);
    assert_eq!(again["imported"], false);
    let mut v2 = body.clone();
    v2["version"] = json!(2);
    let other = dir.join("v2.json");
    std::fs::write(&other, v2.to_string()).unwrap();
    assert!(
        ops::call(
            &engine,
            "activityImportCodexV1",
            &json!({ "path": other.to_str().unwrap(), "computer": "ubuntu" }).to_string()
        )
        .is_err()
    );
}

fn wall_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn a_future_dated_record_never_freezes_live_writes() {
    let dir = temp_dir("act-future");
    let engine = open(&dir);
    let now = wall_now();
    let hour = now / H * H;
    let ahead = hour + 10 * D;
    let probe = ingest(
        &engine,
        vec![complete(
            "ubuntu",
            ahead,
            vec![cell(ahead, Some(SESSION_A), "gpt-6", 5)],
        )],
    );
    assert_eq!(probe["put"], 0, "a record dated after now is not written: {probe}");
    let normal = ingest(
        &engine,
        vec![complete(
            "ubuntu",
            wall_now(),
            vec![cell(hour, Some(SESSION_A), "gpt-6", 100)],
        )],
    );
    assert_eq!(normal["put"], 1, "{normal}");
    assert_eq!(
        tokens_in(&engine, hour - H, hour + H),
        100,
        "the settle line stayed behind now"
    );
    let mut mixed = complete(
        "ubuntu",
        wall_now(),
        vec![
            cell(hour, Some(SESSION_A), "gpt-6", 120),
            cell(ahead, Some(SESSION_B), "gpt-6", 5),
        ],
    );
    mixed["counts"] = json!({ "futureDated": 2 });
    mixed["sessions"] = json!([
        { "sessionKey": SESSION_B, "first": iso(ahead), "last": iso(ahead + H), "parts": [] },
        { "sessionKey": SESSION_A, "first": iso(hour), "last": iso(ahead), "parts": [] }
    ]);
    let third = ingest(&engine, vec![mixed]);
    assert!(third["refused"].as_array().unwrap().is_empty(), "{third}");
    assert_eq!(tokens_in(&engine, hour - H, hour + H), 120);
    assert_eq!(tokens_in(&engine, hour, ahead + D), 120, "nothing stored after now");
    let sources = call(&engine, "activitySources", json!({ "fromMs": hour - D, "toMs": hour }));
    let src = &sources["sources"][0];
    assert_eq!(src["futureDated"], 3, "{sources}");
    assert!(src["lastReadMs"].as_u64().unwrap() <= wall_now());
    let range = call(
        &engine,
        "activityRange",
        json!({ "fromMs": hour - D, "toMs": wall_now() }),
    );
    let sample = range["sessions"]["sample"].as_array().unwrap();
    assert_eq!(sample.len(), 1, "{range}");
    assert_eq!(sample[0]["sessionKey"], SESSION_A);
    assert!(sample[0]["lastMs"].as_u64().unwrap() <= wall_now() + 5 * 60_000);
}

#[test]
fn a_single_tool_gap_is_named_beside_the_computers_union() {
    let dir = temp_dir("act-tool-gaps");
    let engine = open(&dir);
    let day1 = T0 + 40 * D;
    let mut codex = complete("mac", day1, vec![cell(day1 - 5 * H, Some(SESSION_A), "gpt-6", 5)]);
    codex["tool"] = json!("codex");
    let mut claude = complete(
        "mac",
        day1 + 12 * H,
        vec![cell(day1 + 9 * H, Some(SESSION_B), "opus", 3)],
    );
    claude["tool"] = json!("claude");
    ingest(&engine, vec![codex, claude]);
    let s = call(
        &engine,
        "activitySources",
        json!({ "fromMs": day1, "toMs": day1 + 11 * H }),
    );
    let computer = &s["computers"][0];
    assert!(
        computer["gaps"].as_array().unwrap().is_empty(),
        "the union of both tools covers the query: {computer}"
    );
    let tools = computer["toolGaps"].as_array().unwrap();
    assert_eq!(tools.len(), 1, "only Codex left a hole: {tools:?}");
    assert_eq!(tools[0]["tool"], "codex");
    let gaps = tools[0]["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0][0].as_u64(), Some(day1 + H));
    assert_eq!(gaps[0][1].as_u64(), Some(day1 + 12 * H));
}
