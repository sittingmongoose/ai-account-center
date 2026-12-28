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

fn publish(
    engine: &Engine,
    pending: &aac_store::contract::Report,
    window: usize,
    mut before_window: impl FnMut(usize),
) -> aac_store::error::Result<activity::Published> {
    let read = aac_store::contract::Report {
        messages: Vec::new(),
        ..pending.clone()
    };
    let mut places = activity::PendingMessages::new(&read)?;
    for message in &pending.messages {
        places.place(&message.key, &message.at)?;
    }
    places.publish(engine, window, |range| {
        before_window(range.start / window);
        Ok(pending.messages[range].to_vec())
    })
}

fn publish_whole(engine: &Engine, pending: &aac_store::contract::Report) -> Vec<usize> {
    publish(engine, pending, pending.messages.len(), |_| {})
        .unwrap()
        .entries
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
fn rollback_readings_message_updates_survive_reupgrade_and_rebuild() {
    use aac_store::engine::{Config, LogId, Projector};
    use aac_store::error::Result;
    use aac_store::event::Event;
    use aac_store::log::Finding;
    use redb::WriteTransaction;

    struct LegacyActivity(u32);
    impl Projector for LegacyActivity {
        fn name(&self) -> &'static str {
            "activity"
        }
        fn version(&self) -> u32 {
            self.0
        }
        fn reads(&self, _: LogId) -> bool {
            true
        }
        fn apply(&self, txn: &WriteTransaction, log: LogId, event: &Event) -> Result<Vec<Finding>> {
            activity::ActivityProjector.apply(txn, log, event)
        }
        fn reset(&self, txn: &WriteTransaction) -> Result<()> {
            activity::ActivityProjector.reset(txn)
        }
    }

    let dir = temp_dir("msg-rollback-update");
    let read = T0 + 40 * D;
    let hour = read - H;
    {
        let engine = open(&dir);
        let result = ingest(
            &engine,
            vec![complete(
                read,
                vec![cell(hour, 100)],
                vec![message(hour + 1_000, KEY_1, 100, 10)],
            )],
        );
        assert_eq!(result["messages"], 1);
        engine.close().unwrap();
    }

    let output_tokens = |engine: &Engine| {
        messages(engine, hour, hour + H)
            .iter()
            .map(|message| message["outputTokens"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    {
        let rollback = Engine::open(&dir, Config::default(), vec![Box::new(LegacyActivity(1))]).unwrap();
        assert_eq!(output_tokens(&rollback), [10]);
        rollback
            .commit(LogId::Readings, |batch| {
                let payload = aac_store::msgpack::from_json(&json!({
                    "c": "ubuntu", "t": "codex",
                    "put": [
                        {"at": hour + 1_000, "k": KEY_1, "s": SESSION_A, "m": "gpt-6", "i": 100, "o": 42},
                        {"at": hour + 2_000, "k": KEY_2, "s": SESSION_A, "m": "gpt-6", "i": 100, "o": 31},
                    ],
                }))?;
                let observed_at = aac_store::engine::now_ms() + 1;
                batch.push(Event::new("activity.messages", observed_at, payload))?;
                Ok(())
            })
            .unwrap();
        assert_eq!(output_tokens(&rollback), [42, 31]);
        rollback.close().unwrap();
    }

    {
        let release69 = Engine::open(&dir, Config::default(), vec![Box::new(LegacyActivity(2))]).unwrap();
        assert_eq!(output_tokens(&release69), [10, 31]);
        let closed = activity::close_days(&release69, read + 80 * H).unwrap();
        assert_eq!(closed["closed"].as_array().unwrap().len(), 1);
        release69.close().unwrap();
    }

    for phase in ["re-upgrade", "restart", "rebuild", "restart after rebuild"] {
        if phase == "rebuild" {
            std::fs::rename(dir.join("aac.redb"), dir.join("before-rebuild.redb")).unwrap();
        }
        let engine = open(&dir);
        assert_eq!(output_tokens(&engine), [42, 31], "{phase}");
        engine.close().unwrap();
    }
}

#[test]
fn rollback_message_clears_replay_between_ledger_writes_and_day_close_snapshots() {
    use aac_store::engine::LogId;
    use aac_store::event::Event;

    let dir = temp_dir("msg-rollback-clear");
    let hour = T0 + 40 * D;
    let abs_hour = (hour / H) as u32;
    let record = |hour: u64, key: &str, output: u64| json!({"at": hour, "k": key, "m": "gpt-6", "o": output});
    let first = json!({
        "c": "ubuntu", "t": "codex",
        "put": [record(hour, KEY_1, 10), record(hour, KEY_2, 12)],
    });
    let clear = json!({
        "c": "ubuntu", "t": "codex",
        "clear": [abs_hour, abs_hour + 1], "put": [record(hour, KEY_1, 42)],
    });
    let close = json!({
        "day": hour / D, "part": 0, "parts": 2,
    });
    let snapshot = json!({
        "day": hour / D, "part": 1, "parts": 2,
        "msgs": [{
            "c": "ubuntu", "t": "codex",
            "put": [record(hour, KEY_1, 55), record(hour + H, "cccccccccccccccc", 31)],
        }],
    });
    let output_tokens = |engine: &Engine| {
        messages(engine, hour, hour + 2 * H)
            .iter()
            .map(|message| message["outputTokens"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    {
        let engine = open(&dir);
        for (offset, log, kind, payload) in [
            (0, LogId::Ledger, "activity.messages", first),
            (1, LogId::Readings, "activity.messages", clear),
            (2, LogId::Ledger, "activity.day_closed", close),
            (2, LogId::Ledger, "activity.day_closed", snapshot),
        ] {
            engine
                .commit(log, |batch| {
                    batch.push(Event::new(
                        kind,
                        hour + offset,
                        aac_store::msgpack::from_json(&payload)?,
                    ))?;
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(output_tokens(&engine), [42, 31]);
        engine.close().unwrap();
    }

    std::fs::rename(dir.join("aac.redb"), dir.join("before-rebuild.redb")).unwrap();
    let engine = open(&dir);
    assert_eq!(output_tokens(&engine), [42, 31]);
    engine.close().unwrap();
}

#[test]
fn cross_hour_scanner_revision_moves_the_single_message() {
    let dir = temp_dir("msg-cross-hour-revision");
    let ten_am = T0 + 40 * D + 10 * H;
    let original_at = ten_am - 2_000;
    let revised_at = ten_am + 2_000;
    let key = "59aa4ad5589f17ff";
    {
        let engine = open(&dir);
        let original = complete(ten_am, vec![cell(ten_am - H, 3)], vec![message(original_at, key, 0, 3)]);
        assert_eq!(ingest(&engine, vec![original])["messages"], 1);
        let revised_cells = complete(ten_am + 3_000, vec![cell(ten_am, 25)], vec![]);
        assert_eq!(ingest(&engine, vec![revised_cells])["accepted"], 1);
        let pending = typed(complete(ten_am + 3_000, vec![], vec![message(revised_at, key, 0, 25)]));
        assert_eq!(publish_whole(&engine, &pending), [0]);
        let kept = messages(&engine, original_at, revised_at);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["outputTokens"], 25);

        let partial = |read, messages| {
            let mut report = complete(read, vec![], messages);
            report["complete"] = json!(false);
            report["coverFrom"] = Json::Null;
            report["state"] = json!("partial");
            typed(report)
        };
        let both = partial(
            ten_am + 3_000,
            vec![message(original_at, key, 0, 3), message(revised_at, key, 0, 25)],
        );
        assert_eq!(publish_whole(&engine, &both), [0, 1]);
        let next_hour_pending = partial(
            ten_am + H + 3_000,
            vec![
                message(ten_am + 10_000, KEY_2, 0, 7),
                message(ten_am + H + 2_000, KEY_2, 0, 8),
            ],
        );
        assert_eq!(publish_whole(&engine, &next_hour_pending), [0]);
        engine.close().unwrap();
    }
    for phase in ["restart", "rebuild"] {
        if phase == "rebuild" {
            std::fs::rename(dir.join("aac.redb"), dir.join("before-rebuild.redb")).unwrap();
        }
        let engine = open(&dir);
        let kept = messages(&engine, original_at, revised_at);
        assert_eq!(kept.len(), 1, "{phase}");
        assert_eq!(kept[0]["key"], key);
        assert_eq!(kept[0]["at"], iso(revised_at));
        assert_eq!(kept[0]["outputTokens"], 25);
        engine.close().unwrap();
    }
}

#[test]
fn cross_hour_rollback_move_survives_a_snapshot_of_the_old_hour() {
    use aac_store::engine::LogId;
    use aac_store::event::Event;

    let midnight = T0 + 41 * D;
    let original_at = midnight - 2_000;
    let revised_at = midnight + 2_000;
    for snapshot_output in [3, 42] {
        let dir = temp_dir("msg-rollback-move");
        let message_put = |at: u64, output: u64| {
            json!({
                "c": "ubuntu", "t": "codex",
                "put": [{"at": at, "k": KEY_1, "m": "gpt-6", "o": output}],
            })
        };
        {
            let engine = open(&dir);
            for (offset, log, kind, payload) in [
                (0, LogId::Ledger, "activity.messages", message_put(original_at, 3)),
                (1, LogId::Readings, "activity.messages", message_put(revised_at, 25)),
                (
                    2,
                    LogId::Ledger,
                    "activity.day_closed",
                    json!({"day": original_at / D, "part": 0, "parts": 1, "msgs": [message_put(original_at, snapshot_output)]}),
                ),
            ] {
                engine
                    .commit(log, |batch| {
                        batch.push(Event::new(
                            kind,
                            midnight + offset,
                            aac_store::msgpack::from_json(&payload)?,
                        ))?;
                        Ok(())
                    })
                    .unwrap();
            }
            engine.close().unwrap();
        }

        std::fs::rename(dir.join("aac.redb"), dir.join("before-rebuild.redb")).unwrap();
        let engine = open(&dir);
        let kept = messages(&engine, original_at, revised_at);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["at"], iso(revised_at));
        assert_eq!(kept[0]["outputTokens"], 25);
        engine.close().unwrap();
    }
}

#[test]
fn ledger_revision_survives_both_day_closes_with_or_without_readings() {
    use aac_store::engine::LogId;
    use aac_store::event::Event;

    let midnight = T0 + 41 * D;
    let original_at = midnight - 2_000;
    let revised_at = midnight + 2_000;
    let put = |at: u64, key: &str, output: u64| json!({"at": at, "k": key, "m": "gpt-6", "o": output});
    for retire in [false, true] {
        let dir = temp_dir("msg-closed-rollback-move");
        let original = put(original_at, KEY_1, 3);
        let revised = put(revised_at, KEY_1, 25);
        let snapshot_only = put(original_at - 1, KEY_2, 31);
        {
            let engine = open(&dir);
            for (offset, log, kind, payload) in [
                (
                    0,
                    LogId::Readings,
                    "activity.messages",
                    json!({"c":"ubuntu","t":"codex","put":[original,snapshot_only]}),
                ),
                (
                    1,
                    LogId::Ledger,
                    "activity.messages",
                    json!({"c":"ubuntu","t":"codex","put":[revised]}),
                ),
                (
                    2,
                    LogId::Ledger,
                    "activity.day_closed",
                    json!({"day":original_at / D,"part":0,"parts":1,"msgs":[{"c":"ubuntu","t":"codex","put":[original,snapshot_only]}]}),
                ),
                (
                    3,
                    LogId::Ledger,
                    "activity.day_closed",
                    json!({"day":revised_at / D,"part":0,"parts":1,"msgs":[{"c":"ubuntu","t":"codex","put":[revised]}]}),
                ),
            ] {
                engine
                    .commit(log, |batch| {
                        batch.push(Event::new(
                            kind,
                            midnight + offset,
                            aac_store::msgpack::from_json(&payload)?,
                        ))?;
                        Ok(())
                    })
                    .unwrap();
            }
            if retire {
                let mut logs = engine.lock_logs().unwrap();
                logs.readings.seal().unwrap();
                let start = logs.readings.manifest().segments.last().unwrap().start_seq;
                let retirement = logs.readings.retirement(start, &|| Ok(())).unwrap();
                assert!(!retirement.gone.is_empty());
                logs.readings.retire(retirement).unwrap();
            }
            engine.close().unwrap();
        }

        std::fs::rename(dir.join("aac.redb"), dir.join("before-rebuild.redb")).unwrap();
        for phase in ["rebuild", "restart"] {
            let engine = open(&dir);
            let kept = messages(&engine, original_at - 1, revised_at);
            let actual: Vec<_> = kept
                .iter()
                .map(|row| (row["key"].as_str().unwrap(), row["outputTokens"].as_u64().unwrap()))
                .collect();
            assert_eq!(
                actual,
                [(KEY_2, 31), (KEY_1, 25)],
                "{phase}, readings retired: {retire}"
            );
            assert_eq!(kept[1]["at"], iso(revised_at));
            engine.close().unwrap();
        }
    }
}

#[test]
fn cross_hour_additive_reimport_keeps_the_existing_identity() {
    let dir = temp_dir("msg-cross-hour-reimport");
    let engine = open(&dir);
    let read = T0 + 40 * D + 11 * H;
    let hour = read - H;
    let original_at = hour - 2_000;
    let revised_at = hour + 2_000;
    assert_eq!(
        ingest(
            &engine,
            vec![complete(
                read,
                vec![cell(hour - H, 3), cell(hour, 25)],
                vec![message(original_at, KEY_1, 0, 3)],
            )],
        )["messages"],
        1
    );

    let incoming = typed(complete(
        read,
        vec![cell(hour, 25)],
        vec![message(revised_at, KEY_1, 0, 25)],
    ));
    let target_hour = (hour / H) as u32;
    for dry_run in [true, false] {
        let result = activity::reimport_hours(&engine, &incoming, target_hour, target_hour, dry_run).unwrap();
        assert_eq!(
            (result.messages_added, result.message_conflicts, result.events),
            (0, 1, 0)
        );
    }
    let kept = messages(&engine, original_at, revised_at);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["at"], iso(original_at));
    assert_eq!(kept[0]["outputTokens"], 3);
    engine.close().unwrap();
}

#[test]
fn messages_do_not_change_hour_totals() {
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
            let mut logs = old.lock_logs().unwrap();
            logs.readings.seal().unwrap();
            let start = logs.readings.manifest().segments.last().unwrap().start_seq;
            let retirement = logs.readings.retirement(start, &|| Ok(())).unwrap();
            assert!(!retirement.gone.is_empty());
            logs.readings.retire(retirement).unwrap();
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
        json!({ "at": iso(hour), "key": "not-a-key", "modelRaw": "gpt-6",
                "inputTokens": 1, "outputTokens": 1, "cacheCreationTokens": 0,
                "cacheReadTokens": 0, "costUsd": 0.0 }),
        json!({ "at": iso(hour), "key": KEY_1, "modelRaw": "someone@example.com",
                "inputTokens": 1, "outputTokens": 1, "cacheCreationTokens": 0,
                "cacheReadTokens": 0, "costUsd": 0.0 }),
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
fn reimport_is_additive_and_reports_hour_diffs() {
    let dir = temp_dir("msg-reimport-additive");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let h_equal = read - 6 * H;
    let h_higher = read - 5 * H;
    let h_lower = read - 4 * H;
    let h_missing_store = read - 3 * H;
    let h_missing_reread = read - 2 * H;
    ingest(
        &engine,
        vec![complete(
            read,
            vec![
                cell(h_equal, 150),
                cell(h_higher, 150),
                cell(h_lower, 150),
                cell(h_missing_reread, 90),
            ],
            vec![
                message(h_lower + 60_000, KEY_1, 100, 10),
                message(h_lower + 120_000, KEY_2, 50, 5),
            ],
        )],
    );
    let cells_before = activity::dump_cells(&engine).unwrap();
    let key_3 = "cccccccccccccccc";
    let key_4 = "dddddddddddddddd";
    let reread = typed(complete(
        read + H,
        vec![
            cell(h_equal, 150),
            cell(h_higher, 200),
            cell(h_lower, 100),
            cell(h_missing_store, 80),
        ],
        vec![
            message(h_higher + 60_000, key_3, 200, 0),
            message(h_lower + 60_000, KEY_1, 100, 10),
            message(h_missing_store + 60_000, key_4, 80, 0),
        ],
    ));
    let from_h = (h_equal / H) as u32;
    let to_h = (h_missing_reread / H) as u32;

    let expected_diffs = vec![
        activity::HourDiff {
            hour: (h_higher / H) as u32,
            kind: activity::HourDiffKind::Higher,
            stored_cells: 1,
            stored_tokens: 150,
            reread_cells: 1,
            reread_tokens: 200,
        },
        activity::HourDiff {
            hour: (h_lower / H) as u32,
            kind: activity::HourDiffKind::Lower,
            stored_cells: 1,
            stored_tokens: 150,
            reread_cells: 1,
            reread_tokens: 100,
        },
        activity::HourDiff {
            hour: (h_missing_store / H) as u32,
            kind: activity::HourDiffKind::MissingInStore,
            stored_cells: 0,
            stored_tokens: 0,
            reread_cells: 1,
            reread_tokens: 80,
        },
        activity::HourDiff {
            hour: (h_missing_reread / H) as u32,
            kind: activity::HourDiffKind::MissingInReread,
            stored_cells: 1,
            stored_tokens: 90,
            reread_cells: 0,
            reread_tokens: 0,
        },
    ];

    let dry = activity::reimport_hours(&engine, &reread, from_h, to_h, true).unwrap();
    assert!(dry.dry_run);
    assert_eq!(
        dry.before,
        activity::HourTotals {
            cells: 4,
            tokens: 540,
            messages: 2
        }
    );
    assert_eq!(
        dry.after,
        activity::HourTotals {
            cells: 4,
            tokens: 540,
            messages: 3
        }
    );
    assert_eq!(dry.messages_added, 1);
    assert_eq!(dry.messages_unchanged, 1);
    assert_eq!(dry.message_conflicts, 0);
    assert_eq!(dry.messages_skipped_without_cells, 1);
    assert_eq!(dry.events, 0);
    assert_eq!(dry.hour_diffs, expected_diffs);
    assert_eq!(
        messages(&engine, h_equal, h_missing_reread + H).len(),
        2,
        "dry run writes nothing"
    );

    let done = activity::reimport_hours(&engine, &reread, from_h, to_h, false).unwrap();
    assert!(!done.dry_run);
    assert_eq!(
        done.before,
        activity::HourTotals {
            cells: 4,
            tokens: 540,
            messages: 2
        }
    );
    assert_eq!(
        done.after,
        activity::HourTotals {
            cells: 4,
            tokens: 540,
            messages: 3
        }
    );
    assert_eq!(done.messages_added, 1);
    assert_eq!(done.messages_unchanged, 1);
    assert_eq!(done.message_conflicts, 0);
    assert_eq!(done.messages_skipped_without_cells, 1);
    assert_eq!(done.events, 1);
    assert_eq!(done.hour_diffs, expected_diffs);
    assert_eq!(activity::dump_cells(&engine).unwrap(), cells_before);
    let kept = messages(&engine, h_equal, h_missing_reread + H);
    assert_eq!(kept.len(), 3);
    assert!(kept.iter().any(|m| m["key"] == KEY_1));
    assert!(kept.iter().any(|m| m["key"] == KEY_2));
    assert!(kept.iter().any(|m| m["key"] == key_3));
    assert!(!kept.iter().any(|m| m["key"] == key_4));

    let seq_before = engine.write_seq();
    let again = activity::reimport_hours(&engine, &reread, from_h, to_h, false).unwrap();
    assert_eq!(again.messages_added, 0);
    assert_eq!(again.messages_unchanged, 2);
    assert_eq!(again.message_conflicts, 0);
    assert_eq!(again.messages_skipped_without_cells, 1);
    assert_eq!(again.events, 0);
    assert_eq!(engine.write_seq(), seq_before);
}

#[test]
fn reimport_backfills_open_and_closed_days_without_changing_cells_and_replays() {
    let dir = temp_dir("msg-reimport-open-closed");
    let midnight = T0 + 40 * D;
    let closed_h = midnight - H;
    let open_h = midnight;
    let read = midnight + 2 * H;
    let cells_before = {
        let engine = open(&dir);
        let seeded = ingest(
            &engine,
            vec![complete(read, vec![cell(closed_h, 150), cell(open_h, 75)], vec![])],
        );
        assert_eq!(seeded["accepted"], 1, "{seeded}");
        let closed = activity::close_days(&engine, midnight + activity::CLOSE_AFTER_MS).unwrap();
        assert_eq!(closed["closed"].as_array().unwrap().len(), 1, "{closed}");

        let cells_before = activity::dump_cells(&engine).unwrap();
        let reread = typed(complete(
            read + H,
            vec![cell(closed_h, 100), cell(open_h, 120)],
            vec![
                message(closed_h + 60_000, KEY_1, 100, 10),
                message(open_h + 60_000, KEY_2, 75, 5),
            ],
        ));
        let done =
            activity::reimport_hours(&engine, &reread, (closed_h / H) as u32, (open_h / H) as u32, false).unwrap();
        assert_eq!(done.messages_added, 2);
        assert_eq!(done.events, 1);
        assert_eq!(done.hour_diffs.len(), 2);
        assert_eq!(done.hour_diffs[0].kind, activity::HourDiffKind::Lower);
        assert_eq!(done.hour_diffs[1].kind, activity::HourDiffKind::Higher);
        assert_eq!(activity::dump_cells(&engine).unwrap(), cells_before);
        assert_eq!(messages(&engine, closed_h, open_h + H).len(), 2);
        engine.close().expect("close");
        cells_before
    };

    std::fs::remove_file(dir.join("aac.redb")).expect("remove redb");
    let engine = open(&dir);
    assert_eq!(activity::dump_cells(&engine).unwrap(), cells_before);
    let replayed = messages(&engine, closed_h, open_h + H);
    assert_eq!(replayed.len(), 2);
    assert!(replayed.iter().any(|m| m["key"] == KEY_1));
    assert!(replayed.iter().any(|m| m["key"] == KEY_2));
    engine.close().expect("close replayed");
}

#[test]
fn scanner_messages_sum_to_their_hour_cells() {
    use aac_store::collect::{self, Price, Pricing, PricingResolution, Rates};
    use aac_store::report;
    use aac_store::scan_row::{Interner, ScanMessage, ScanRow};

    struct Flat;
    impl Pricing for Flat {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
            PricingResolution {
                price: Price::one(Rates {
                    input: 1.0,
                    output: 2.0,
                    cache_creation: 3.0,
                    cache_read: 0.5,
                }),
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
    let closed = activity::close_days(&engine, read + 80 * H).unwrap();
    assert!(!closed["closed"].as_array().unwrap().is_empty(), "{closed}");
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["key"], KEY_1);
    let counts = call(&engine, "activityCounts", json!({}));
    assert_eq!(counts["messages"], 1, "{counts}");
}

fn active_ledger_file(dir: &Path) -> std::path::PathBuf {
    std::fs::read_dir(dir.join("log/ledger"))
        .expect("read ledger dir")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".active"))
        })
        .expect("active ledger segment")
}

#[test]
fn reimport_crash_between_frames_preserves_stored_records_and_reruns_to_full() {
    let dir = temp_dir("msg-reimport-crash");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;
    {
        let engine = open(&dir);
        let seeded = ingest(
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
        assert_eq!(seeded["accepted"], 1, "{seeded}");
        engine.close().expect("close seeded");
    }

    let db_backup = std::fs::read(dir.join("aac.redb")).expect("backup redb");
    let ledger_dir = dir.join("log/ledger");
    let readings_dir = dir.join("log/readings");
    let manifest_path = ledger_dir.join("manifest.v1.msgpack");
    let manifest_backup = std::fs::read(&manifest_path).expect("backup manifest");
    let pre_ledger_files: std::collections::BTreeSet<std::ffi::OsString> = std::fs::read_dir(&ledger_dir)
        .expect("list ledger")
        .map(|e| e.expect("entry").file_name())
        .collect();
    let pre_readings_files: std::collections::BTreeSet<std::ffi::OsString> = std::fs::read_dir(&readings_dir)
        .expect("list readings")
        .map(|e| e.expect("entry").file_name())
        .collect();

    let mut incoming_msgs = vec![message(hour + 60_000, KEY_1, 100, 10)];
    for i in 0..2050u64 {
        let key = format!("{:016x}", 0x1000_0000_0000_0000u64 + i);
        incoming_msgs.push(message(hour + 180_000 + i * 100, &key, 10, 1));
    }
    let report = typed(complete(read + H, vec![cell(hour, 100)], incoming_msgs));

    let (active_path, active_after) = {
        let engine = open(&dir);
        activity::reimport_hours(&engine, &report, abs_hour, abs_hour, false).expect("reimport");
        let path = active_ledger_file(&dir);
        let bytes = std::fs::read(&path).expect("read active");
        engine.close().expect("close after reimport");
        (path, bytes)
    };
    let post_readings_files: std::collections::BTreeSet<std::ffi::OsString> = std::fs::read_dir(&readings_dir)
        .expect("list readings after")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(
        post_readings_files, pre_readings_files,
        "reimport must write only to ledger"
    );

    let scanned = aac_store::log::scan(&active_after);
    assert!(scanned.stop.is_none(), "active ledger segment should scan cleanly");
    let mut prev_seq = None;
    let mut reimport_frames = Vec::new();
    for f in &scanned.frames {
        let raw = &active_after[f.offset..f.offset + f.len];
        let frame = aac_store::frame::decode(raw, aac_store::log::GENERATION, prev_seq).expect("frame");
        prev_seq = Some(frame.sequence);
        let event = aac_store::event::Event::decode(&frame).expect("event");
        if event.event_type == "store.opened" {
            continue;
        }
        assert_eq!(
            event.event_type, "activity.messages",
            "additive reimport must emit only activity.messages frames, never {}",
            event.event_type
        );
        let payload = aac_store::msgpack::to_json(&event.payload);
        assert!(
            payload.get("clear").is_none(),
            "additive reimport must never emit a clear field: {payload}"
        );
        reimport_frames.push(f);
    }
    assert!(
        reimport_frames.len() >= 2,
        "expected >= 2 message frames for 2050 new messages, got {}",
        reimport_frames.len()
    );

    for entry in std::fs::read_dir(&ledger_dir).expect("list ledger after") {
        let entry = entry.expect("entry");
        if !pre_ledger_files.contains(&entry.file_name()) {
            std::fs::remove_file(entry.path()).expect("remove post-reimport segment");
        }
    }
    let cut = reimport_frames[0].offset + reimport_frames[0].len + 10;
    assert!(cut < active_after.len());
    std::fs::write(dir.join("aac.redb"), &db_backup).expect("restore redb");
    std::fs::write(&manifest_path, &manifest_backup).expect("restore manifest");
    std::fs::write(&active_path, &active_after[..cut]).expect("write torn active");

    let engine = open(&dir);
    let recovered_totals = activity::hour_totals(&engine, "ubuntu", "codex", abs_hour, abs_hour).unwrap();
    assert_eq!(
        (recovered_totals.cells, recovered_totals.tokens),
        (1, 150),
        "stored cells must remain untouched after crash recovery"
    );
    assert_eq!(
        recovered_totals.messages, 2002,
        "crash after frame 0 must keep both stored messages and frame 0's 2000 new messages"
    );
    let recovered_msgs = messages(&engine, hour, hour + H);
    assert!(recovered_msgs.iter().any(|m| m["key"] == KEY_1), "KEY_1 lost");
    assert!(recovered_msgs.iter().any(|m| m["key"] == KEY_2), "KEY_2 lost");

    let rerun = activity::reimport_hours(&engine, &report, abs_hour, abs_hour, false).expect("rerun");
    assert_eq!(rerun.messages_added, 50);
    assert_eq!(rerun.messages_unchanged, 2001);
    assert_eq!(rerun.message_conflicts, 0);
    assert_eq!(rerun.events, 1);
    let final_totals = activity::hour_totals(&engine, "ubuntu", "codex", abs_hour, abs_hour).unwrap();
    assert_eq!(final_totals.cells, 1);
    assert_eq!(final_totals.tokens, 150);
    assert_eq!(final_totals.messages, 2052);
    let seq = engine.write_seq();
    let noop = activity::reimport_hours(&engine, &report, abs_hour, abs_hour, false).expect("noop");
    assert_eq!(noop.messages_added, 0);
    assert_eq!(noop.events, 0);
    assert_eq!(engine.write_seq(), seq);
    engine.close().expect("close final");
}

#[test]
fn reimport_backfills_missing_messages_without_changing_cells() {
    let dir = temp_dir("msg-reimport-backfill");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;
    ingest(&engine, vec![complete(read, vec![cell(hour, 150)], vec![])]);
    assert_eq!(
        activity::hour_totals(&engine, "ubuntu", "codex", abs_hour, abs_hour).unwrap(),
        activity::HourTotals {
            cells: 1,
            tokens: 150,
            messages: 0,
        }
    );
    let cells_before = activity::dump_cells(&engine).unwrap();

    let reread = typed(complete(
        read + H,
        vec![cell(hour, 100)],
        vec![
            message(hour + 60_000, KEY_1, 100, 10),
            message(hour + 120_000, KEY_2, 50, 5),
        ],
    ));
    let done = activity::reimport_hours(&engine, &reread, abs_hour, abs_hour, false).expect("backfill");
    assert_eq!(done.messages_added, 2);
    assert_eq!(done.message_conflicts, 0);
    assert_eq!(done.hour_diffs.len(), 1);
    assert_eq!(done.hour_diffs[0].kind, activity::HourDiffKind::Lower);
    assert_eq!(
        activity::dump_cells(&engine).unwrap(),
        cells_before,
        "backfill must leave stored cells untouched"
    );
    assert_eq!(
        activity::hour_totals(&engine, "ubuntu", "codex", abs_hour, abs_hour).unwrap(),
        activity::HourTotals {
            cells: 1,
            tokens: 150,
            messages: 2,
        }
    );
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 2);
}

#[test]
fn reimport_same_key_conflict_keeps_stored_message() {
    let dir = temp_dir("msg-reimport-conflict");
    let engine = open(&dir);
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;
    ingest(
        &engine,
        vec![complete(
            read,
            vec![cell(hour, 150)],
            vec![message(hour + 60_000, KEY_1, 100, 10)],
        )],
    );

    let conflict_only = typed(complete(
        read + H,
        vec![cell(hour, 150)],
        vec![message(hour + 60_000, KEY_1, 100, 99)],
    ));
    let seq = engine.write_seq();
    let dry = activity::reimport_hours(&engine, &conflict_only, abs_hour, abs_hour, true).expect("dry");
    assert_eq!(
        (
            dry.messages_added,
            dry.messages_unchanged,
            dry.message_conflicts,
            dry.events
        ),
        (0, 0, 1, 0)
    );
    let noop = activity::reimport_hours(&engine, &conflict_only, abs_hour, abs_hour, false).expect("noop");
    assert_eq!(
        (
            noop.messages_added,
            noop.messages_unchanged,
            noop.message_conflicts,
            noop.events
        ),
        (0, 0, 1, 0)
    );
    assert_eq!(engine.write_seq(), seq);
    assert_eq!(messages(&engine, hour, hour + H)[0]["outputTokens"], 10);

    let mixed = typed(complete(
        read + H,
        vec![cell(hour, 150)],
        vec![
            message(hour + 60_000, KEY_1, 100, 99),
            message(hour + 120_000, KEY_2, 50, 5),
        ],
    ));
    let done = activity::reimport_hours(&engine, &mixed, abs_hour, abs_hour, false).expect("reimport");
    assert_eq!(
        (
            done.messages_added,
            done.messages_unchanged,
            done.message_conflicts,
            done.events
        ),
        (1, 0, 1, 1)
    );
    let kept = messages(&engine, hour, hour + H);
    assert_eq!(kept.len(), 2);
    let key1 = kept.iter().find(|m| m["key"] == KEY_1).expect("KEY_1");
    assert_eq!(
        key1["outputTokens"], 10,
        "same-key conflict must keep the stored record"
    );
    assert!(kept.iter().any(|m| m["key"] == KEY_2), "new KEY_2 must be added");
}

#[test]
fn legacy_clear_event_still_replays_correctly() {
    let dir = temp_dir("msg-legacy-clear-replay");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;
    {
        let engine = open(&dir);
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
        let legacy = json!({
            "c": "ubuntu",
            "t": "codex",
            "clear": [abs_hour],
            "put": [{
                "at": hour + 60_000,
                "k": KEY_1,
                "s": SESSION_A,
                "r": "",
                "m": "gpt-6",
                "i": 100,
                "o": 10,
                "cn": 1_000_000,
                "fb": 0
            }]
        });
        engine
            .commit(aac_store::engine::LogId::Ledger, |batch| {
                let event = aac_store::event::Event::new(
                    "activity.messages",
                    aac_store::engine::now_ms(),
                    aac_store::msgpack::from_json(&legacy)?,
                );
                batch.push(event)?;
                Ok(())
            })
            .expect("commit legacy clear");
        let kept = messages(&engine, hour, hour + H);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["key"], KEY_1);
        engine.close().expect("close");
    }

    std::fs::remove_file(dir.join("aac.redb")).expect("remove redb");
    let engine = open(&dir);
    let replayed = messages(&engine, hour, hour + H);
    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0]["key"], KEY_1);
    assert_eq!(replayed[0]["inputTokens"], 100);
    assert_eq!(replayed[0]["outputTokens"], 10);
    engine.close().expect("close replayed");
}

#[test]
fn live_ingest_then_additive_reimport_then_crash_and_replay_keeps_every_message_once() {
    use aac_store::engine::{Config, LogId, Projector};
    use aac_store::error::Result;
    use aac_store::event::Event;
    use aac_store::log::Finding;
    use redb::WriteTransaction;
    use std::collections::BTreeSet;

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

    let dir = temp_dir("msg-combined-live-reimport-crash");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;

    let (cells_before, rows_before) = {
        let engine = open(&dir);
        let live = ingest(
            &engine,
            vec![complete(
                read,
                vec![cell(hour, 150)],
                vec![message(hour + 60_000, KEY_1, 100, 10)],
            )],
        );
        assert_eq!(live["accepted"], 1, "{live}");
        assert_eq!(live["messages"], 1, "{live}");
        let cells = activity::dump_cells(&engine).unwrap();
        let rows = range_rows(&engine, hour, hour);
        engine.close().expect("close after live ingest");
        (cells, rows)
    };

    let db_backup = std::fs::read(dir.join("aac.redb")).expect("backup redb");
    let ledger_dir = dir.join("log/ledger");
    let manifest_path = ledger_dir.join("manifest.v1.msgpack");
    let manifest_backup = std::fs::read(&manifest_path).expect("backup manifest");
    let pre_ledger_files: BTreeSet<std::ffi::OsString> = std::fs::read_dir(&ledger_dir)
        .expect("list ledger")
        .map(|e| e.expect("entry").file_name())
        .collect();

    let mut expected_keys = BTreeSet::from([KEY_1.to_string(), KEY_2.to_string()]);
    let mut incoming_msgs = vec![
        message(hour + 60_000, KEY_1, 100, 10),
        message(hour + 120_000, KEY_2, 50, 5),
    ];
    for i in 0..2050u64 {
        let key = format!("{:016x}", 0x2000_0000_0000_0000u64 + i);
        expected_keys.insert(key.clone());
        incoming_msgs.push(message(hour + 180_000 + i * 100, &key, 10, 1));
    }
    let reread = typed(complete(read + H, vec![cell(hour, 100)], incoming_msgs));

    let (active_path, active_after) = {
        let engine = open(&dir);
        let done = activity::reimport_hours(&engine, &reread, abs_hour, abs_hour, false).expect("reimport");
        assert_eq!(done.messages_added, 2051);
        assert_eq!(done.messages_unchanged, 1);
        assert_eq!(done.message_conflicts, 0);
        assert_eq!(done.events, 2);
        let path = active_ledger_file(&dir);
        let bytes = std::fs::read(&path).expect("read active ledger");
        engine.close().expect("close after reimport");
        (path, bytes)
    };

    let scanned = aac_store::log::scan(&active_after);
    assert!(scanned.stop.is_none());
    let mut prev_seq = None;
    let mut msg_frames = Vec::new();
    for f in &scanned.frames {
        let raw = &active_after[f.offset..f.offset + f.len];
        let frame = aac_store::frame::decode(raw, aac_store::log::GENERATION, prev_seq).expect("frame");
        prev_seq = Some(frame.sequence);
        let event = aac_store::event::Event::decode(&frame).expect("event");
        if event.event_type == "activity.messages" {
            let payload = aac_store::msgpack::to_json(&event.payload);
            assert!(payload.get("clear").is_none(), "no clear frame: {payload}");
            msg_frames.push(f);
        }
    }
    assert_eq!(msg_frames.len(), 2);

    for entry in std::fs::read_dir(&ledger_dir).expect("list ledger after") {
        let entry = entry.expect("entry");
        if !pre_ledger_files.contains(&entry.file_name()) {
            std::fs::remove_file(entry.path()).expect("remove sealed segment");
        }
    }
    let cut = msg_frames[0].offset + msg_frames[0].len + 10;
    std::fs::write(dir.join("aac.redb"), &db_backup).expect("restore redb");
    std::fs::write(&manifest_path, &manifest_backup).expect("restore manifest");
    std::fs::write(&active_path, &active_after[..cut]).expect("write torn active");

    {
        let engine = open(&dir);
        assert_eq!(activity::dump_cells(&engine).unwrap(), cells_before);
        let mid = activity::hour_totals(&engine, "ubuntu", "codex", abs_hour, abs_hour).unwrap();
        assert_eq!((mid.cells, mid.tokens, mid.messages), (1, 150, 2001));
        let rerun = activity::reimport_hours(&engine, &reread, abs_hour, abs_hour, false).expect("rerun");
        assert_eq!(rerun.messages_added, 51);
        assert_eq!(rerun.messages_unchanged, 2001);
        assert_eq!(rerun.message_conflicts, 0);
        assert_eq!(rerun.events, 1);
        engine.close().expect("close after rerun");
    }

    {
        let old = Engine::open(&dir, Config::default(), vec![Box::new(HoursOnly)]).unwrap();
        let closed = activity::close_days(&old, read + 80 * H).unwrap();
        assert_eq!(closed["closed"].as_array().unwrap().len(), 1);
        let mut logs = old.lock_logs().unwrap();
        logs.readings.seal().unwrap();
        let start = logs.readings.manifest().segments.last().unwrap().start_seq;
        let retirement = logs.readings.retirement(start, &|| Ok(())).unwrap();
        assert!(!retirement.gone.is_empty());
        logs.readings.retire(retirement).unwrap();
        drop(logs);
        old.close().unwrap();
    }

    std::fs::remove_file(dir.join("aac.redb")).expect("remove redb for replay");
    let engine = open(&dir);
    assert_eq!(
        activity::dump_cells(&engine).unwrap(),
        cells_before,
        "cells unchanged after replay"
    );
    assert_eq!(
        range_rows(&engine, hour, hour),
        rows_before,
        "Analytics rows unchanged after replay"
    );
    let replayed = activity::dump_messages(&engine).unwrap();
    assert_eq!(replayed.len(), expected_keys.len(), "every message kept once");
    let actual_keys: BTreeSet<String> = replayed.iter().map(|(_, _, m)| m.k.clone()).collect();
    assert_eq!(actual_keys, expected_keys, "exact set of unique message keys");
    let key1 = replayed.iter().find(|(_, _, m)| m.k == KEY_1).expect("KEY_1");
    assert_eq!((key1.2.i, key1.2.o), (100, 10));
    engine.close().expect("close final");
}

#[test]
fn preview_reimport_refuses_older_activity_projector_version_as_unsupported() {
    use redb::ReadableTable;

    let dir = temp_dir("msg-ro-proj-version");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    let abs_hour = (hour / H) as u32;
    let report = typed(complete(
        read,
        vec![cell(hour, 110)],
        vec![message(hour + 60_000, KEY_1, 100, 10)],
    ));
    {
        let engine = open(&dir);
        let seeded = ingest(
            &engine,
            vec![complete(
                read,
                vec![cell(hour, 110)],
                vec![message(hour + 60_000, KEY_1, 100, 10)],
            )],
        );
        assert_eq!(seeded["accepted"], 1, "{seeded}");
        engine.close().expect("close seeded");
    }

    {
        let db = redb::Database::open(dir.join("aac.redb")).expect("open redb");
        let txn = db.begin_write().expect("begin write");
        {
            let mut cp_table = txn.open_table(aac_store::db::CHECKPOINT).expect("checkpoint");
            for name in ["activity/readings", "activity/ledger"] {
                if let Some(mut cp) = aac_store::db::read_checkpoint(&cp_table, name).expect("read cp") {
                    cp.projector_schema_version = 1;
                    let bytes = aac_store::msgpack::to_bytes(&cp).expect("encode cp");
                    cp_table.insert(name, bytes.as_slice()).expect("write v1 cp");
                }
            }
        }
        {
            let mut dict = txn.open_table(activity::ACT_DICT).expect("act_dict");
            let msg_keys: Vec<Vec<u8>> = dict
                .iter()
                .expect("iter dict")
                .filter_map(|row| {
                    let (k, _) = row.ok()?;
                    matches!(k.value().first().copied(), Some(9..=12)).then(|| k.value().to_vec())
                })
                .collect();
            for key in msg_keys {
                dict.remove(key.as_slice()).expect("remove msg dict key");
            }
        }
        txn.commit().expect("commit v1 simulation");
    }

    let err = activity::preview_reimport_hours(&dir, &report, abs_hour, abs_hour)
        .expect_err("preview on projector v1 store must fail as unsupported");
    assert_eq!(
        err.code, "unsupported",
        "must report unsupported (not false corrupt): {err}"
    );

    {
        let engine = open(&dir);
        engine.close().expect("close rebuilt");
    }
    let preview = activity::preview_reimport_hours(&dir, &report, abs_hour, abs_hour).expect("preview after rebuild");
    assert_eq!(preview.messages_added, 0);
    assert_eq!(preview.messages_unchanged, 1);
    assert_eq!(preview.message_conflicts, 0);
}

#[test]
fn antigravity_cross_hour_timestamp_upgrade_moves_single_message() {
    let dir = temp_dir("msg-agy-cross-hour");
    let boundary = T0 + 40 * D + 10 * H;
    let before = boundary - 10_000;
    let after = boundary + 10_000;
    let key = "b36506e0d4d90cbd";
    let agy_report = |read_at: u64, cells: Vec<Json>, msgs: Vec<Json>| {
        let mut r = complete(read_at, cells, msgs);
        r["tool"] = json!("antigravity");
        r
    };
    let agy_messages = |engine: &Engine| {
        call(
            engine,
            "activityMessages",
            json!({
                "computer": "ubuntu",
                "tool": "antigravity",
                "fromMs": boundary - H,
                "toMs": boundary + H,
            }),
        )["messages"]
            .as_array()
            .unwrap()
            .clone()
    };
    {
        let engine = open(&dir);
        let first = agy_report(
            boundary,
            vec![cell(boundary - H, 100)],
            vec![message(before, key, 100, 20)],
        );
        assert_eq!(ingest(&engine, vec![first])["messages"], 1);
        let second_cells = agy_report(boundary + 20_000, vec![cell(boundary, 100)], vec![]);
        assert_eq!(ingest(&engine, vec![second_cells])["accepted"], 1);
        let second_msgs = typed(agy_report(
            boundary + 20_000,
            vec![],
            vec![message(after, key, 100, 20)],
        ));
        assert_eq!(publish_whole(&engine, &second_msgs), [0]);
        let kept = agy_messages(&engine);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["key"], key);
        assert_eq!(kept[0]["at"], iso(after));
        assert_eq!(kept[0]["inputTokens"], 100);
        engine.close().unwrap();
    }
    for phase in ["restart", "rebuild"] {
        if phase == "rebuild" {
            std::fs::remove_file(dir.join("aac.redb")).unwrap();
        }
        let engine = open(&dir);
        let kept = agy_messages(&engine);
        assert_eq!(kept.len(), 1, "{phase}: {kept:?}");
        assert_eq!(kept[0]["key"], key);
        assert_eq!(kept[0]["at"], iso(after));
        assert_eq!(kept[0]["inputTokens"], 100);
        engine.close().unwrap();
    }
}

fn zcode_hour_cells(legacy: bool, same_hour: bool) {
    use aac_store::collect::{cells_of_rows, worker_for_report, worker_from_rows};
    use aac_store::report::{self, ReportArgs, RowsReportArgs};
    use aac_store::scan_row::ScanRow;

    let read = T0 + 40 * D;
    let first = read - 5 * H;
    let second = if same_hour { first } else { first + H };
    let session_b = "fedcba9876543210";
    let hour_row = |at, session: Option<&str>, input, output, events| {
        let time = iso(at);
        let mut row = json!({
            "k": "zcode", "f": "one-database", "m": "fixture-model", "p": "fixture-provider",
            "h": time[..16].replace('T', " "), "i": input, "o": output, "n": events,
        });
        if let Some(session) = session {
            row["s"] = json!(session);
        }
        serde_json::from_value::<ScanRow>(row).unwrap()
    };
    let session_row = |at, session, input, output| {
        serde_json::from_value::<ScanRow>(json!({
            "k": "zcode", "f": "one-database", "m": "fixture-model", "p": "fixture-provider",
            "s": session, "a": at, "z": at + 60_000, "i": input, "o": output, "n": 1,
        }))
        .unwrap()
    };
    let rows = if legacy && same_hour {
        vec![hour_row(first, None, 300, 30, 2)]
    } else {
        vec![
            hour_row(first, (!legacy).then_some(SESSION_A), 100, 10, 1),
            hour_row(second, (!legacy).then_some(session_b), 200, 20, 1),
        ]
    };
    let a = session_row(first, SESSION_A, 100, 10);
    let b = session_row(second, session_b, 200, 20);
    let rows = rows.iter().collect::<Vec<_>>();
    let expected = if legacy && same_hour {
        vec![(iso(first), None, 300, 30, 2)]
    } else {
        vec![
            (iso(first), (!legacy).then_some(SESSION_A.to_owned()), 100, 10, 1),
            (iso(second), (!legacy).then_some(session_b.to_owned()), 200, 20, 1),
        ]
    };
    let pricing = &aac_store::kimi_history::Unpriced;
    for sessions in [[&a, &b], [&b, &a]] {
        let history = worker_from_rows(&rows, &sessions, "ubuntu", read as i64, pricing);
        let live = worker_for_report(&rows, &sessions, "ubuntu", read as i64, pricing);
        assert_eq!(live["cells"], history["cells"]);
        assert_eq!(
            cells_of_rows(&rows, &sessions, read as i64, pricing),
            history["cells"].as_array().unwrap().as_slice()
        );
        let live = report::build_activity_reports(&ReportArgs {
            local: &Default::default(),
            remote: &[json!({"tool": "zcode", "host": "ubuntu", "data": live})],
            states: &[json!({
                "tool": "zcode", "host": "ubuntu", "state": "ok", "complete": true, "lastScanAt": iso(read),
            })],
            window_from_ms: (read - D) as i64,
            now: read as i64,
            local_complete: &Default::default(),
            scanner_owned: &Default::default(),
        });
        let history = report::rows_report(&RowsReportArgs {
            computer: "ubuntu",
            tool: "zcode",
            data: &[history],
            kind: "backfill",
            read_at: read as i64,
            complete: true,
            unreadable_records: None,
            cause: None,
            now: read as i64,
        });
        assert_eq!(live.len(), 1);
        for report in [&live[0], &history] {
            let dir = temp_dir("zcode-hour-cells");
            let engine = open(&dir);
            let result = ingest(&engine, vec![report.clone()]);
            assert_eq!(result["accepted"], 1, "{result}");
            drop(engine);
            let reopened = open(&dir);
            let range = call(&reopened, "activityRange", json!({"fromMs": first, "toMs": read}));
            let total: u64 = range["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[5].as_u64().unwrap() + row[6].as_u64().unwrap())
                .sum();
            assert_eq!(total, 330);
            assert_eq!(range["sessions"]["total"], 2);
            let mut summaries = range["sessions"]["sample"]
                .as_array()
                .unwrap()
                .iter()
                .map(|session| {
                    let part = &session["parts"][0];
                    (
                        session["sessionKey"].as_str().unwrap(),
                        part["inputTokens"].as_u64().unwrap(),
                        part["outputTokens"].as_u64().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            summaries.sort_unstable();
            assert_eq!(summaries, [(SESSION_A, 100, 10), (session_b, 200, 20)]);
            let mut cells = activity::dump_cells(&reopened)
                .unwrap()
                .into_iter()
                .map(|(_, _, cell)| (iso(u64::from(cell.h) * H), cell.s, cell.i, cell.o, cell.ev.unwrap()))
                .collect::<Vec<_>>();
            cells.sort_unstable();
            assert_eq!(cells, expected);
        }
    }
}

#[test]
fn zcode_keeps_same_hour_sessions_after_reopen() {
    zcode_hour_cells(false, true);
}

#[test]
fn zcode_keeps_different_hour_sessions_after_reopen() {
    zcode_hour_cells(false, false);
}

#[test]
fn zcode_legacy_aggregate_hours_have_unknown_session_after_reopen() {
    zcode_hour_cells(true, true);
    zcode_hour_cells(true, false);
}

#[test]
fn zcode_hourly_unknown_session_stays_unknown_with_one_session_summary() {
    use aac_store::scan_row::ScanRow;

    let known = serde_json::from_value::<ScanRow>(json!({
        "k":"zcode", "f":"zcode-db", "m":"fixture-model", "s":SESSION_A
    }))
    .unwrap();
    let row = |session| {
        serde_json::from_value::<ScanRow>(json!({
            "k":"zcode", "f":"zcode-db", "m":"fixture-model", "h":"2025-09-09 19:00",
            "s":session, "i":100, "o":10, "n":1
        }))
        .unwrap()
    };
    let cells = |session| {
        aac_store::collect::cells_of_rows(
            &[&row(session)],
            &[&known, &known],
            (T0 + 40 * D) as i64,
            &aac_store::kimi_history::Unpriced,
        )
    };
    assert_eq!(cells(None)[0]["sessionKey"], SESSION_A);
    assert!(cells(Some(""))[0]["sessionKey"].is_null());
}

fn pending_revisions(complete_read: bool) -> (Json, aac_store::contract::Report) {
    let read = T0 + 40 * D;
    let hour = |n: u64| read - 9 * H + n * H;
    let key = |n: u64| format!("{n:016x}");
    let cells = complete(read, [1, 2, 4].map(|n| cell(hour(n), 9)).to_vec(), vec![]);
    let list = vec![
        message(read - 35 * D, &key(9), 0, 90),
        message(hour(0) + 5, &key(7), 0, 70),
        message(hour(1) + 1, &key(1), 0, 10),
        message(hour(1) + 1, &key(2), 0, 20),
        message(hour(1) + 2, &key(2), 0, 21),
        message(hour(1) + 3, &key(3), 0, 30),
        message(hour(1) + 4, &key(4), 0, 40),
        message(hour(2) + 1, &key(1), 0, 11),
        message(hour(2) + 1, &key(5), 0, 50),
        message(hour(3) + 1, &key(3), 0, 31),
        message(hour(3) + 1, &key(6), 0, 60),
        message(hour(4) + 1, &key(1), 0, 12),
        message(hour(4) + 1, &key(8), 0, 80),
    ];
    let mut pending = complete(read, vec![], list);
    if !complete_read {
        pending["complete"] = json!(false);
        pending["state"] = json!("partial");
        pending["coverFrom"] = Json::Null;
    }
    (cells, typed(pending))
}

fn kept_tokens(engine: &Engine) -> Vec<(String, u64)> {
    let read = T0 + 40 * D;
    messages(engine, read - 40 * D, read)
        .iter()
        .map(|row| {
            (
                row["key"].as_str().unwrap()[15..].to_owned(),
                row["outputTokens"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn every_window_size_saves_what_the_whole_list_saves() {
    let newest = [(2, 21), (3, 30), (4, 40), (5, 50), (1, 12), (8, 80)].map(|(key, tokens)| (key.to_string(), tokens));
    for (complete_read, waiting, refused_without_usage) in [(false, vec![1, 9, 10], 1), (true, vec![], 3)] {
        let (cells, pending) = pending_revisions(complete_read);
        let len = pending.messages.len();
        let published: Vec<usize> = (0..len).filter(|index| !waiting.contains(index)).collect();
        for window in (1..=len).rev() {
            let engine = open(&temp_dir("msg-windows"));
            assert_eq!(ingest(&engine, vec![cells.clone()])["accepted"], 1);
            assert_eq!(
                publish(&engine, &pending, window, |_| {}).unwrap(),
                activity::Published {
                    entries: published.clone(),
                    refused_without_usage,
                },
                "window {window}"
            );
            assert_eq!(kept_tokens(&engine), newest, "window {window}");
            engine.close().unwrap();
        }
    }
}

#[test]
fn a_stop_between_any_two_windows_leaves_only_final_revisions_and_the_retry_completes() {
    let (cells, pending) = pending_revisions(false);
    let whole = {
        let engine = open(&temp_dir("msg-window-whole"));
        ingest(&engine, vec![cells.clone()]);
        publish_whole(&engine, &pending);
        kept_tokens(&engine)
    };
    for window in 1..pending.messages.len() {
        for stop in 0..pending.messages.len().div_ceil(window) {
            let dir = temp_dir("msg-window-stop");
            let engine = open(&dir);
            ingest(&engine, vec![cells.clone()]);
            let stopped = publish(&engine, &pending, window, |at| {
                if at == stop {
                    engine.close_refusing_work().unwrap();
                }
            });
            assert!(stopped.is_err_and(|error| error.code == "closed"));
            drop(engine);
            let engine = open(&dir);
            let partly = kept_tokens(&engine);
            assert!(
                partly.iter().all(|row| whole.contains(row)),
                "{window}/{stop}: {partly:?}"
            );
            publish(&engine, &pending, window, |_| {}).unwrap();
            assert_eq!(kept_tokens(&engine), whole, "{window}/{stop}");
        }
    }
}
