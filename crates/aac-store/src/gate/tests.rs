use crate::contract::Report;
use crate::engine::{Engine, LogId, begin, now_ms};
use crate::error::Result;
use crate::usage::{Sampled, iso};
use crate::{activity, analytics_cache, capture, fsx, kimi_history, legacy, logins, ops, runs, sampler};
use crate::{scoreboard_agg, scoreboard_inputs, usage};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

const HOUR: u64 = 3_600_000;
const DAY: u64 = 86_400_000;
const READ_AT: u64 = 1_754_006_400_000 + 40 * DAY;
const USED_AT: u64 = READ_AT - 5 * HOUR;
const SESSION: &str = "0123456789abcdef";
const RETENTION_DAYS: u64 = 30;
const CACHE_KEY: &str = "gate/kept";

struct Writer {
    name: &'static str,
    prepare: fn(&Engine, &Path),
    write: fn(&Engine, &Path) -> Result<()>,
}

const OWN_WAY_IN: [&str; 2] = ["engine::close", "engine::close_refusing_work"];

const WRITERS: &[Writer] = &[
    Writer {
        name: "activity::backfill_mark",
        prepare: nothing,
        write: |engine, _| {
            let row = json!({ "state": "running", "at": READ_AT, "started": READ_AT });
            activity::backfill_mark(engine, "ubuntu", "codex", from_json(row))
        },
    },
    Writer {
        name: "activity::close_days",
        prepare: ingest_usage,
        write: |engine, _| {
            let closed = activity::close_days(engine, READ_AT + 40 * DAY)?;
            assert_ne!(closed["closed"], json!([]), "{closed}");
            Ok(())
        },
    },
    Writer {
        name: "activity::ingest",
        prepare: nothing,
        write: |engine, _| {
            let done = activity::ingest(engine, &[usage_report("codex", None, true)])?;
            assert_eq!((done.accepted, done.messages), (1, 1), "{:?}", done.refused);
            Ok(())
        },
    },
    Writer {
        name: "activity::ingest_scanner_reports",
        prepare: nothing,
        write: |engine, _| {
            let done = activity::ingest_scanner_reports(engine, &[usage_report("codex", None, true)])?;
            assert_eq!(done.accepted, 1, "{:?}", done.refused);
            Ok(())
        },
    },
    Writer {
        name: "activity::note_messages_without_usage",
        prepare: ingest_usage,
        write: |engine, _| {
            activity::note_messages_without_usage(engine, "ubuntu", "codex", 2)?;
            let range = json!({"fromMs": READ_AT - DAY, "toMs": READ_AT}).to_string();
            let source = ops::call(engine, "activitySources", &range)?["sources"][0].clone();
            assert_eq!(source["counts"]["messages_without_usage"], 2, "{source}");
            Ok(())
        },
    },
    Writer {
        name: "activity::prune",
        prepare: ingest_usage,
        write: |engine, _| {
            let pruned = activity::prune(engine, READ_AT + 400 * DAY, Some(90))?;
            assert_ne!(pruned["removedRows"], 0, "{pruned}");
            Ok(())
        },
    },
    Writer {
        name: "activity::publish",
        prepare: ingest_cells,
        write: |engine, _| {
            let mut read = usage_report("codex", None, true);
            let bodies = std::mem::take(&mut read.messages);
            let mut pending = activity::PendingMessages::new(&read)?;
            pending.place(&bodies[0].key, &bodies[0].at)?;
            let published = pending.publish(engine, 1, |window| Ok(bodies[window].to_vec()))?;
            assert_eq!(published.entries, [0]);
            Ok(())
        },
    },
    Writer {
        name: "activity::reconcile_claude_projection",
        prepare: ingest_import,
        write: |engine, _| {
            let converged =
                activity::reconcile_claude_projection(engine, &imported(true), &imported(false), &BTreeMap::new())?;
            assert!(converged);
            assert!(activity::dump_cells(engine)?.is_empty());
            Ok(())
        },
    },
    Writer {
        name: "activity::reimport_hours",
        prepare: ingest_cells,
        write: |engine, _| {
            let hour = (USED_AT / HOUR) as u32;
            let done = activity::reimport_hours(engine, &usage_report("codex", None, true), hour, hour, false)?;
            assert_eq!(done.messages_added, 1);
            Ok(())
        },
    },
    Writer {
        name: "activity::repair_remote_import",
        prepare: ingest_import,
        write: |engine, _| {
            activity::repair_remote_import(engine, &imported(true), &imported(false), &BTreeMap::new(), true)?;
            assert!(activity::dump_cells(engine)?.is_empty());
            Ok(())
        },
    },
    Writer {
        name: "analytics_cache::archive",
        prepare: nothing,
        write: |engine, _| analytics_cache::archive(engine, &[("legacy/one".into(), b"one".to_vec())]),
    },
    Writer {
        name: "analytics_cache::clear_remote_folders",
        prepare: |engine, _| {
            let folder = json!({ "sessions": { "one": { "cwd": "/fixture" } } }).to_string();
            let path = "legacy/cache/analytics-remote-v1/one.json".to_owned();
            analytics_cache::archive(engine, &[(path, folder.into_bytes())]).unwrap();
        },
        write: |engine, _| {
            assert_eq!(analytics_cache::clear_remote_folders(engine)?, 1);
            Ok(())
        },
    },
    Writer {
        name: "analytics_cache::put",
        prepare: nothing,
        write: |engine, _| analytics_cache::put(engine, CACHE_KEY, b"new"),
    },
    Writer {
        name: "analytics_cache::put_many",
        prepare: nothing,
        write: |engine, _| analytics_cache::put_many(engine, &[(CACHE_KEY.into(), b"new".to_vec())]),
    },
    Writer {
        name: "analytics_cache::remove",
        prepare: keep_cache,
        write: |engine, _| analytics_cache::remove(engine, CACHE_KEY),
    },
    Writer {
        name: "analytics_cache::replace_many",
        prepare: keep_cache,
        write: |engine, _| {
            analytics_cache::replace_many(engine, &[("gate/next".into(), b"new".to_vec())], &[CACHE_KEY.into()])
        },
    },
    Writer {
        name: "analytics_cache::rewrite",
        prepare: keep_cache,
        write: |engine, _| {
            let ((), committed) = analytics_cache::rewrite(engine, |table| {
                table.insert("gate/next", b"new")?;
                table.remove(CACHE_KEY)?;
                table.commit();
                Ok(())
            })?;
            committed
        },
    },
    Writer {
        name: "analytics_cache::rewrite_prefixed",
        prepare: keep_cache,
        write: |engine, _| {
            let changed = analytics_cache::rewrite_prefixed(engine, &["gate/"], |_, _| Ok(Some(b"new".to_vec())))?;
            assert_eq!(changed, [CACHE_KEY]);
            Ok(())
        },
    },
    Writer {
        name: "analytics_cache::update",
        prepare: nothing,
        write: |engine, _| analytics_cache::update(engine, CACHE_KEY, |_| Some(b"new".to_vec())),
    },
    Writer {
        name: "capture::record",
        prepare: nothing,
        write: |engine, _| {
            assert_eq!(capture::record(engine, vec![captured()])?["stored"], 1);
            Ok(())
        },
    },
    Writer {
        name: "engine::accept_loss",
        prepare: |engine, _| {
            ingest_usage(engine, Path::new(""));
            engine.lock_logs().unwrap().readings.seal().unwrap();
            let start = {
                let logs = engine.lock_logs().unwrap();
                let segment = logs.readings.manifest().segments.last().expect("a sealed segment");
                std::fs::remove_file(logs.readings.dir().join(segment.file_name())).unwrap();
                segment.start_seq
            };
            engine
                .set_meta(crate::engine::FILLED_WITHOUT_META, &json!([start]).to_string())
                .unwrap();
        },
        write: |engine, _| {
            let file = {
                let logs = engine.lock_logs()?;
                logs.readings
                    .manifest()
                    .segments
                    .last()
                    .map(|segment| segment.file_name())
                    .unwrap_or_default()
            };
            engine.accept_loss(&file, "").map(|_| ())
        },
    },
    Writer {
        name: "engine::backup",
        prepare: |engine, root| {
            record_usage(engine, 1, now_ms());
            let old = engine.backup(&backup_roots(root), true, 1, 1).unwrap();
            for sets in backup_roots(root).map(|root| root.join("sets")) {
                fs::rename(
                    sets.join(old["id"].as_str().unwrap()),
                    sets.join("20200101T000000Z-0000"),
                )
                .unwrap();
            }
            record_usage(engine, 2, now_ms());
        },
        write: |engine, root| {
            let done = engine.backup(&backup_roots(root), true, 1, 1)?;
            assert_eq!(done["mirrors"][0]["ok"], true, "{done}");
            Ok(())
        },
    },
    Writer {
        name: "engine::commit",
        prepare: nothing,
        write: |engine, _| {
            let event = crate::event::Event::new(
                "store.backup_verified",
                now_ms(),
                crate::msgpack::from_json(&json!({}))?,
            );
            engine.commit(LogId::Ledger, |batch| batch.push(event)).map(|_| ())
        },
    },
    Writer {
        name: "engine::compact",
        prepare: |engine, _| {
            let blob: Vec<u8> = (0..4u32 << 20).map(|n| (n % 251) as u8).collect();
            analytics_cache::put(engine, "gate/blob", &blob).unwrap();
            analytics_cache::remove(engine, "gate/blob").unwrap();
        },
        write: |engine, _| {
            assert!(engine.compact()?);
            Ok(())
        },
    },
    Writer {
        name: "engine::lock_logs",
        prepare: |engine, _| record_usage(engine, 1, now_ms()),
        write: |engine, _| engine.lock_logs()?.readings.seal().map(|_| ()),
    },
    Writer {
        name: "engine::refresh_stats",
        prepare: nothing,
        write: |engine, _| engine.refresh_stats(),
    },
    Writer {
        name: "engine::seal_and_compress",
        prepare: |engine, _| {
            record_usage(engine, 1, now_ms());
            ingest_usage(engine, Path::new(""));
        },
        write: |engine, _| {
            let done = engine.seal_and_compress(now_ms() + 2 * DAY)?;
            assert_ne!(done["compressed"], 0, "{done}");
            Ok(())
        },
    },
    Writer {
        name: "engine::set_meta",
        prepare: nothing,
        write: |engine, _| engine.set_meta("gate:fixture", "1"),
    },
    Writer {
        name: "engine::status",
        prepare: nothing,
        write: |engine, _| engine.status().map(|_| ()),
    },
    Writer {
        name: "engine::verify",
        prepare: nothing,
        write: |engine, _| {
            assert_eq!(engine.verify()?["findings"], json!([]));
            Ok(())
        },
    },
    Writer {
        name: "kimi_history::ingest_kimi_from_omp_scan",
        prepare: nothing,
        write: |engine, _| {
            let hour = iso(USED_AT as i64);
            let scan = json!({
                "version": 2, "reader": { "name": "aac-usage-scan" }, "kinds": { "omp": { "state": "ok" } },
                "rows": [{ "k": "omp", "f": "old", "m": "kimi-k3", "p": "moonshotai",
                    "h": format!("{} {}", &hour[..10], &hour[11..16]),
                    "i": 200, "o": 0, "cr": 0, "cw": 0, "c": 0, "n": 1 }],
                "srows": [],
            });
            let done = kimi_history::ingest_kimi_from_omp_scan(
                engine,
                "ubuntu",
                &scan,
                READ_AT as i64,
                &kimi_history::Unpriced,
            )?;
            assert_eq!(done.put, 1, "{:?}", done.refused);
            Ok(())
        },
    },
    Writer {
        name: "kimi_history::mark_done",
        prepare: nothing,
        write: |engine, _| kimi_history::mark_done(engine, "ubuntu", READ_AT as i64),
    },
    Writer {
        name: "legacy::import_codex_v1",
        prepare: |_, root| fs::write(root.join("codex.json"), codex_cache()).unwrap(),
        write: |engine, root| {
            let done = legacy::import_codex_v1(engine, &root.join("codex.json"), "ubuntu")?;
            assert_eq!(done["imported"], true, "{done}");
            Ok(())
        },
    },
    Writer {
        name: "legacy::import_codex_v1_bytes",
        prepare: nothing,
        write: |engine, _| {
            let done = legacy::import_codex_v1_bytes(engine, codex_cache().as_bytes(), "ubuntu")?;
            assert_eq!(done["imported"], true, "{done}");
            Ok(())
        },
    },
    Writer {
        name: "logins::record",
        prepare: nothing,
        write: |engine, _| {
            let record = logins::Record {
                transition: logins::Transition::Delivered,
                observed_at_ms: READ_AT,
                operation: Some("0123456789abcdef0123456789abcdef".into()),
                fact: logins::Fact {
                    login_id: "01234567".into(),
                    kind: logins::Kind::ClaudeToken,
                    account: logins::account_key("claude:fixture"),
                    computer: "linux-test".into(),
                    fingerprint: "sha256:0000000000000000".into(),
                    expires_at: Some("2026-12-30T00:00:00Z".into()),
                },
            };
            assert_eq!(logins::record(engine, &[record])?, 1);
            Ok(())
        },
    },
    Writer {
        name: "ops::call",
        prepare: nothing,
        write: |engine, _| {
            let args = json!({ "observations": [observation(1, READ_AT)] });
            assert_eq!(ops::call(engine, "record", &args.to_string())?["sampled"], 1);
            Ok(())
        },
    },
    Writer {
        name: "runs::record",
        prepare: nothing,
        write: |engine, _| {
            let done = runs::record(engine, from_json(run_file()))?;
            assert_eq!(done["recorded"], 1, "{done}");
            Ok(())
        },
    },
    Writer {
        name: "runs::wipe_payload_blocks_for_test",
        prepare: record_run,
        write: |engine, _| runs::wipe_payload_blocks_for_test(engine),
    },
    Writer {
        name: "sampler::backfill",
        prepare: nothing,
        write: |engine, _| {
            let vectors = include_str!("../../../../tests/spec/analytics-writers/sampler-vectors.json");
            let vectors: Json = serde_json::from_str(vectors)?;
            let text = vectors["sources"][0]["text"].as_str().unwrap();
            let source = sampler::BackfillSource {
                label: "fixture".into(),
                sha256: fsx::sha256_hex(text.as_bytes()),
                records: sampler::records_from_text(text).0,
            };
            let now = vectors["now"].as_i64().unwrap();
            let done = sampler::backfill(engine, &[source], &HashMap::new(), now, 0)?;
            assert_ne!(done.records, 0);
            Ok(())
        },
    },
    Writer {
        name: "sampler::record_sample",
        prepare: nothing,
        write: |engine, _| {
            assert_eq!(
                sampler::record_sample(engine, &[dashboard_account()], READ_AT as i64)?.sampled,
                1
            );
            Ok(())
        },
    },
    Writer {
        name: "sampler::tick",
        prepare: nothing,
        write: |engine, _| {
            let dashboards = [json!({ "accounts": [dashboard_account()] })];
            assert_eq!(sampler::tick(engine, &dashboards, READ_AT as i64)?.1.sampled, 1);
            Ok(())
        },
    },
    Writer {
        name: "scoreboard_agg::accepted_receipts",
        prepare: distrust_aggregates,
        write: |engine, _| scoreboard_agg::accepted_receipts(engine).map(|_| ()),
    },
    Writer {
        name: "scoreboard_agg::accepted_receipts_with_rev",
        prepare: distrust_aggregates,
        write: |engine, _| scoreboard_agg::accepted_receipts_with_rev(engine).map(|_| ()),
    },
    Writer {
        name: "scoreboard_agg::read_for_scoreboard",
        prepare: distrust_aggregates,
        write: |engine, _| {
            scoreboard_agg::read_for_scoreboard(engine, &Default::default(), &[], &HashMap::new()).map(|_| ())
        },
    },
    Writer {
        name: "scoreboard_inputs::put",
        prepare: nothing,
        write: |engine, _| scoreboard_inputs::put(engine, &[7; 32], scoreboard_inputs::Input::Seed, b"new"),
    },
    Writer {
        name: "usage::close_days",
        prepare: |engine, _| record_usage(engine, 1, READ_AT),
        write: |engine, _| {
            let closed = usage::close_days(engine, READ_AT + DAY + 3 * HOUR)?;
            assert_ne!(closed["closed"], json!([]), "{closed}");
            Ok(())
        },
    },
    Writer {
        name: "usage::migrate_account_states",
        prepare: |engine, _| record_usage(engine, 1, READ_AT),
        write: |engine, _| {
            assert_ne!(usage::migrate_account_states(engine, true)?["rewrittenStates"], 0);
            assert_ne!(usage::migrate_account_states(engine, false)?["rewrittenStates"], 0);
            Ok(())
        },
    },
    Writer {
        name: "usage::prune",
        prepare: |engine, _| {
            record_usage(engine, 1, READ_AT);
            record_usage(engine, 1, READ_AT + HOUR);
        },
        write: |engine, _| {
            let pruned = usage::prune(engine, READ_AT + 100 * DAY)?;
            assert_ne!(pruned["removedRows"], 0, "{pruned}");
            Ok(())
        },
    },
    Writer {
        name: "usage::record",
        prepare: nothing,
        write: |engine, _| {
            let observed: Sampled = from_json(observation(1, READ_AT));
            assert_eq!(usage::record(engine, vec![observed])?.sampled, 1);
            Ok(())
        },
    },
    Writer {
        name: "usage::retire_segments",
        prepare: |engine, _| {
            let day = tomorrow();
            record_usage(engine, 1, day);
            engine.lock_logs().unwrap().readings.seal().unwrap();
            record_usage(engine, 1, day + DAY);
            engine.lock_logs().unwrap().readings.seal().unwrap();
            usage::close_days(engine, day + DAY + 3 * HOUR).unwrap();
        },
        write: |engine, _| {
            let retired = usage::retire_segments(engine, tomorrow() + 100 * DAY, None)?;
            assert_ne!(retired["retired"], 0, "{retired}");
            Ok(())
        },
    },
];

fn nothing(_: &Engine, _: &Path) {}

fn from_json<T: serde::de::DeserializeOwned>(value: Json) -> T {
    serde_json::from_value(value).unwrap()
}

fn tomorrow() -> u64 {
    (now_ms() / DAY + 1) * DAY
}

fn usage_report(tool: &str, kind: Option<&str>, with_message: bool) -> Report {
    let tokens = json!({
        "sessionKey": SESSION, "route": "", "modelRaw": "gpt-6",
        "inputTokens": 100, "outputTokens": 10, "cacheCreationTokens": 0, "cacheReadTokens": 0,
        "costUsd": 0.001, "fallbackCostUsd": 0.0,
    });
    let mut cell = tokens.clone();
    cell["hour"] = json!(iso(USED_AT as i64));
    cell["events"] = json!(1);
    let mut message = tokens;
    message["at"] = json!(iso(USED_AT as i64 + 60_000));
    message["key"] = json!("aaaaaaaaaaaaaaaa");
    from_json(json!({
        "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": tool, "kind": kind,
        "readAt": iso(READ_AT as i64), "state": "ok", "complete": true,
        "coverFrom": iso((READ_AT - 31 * DAY) as i64),
        "cells": [cell], "messages": if with_message { vec![message] } else { vec![] },
    }))
}

fn imported(with_cells: bool) -> Report {
    let mut report = usage_report("claude", Some("import"), false);
    if !with_cells {
        report.cells.clear();
    }
    report
}

fn ingested(engine: &Engine, report: Report) {
    let done = activity::ingest(engine, &[report]).unwrap();
    assert_eq!(done.accepted, 1, "{:?}", done.refused);
}

fn ingest_usage(engine: &Engine, _: &Path) {
    ingested(engine, usage_report("codex", None, true));
}

fn ingest_cells(engine: &Engine, _: &Path) {
    ingested(engine, usage_report("codex", None, false));
}

fn ingest_import(engine: &Engine, _: &Path) {
    ingested(engine, imported(true));
}

fn keep_cache(engine: &Engine, _: &Path) {
    analytics_cache::put(engine, CACHE_KEY, b"old").unwrap();
}

fn observation(account: u32, at: u64) -> Json {
    let used = at / HOUR % 97;
    json!({
        "account": {
            "identity": format!("{account:064x}"), "provider": "claude", "account_id": format!("claude:a{account}"),
            "plan": "max", "platform": "ubuntu", "source": "test source", "status": "ok", "is_active": true,
        },
        "sampled_at_ms": at, "observed_at_ms": at + 500,
        "windows": [{
            "identity": "[\"seven_day\",\"rate_limit\",null]", "key": "seven_day", "label": "seven_day",
            "kind": "rate_limit", "unit": null, "used_pct": used, "remaining_pct": 100 - used,
            "reset_at_ms": at + 5 * DAY, "window_minutes": 300.0,
        }],
    })
}

fn record_usage(engine: &Engine, account: u32, at: u64) {
    assert_eq!(
        usage::record(engine, vec![from_json(observation(account, at))])
            .unwrap()
            .sampled,
        1
    );
}

fn dashboard_account() -> Json {
    json!({
        "id": "antigravity:fixture", "provider": "antigravity", "status": "ok", "source": "fixture",
        "host": "windows", "sampledAt": iso(READ_AT as i64),
        "windows": [{ "key": "gemini-weekly", "label": "Gemini weekly (app)", "poolId": "gemini-app", "usedPercent": 27 }],
    })
}

fn captured() -> capture::Report {
    let doc = json!({
        "schema": "agent-reports/thread@1", "writer": "vm.example", "seq": 1,
        "writtenAt": "2026-11-13T10:00:00Z", "state": "working", "doing": "fixture",
        "agent": { "t3Thread": "thread:example", "model": "openai/example", "effort": "high" },
    });
    capture::Report {
        kind: "thread".into(),
        writer: "vm.example".into(),
        object_id: "vm.example".into(),
        seq: 1,
        written_at_ms: 1_794_564_000_000,
        observed_at_ms: 1_794_564_001_000,
        source_sha256: fsx::sha256_hex(doc.to_string().as_bytes()),
        ids: json!({ "computer": "ubuntu", "t3ThreadId": "thread:example", "writer": "vm.example" }),
        doc,
    }
}

fn codex_cache() -> String {
    json!({
        "version": 1, "includeCliproxySessions": false, "generatedAt": 1,
        "files": { "/gone/rollout-a.jsonl": { "path": "/gone/rollout-a.jsonl", "size": 1, "mtimeMs": 1, "entries": [{
            "inputTokens": 1000, "outputTokens": 50, "cacheCreationTokens": 0, "cacheReadTokens": 900,
            "model": "gpt-5.6-sol", "sessionId": "raw-session-a", "timestamp": iso(USED_AT as i64),
            "projectPath": "/fixture", "version": "0.1", "target": "codex",
        }] } },
    })
    .to_string()
}

fn run_file() -> Json {
    let ended = iso(USED_AT as i64);
    let day = &ended[..10];
    let text = json!({
        "schema": "agent-reports/run@1", "id": "vm.lead--r1", "writer": "vm.lead", "seq": 1,
        "writtenAt": ended, "source": "observed", "project": "proj", "stream": null,
        "task": { "id": "node:delegated-task:command%3Ar1", "type": "build", "title": "Task r1" },
        "model": { "id": "gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
        "startedAt": iso(USED_AT as i64 - 60_000), "endedAt": ended, "wallSeconds": 60, "outcome": "done",
        "cost": null, "scope": {}, "review": null, "flags": [], "evidence": [],
    })
    .to_string();
    json!({
        "files": [{ "path": format!("writers/vm.lead/runs/{day}/vm.lead--r1.json"), "text": text,
            "size": text.len(), "mtimeMs": 1 }],
        "nowMs": READ_AT,
    })
}

fn record_run(engine: &Engine, _: &Path) {
    assert_eq!(runs::record(engine, from_json(run_file())).unwrap()["recorded"], 1);
}

fn distrust_aggregates(engine: &Engine, root: &Path) {
    record_run(engine, root);
    engine
        .with_db(|db| {
            let txn = begin(db)?;
            txn.open_table(runs::RUN_META)?.remove("sb_agg_version")?;
            txn.commit()?;
            Ok(())
        })
        .unwrap();
}

fn backup_roots(root: &Path) -> [PathBuf; 2] {
    [root.join("backup"), root.join("mirror")]
}

fn open(root: &Path) -> Arc<Engine> {
    let dir = root.join("store");
    Arc::new(ops::open_engine(dir.to_str().unwrap(), None, Some(RETENTION_DAYS)).unwrap())
}

fn prepared(writer: &Writer) -> (tempfile::TempDir, Arc<Engine>) {
    let root = tempfile::tempdir().unwrap();
    let engine = open(root.path());
    (writer.prepare)(&engine, root.path());
    (root, engine)
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.insert(path.clone(), Vec::new());
                folders.push(path);
            } else if !path.ends_with("store.lock") {
                let bytes = fs::read(&path).unwrap();
                found.insert(path, bytes);
            }
        }
    }
    found
}

fn changed(before: &BTreeMap<PathBuf, Vec<u8>>, after: &BTreeMap<PathBuf, Vec<u8>>) -> Vec<PathBuf> {
    before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .cloned()
        .collect()
}

fn unfinished(files: &BTreeMap<PathBuf, Vec<u8>>) -> Vec<&PathBuf> {
    files
        .keys()
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                [".partial", ".tmp-"]
                    .iter()
                    .any(|part| name.to_string_lossy().contains(part))
            })
        })
        .collect()
}

fn for_each_writer(check: impl Fn(&Writer) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            scope.spawn(|| {
                while let Some(writer) = WRITERS.get(next.fetch_add(1, Ordering::Relaxed)) {
                    check(writer);
                }
            });
        }
    });
}

#[test]
fn every_writer_works_on_an_open_store_and_changes_nothing_once_it_has_closed() {
    for_each_writer(|writer| {
        let (root, engine) = prepared(writer);
        (writer.write)(&engine, root.path()).unwrap_or_else(|error| panic!("{} while open: {error}", writer.name));

        let (root, engine) = prepared(writer);
        engine.close_refusing_work().unwrap();
        let closed = files(root.path());
        let refused = (writer.write)(&engine, root.path());
        assert!(
            refused.as_ref().is_err_and(|error| error.code == "closed"),
            "{} after the close: {refused:?}",
            writer.name
        );
        assert_eq!(
            changed(&closed, &files(root.path())),
            Vec::<PathBuf>::new(),
            "{}",
            writer.name
        );
    });
}

enum Seen {
    Asked,
    Finished(std::thread::Result<Result<()>>),
}

fn close_at_ask(writer: &Writer, nth: usize) -> bool {
    let (root, engine) = prepared(writer);
    drop(engine);
    let already: Vec<Json> = {
        let looked = open(root.path());
        let findings = looked.status().unwrap()["findings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        drop(looked);
        findings
    };
    drop(root);
    let (root, engine) = prepared(writer);
    let (saw, seen) = mpsc::channel();
    let (go_on, wait) = mpsc::channel();
    let asked = saw.clone();
    let mut left = nth;
    *engine.gate.on_ask.lock().unwrap() = Some(Box::new(move || {
        left = left.wrapping_sub(1);
        if left == 0 {
            asked.send(Seen::Asked).unwrap();
            wait.recv().unwrap();
        }
    }));
    let folder = root.path();
    std::thread::scope(|scope| {
        let working = Arc::clone(&engine);
        let write = writer.write;
        let worker = scope.spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| write(&working, folder)));
            drop(working);
            saw.send(Seen::Finished(result)).unwrap();
        });
        let context = format!("{} closed at its question {nth}", writer.name);
        match seen.recv().unwrap() {
            Seen::Finished(result) => {
                result
                    .unwrap_or_else(|panicked| resume_unwind(panicked))
                    .unwrap_or_else(|error| panic!("{} was never asked to stop: {error}", writer.name));
                return false;
            }
            Seen::Asked => {}
        }
        engine.gate.refuse();
        go_on.send(()).unwrap();
        engine.close_refusing_work().unwrap();
        let closed = files(folder);
        assert_eq!(unfinished(&closed), Vec::<&PathBuf>::new(), "{context}");
        worker.join().unwrap();
        let Seen::Finished(result) = seen.recv().unwrap() else {
            panic!("{context}: asked twice");
        };
        let result = result.unwrap_or_else(|panicked| resume_unwind(panicked));
        assert!(
            result.as_ref().is_err_and(|error| error.code == "closed"),
            "{context}: {result:?}"
        );
        assert_eq!(changed(&closed, &files(folder)), Vec::<PathBuf>::new(), "{context}");
        drop(engine);
        let reopened = open(folder);
        let fresh: Vec<Json> = reopened.status().unwrap()["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| !already.contains(finding))
            .cloned()
            .collect();
        assert!(
            fresh.is_empty(),
            "{context}: a close during a write left findings the store did not already hold: {fresh:?}"
        );
        true
    })
}

#[test]
fn a_close_during_any_step_of_any_writer_is_final() {
    for_each_writer(|writer| {
        let stops = (1..).take_while(|nth| close_at_ask(writer, *nth)).count();
        assert_ne!(stops, 0, "{} never asked", writer.name);
    });
}

struct Function {
    owner: Option<String>,
    signature: String,
    body: String,
    public: bool,
}

type Functions = BTreeMap<(String, String), Vec<Function>>;

fn functions() -> Functions {
    let header = regex::Regex::new(r"(?m)^( *)(pub(?:\(crate\))? )?(?:const )?fn ([a-z0-9_]+)").unwrap();
    let block = regex::Regex::new(r"(?m)^impl.*[ >]([A-Z][A-Za-z0-9_]*)(?:<[^>{]*>)? \{$").unwrap();
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Functions::new();
    for entry in fs::read_dir(sources).unwrap() {
        let path = entry.unwrap().path();
        let module = path.file_stem().unwrap().to_string_lossy().into_owned();
        if path.is_dir() || ["gate", "fsx", "log"].contains(&module.as_str()) {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let text = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
        let blocks: Vec<_> = block.captures_iter(text).collect();
        for header in header.captures_iter(text) {
            let start = header.get(0).unwrap().start();
            let rest = &text[start..];
            let owner = blocks
                .iter()
                .rfind(|block| !header[1].is_empty() && block.get(0).unwrap().start() < start);
            let end = rest.find(&format!("\n{}}}", &header[1])).unwrap_or(rest.len());
            let (signature, body) = rest[..end].split_once('{').unwrap_or((&rest[..end], ""));
            found
                .entry((module.clone(), header[3].to_owned()))
                .or_default()
                .push(Function {
                    owner: owner.map(|block| block[1].to_owned()),
                    signature: signature.to_owned(),
                    body: body.to_owned(),
                    public: header.get(2).is_some_and(|word| word.as_str() == "pub "),
                });
        }
    }
    found
}

fn calls(functions: &Functions, module: &str, body: &str) -> BTreeSet<(String, String)> {
    let call = regex::Regex::new(r"(?:([A-Za-z0-9_]+)(?:::|\.))?([a-z0-9_]+)\(").unwrap();
    call.captures_iter(body)
        .map(|found| {
            let owner = match found.get(1).map(|owner| owner.as_str()) {
                None | Some("self" | "Self") => module,
                Some(owner) => owner,
            };
            (owner.to_owned(), found[2].to_owned())
        })
        .filter(|called| functions.contains_key(called))
        .collect()
}

#[test]
fn every_public_function_that_can_write_is_in_the_table() {
    const WRITES: [&str; 15] = [
        "begin(",
        "begin_write(",
        ".commit(",
        "lock_logs(",
        "gate.logs(",
        "gate.job(",
        "database_alone(",
        "fs::write(",
        "fs::rename(",
        "fs::remove",
        "fs::create_dir",
        "fs::copy(",
        "File::create(",
        "OpenOptions",
        "_atomic",
    ];
    let functions = functions();
    let mut writing: BTreeSet<_> = functions
        .iter()
        .filter(|(_, all)| all.iter().any(|one| WRITES.iter().any(|word| one.body.contains(word))))
        .map(|(name, _)| name.clone())
        .collect();
    loop {
        let reached: Vec<_> = functions
            .iter()
            .filter(|(name, all)| {
                !writing.contains(name)
                    && all
                        .iter()
                        .any(|one| !calls(&functions, &name.0, &one.body).is_disjoint(&writing))
            })
            .map(|(name, _)| name.clone())
            .collect();
        if reached.is_empty() {
            break;
        }
        writing.extend(reached);
    }
    let public: BTreeSet<String> = writing
        .iter()
        .filter(|name| {
            functions[*name].iter().any(|one| {
                one.public
                    && (one.signature.contains("&Engine") || name.0 == "engine" && one.signature.contains("self"))
            })
        })
        .map(|(module, name)| format!("{module}::{name}"))
        .filter(|name| !OWN_WAY_IN.contains(&name.as_str()))
        .collect();
    let table: BTreeSet<String> = WRITERS.iter().map(|writer| writer.name.to_owned()).collect();
    assert_eq!(public, table);
}

#[test]
fn work_that_waited_for_the_database_is_refused_when_the_store_closes_meanwhile() {
    let root = tempfile::tempdir().unwrap();
    let engine = open(root.path());
    let alone = engine.gate.database_alone().unwrap();
    let (asked, has_asked) = mpsc::channel();
    *engine.gate.on_ask.lock().unwrap() = Some(Box::new(move || asked.send(()).unwrap()));
    std::thread::scope(|scope| {
        let read = scope.spawn(|| engine.with_db(|db| db.begin_read().map(|_| ())));
        has_asked.recv().unwrap();
        engine.gate.refuse();
        drop(alone);
        assert!(read.join().unwrap().is_err_and(|error| error.code == "closed"));
    });
}

#[test]
fn a_close_during_any_step_of_a_backup_with_a_large_database_is_final() {
    fn database_bytes(root: &Path) -> u64 {
        fs::metadata(root.join("store").join("aac.redb")).unwrap().len()
    }
    fn stops(name: &'static str, prepare: fn(&Engine, &Path)) -> usize {
        let backup = Writer {
            name,
            prepare,
            write: |engine, root| engine.backup(&backup_roots(root)[..1], true, 1, 1).map(|_| ()),
        };
        (1..).take_while(|nth| close_at_ask(&backup, *nth)).count()
    }
    let small = stops("engine::backup of a small database", |_, root| {
        assert!(database_bytes(root) < crate::fsx::STEP_BYTES);
    });
    let large = stops("engine::backup of a large database", |engine, root| {
        analytics_cache::put(engine, "gate/large", &vec![1; 5 << 20]).unwrap();
        assert!(database_bytes(root) > crate::fsx::STEP_BYTES);
    });
    assert!(large > small, "{large} stops, {small} with a small database");
}

#[test]
fn every_producer_the_registry_names_is_a_function_of_the_store() {
    let functions = functions();
    let path = regex::Regex::new(r"(?:([a-z0-9_]+)::)?(?:([A-Z][A-Za-z0-9]*)::)?([a-z0-9_]+)").unwrap();
    let registry: Json = serde_json::from_str(include_str!("../../registry.json")).unwrap();
    for event in registry["events"].as_array().unwrap() {
        let producer = event["producer"].as_str().unwrap();
        let named: Vec<_> = path
            .captures_iter(producer)
            .filter(|named| named[0].contains("::"))
            .collect();
        assert!(!named.is_empty(), "{} names no producer: {producer}", event["type"]);
        for named in named {
            let exists = functions.iter().any(|((module, name), all)| {
                *name == named[3]
                    && named.get(1).is_none_or(|wanted| wanted.as_str() == module)
                    && all
                        .iter()
                        .any(|one| one.owner.as_deref() == named.get(2).map(|wanted| wanted.as_str()))
            });
            assert!(
                exists,
                "{} names {}, which the store does not have",
                event["type"], &named[0]
            );
        }
    }
}
