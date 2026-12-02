//! Per-message Analytics records (DESIGN 1.4a/3.3a, docs/store.md 12): a report's `messages[]`
//! are kept beside their hour cells, deduped by key on re-send, and never change the hour
//! totals the dashboard reads. Every store lives in a temporary folder; never the real home.

mod common;

use aac_store::activity;
use aac_store::engine::Engine;
use aac_store::ops;
use common::temp_dir;
use serde_json::{Value as Json, json};
use std::path::Path;

const H: u64 = 3_600_000;
const D: u64 = 86_400_000;
/// 2025-08-01T00:00:00Z (as tests/activity.rs): every read below is in the past.
const T0: u64 = 1_754_006_400_000;
const SESSION_A: &str = "0123456789abcdef";
const KEY_1: &str = "aaaaaaaaaaaaaaaa";
const KEY_2: &str = "bbbbbbbbbbbbbbbb";

fn iso(ms: u64) -> String {
    aac_store::usage::iso(ms as i64)
}

fn open(dir: &Path) -> Engine {
    ops::open_engine(dir.to_str().unwrap(), None, None).unwrap()
}

fn call(engine: &Engine, method: &str, args: Json) -> Json {
    ops::call(engine, method, &args.to_string()).unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn cell(hour: u64, tokens: u64) -> Json {
    json!({
        "hour": iso(hour), "sessionKey": SESSION_A, "route": "", "modelRaw": "gpt-6",
        "inputTokens": tokens, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "costUsd": tokens as f64 / 1e6, "fallbackCostUsd": 0.0, "events": 2,
    })
}

fn message(at: u64, key: &str, input: u64, output: u64) -> Json {
    json!({
        "at": iso(at), "key": key, "sessionKey": SESSION_A, "thread": null,
        "route": "", "modelRaw": "gpt-6",
        "inputTokens": input, "outputTokens": output,
        "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "loggedCostUsd": null, "costUsd": 0.001, "fallbackCostUsd": 0.0,
    })
}

/// A complete live read at `read_at` covering the 31 days before it, with messages.
fn complete(read_at: u64, cells: Vec<Json>, messages: Vec<Json>) -> Json {
    let from = (read_at - 31 * D) / H * H;
    json!({
        "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "codex",
        "readAt": iso(read_at), "state": "ok", "complete": true, "coverFrom": iso(from),
        "cells": cells, "messages": messages,
    })
}

fn ingest(engine: &Engine, reports: Vec<Json>) -> Json {
    call(engine, "activityIngest", json!({ "reports": reports }))
}

fn messages(engine: &Engine, from: u64, to: u64) -> Vec<Json> {
    let answer = call(
        engine,
        "activityMessages",
        json!({ "computer": "ubuntu", "tool": "codex", "fromMs": from, "toMs": to }),
    );
    answer["messages"].as_array().expect("messages list").clone()
}

fn range_rows(engine: &Engine, from: u64, to: u64) -> Json {
    call(engine, "activityRange", json!({ "fromMs": from, "toMs": to }))["rows"].clone()
}

#[test]
fn messages_are_kept_and_deduped_on_resend() {
    let dir = temp_dir("msg-keep");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let report = complete(
        read,
        vec![cell(hour, 150)],
        vec![
            message(hour + 60_000, KEY_1, 100, 10),
            message(hour + 120_000, KEY_2, 50, 5),
        ],
    );
    let first = ingest(&engine, vec![report.clone()]);
    assert_eq!(first["accepted"], 1, "refused: {}", first["refused"]);
    assert_eq!(first["messages"], 2);
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0]["key"], KEY_1);
    assert_eq!(kept[0]["sessionKey"], SESSION_A);
    assert_eq!(kept[0]["inputTokens"], 100);
    assert_eq!(kept[1]["key"], KEY_2);

    // The same report again (a re-read of the same logs): nothing is written twice.
    let again = ingest(&engine, vec![report]);
    assert_eq!(again["messages"], 0, "a re-send writes no message again: {again}");
    assert_eq!(messages(&engine, hour, hour + H).len(), 2);
}

#[test]
fn an_updated_message_replaces_by_key() {
    let dir = temp_dir("msg-update");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    ingest(
        &engine,
        vec![complete(
            read,
            vec![cell(hour, 100)],
            vec![message(hour + 1_000, KEY_1, 100, 10)],
        )],
    );
    // The same response read again with its final, larger counts (a streamed reply).
    let second = ingest(
        &engine,
        vec![complete(
            read + 60_000,
            vec![cell(hour, 100)],
            vec![message(hour + 1_000, KEY_1, 100, 42)],
        )],
    );
    assert_eq!(second["messages"], 1);
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 1, "one record per (tool, key): {kept:?}");
    assert_eq!(kept[0]["outputTokens"], 42);
}

#[test]
fn messages_do_not_change_hour_totals() {
    // Golden: the same cells with and without messages give the same Analytics rows.
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let plain_dir = temp_dir("msg-golden-plain");
    let plain = open(&plain_dir);
    ingest(&plain, vec![complete(read, vec![cell(hour, 150)], vec![])]);
    let rich_dir = temp_dir("msg-golden-rich");
    let rich = open(&rich_dir);
    ingest(
        &rich,
        vec![complete(
            read,
            vec![cell(hour, 150)],
            vec![
                message(hour + 60_000, KEY_1, 100, 10),
                message(hour + 120_000, KEY_2, 50, 5),
            ],
        )],
    );
    assert_eq!(range_rows(&plain, read - D, read), range_rows(&rich, read - D, read));
    let dump = |engine: &Engine| {
        activity::dump_cells(engine)
            .unwrap()
            .into_iter()
            .map(|(c, t, e)| format!("{c} {t} {} {} {}", e.h, e.m, e.i + e.o + e.cw + e.cr))
            .collect::<Vec<_>>()
    };
    assert_eq!(dump(&plain), dump(&rich));
}

#[test]
fn cross_day_reads_only_the_requested_computer_and_tool() {
    let engine = open(&temp_dir("msg-cross-day"));
    let first = T0 + 40 * D;
    let last = first + 2 * D;
    let read = last + H;
    let middle = first + D;
    let mut other_computer = complete(read, vec![cell(middle, 100)], vec![message(middle, KEY_1, 100, 0)]);
    other_computer["computer"] = json!("mac");
    let mut other_tool = complete(read, vec![cell(middle, 200)], vec![message(middle, KEY_2, 200, 0)]);
    other_tool["tool"] = json!("claude");
    let own = complete(
        read,
        vec![cell(first, 10), cell(last, 20)],
        vec![message(first, KEY_1, 10, 0), message(last, KEY_2, 20, 0)],
    );
    let result = ingest(&engine, vec![own, other_computer, other_tool]);
    assert_eq!(result["accepted"], 3, "{result}");
    let kept = messages(&engine, first, last);
    let totals = activity::hour_totals(&engine, "ubuntu", "codex", (first / H) as u32, (last / H) as u32).unwrap();
    assert_eq!(
        (
            kept.iter()
                .map(|m| m["inputTokens"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            totals
        ),
        (
            vec![10, 20],
            activity::HourTotals {
                cells: 2,
                tokens: 30,
                messages: 2
            }
        ),
    );
}

#[test]
fn a_message_label_never_reorders_the_hour_rows_or_their_dictionaries() {
    let plain = open(&temp_dir("msg-order-plain"));
    let with_messages = open(&temp_dir("msg-order-rich"));
    let read = T0 + 40 * D;
    let hour = read - H;
    let mut early_message = message(hour, KEY_1, 5, 0);
    early_message["modelRaw"] = json!("model-z");
    let mut model_a = cell(hour, 100);
    model_a["modelRaw"] = json!("model-a");
    let mut model_z = cell(hour, 200);
    model_z["modelRaw"] = json!("model-z");
    let read_bytes = |store: &Engine| {
        serde_json::to_vec(&call(store, "activityRange", json!({ "fromMs": hour, "toMs": read }))).unwrap()
    };
    let mut second = complete(read + 60_000, vec![model_a, model_z], vec![]);
    second["kind"] = json!("backfill");
    for (engine, messages) in [(&plain, vec![]), (&with_messages, vec![early_message])] {
        assert_eq!(
            ingest(engine, vec![complete(read, vec![cell(hour, 7)], messages)])["accepted"],
            1
        );
        assert_eq!(ingest(engine, vec![second.clone()])["accepted"], 1);
    }
    assert_eq!(read_bytes(&plain), read_bytes(&with_messages));
}

#[test]
fn a_legacy_day_close_and_readings_retirement_preserve_ledgered_messages() {
    use aac_store::engine::{Config, LogId, Projector};
    use aac_store::error::Result;
    use aac_store::event::Event;
    use aac_store::log::Finding;
    use redb::WriteTransaction;

    // The rollback projector can read hours and close their day, but does not know the
    // message event. A version change makes it replay just as an older binary would.
    struct HoursOnly;
    impl Projector for HoursOnly {
        fn name(&self) -> &'static str {
            "activity"
        }
        fn version(&self) -> u32 {
            0
        }
        fn reads(&self, _: LogId) -> bool {
            true
        }
        fn apply(&self, txn: &WriteTransaction, log: LogId, event: &Event) -> Result<Vec<Finding>> {
            if event.event_type == "activity.messages" {
                return Ok(Vec::new());
            }
            activity::ActivityProjector.apply(txn, log, event)
        }
        fn reset(&self, txn: &WriteTransaction) -> Result<()> {
            activity::ActivityProjector.reset(txn)
        }
    }

    // Test both replay with the readings present (the old close used to erase the message)
    // and replay after their retirement (a message must never depend on those segments).
    for retire in [false, true] {
        let dir = temp_dir("msg-rollback");
        let engine = open(&dir);
        let read = T0 + 40 * D;
        let hour = read - H;
        let report = complete(read, vec![cell(hour, 31)], vec![message(hour, KEY_1, 31, 0)]);
        assert_eq!(ingest(&engine, vec![report])["messages"], 1);
        let rows = range_rows(&engine, hour, hour);
        engine.close().unwrap();
        drop(engine);

        let old = Engine::open(&dir, Config::default(), vec![Box::new(HoursOnly)]).unwrap();
        assert!(messages(&old, hour, hour).is_empty());
        let closed = activity::close_days(&old, read + 80 * H).unwrap();
        assert_eq!(closed["closed"].as_array().unwrap().len(), 1);
        if retire {
            let mut logs = old.lock_logs();
            logs.readings.seal().unwrap();
            let start = logs.readings.manifest().segments.last().unwrap().start_seq;
            assert!(!logs.readings.retire_through(start).unwrap().is_empty());
        }
        old.close().unwrap();
        drop(old);

        let engine = open(&dir);
        assert_eq!(range_rows(&engine, hour, hour), rows);
        let kept = messages(&engine, hour, hour);
        assert_eq!(kept.len(), 1, "readings retired: {retire}");
        assert_eq!(kept[0]["key"], KEY_1);
    }
}

#[test]
fn a_failed_ledger_cell_commit_keeps_messages_pending_until_the_retry() {
    use aac_store::engine::{Config, LogId, Projector};
    use aac_store::error::{Error, Result};
    use aac_store::event::Event;
    use aac_store::log::Finding;
    use redb::WriteTransaction;

    struct FailLedgerCells;
    impl Projector for FailLedgerCells {
        fn name(&self) -> &'static str {
            "activity"
        }
        fn version(&self) -> u32 {
            activity::ACTIVITY_PROJECTOR_VERSION
        }
        fn reads(&self, _: LogId) -> bool {
            true
        }
        fn apply(&self, txn: &WriteTransaction, log: LogId, event: &Event) -> Result<Vec<Finding>> {
            if log == LogId::Ledger && event.event_type == "activity.cells" {
                return Err(Error::new("fixture_io", "interrupted before closed-hour cells"));
            }
            activity::ActivityProjector.apply(txn, log, event)
        }
        fn reset(&self, txn: &WriteTransaction) -> Result<()> {
            activity::ActivityProjector.reset(txn)
        }
    }

    let dir = temp_dir("msg-log-boundary");
    let engine = Engine::open(&dir, Config::default(), vec![Box::new(FailLedgerCells)]).unwrap();
    let closed_hour = T0 + 40 * D;
    let open_hour = closed_hour + D;
    engine
        .commit(LogId::Ledger, |batch| {
            let payload = aac_store::msgpack::from_json(&json!({
                "day": closed_hour / D, "part": 0, "parts": 1,
            }))?;
            batch.push(Event::new("activity.day_closed", open_hour, payload))?;
            Ok(())
        })
        .unwrap();
    let report = typed(complete(
        open_hour + H,
        vec![cell(closed_hour, 17), cell(open_hour, 23)],
        vec![message(closed_hour, KEY_1, 17, 0), message(open_hour, KEY_2, 23, 0)],
    ));
    assert_eq!(
        activity::ingest(&engine, std::slice::from_ref(&report))
            .err()
            .unwrap()
            .code,
        "fixture_io"
    );
    engine.close().unwrap();
    drop(engine);

    let engine = open(&dir);
    let before = activity::hour_totals(
        &engine,
        "ubuntu",
        "codex",
        (closed_hour / H) as u32,
        (open_hour / H) as u32,
    )
    .unwrap();
    assert_eq!((before.cells, before.tokens, before.messages), (1, 23, 0));
    let retried = activity::ingest(&engine, &[report]).unwrap();
    assert_eq!((retried.put, retried.messages), (1, 2));
    assert_eq!(messages(&engine, closed_hour, open_hour).len(), 2);
}

#[test]
fn malformed_messages_refuse_the_whole_report() {
    let dir = temp_dir("msg-refuse");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    for bad in [
        // not a 16-hex dedupe key
        json!({ "at": iso(hour), "key": "not-a-key", "modelRaw": "gpt-6",
                "inputTokens": 1, "outputTokens": 1, "cacheCreationTokens": 0,
                "cacheReadTokens": 0, "costUsd": 0.0 }),
        // a credential-shaped model label (the shared secret policy)
        json!({ "at": iso(hour), "key": KEY_1, "modelRaw": "someone@example.com",
                "inputTokens": 1, "outputTokens": 1, "cacheCreationTokens": 0,
                "cacheReadTokens": 0, "costUsd": 0.0 }),
        // a negative cost
        json!({ "at": iso(hour), "key": KEY_1, "modelRaw": "gpt-6",
                "inputTokens": 1, "outputTokens": 1, "cacheCreationTokens": 0,
                "cacheReadTokens": 0, "costUsd": -1.0 }),
    ] {
        let result = ingest(&engine, vec![complete(read, vec![cell(hour, 10)], vec![bad])]);
        assert_eq!(result["accepted"], 0, "{result}");
        assert_eq!(result["refused"][0]["code"], "invalid", "{result}");
    }
    assert!(messages(&engine, hour, hour + H).is_empty());
    assert_eq!(range_rows(&engine, read - D, read), json!([]));
}

#[test]
fn messages_only_ride_reads_that_may_carry_cells() {
    let dir = temp_dir("msg-state");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let mut failed = complete(read, vec![], vec![message(hour, KEY_1, 1, 1)]);
    failed["state"] = json!("unreadable");
    failed["complete"] = json!(false);
    failed["coverFrom"] = Json::Null;
    let result = ingest(&engine, vec![failed]);
    assert_eq!(result["accepted"], 0, "a failed read carries no messages: {result}");
}

fn typed(report: Json) -> aac_store::contract::Report {
    serde_json::from_value(report).expect("typed report")
}

#[test]
fn reimport_replaces_an_old_hour_and_its_messages() {
    let dir = temp_dir("msg-reimport");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;
    // What the first, buggy collector read: 150 tokens and both messages.
    ingest(
        &engine,
        vec![complete(
            read,
            vec![cell(hour, 150)],
            vec![
                message(hour + 60_000, KEY_1, 100, 10),
                message(hour + 120_000, KEY_2, 50, 5),
            ],
        )],
    );
    // The fixed collector's re-read of the same logs: KEY_2 was a double count.
    let fixed = typed(complete(
        read + H,
        vec![cell(hour, 100)],
        vec![message(hour + 60_000, KEY_1, 100, 10)],
    ));
    let dry = activity::reimport_hours(&engine, &fixed, abs_hour, abs_hour, true).unwrap();
    assert_eq!(
        (dry.before.cells, dry.before.tokens, dry.before.messages),
        (1, 150, 2),
        "the dry run names what is stored"
    );
    assert_eq!(
        (dry.after.cells, dry.after.tokens, dry.after.messages),
        (1, 100, 1),
        "and what the re-read holds"
    );
    assert_eq!(messages(&engine, hour, hour + H).len(), 2, "a dry run writes nothing");

    let done = activity::reimport_hours(&engine, &fixed, abs_hour, abs_hour, false).unwrap();
    assert_eq!(done.after.tokens, 100);
    assert_eq!(done.cleared_hours, 1);
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["key"], KEY_1);
    // The hour total the dashboard reads is the corrected one, lower than before: a plain
    // ingest behind the settle line could never do this.
    let rows = range_rows(&engine, hour, hour);
    assert_eq!(rows[0][5], 100, "{rows}");

    // Re-importing the same re-read again changes nothing.
    let again = activity::reimport_hours(&engine, &fixed, abs_hour, abs_hour, false).unwrap();
    assert_eq!(
        (again.put, again.deleted, again.messages, again.cleared_hours),
        (0, 0, 0, 0)
    );
}

#[test]
fn scanner_messages_sum_to_their_hour_cells() {
    // Golden (collect level): the same events as compact rows and as per-message records
    // shape into one report whose cells and messages carry the same token totals, and the
    // Analytics answer equals the one built without messages.
    use aac_store::collect::{self, Pricing, PricingResolution, Rates};
    use aac_store::report;
    use aac_store::scan_row::{Interner, ScanMessage, ScanRow};

    struct Flat;
    impl Pricing for Flat {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
            PricingResolution {
                rates: Rates {
                    input: 1.0,
                    output: 2.0,
                    cache_creation: 3.0,
                    cache_read: 0.5,
                },
                source: "test".into(),
            }
        }
    }

    let dir = temp_dir("msg-scanner-golden");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let hour_label = {
        let text = iso(hour);
        format!("{} {}", &text[..10], &text[11..13])
    };
    let mut interner = Interner::default();
    // Two events of one session and model in one hour: 100+10 in, 10+5 out.
    let rows: Vec<ScanRow> =
        [json!({"k":"codex","f":"file-a","m":"gpt-6","h":hour_label,"i":110,"o":15,"cr":7,"cw":0,"c":0.0,"n":2})]
            .iter()
            .map(|row| ScanRow::from_value(row, &mut interner))
            .collect();
    let srows: Vec<ScanRow> = [
        json!({"k":"codex","f":"file-a","s":SESSION_A,"m":"gpt-6","a":hour,"z":hour + 120_000,"i":110,"o":15,"cr":7,"cw":0,"c":0.0,"n":2}),
    ]
    .iter()
    .map(|row| ScanRow::from_value(row, &mut interner))
    .collect();
    let msgs: Vec<ScanMessage> = [
        json!({"k":"codex","f":"file-a","key":KEY_1,"at":hour + 60_000,"s":SESSION_A,"m":"gpt-6","p":null,"i":100,"o":10,"cr":7,"cw":0,"c":0.0}),
        json!({"k":"codex","f":"file-a","key":KEY_2,"at":hour + 120_000,"s":SESSION_A,"m":"gpt-6","p":null,"i":10,"o":5,"cr":0,"cw":0,"c":0.0}),
    ]
    .iter()
    .map(|msg| ScanMessage::from_value(msg, &mut interner))
    .collect();

    let build = |with_messages: bool| {
        let mut worker = collect::worker_from_rows(
            &rows.iter().collect::<Vec<_>>(),
            &srows.iter().collect::<Vec<_>>(),
            "ubuntu",
            read as i64,
            &Flat,
        );
        if with_messages {
            let (list, future) = collect::report_messages(&msgs.iter().collect::<Vec<_>>(), read as i64, &Flat);
            assert_eq!(future, 0);
            worker["reportMessages"] = Json::Array(list);
        }
        let value = report::rows_report(&report::RowsReportArgs {
            computer: "ubuntu",
            tool: "codex",
            data: &[worker],
            kind: "backfill",
            read_at: read as i64,
            complete: true,
            unreadable_records: None,
            cause: None,
            now: read as i64,
        });
        typed(value)
    };

    let plain_dir = temp_dir("msg-scanner-plain");
    let plain = open(&plain_dir);
    activity::ingest(&plain, &[build(false)]).unwrap();
    activity::ingest(&engine, &[build(true)]).unwrap();

    assert_eq!(
        range_rows(&plain, read - D, read),
        range_rows(&engine, read - D, read),
        "the Analytics rows are the cells' alone"
    );
    let cells = activity::dump_cells(&engine).unwrap();
    let cell_tokens: u64 = cells.iter().map(|(_, _, e)| e.i + e.o + e.cw + e.cr).sum();
    let kept = activity::dump_messages(&engine).unwrap();
    assert_eq!(kept.len(), 2);
    let msg_tokens: u64 = kept.iter().map(|(_, _, e)| e.i + e.o + e.cw + e.cr).sum();
    assert_eq!(cell_tokens, 132);
    assert_eq!(msg_tokens, cell_tokens, "the messages sum to their hour cell");
    // Route and model labels agree between the two shapes of the same events.
    assert_eq!(cells[0].2.r, kept[0].2.r);
    assert_eq!(cells[0].2.m, kept[0].2.m);
    assert_eq!(cells[0].2.s.as_deref(), kept[0].2.s.as_deref());
}

#[test]
fn messages_survive_day_close() {
    let dir = temp_dir("msg-close");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    ingest(
        &engine,
        vec![complete(
            read,
            vec![cell(hour, 150)],
            vec![message(hour + 5_000, KEY_1, 100, 10)],
        )],
    );
    // Close every day that has finished (74 hours after it ends).
    let closed = activity::close_days(&engine, read + 80 * H).unwrap();
    assert!(!closed["closed"].as_array().unwrap().is_empty(), "{closed}");
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["key"], KEY_1);
    let counts = call(&engine, "activityCounts", json!({}));
    assert_eq!(counts["messages"], 1, "{counts}");
}
