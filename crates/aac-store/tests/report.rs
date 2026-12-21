use aac_store::activity::IngestResult;
use aac_store::report::{self, Ingestor, Remember, ReportArgs, RowsReportArgs};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

fn vectors() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/spec/analytics-writers/report-vectors.json"
    );
    let text = std::fs::read_to_string(path).expect("report-vectors.json (run the generator)");
    serde_json::from_str(&text).expect("vectors parse")
}

fn numbers(value: &Value) -> Value {
    match value {
        Value::Number(n) => serde_json::json!(n.as_f64().expect("finite vector number")),
        Value::Array(list) => Value::Array(list.iter().map(numbers).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), numbers(v)))
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

fn string_set(value: &Value) -> HashSet<String> {
    value
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn local_map(value: &Value) -> HashMap<String, Vec<Value>> {
    value
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_array().cloned().unwrap_or_default()))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn passes_match_the_ts_builder() {
    let doc = vectors();
    for case in doc["passes"].as_array().expect("passes") {
        let input = &case["input"];
        let local = local_map(&input["local"]);
        let remote = input["remote"].as_array().cloned().unwrap_or_default();
        let states = input["states"].as_array().cloned().unwrap_or_default();
        let local_complete = string_set(&input["localComplete"]);
        let scanner_owned = string_set(&input["scannerOwned"]);
        let args = ReportArgs {
            local: &local,
            remote: &remote,
            states: &states,
            window_from_ms: input["windowFromMs"].as_i64().expect("windowFromMs"),
            now: input["now"].as_i64().expect("now"),
            local_complete: &local_complete,
            scanner_owned: &scanner_owned,
        };
        let got = numbers(&Value::Array(report::build_activity_reports(&args)));
        let expected = numbers(&case["expected"]);
        assert_eq!(got, expected, "pass {}", case["name"].as_str().unwrap_or("?"));
        let typed = report::contract_reports(&report::build_activity_reports(&args)).expect("contract reports");
        assert_eq!(typed.len(), states.len(), "pass {} report count", case["name"]);
    }
}

#[test]
fn rows_reports_match_the_ts_builder() {
    let doc = vectors();
    for case in doc["rows"].as_array().expect("rows") {
        let input = &case["input"];
        let data = input["data"].as_array().cloned().unwrap_or_default();
        let args = RowsReportArgs {
            computer: input["computer"].as_str().expect("computer"),
            tool: input["tool"].as_str().expect("tool"),
            data: &data,
            kind: input["kind"].as_str().expect("kind"),
            read_at: input["readAt"].as_i64().expect("readAt"),
            complete: input["complete"].as_bool().expect("complete"),
            unreadable_records: None,
            cause: input["cause"].as_str(),
            now: input["now"].as_i64().expect("now"),
        };
        let got = numbers(&report::rows_report(&args));
        let expected = numbers(&case["expected"]);
        assert_eq!(got, expected, "rows {}", case["name"].as_str().unwrap_or("?"));
        report::contract_reports(&[report::rows_report(&args)]).expect("contract report");
    }
}

type Trim = fn(&mut Ingestor, &[Value]) -> (Vec<Value>, Vec<Remember>);

fn oracle_trim(ingestor: &mut Ingestor, reports: &[Value]) -> (Vec<Value>, Vec<Remember>) {
    ingestor.trim(reports)
}

fn scanner_trim(ingestor: &mut Ingestor, reports: &[Value]) -> (Vec<Value>, Vec<Remember>) {
    report::contract_reports(reports)
        .expect("contract reports")
        .into_iter()
        .map(|report| {
            let (trimmed, remember) = ingestor.trim_scanner_report(report);
            (serde_json::to_value(trimmed).expect("trimmed report"), remember)
        })
        .unzip()
}

#[test]
fn ingestor_trims_unchanged_days_and_sessions() {
    trims_unchanged_days_and_sessions(oracle_trim);
}

#[test]
fn scanner_trim_drops_unchanged_days_and_sessions() {
    trims_unchanged_days_and_sessions(scanner_trim);
}

fn trims_unchanged_days_and_sessions(trim: Trim) {
    let doc = vectors();
    let case = &doc["passes"][0];
    let input = &case["input"];
    let local = local_map(&input["local"]);
    let remote = input["remote"].as_array().cloned().unwrap_or_default();
    let states = input["states"].as_array().cloned().unwrap_or_default();
    let local_complete = string_set(&input["localComplete"]);
    let scanner_owned = string_set(&input["scannerOwned"]);
    let args = ReportArgs {
        local: &local,
        remote: &remote,
        states: &states,
        window_from_ms: input["windowFromMs"].as_i64().unwrap(),
        now: input["now"].as_i64().unwrap(),
        local_complete: &local_complete,
        scanner_owned: &scanner_owned,
    };
    let reports = report::build_activity_reports(&args);
    let mut ingestor = Ingestor::new();

    let (first, remember) = trim(&mut ingestor, &reports);
    assert!(first.iter().all(|r| r["sameDays"].as_array().is_none_or(Vec::is_empty)));
    let first_cells: usize = first
        .iter()
        .map(|r| r["cells"].as_array().map(Vec::len).unwrap_or(0))
        .sum();
    assert!(first_cells > 0, "first pass sends cells");
    ingestor.accept(remember, &IngestResult::default());

    let (second, remember) = trim(&mut ingestor, &reports);
    for r in &second {
        assert_eq!(r["cells"].as_array().map(Vec::len), Some(0), "unchanged cells dropped");
        assert!(r["sameDays"].as_array().is_some_and(|d| !d.is_empty()));
    }
    ingestor.accept(remember, &IngestResult::default());

    let (third, remember) = trim(&mut ingestor, &reports);
    ingestor.accept(
        remember,
        &IngestResult {
            refused: vec![serde_json::json!({"index": 0})],
            ..IngestResult::default()
        },
    );
    let (fourth, _) = trim(&mut ingestor, &reports);
    let fourth_cells: usize = fourth[0]["cells"].as_array().map(Vec::len).unwrap_or(0);
    assert!(fourth_cells > 0, "refused source resent");
    let _ = third;
}

#[test]
fn ingestor_bounds_resends_for_skipped_days_until_the_watermark() {
    bounds_resends_for_skipped_days_until_the_watermark(oracle_trim);
}

#[test]
fn scanner_trim_bounds_resends_for_skipped_days_until_the_watermark() {
    bounds_resends_for_skipped_days_until_the_watermark(scanner_trim);
}

fn bounds_resends_for_skipped_days_until_the_watermark(trim: Trim) {
    let hour = "2025-08-01T00:00:00.000Z";
    let hour_ms = 1_754_006_400_000u64;
    let hour_index = (hour_ms / 3_600_000) as u32;
    let watermark = hour_ms + 50 * 60_000;
    let report = |read_at: &str, tokens: u64| {
        serde_json::json!({
            "schema": aac_store::contract::REPORT_SCHEMA, "computer": "ubuntu", "tool": "codex",
            "readAt": read_at, "state": "ok", "complete": true,
            "cells": [{"hour": hour, "route": "codex", "modelRaw": "gpt-test", "inputTokens": tokens,
                "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0, "quality": []}],
            "sessions": [],
        })
    };
    let skipped = || IngestResult {
        skipped_cell_hours: [(0usize, vec![hour_index])].into_iter().collect(),
        skipped_observed_at_ms: [(0usize, watermark)].into_iter().collect(),
        ..IngestResult::default()
    };
    let sent = |reports: &[Value]| reports[0]["cells"].as_array().map(Vec::len).unwrap_or(0);
    let mut ingestor = Ingestor::new();
    let (first, remember) = trim(&mut ingestor, &[report("2025-08-01T00:50:00.000Z", 1200)]);
    assert_eq!(sent(&first), 1);
    ingestor.accept(remember, &IngestResult::default());
    let (second, remember) = trim(&mut ingestor, &[report("2025-08-01T00:10:00.000Z", 200)]);
    assert_eq!(sent(&second), 1);
    ingestor.accept(remember, &skipped());
    let (third, remember) = trim(&mut ingestor, &[report("2025-08-01T00:20:00.000Z", 200)]);
    assert_eq!(sent(&third), 0);
    assert_eq!(third[0]["sameDays"], serde_json::json!([hour_ms / 86_400_000]));
    ingestor.accept(remember, &IngestResult::default());
    let (fourth, remember) = trim(&mut ingestor, &[report("2025-08-01T00:30:00.000Z", 250)]);
    assert_eq!(sent(&fourth), 1);
    ingestor.accept(remember, &skipped());
    let (fifth, remember) = trim(&mut ingestor, &[report("2025-08-01T00:40:00.000Z", 250)]);
    assert_eq!(sent(&fifth), 0);
    ingestor.accept(remember, &IngestResult::default());
    let (sixth, remember) = trim(&mut ingestor, &[report("2025-08-01T01:00:00.000Z", 250)]);
    assert_eq!(sent(&sixth), 1);
    ingestor.accept(remember, &IngestResult::default());
    let (seventh, _) = trim(&mut ingestor, &[report("2025-08-01T01:10:00.000Z", 250)]);
    assert_eq!(sent(&seventh), 0);
}

#[test]
fn handed_over_results_build_the_same_reports_even_for_a_repeated_source() {
    let doc = vectors();
    let mut moved = 0usize;
    for case in doc["passes"].as_array().expect("passes") {
        let input = &case["input"];
        let local = local_map(&input["local"]);
        let remote = input["remote"].as_array().cloned().unwrap_or_default();
        let states = input["states"].as_array().cloned().unwrap_or_default();
        let local_complete = string_set(&input["localComplete"]);
        let scanner_owned = string_set(&input["scannerOwned"]);
        let window_from_ms = input["windowFromMs"].as_i64().expect("windowFromMs");
        let now = input["now"].as_i64().expect("now");
        let borrowed = report::build_activity_reports(&ReportArgs {
            local: &local,
            remote: &remote,
            states: &states,
            window_from_ms,
            now,
            local_complete: &local_complete,
            scanner_owned: &scanner_owned,
        });
        let name = case["name"].as_str().unwrap_or("?");
        let owned = report::build_activity_reports_owned(report::OwnedReportArgs {
            local: local.clone(),
            remote: remote.clone(),
            states: &states,
            window_from_ms,
            now,
            local_complete: &local_complete,
            scanner_owned: &scanner_owned,
        });
        assert_eq!(
            serde_json::to_string(&owned).unwrap(),
            serde_json::to_string(&borrowed).unwrap(),
            "pass {name}"
        );
        let twice: Vec<Value> = states.iter().chain(states.iter()).cloned().collect();
        let repeated = report::build_activity_reports_owned(report::OwnedReportArgs {
            local: local.clone(),
            remote: remote.clone(),
            states: &twice,
            window_from_ms,
            now,
            local_complete: &local_complete,
            scanner_owned: &scanner_owned,
        });
        let expected: Vec<&Value> = borrowed.iter().chain(borrowed.iter()).collect();
        assert_eq!(
            serde_json::to_string(&repeated).unwrap(),
            serde_json::to_string(&expected).unwrap(),
            "pass {name} with every source listed twice"
        );
        moved += borrowed
            .iter()
            .map(|r| r["cells"].as_array().map_or(0, Vec::len) + r["sessions"].as_array().map_or(0, Vec::len))
            .sum::<usize>();
    }
    assert!(moved > 0, "the vectors carry cells and sessions to move");
}
