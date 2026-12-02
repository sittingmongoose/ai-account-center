//! `aac-xtask reimport-hours` over a saved scanner answer: a dry run writes nothing, a
//! real run replaces the chosen hours and their messages, and a range whose logs hold
//! nothing is refused. Every store and home here is temporary; never the real one.

use serde_json::{Value as Json, json};
use std::path::Path;

const H: u64 = 3_600_000;
const D: u64 = 86_400_000;
const T0: u64 = 1_754_006_400_000; // 2025-08-01T00:00:00Z
const SESSION_A: &str = "0123456789abcdef";

fn iso(ms: u64) -> String {
    aac_store::usage::iso(ms as i64)
}

fn open(dir: &Path) -> aac_store::engine::Engine {
    aac_store::ops::open_engine(dir.to_str().expect("utf8 dir"), None, None).expect("open store")
}

fn seed(store: &Path, read: u64, hour: u64) {
    let engine = open(store);
    let from = (read - 31 * D) / H * H;
    let report = json!({
        "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "codex",
        "readAt": iso(read), "state": "ok", "complete": true, "coverFrom": iso(from),
        "cells": [{
            "hour": iso(hour), "sessionKey": SESSION_A, "route": "", "modelRaw": "gpt-6",
            "inputTokens": 150, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
            "costUsd": 0.0, "fallbackCostUsd": 0.0, "events": 2,
        }],
        "messages": [
            {"at": iso(hour + 60_000), "key": "aaaaaaaaaaaaaaaa", "sessionKey": SESSION_A,
             "route": "", "modelRaw": "gpt-6", "inputTokens": 100, "outputTokens": 10,
             "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.0},
            {"at": iso(hour + 120_000), "key": "bbbbbbbbbbbbbbbb", "sessionKey": SESSION_A,
             "route": "", "modelRaw": "gpt-6", "inputTokens": 50, "outputTokens": 5,
             "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.0},
        ],
    });
    let answer = aac_store::ops::call(
        &engine,
        "activityIngest",
        &json!({ "reports": [report] }).to_string(),
    )
    .expect("seed ingest");
    assert_eq!(answer["accepted"], 1, "{answer}");
    engine.close().expect("close");
}

fn totals(store: &Path, hour: u64) -> (usize, u64, usize) {
    let engine = open(store);
    let totals = aac_store::activity::hour_totals(
        &engine,
        "ubuntu",
        "codex",
        (hour / H) as u32,
        (hour / H) as u32,
    )
    .expect("totals");
    engine.close().expect("close");
    (totals.cells, totals.tokens, totals.messages)
}

/// The corrected re-read as a scanner answer: the second event was a double count.
fn answer_file(dir: &Path, hour: u64) -> std::path::PathBuf {
    let label = {
        let text = iso(hour);
        format!("{} {}", &text[..10], &text[11..13])
    };
    let answer = json!({
        "version": 2, "truncated": false, "reader": {"name": "aac-usage-scan"},
        "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
        "rows": [{"k":"codex","f":"file-a","m":"gpt-6","h":label,"i":100,"o":10,"cr":0,"cw":0,"c":0.0,"n":1}],
        "srows": [{"k":"codex","f":"file-a","s":SESSION_A,"m":"gpt-6","a":hour,"z":hour + 60_000,"i":100,"o":10,"cr":0,"cw":0,"c":0.0,"n":1}],
        "messages": [{"k":"codex","f":"file-a","key":"aaaaaaaaaaaaaaaa","at":hour + 60_000,
                      "s":SESSION_A,"m":"gpt-6","p":null,"i":100,"o":10,"cr":0,"cw":0,"c":0.0}],
        "discovery": {},
    });
    let path = dir.join("answer.json");
    std::fs::write(&path, answer.to_string()).expect("write answer");
    path
}

fn args(ccs: &Path, store: &Path, answer: &Path, hour: u64, dry: bool) -> Vec<String> {
    let mut args = vec![
        "--computer".into(),
        "ubuntu".into(),
        "--tool".into(),
        "codex".into(),
        "--from".into(),
        iso(hour),
        "--to".into(),
        iso(hour),
        "--ccs-home".into(),
        ccs.to_string_lossy().into_owned(),
        "--store".into(),
        store.to_string_lossy().into_owned(),
        "--answer".into(),
        answer.to_string_lossy().into_owned(),
    ];
    if dry {
        args.push("--dry-run".into());
    }
    args
}

#[test]
fn reimport_hours_dry_run_then_replaces() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    std::fs::create_dir_all(&store).expect("store dir");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed(&store, read, hour);
    assert_eq!(totals(&store, hour), (1, 150, 2));

    let answer = answer_file(tmp.path(), hour);
    aac_xtask::reimport::run(&args(&ccs, &store, &answer, hour, true)).expect("dry run");
    assert_eq!(
        totals(&store, hour),
        (1, 150, 2),
        "a dry run writes nothing"
    );

    aac_xtask::reimport::run(&args(&ccs, &store, &answer, hour, false)).expect("reimport");
    assert_eq!(
        totals(&store, hour),
        (1, 110, 1),
        "the hour and its messages are the re-read's"
    );
}

#[test]
fn reimport_hours_refuses_a_range_whose_logs_are_gone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    std::fs::create_dir_all(&store).expect("store dir");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed(&store, read, hour);

    let empty = json!({
        "version": 2, "truncated": false, "reader": {"name": "aac-usage-scan"},
        "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
        "rows": [], "srows": [], "messages": [], "discovery": {},
    });
    let answer = tmp.path().join("empty.json");
    std::fs::write(&answer, empty.to_string()).expect("write answer");
    let err = aac_xtask::reimport::run(&args(&ccs, &store, &answer, hour, false))
        .expect_err("an empty re-read must refuse");
    assert!(err.to_string().contains("no codex source records"), "{err}");
    assert_eq!(totals(&store, hour), (1, 150, 2), "stored history stands");
}
