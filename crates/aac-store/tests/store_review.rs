//! Regressions from the first code review of the store: projections over a log that lost
//! acknowledged frames, restore paths outside the store, and credentials in persisted strings.

mod common;

use aac_store::engine::{Engine, now_ms};
use aac_store::ops;
use common::{copy_dir, find, temp_dir};
use redb::{ReadableTable, TableHandle};
use serde_json::{Value as Json, json};
use std::fs;
use std::path::Path;

const MIN: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;
const T0: i64 = 1_793_000_000_000 - 1_793_000_000_000 % DAY + 9 * HOUR;

fn obs(t: i64, used: f64) -> Json {
    obs_with(t, used, |_| {})
}

fn obs_with(t: i64, used: f64, edit: impl FnOnce(&mut Json)) -> Json {
    let mut o = json!({
        "account": {
            "identity": format!("{:064x}", 1), "provider": "claude", "account_id": "claude:a1",
            "plan": "max", "platform": "ubuntu", "source": "test source", "status": "ok", "is_active": true,
        },
        "sampled_at_ms": t, "observed_at_ms": t,
        "windows": [{
            "identity": "[\"five_hour\",\"rate_limit\",null]", "key": "five_hour", "label": "5 hour",
            "kind": "rate_limit", "used_pct": used, "remaining_pct": 100.0 - used,
            "reset_at_ms": T0 + 4 * HOUR, "window_minutes": 300.0,
        }],
    });
    edit(&mut o);
    o
}

fn open(dir: &Path) -> Engine {
    ops::open_engine(dir.to_str().unwrap(), None, Some(90)).unwrap()
}

fn call(engine: &Engine, method: &str, args: Json) -> Json {
    ops::call(engine, method, &args.to_string()).unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn raw_starts(engine: &Engine) -> Vec<i64> {
    let answer = call(
        engine,
        "seriesPoints",
        json!({ "fromMs": T0 - DAY, "toMs": T0 + DAY, "resolution": "raw" }),
    );
    answer["series"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["points"].as_array().unwrap().iter())
        .map(|p| p[0].as_i64().unwrap())
        .collect()
}

fn kinds(engine: &Engine) -> Vec<String> {
    engine.status().unwrap()["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

/// The ledger's `store.integrity_detected` events as (log, kind) pairs.
fn integrity_events(dir: &Path) -> Vec<(String, String)> {
    let (log, _) = aac_store::log::Log::open(&dir.join("log/ledger"), "ledger", "l").unwrap();
    let mut out = Vec::new();
    log.read_after(None, |e| {
        if e.event_type == "store.integrity_detected" {
            let payload = aac_store::msgpack::to_json(&e.payload);
            out.push((
                payload["log"].as_str().unwrap_or("").to_string(),
                payload["kind"].as_str().unwrap_or("").to_string(),
            ));
        }
        Ok(())
    })
    .unwrap();
    out
}

/// A sealed segment loses its last (acknowledged) frame: the projection must not keep it.
#[test]
fn projections_follow_the_log_when_acknowledged_frames_are_lost() {
    let dir = temp_dir("review-loss");
    {
        let engine = open(&dir);
        record(&engine, vec![obs(T0, 10.0), obs(T0 + 5 * MIN, 20.0)]);
        assert_eq!(raw_starts(&engine), vec![T0, T0 + 5 * MIN]);
        engine.close().unwrap();
    }
    let sealed = find(&dir.join("log").join("readings"), ".seglog")
        .pop()
        .expect("a sealed segment");
    let mut bytes = fs::read(&sealed).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    fs::write(&sealed, &bytes).unwrap();

    let rebuilt = {
        let copy = temp_dir("review-loss-rebuild");
        copy_dir(&dir, &copy);
        fs::remove_file(copy.join("aac.redb")).unwrap();
        let engine = open(&copy);
        let starts = raw_starts(&engine);
        engine.close().unwrap();
        drop(engine);
        fs::remove_dir_all(&copy).unwrap();
        starts
    };
    assert_eq!(rebuilt, vec![T0], "the log keeps only the first reading");

    let engine = open(&dir);
    assert_eq!(
        raw_starts(&engine),
        rebuilt,
        "the projection matches a rebuild from the log"
    );
    let found = kinds(&engine);
    assert!(found.iter().any(|k| k == "segment_degraded"), "{found:?}");
    assert!(found.iter().any(|k| k == "projection_missing_events"), "{found:?}");
    assert_eq!(engine.status().unwrap()["state"], "degraded");
    // The loss is recorded in the ledger: a plain reopen still discloses it, without rebuilding
    // again, and so does a rebuild.
    engine.close().unwrap();
    drop(engine);
    let engine = open(&dir);
    assert_eq!(raw_starts(&engine), rebuilt);
    let found = kinds(&engine);
    assert!(found.iter().any(|k| k == "projection_missing_events"), "{found:?}");
    assert!(!found.iter().any(|k| k == "projector_rebuilt"), "{found:?}");
    assert_eq!(engine.status().unwrap()["state"], "degraded");
    engine.close().unwrap();
    drop(engine);
    fs::remove_file(dir.join("aac.redb")).unwrap();
    let engine = open(&dir);
    assert!(kinds(&engine).iter().any(|k| k == "projection_missing_events"));
    assert_eq!(engine.status().unwrap()["state"], "degraded");
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// Retired segments are a legal gap: reopening after retirement keeps the projection.
#[test]
fn retirement_is_not_mistaken_for_loss() {
    let dir = temp_dir("review-retire");
    let backups = temp_dir("review-retire-backups");
    let start = now_ms() as i64 - 3 * DAY;
    {
        let engine = open(&dir);
        let mut observations = Vec::new();
        for minute in 0..2 * 1440 {
            observations.push(obs(start + minute * MIN, (minute / 9) as f64 % 90.0));
        }
        record(&engine, observations);
        engine.close().unwrap();
    }
    let engine = open(&dir);
    call(&engine, "maintain", json!({ "nowMs": now_ms() + 100 * DAY as u64 }));
    call(
        &engine,
        "backup",
        json!({ "roots": [backups.to_str().unwrap()], "withRedb": false }),
    );
    let retired = call(&engine, "maintain", json!({ "nowMs": now_ms() + 100 * DAY as u64 }));
    assert!(retired["retired"]["retired"].as_u64().unwrap() >= 1, "{retired:#}");
    let before = call(&engine, "counts", json!({}));
    engine.close().unwrap();
    drop(engine);
    let engine = open(&dir);
    let found = kinds(&engine);
    assert!(
        !found.iter().any(|k| k.contains("missing") || k == "projector_rebuilt"),
        "{found:?}"
    );
    assert_eq!(call(&engine, "counts", json!({}))["rollup_hour"], before["rollup_hour"]);
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&backups).unwrap();
}

fn record(engine: &Engine, observations: Vec<Json>) -> Json {
    call(engine, "record", json!({ "observations": observations }))
}

fn restore(dir: &Path, backup: &Path) -> Result<String, String> {
    ops::dispatch(
        &ops::Slot::new(None),
        "restore",
        &json!({ "dir": dir.to_str().unwrap(), "backupDir": backup.to_str().unwrap() }).to_string(),
    )
    .map_err(|e| format!("{}: {}", e.code, e.message))
}

fn write_backup(root: &Path, name: &str, manifest: &Json) -> std::path::PathBuf {
    let set = root.join("sets").join(name);
    fs::create_dir_all(&set).unwrap();
    fs::write(set.join("backup.json"), manifest.to_string()).unwrap();
    set
}

fn walk(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    fn rec(base: &Path, path: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(path).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                rec(base, &entry.path(), out);
            } else if entry.file_name() != "store.lock" {
                out.push((
                    entry.path().strip_prefix(base).unwrap().display().to_string(),
                    fs::read(entry.path()).unwrap(),
                ));
            }
        }
    }
    rec(dir, dir, &mut out);
    out.sort();
    out
}

/// A backup manifest names nothing outside the store and its backup root.
#[test]
fn restore_refuses_manifests_that_reach_outside() {
    let base = temp_dir("review-restore");
    let store = base.join("store");
    {
        let engine = open(&store);
        record(&engine, vec![obs(T0, 10.0)]);
        engine.close().unwrap();
    }
    let victim = base.join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("keep"), b"keep me").unwrap();
    fs::create_dir_all(store.join("tmp").join("restore-x")).unwrap();
    let root = base.join("backups");
    let sha = "0".repeat(64);
    let good_logs = json!({
        "readings": { "manifest": "readings.manifest.v1.msgpack", "segments": [], "active": null },
        "ledger": { "manifest": "ledger.manifest.v1.msgpack", "segments": [], "active": null },
    });
    let manifest = |id: &str, files: Json, logs: Json| {
        json!({ "schema": "aac-store-backup@1", "id": id, "storeSchemaVersion": 1, "storeRelease": 1, "withRedb": false,
                "instanceId": "0".repeat(32), "logs": logs, "files": files })
    };
    // (what, the backup's folder, the guard's words, manifest): each folder matches its id unless
    // the id itself is the case, so every case reaches the guard it names.
    let cases = [
        (
            "the reported id",
            "case0",
            "has an invalid id",
            manifest("x/../../../victim", json!([]), json!({})),
        ),
        (
            "an absolute id",
            "case1",
            "has an invalid id",
            manifest(victim.to_str().unwrap(), json!([]), json!({})),
        ),
        (
            "a folder that is not its id",
            "case2",
            "does not match its folder",
            manifest("b2", json!([]), good_logs.clone()),
        ),
        (
            "a file path with ..",
            "b3",
            "lists a file outside the backup",
            manifest(
                "b3",
                json!([{ "path": "pool/readings/../../../victim/keep", "sha256": sha, "bytes": 7 }]),
                good_logs.clone(),
            ),
        ),
        (
            "an absolute file path",
            "b4",
            "lists a file outside the backup",
            manifest(
                "b4",
                json!([{ "path": victim.join("keep").to_str().unwrap(), "sha256": sha, "bytes": 7 }]),
                good_logs.clone(),
            ),
        ),
        (
            "a segment name with ..",
            "b5",
            "names an invalid segment",
            manifest(
                "b5",
                json!([]),
                json!({
                    "readings": { "manifest": "readings.manifest.v1.msgpack", "segments": ["../../victim/keep"], "active": null },
                    "ledger": { "manifest": "ledger.manifest.v1.msgpack", "segments": [], "active": null },
                }),
            ),
        ),
        (
            "a restored file without a hash",
            "b6",
            "does not list with a hash",
            manifest("b6", json!([]), good_logs.clone()),
        ),
    ];
    let before = walk(&store);
    for (what, folder, guard, m) in cases.iter() {
        let set = write_backup(&root, folder, m);
        let answer = restore(&store, &set);
        let Err(error) = answer else {
            panic!("{what}: restored {answer:?}");
        };
        assert!(error.contains(guard), "{what}: refused by another check: {error}");
        assert_eq!(fs::read(victim.join("keep")).unwrap(), b"keep me", "{what}");
        assert_eq!(walk(&store), before, "{what}: the store is unchanged");
    }
    assert!(
        store.join("tmp").join("restore-x").exists(),
        "unrelated folders are left alone"
    );
    fs::remove_dir_all(&base).unwrap();
}

/// A restored file must be a regular file inside the backup root, not a link out of it.
#[test]
fn restore_refuses_a_linked_file() {
    let base = temp_dir("review-link");
    let store = base.join("store");
    let backups = base.join("backups");
    {
        let engine = open(&store);
        record(&engine, vec![obs(T0, 10.0)]);
        call(&engine, "maintain", json!({ "nowMs": now_ms() + 2 * DAY as u64 }));
        let made = call(
            &engine,
            "backup",
            json!({ "roots": [backups.to_str().unwrap()], "withRedb": false }),
        );
        assert!(made["id"].is_string());
        engine.close().unwrap();
    }
    let set = fs::read_dir(backups.join("sets"))
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    let pooled = fs::read_dir(backups.join("pool").join("readings"))
        .unwrap()
        .flatten()
        .next()
        .map(|e| e.path());
    let outside = base.join("outside.bin");
    let Some(pooled) = pooled else {
        panic!("the backup pooled no segment");
    };
    fs::copy(&pooled, &outside).unwrap();
    fs::remove_file(&pooled).unwrap();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, &pooled).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&outside, &pooled).is_ok();
    if !linked {
        eprintln!("[!] this account cannot create symbolic links: the link case is not checked here");
        fs::remove_dir_all(&base).unwrap();
        return;
    }
    let before = walk(&store);
    let error = restore(&store, &set).expect_err("a linked file is refused");
    assert!(error.contains("a link"), "refused by another check: {error}");
    assert_eq!(walk(&store), before);
    fs::remove_dir_all(&base).unwrap();
}

/// No credential reaches the log, whichever persisted string carries it.
#[test]
fn credentials_are_refused_before_the_log() {
    let dir = temp_dir("review-secret");
    let engine = open(&dir);
    // Synthetic values only: shaped like credentials, valid for nothing.
    let secrets = [
        "Bearer sk-ant-api03-SYNTHETIC_SECRET_1234567890",
        "sk-ant-SYNTHETIC_SECRET_abcdefgh",
        "sk-SYNTHETICSECRETabcdefghijklmnopqrstuvwxyz0123",
        "xoxb-SYNTHETIC-SECRET-1234",
        "ghp_SYNTHETICSECRETabcdefghijklmnopqrstuvwxyz",
        "github_pat_SYNTHETIC_SECRET_abcdefghij",
        "glpat-SYNTHETIC_SECRET_abcdef",
        "AIzaSYNTHETIC_SECRET_abcdefghijklmnopqrstuvw",
        "eyJSYNTHETICxx.eyJSYNTHETICyy.signature",
        "api_key=SYNTHETIC_SECRET",
        "aacd_SYNTHETIC_SECRET_abcdef",
        "-----BEGIN PRIVATE KEY----- SYNTHETIC_SECRET",
        "Token SYNTHETIC_SECRET_12345",
    ];
    type Setter = fn(&mut Json, &str);
    let fields: [(&str, Setter); 8] = [
        ("source", |o, s| o["account"]["source"] = json!(s)),
        ("account_id", |o, s| o["account"]["account_id"] = json!(s)),
        ("plan", |o, s| o["account"]["plan"] = json!(s)),
        ("label", |o, s| o["windows"][0]["label"] = json!(s)),
        ("pool_label", |o, s| o["windows"][0]["pool_label"] = json!(s)),
        ("pool_id", |o, s| o["windows"][0]["pool_id"] = json!(s)),
        ("model_ids", |o, s| o["windows"][0]["model_ids"] = json!([s])),
        ("import_ref", |o, s| o["import_ref"] = json!(s)),
    ];
    let mut t = T0;
    for secret in secrets {
        for (name, set) in fields.iter() {
            t += MIN;
            let o = obs_with(t, 10.0, |o| set(o, secret));
            let answer = record(&engine, vec![o]);
            assert_eq!(answer["rejected"], 1, "{name} with {secret}: {answer}");
        }
    }
    // Ordinary text that merely mentions tokens, or holds a prefix inside a word, is stored.
    for (i, label) in [
        "Tokens per day",
        "Token requests",
        "Token budget for the week",
        "task-0123456789abcdef0123456789abcdef",
        "risk-0123456789abcdef0123456789abcdef",
        "Basic plan",
        "Bearer of the weekly quota",
    ]
    .iter()
    .enumerate()
    {
        let ordinary = obs_with(t + (i as i64 + 1) * MIN, 11.0 + i as f64, |o| {
            o["windows"][0]["label"] = json!(label);
            o["account"]["source"] = json!("Codex token quota on Mac");
        });
        assert_eq!(record(&engine, vec![ordinary])["sampled"], 1, "{label}");
    }
    engine.close().unwrap();
    drop(engine);
    for (path, bytes) in walk(&dir) {
        assert!(
            !bytes.windows(b"SYNTHETIC".len()).any(|w| w == b"SYNTHETIC"),
            "{path} holds a synthetic credential"
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// A lost frame at the start of a segment is reported with ordered bounds that hold it.
#[test]
fn loss_bounds_are_ordered_and_hold_the_lost_event() {
    let dir = temp_dir("review-bounds");
    {
        let engine = open(&dir);
        record(&engine, vec![obs(T0, 10.0)]);
        record(&engine, vec![obs(T0 + 5 * MIN, 20.0)]);
        engine.close().unwrap();
    }
    let sealed = find(&dir.join("log").join("readings"), ".seglog").pop().unwrap();
    let mut bytes = fs::read(&sealed).unwrap();
    let frames = aac_store::log::scan(&bytes).frames;
    assert_eq!(frames.iter().map(|f| f.seq).collect::<Vec<_>>(), vec![1, 2]);
    let end_of_first = frames[0].offset + frames[0].len - 1;
    bytes[end_of_first] ^= 0x01;
    fs::write(&sealed, &bytes).unwrap();
    let engine = open(&dir);
    assert_eq!(raw_starts(&engine), vec![T0 + 5 * MIN]);
    let findings = engine.status().unwrap()["findings"].clone();
    let loss = findings
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "projection_missing_events")
        .cloned()
        .unwrap_or_else(|| panic!("{findings:#}"));
    let (start, end) = (loss["start_seq"].as_u64().unwrap(), loss["end_seq"].as_u64().unwrap());
    assert!(start <= end, "{loss}");
    assert!(start <= 1 && 1 <= end, "the lost event 1 is inside {start}..={end}");
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// Burn over lost history is unknown, not zero; a healthy flat span says watched, no change (D3 = C).
#[test]
fn burn_over_lost_history_is_null_and_a_flat_span_says_watched() {
    let dir = temp_dir("review-burn");
    let series = |n: u32| json!({ "identity": format!("{n:064x}"), "window": "[\"five_hour\",\"rate_limit\",null]" });
    let burn = |engine: &Engine| {
        call(
            engine,
            "burnLong",
            json!({ "series": [series(1), series(9)], "spansMs": [HOUR, DAY], "nowMs": T0 + HOUR }),
        )
    };
    {
        let engine = open(&dir);
        // Flat at 30% inside one hour: watched, no change (never a zero, never unknown).
        record(
            &engine,
            vec![obs(T0, 30.0), obs(T0 + 5 * MIN, 30.0), obs(T0 + 10 * MIN, 30.0)],
        );
        let measured = burn(&engine);
        let hour = &measured[0]["spans"][0];
        assert_eq!(hour["state"], "watched", "{measured}");
        assert!(hour["consumed"].is_null(), "never a zero: {measured}");
        // Known, but no reading in the span: ten days on, the last hour and day are unknown.
        let later = call(
            &engine,
            "burnLong",
            json!({ "series": [series(1)], "spansMs": [HOUR, DAY], "nowMs": T0 + 10 * DAY }),
        );
        for span in later[0]["spans"].as_array().unwrap() {
            assert!(
                span["consumed"].is_null(),
                "known series, no reading in the span: {later}"
            );
            assert!(span["rate"].is_null());
            assert_eq!(span["state"], "unknown", "{later}");
        }
        assert!(
            measured[1]["spans"][0]["consumed"].is_null(),
            "unknown series: {measured}"
        );
        assert_eq!(measured[1]["spans"][0]["state"], "unknown", "{measured}");
        engine.close().unwrap();
    }
    // Lose the only readings segment.
    for segment in find(&dir.join("log").join("readings"), ".seglog") {
        fs::remove_file(segment).unwrap();
    }
    let engine = open(&dir);
    let lost = burn(&engine);
    for span in lost[0]["spans"].as_array().unwrap() {
        assert!(span["consumed"].is_null(), "known but lost: {lost}");
        assert!(span["rate"].is_null());
    }
    assert!(lost[1]["spans"][0]["consumed"].is_null());
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// Filtered queries read only the selected series' rows: with unrelated metadata, open spans and
/// old account states made unreadable, they still answer.
#[test]
fn filtered_queries_read_only_the_selected_rows() {
    let dir = temp_dir("review-index");
    let other = |t: i64, used: f64| {
        obs_with(t, used, |o| {
            o["account"]["identity"] = json!(format!("{:064x}", 2));
            o["account"]["account_id"] = json!("codex:b");
            o["account"]["provider"] = json!("codex");
        })
    };
    let engine = open(&dir);
    // Account 1 has an old error state, then readings; account 2 is another provider.
    let failing = obs_with(T0 - 2 * DAY, 10.0, |o| {
        o["account"]["status"] = json!("error");
        o["windows"] = json!([]);
    });
    record(&engine, vec![obs(T0 - 3 * DAY, 5.0), failing]);
    record(
        &engine,
        vec![
            obs(T0, 10.0),
            other(T0, 50.0),
            obs(T0 + 5 * MIN, 20.0),
            other(T0 + 5 * MIN, 60.0),
        ],
    );
    let id1 = format!("{:064x}", 1);
    let queries = [
        (
            "seriesPoints",
            json!({ "identities": [id1], "fromMs": T0, "toMs": T0 + HOUR, "resolution": "raw" }),
        ),
        (
            "seriesPoints",
            json!({ "provider": "claude", "fromMs": T0, "toMs": T0 + HOUR, "resolution": "hour" }),
        ),
        (
            "seriesList",
            json!({ "identities": [id1], "fromMs": T0, "toMs": T0 + HOUR }),
        ),
        (
            "seriesList",
            json!({ "provider": "claude", "fromMs": T0, "toMs": T0 + HOUR }),
        ),
        (
            "historyRecords",
            json!({ "identities": [id1], "fromMs": T0, "toMs": T0 + HOUR, "nowMs": T0 + HOUR, "thinning": { "kind": "none" } }),
        ),
    ];
    let live: Vec<Json> = queries.iter().map(|(m, a)| call(&engine, m, a.clone())).collect();
    // The answers are frozen in `fixtures/`: the corruption below must not move them, and a filter that
    // stopped applying would come back with another account's series instead of these.
    let expected: Vec<Json> = serde_json::from_str(include_str!("fixtures/store-review-filtered.json"))
        .expect("the frozen filtered answers parse");
    assert_eq!(live, expected, "the filtered answers are the recorded ones");
    assert!(expected[0]["series"].as_array().unwrap().len() == 1);
    engine.close().unwrap();
    drop(engine);
    // Unrelated rows a filtered query has no reason to read: account 2's series, open span and
    // account; account 1's state from three days before the range.
    {
        let database = redb::Database::create(dir.join("aac.redb")).unwrap();
        let txn = database.begin_write().unwrap();
        let bad: &[u8] = &[105, 0, 0];
        let a2 = {
            let rev = txn.open_table(aac_store::db::DICT_REV).unwrap();
            aac_store::db::lookup_id(&rev, aac_store::db::KIND_ACCOUNT, &format!("{:064x}", 2))
                .unwrap()
                .unwrap()
        };
        let a1 = {
            let rev = txn.open_table(aac_store::db::DICT_REV).unwrap();
            aac_store::db::lookup_id(&rev, aac_store::db::KIND_ACCOUNT, &id1)
                .unwrap()
                .unwrap()
        };
        // A `latest` value long enough to be decoded as a span, with a bad row version.
        let mut bad_latest = vec![0u8; 16];
        bad_latest.extend_from_slice(&[105u8; 16]);
        for def in [aac_store::db::SERIES, aac_store::db::LATEST] {
            let keys: Vec<Vec<u8>> = {
                let table = txn.open_table(def).unwrap();
                let prefix = a2.to_be_bytes();
                table
                    .range(prefix.as_slice()..)
                    .unwrap()
                    .map(|i| i.unwrap().0.value().to_vec())
                    .filter(|k| k.starts_with(&prefix))
                    .collect()
            };
            assert!(!keys.is_empty());
            let mut table = txn.open_table(def).unwrap();
            let value: &[u8] = if def.name() == "latest" { &bad_latest } else { bad };
            for key in keys {
                table.insert(key.as_slice(), value).unwrap();
            }
        }
        txn.open_table(aac_store::db::ACCOUNT)
            .unwrap()
            .insert(a2.to_be_bytes().as_slice(), bad)
            .unwrap();
        let first_state: Vec<u8> = {
            let table = txn.open_table(aac_store::db::ACCOUNT_STATE).unwrap();
            let prefix = a1.to_be_bytes();
            let key = table
                .range(prefix.as_slice()..)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .0
                .value()
                .to_vec();
            assert!(key.starts_with(&prefix));
            key
        };
        txn.open_table(aac_store::db::ACCOUNT_STATE)
            .unwrap()
            .insert(first_state.as_slice(), bad)
            .unwrap();
        txn.commit().unwrap();
    }
    let engine = open(&dir);
    for ((method, args), want) in queries.iter().zip(&expected) {
        let got = ops::call(&engine, method, &args.to_string());
        assert_eq!(got.as_ref().ok(), Some(want), "{method} {args}: {got:?}");
    }
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// A window filter reads only that window's series: another window's metadata and open spans
/// are unreadable here.
#[test]
fn a_window_filter_reads_only_that_windows_series() {
    let dir = temp_dir("review-window");
    let engine = open(&dir);
    let two = |t: i64, used: f64| {
        obs_with(t, used, |o| {
            let mut week = o["windows"][0].clone();
            week["identity"] = json!("[\"seven_day\",\"rate_limit\",null]");
            week["key"] = json!("seven_day");
            o["windows"].as_array_mut().unwrap().push(week);
        })
    };
    record(&engine, vec![two(T0, 10.0), two(T0 + 5 * MIN, 20.0)]);
    let id1 = format!("{:064x}", 1);
    let queries = [
        (
            "seriesPoints",
            json!({ "windowKey": "five_hour", "fromMs": T0, "toMs": T0 + HOUR, "resolution": "raw" }),
        ),
        (
            "seriesList",
            json!({ "windowKey": "five_hour", "fromMs": T0, "toMs": T0 + HOUR }),
        ),
        (
            "seriesPoints",
            json!({ "identities": [id1], "windowKey": "five_hour", "fromMs": T0, "toMs": T0 + HOUR, "resolution": "hour" }),
        ),
        (
            "seriesList",
            json!({ "provider": "claude", "windowKey": "five_hour", "fromMs": T0, "toMs": T0 + HOUR }),
        ),
    ];
    let live: Vec<Json> = queries.iter().map(|(m, a)| call(&engine, m, a.clone())).collect();
    // The answers are frozen in `fixtures/`: the corruption below must not move them, and a window filter
    // that stopped applying would come back with the other window's rows instead of these.
    let expected: Vec<Json> = serde_json::from_str(include_str!("fixtures/store-review-window.json"))
        .expect("the frozen window answers parse");
    assert_eq!(live, expected, "the window-filtered answers are the recorded ones");
    assert_eq!(expected[1].as_array().unwrap().len(), 1);
    engine.close().unwrap();
    drop(engine);
    {
        let database = redb::Database::create(dir.join("aac.redb")).unwrap();
        let txn = database.begin_write().unwrap();
        let (a1, week) = {
            let rev = txn.open_table(aac_store::db::DICT_REV).unwrap();
            (
                aac_store::db::lookup_id(&rev, aac_store::db::KIND_ACCOUNT, &id1)
                    .unwrap()
                    .unwrap(),
                aac_store::db::lookup_id(&rev, aac_store::db::KIND_WINDOW, "[\"seven_day\",\"rate_limit\",null]")
                    .unwrap()
                    .unwrap(),
            )
        };
        let key = aac_store::db::Key::new().u32(a1).u32(week);
        let mut bad_latest = vec![0u8; 16];
        bad_latest.extend_from_slice(&[105u8; 16]);
        txn.open_table(aac_store::db::SERIES)
            .unwrap()
            .insert(key.as_slice(), [105u8, 0, 0].as_slice())
            .unwrap();
        txn.open_table(aac_store::db::LATEST)
            .unwrap()
            .insert(key.as_slice(), bad_latest.as_slice())
            .unwrap();
        txn.commit().unwrap();
    }
    let engine = open(&dir);
    for ((method, args), want) in queries.iter().zip(&expected) {
        let got = ops::call(&engine, method, &args.to_string());
        assert_eq!(got.as_ref().ok(), Some(want), "{method} {args}: {got:?}");
    }
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// Opens the store named by `AAC_CHILD_DIR` and closes it: run in a child process that the kill
/// test stops part way.
#[test]
#[ignore]
fn child_opens_the_store() {
    if let Ok(dir) = std::env::var("AAC_CHILD_DIR") {
        let engine = open(Path::new(&dir));
        engine.close().unwrap();
    }
}

const MANY: usize = 20_000;

/// A version-1 store whose redb keeps `MANY` loss findings not yet in the ledger: what a kill
/// after the projection committed them, and before the open ledgered them, leaves behind.
fn many_unledgered(dir: &Path) {
    {
        let engine = open(dir);
        record(&engine, vec![obs(T0, 10.0)]);
        engine.close().unwrap();
    }
    let database = redb::Database::create(dir.join("aac.redb")).unwrap();
    let txn = database.begin_write().unwrap();
    {
        let mut table = txn.open_table(aac_store::db::FINDING).unwrap();
        for i in 0..MANY as u64 {
            let finding =
                json!({ "kind": "segment_missing", "detail": "skipped", "start_seq": 1000 + i, "end_seq": 1000 + i });
            let value = json!({ "finding": finding, "ledgered": false });
            let bytes = aac_store::msgpack::encode(&aac_store::msgpack::from_json(&value).unwrap()).unwrap();
            table
                .insert(
                    format!("segment_missing:{}:{}", 1000 + i, 1000 + i).as_str(),
                    bytes.as_slice(),
                )
                .unwrap();
        }
    }
    txn.commit().unwrap();
}

/// The ledger's `store.integrity_detected` events for those findings, by sequence.
fn ledgered_findings(dir: &Path) -> Vec<u64> {
    let (log, _) = aac_store::log::Log::open(&dir.join("log").join("ledger"), "ledger", "l").unwrap();
    let mut out = Vec::new();
    log.read_after(None, |e| {
        if e.event_type == "store.integrity_detected" {
            let payload = aac_store::msgpack::to_json(&e.payload);
            if payload["kind"] == "segment_missing" {
                out.push(payload["start_seq"].as_u64().unwrap());
            }
        }
        Ok(())
    })
    .unwrap();
    out
}

fn missing(engine: &Engine) -> usize {
    kinds(engine).iter().filter(|k| *k == "segment_missing").count()
}

/// More findings than one batch holds: the store opens, ledgers each once, and a reopen adds
/// nothing to the ledger.
#[test]
fn a_store_with_twenty_thousand_unledgered_findings_opens() {
    let dir = temp_dir("review-many");
    many_unledgered(&dir);
    let engine = open(&dir);
    assert_eq!(missing(&engine), MANY);
    assert_eq!(engine.status().unwrap()["state"], "degraded");
    engine.close().unwrap();
    drop(engine);
    assert_eq!(ledgered_findings(&dir).len(), MANY);
    let engine = open(&dir);
    assert_eq!(missing(&engine), MANY);
    engine.close().unwrap();
    drop(engine);
    assert_eq!(ledgered_findings(&dir).len(), MANY, "a reopen ledgers nothing again");
    // A rebuild from the logs restores them all from the ledger.
    fs::remove_file(dir.join("aac.redb")).unwrap();
    let engine = open(&dir);
    assert_eq!(missing(&engine), MANY);
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// A kill while the open ledgers its findings leaves nothing half written: the next open
/// discloses every finding, each ledgered exactly once. The kill points are the ledger's own
/// growth (SP-8): each round waits until the active segment is one projector group larger than it
/// was, instead of five wall-clock naps whose hit-or-miss depends on the machine.
#[test]
fn a_kill_while_ledgering_many_findings_recovers() {
    let dir = temp_dir("review-many-kill");
    many_unledgered(&dir);
    let ledger = dir.join("log").join("ledger");
    let exe = std::env::current_exe().unwrap();
    let mut stopped = 0;
    for round in 0..5 {
        let start = ledger_segment_bytes(&ledger);
        // One group is PROJECTOR_BATCH - 1 findings, about 108 KiB of ledger events; 50 KiB is
        // crossed by the group's commit, so the kill lands after that commit and before the next.
        let target = start + 50_000;
        let mut child = std::process::Command::new(&exe)
            .args([
                "--ignored",
                "--exact",
                "child_opens_the_store",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("AAC_CHILD_DIR", &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
        loop {
            if ledger_segment_bytes(&ledger) >= target {
                break;
            }
            if let Some(status) = child.try_wait().unwrap() {
                panic!("the fixture exited ({status:?}) before its round-{round} kill point");
            }
            assert!(
                std::time::Instant::now() < deadline,
                "round {round}: the active ledger segment never reached {target} bytes"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        child.kill().unwrap();
        stopped += 1;
        child.wait().unwrap();
        let mut seen = ledgered_findings(&dir);
        let all = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(
            seen.len(),
            all,
            "after the round-{round} kill at {target} ledger bytes: no finding is ledgered twice"
        );
    }
    assert_eq!(stopped, 5, "every kill landed while the open was ledgering");
    let engine = open(&dir);
    assert_eq!(missing(&engine), MANY, "every finding is disclosed");
    engine.close().unwrap();
    drop(engine);
    let mut seen = ledgered_findings(&dir);
    assert_eq!(seen.len(), MANY);
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), MANY, "each exactly once");
    fs::remove_dir_all(&dir).unwrap();
}

/// The active ledger segment's size: the largest file under the ledger's folder. The manifest and
/// lock files grow by a byte or two per open and would otherwise trip a byte mark before any
/// finding is ledgered (the 64 KiB measurement in the row hit +2 bytes, not a group).
fn ledger_segment_bytes(path: &Path) -> u64 {
    fn largest(path: &Path) -> u64 {
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        entries
            .flatten()
            .map(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    largest(&path)
                } else {
                    entry.metadata().map(|meta| meta.len()).unwrap_or(0)
                }
            })
            .max()
            .unwrap_or(0)
    }
    largest(path)
}

/// A store written by one of the branch's unreleased test builds (logs or a redb file, but no
/// release marker), or one marked with another release, is refused with the owner's message and
/// left exactly as it was; nothing is deleted. A new folder starts a version-1 store.
#[test]
fn a_store_from_an_unreleased_test_build_is_refused_untouched() {
    let base = temp_dir("review-unreleased");
    // A version-1 store, then the same files as a test build left them: no marker.
    let dev = base.join("dev");
    {
        let engine = open(&dev);
        record(&engine, vec![obs(T0, 10.0)]);
        engine.close().unwrap();
    }
    assert_eq!(fs::read_to_string(dev.join("release")).unwrap(), "1");
    fs::remove_file(dev.join("release")).unwrap();
    let only_log = base.join("only-log");
    common::copy_dir(&dev.join("log"), &only_log.join("log"));
    let other = base.join("other");
    common::copy_dir(&dev, &other);
    fs::write(other.join("release"), "0").unwrap();
    for store in [&dev, &only_log, &other] {
        let before = walk(store);
        let refused = ops::open_engine(store.to_str().unwrap(), None, None);
        let error = refused.err().expect("a test-build store is refused");
        assert_eq!(error.code, "unreleased_store");
        assert_eq!(
            error.message,
            "This store was written by an unreleased test build; move it aside and AAC will start a new one."
        );
        assert_eq!(walk(store), before, "{}: left untouched", store.display());
    }
    // A newer release is reported as newer, not unreleased.
    let newer = base.join("newer");
    common::copy_dir(&dev, &newer);
    fs::write(newer.join("release"), "2").unwrap();
    let error = ops::open_engine(newer.to_str().unwrap(), None, None).err().unwrap();
    assert_eq!(error.code, "newer_store");
    // Moved aside, a new store starts in its place.
    let fresh = base.join("fresh");
    let engine = open(&fresh);
    assert_eq!(fs::read_to_string(fresh.join("release")).unwrap(), "1");
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&base).unwrap();
}

/// A pending restore intent never acts on a store the build refuses: admission runs before the
/// restore, so a dev-build store (data files, a restore intent, no release marker) is refused
/// with every byte left as it was.
#[test]
fn a_pending_restore_never_touches_a_refused_store() {
    let base = temp_dir("review-refused-restore");
    let dev = base.join("dev");
    fs::create_dir_all(dev.join("log/readings")).unwrap();
    fs::write(dev.join("log/readings/000001"), b"reading bytes").unwrap();
    fs::write(dev.join("aac.redb"), b"redb bytes").unwrap();
    let staging = dev.join("tmp/restore-0123456789abcdef");
    fs::create_dir_all(staging.join("log")).unwrap();
    fs::write(staging.join("log/staged"), b"staged bytes").unwrap();
    let quarantine = dev.join("quarantine/20261122T000000Z-pre-restore-01");
    fs::create_dir_all(&quarantine).unwrap();
    fs::write(
        dev.join("restore.intent.json"),
        format!(
            "{{\"staging\":\"{}\",\"quarantine\":\"{}\",\"backup\":\"test\"}}",
            staging.display(),
            quarantine.display()
        ),
    )
    .unwrap();
    let before = walk(&dev);
    let error = ops::open_engine(dev.to_str().unwrap(), None, None)
        .err()
        .expect("a test-build store is refused");
    assert_eq!(error.code, "unreleased_store");
    assert_eq!(walk(&dev), before, "a refused store is left exactly as it was");
    fs::remove_dir_all(&base).unwrap();
}

/// A markerless interrupted restore into an empty destination (restore intent + staged reading
/// under `tmp/restore-*`, no top-level `log/` or `aac.redb`, no `release` marker) is refused
/// before any promotion or release-marker write and keeps all staged data. The same crash layout
/// with `release = "1"` still finishes recovery, and a truly empty folder is still admitted as new.
#[test]
fn a_markerless_interrupted_restore_into_empty_dir_is_refused_untouched() {
    let base = temp_dir("review-markerless-restore-empty");
    let seed = base.join("seed");
    let backups = base.join("backups");
    let backup_id = {
        let engine = open(&seed);
        record(&engine, vec![obs(T0, 10.0)]);
        assert_eq!(raw_starts(&engine), vec![T0]);
        let made = call(
            &engine,
            "backup",
            json!({ "roots": [backups.to_str().unwrap()], "withRedb": true }),
        );
        let id = made["id"].as_str().unwrap().to_string();
        engine.close().unwrap();
        id
    };
    let backup_set = backups.join("sets").join(&backup_id);

    // Fresh-destination pre-release crash layout: intent + staged reading, no top-level data,
    // no release marker.
    let crash = base.join("crash");
    let staging = crash.join("tmp/restore-0123456789abcdef");
    let quarantine = crash.join("quarantine/20261122T000000Z-pre-restore-01");
    common::copy_dir(&seed.join("log"), &staging.join("log"));
    fs::copy(seed.join("aac.redb"), staging.join("aac.redb")).unwrap();
    fs::write(
        crash.join("restore.intent.json"),
        json!({
            "staging": staging.display().to_string(),
            "quarantine": quarantine.display().to_string(),
            "backup": backup_id,
        })
        .to_string(),
    )
    .unwrap();
    assert!(!crash.join("release").exists());
    assert!(!crash.join("log").exists());
    assert!(!crash.join("aac.redb").exists());

    let before = walk(&crash);
    let error = ops::open_engine(crash.to_str().unwrap(), None, None)
        .err()
        .expect("a markerless interrupted restore must be refused, not admitted as new");
    assert_eq!(error.code, "unreleased_store");
    assert!(
        !crash.join("release").exists(),
        "release marker must not be written on refusal"
    );
    assert!(crash.join("restore.intent.json").exists(), "intent must be kept");
    assert!(staging.join("log").exists(), "staged reading data must be kept");
    assert_eq!(
        walk(&crash),
        before,
        "a refused markerless restore is left byte-for-byte untouched"
    );

    let restore_err =
        restore(&crash, &backup_set).expect_err("restore into a markerless interrupted restore must be refused");
    assert!(restore_err.starts_with("unreleased_store: "), "{restore_err}");
    assert!(
        !crash.join("release").exists(),
        "restore refusal must not write release marker"
    );
    assert_eq!(walk(&crash), before, "restore refusal leaves staged data untouched");

    // Control 1: the exact same fresh-destination crash layout WITH `release = "1"` still finishes
    // recovery and exposes the staged reading.
    let marked = base.join("marked");
    let marked_staging = marked.join("tmp/restore-0123456789abcdef");
    let marked_quarantine = marked.join("quarantine/20261122T000000Z-pre-restore-01");
    common::copy_dir(&seed.join("log"), &marked_staging.join("log"));
    fs::copy(seed.join("aac.redb"), marked_staging.join("aac.redb")).unwrap();
    fs::write(marked.join("release"), "1").unwrap();
    fs::write(
        marked.join("restore.intent.json"),
        json!({
            "staging": marked_staging.display().to_string(),
            "quarantine": marked_quarantine.display().to_string(),
            "backup": backup_id,
        })
        .to_string(),
    )
    .unwrap();
    let engine = ops::open_engine(marked.to_str().unwrap(), None, None).expect("marked store finishes pending restore");
    assert_eq!(raw_starts(&engine), vec![T0], "staged reading is recovered");
    assert_eq!(fs::read_to_string(marked.join("release")).unwrap(), "1");
    assert!(!marked.join("restore.intent.json").exists());
    assert!(!marked_staging.exists());
    engine.close().unwrap();
    drop(engine);

    // Control 2: a truly empty folder is still admitted as new (both open and restore).
    let empty_open = base.join("empty-open");
    fs::create_dir_all(&empty_open).unwrap();
    let engine =
        ops::open_engine(empty_open.to_str().unwrap(), None, None).expect("a truly empty folder is admitted as new");
    assert_eq!(fs::read_to_string(empty_open.join("release")).unwrap(), "1");
    assert!(raw_starts(&engine).is_empty());
    engine.close().unwrap();
    drop(engine);

    let empty_restore = base.join("empty-restore");
    fs::create_dir_all(&empty_restore).unwrap();
    restore(&empty_restore, &backup_set).expect("a truly empty folder accepts a release-1 restore");
    assert_eq!(fs::read_to_string(empty_restore.join("release")).unwrap(), "1");
    let engine = open(&empty_restore);
    assert_eq!(raw_starts(&engine), vec![T0]);
    engine.close().unwrap();
    drop(engine);

    fs::remove_dir_all(&base).unwrap();
}

/// Staged `tmp/restore-*` data without a release marker (for example a pre-release restore killed
/// before writing `restore.intent.json`) is also refused untouched and never deleted.
#[test]
fn a_markerless_staged_restore_without_intent_is_refused_untouched() {
    let base = temp_dir("review-markerless-staged-only");
    let seed = base.join("seed");
    let backups = base.join("backups");
    let backup_id = {
        let engine = open(&seed);
        record(&engine, vec![obs(T0, 10.0)]);
        let made = call(
            &engine,
            "backup",
            json!({ "roots": [backups.to_str().unwrap()], "withRedb": false }),
        );
        let id = made["id"].as_str().unwrap().to_string();
        engine.close().unwrap();
        id
    };
    let backup_set = backups.join("sets").join(&backup_id);

    let staged_only = base.join("staged-only");
    let staging = staged_only.join("tmp/restore-fedcba9876543210");
    common::copy_dir(&seed.join("log"), &staging.join("log"));
    let before = walk(&staged_only);

    let error = ops::open_engine(staged_only.to_str().unwrap(), None, None)
        .err()
        .expect("markerless staged restore data must be refused");
    assert_eq!(error.code, "unreleased_store");
    assert!(!staged_only.join("release").exists());
    assert!(staging.join("log").exists(), "staged data must not be deleted");
    assert_eq!(walk(&staged_only), before);

    let restore_err =
        restore(&staged_only, &backup_set).expect_err("restore into markerless staged data must be refused");
    assert!(restore_err.starts_with("unreleased_store: "), "{restore_err}");
    assert!(!staged_only.join("release").exists());
    assert_eq!(walk(&staged_only), before);

    fs::remove_dir_all(&base).unwrap();
}

/// A release marker above `u32::MAX` is a newer store, not an unreleased one: the marker is
/// read as a number first, so any numeric value above this build's release is `newer_store`.
#[test]
fn a_release_marker_above_u32_is_newer_not_unreleased() {
    let base = temp_dir("review-release-marker");
    for (i, (text, code)) in [
        ("4294967297", "newer_store"),
        ("18446744073709551615", "newer_store"),
        // Digits too long for u64 are still a number, and a number above this build's release is
        // a newer store, not an unreleased one.
        ("18446744073709551616", "newer_store"),
        ("99999999999999999999999", "newer_store"),
        ("2", "newer_store"),
        ("0", "unreleased_store"),
        ("", "unreleased_store"),
        ("abc", "unreleased_store"),
        ("-2", "unreleased_store"),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = base.join(format!("m{i}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("release"), text).unwrap();
        let error = ops::open_engine(dir.to_str().unwrap(), None, None)
            .err()
            .unwrap_or_else(|| panic!("{text:?}: expected a refusal"));
        assert_eq!(error.code, code, "{text:?}");
    }
    fs::remove_dir_all(&base).unwrap();
}

/// A staging folder the build cannot list refuses admission, names the folder, and leaves the store untouched:
/// a pre-created `tmp` without read permission made the first admission fail closed with a bare I/O error that
/// named neither the store nor the folder (AAC-FOLLOWUPS cl-store-guards-L5).
#[cfg(unix)]
#[test]
fn an_unreadable_staging_folder_is_named_and_refused_untouched() {
    use std::os::unix::fs::PermissionsExt;
    let base = temp_dir("review-unreadable-tmp");
    let store = base.join("store");
    let tmp = store.join("tmp");
    fs::create_dir_all(&tmp).unwrap();
    let before = walk(&store);
    let original = fs::metadata(&tmp).unwrap().permissions();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o000)).unwrap();
    let refused = ops::open_engine(store.to_str().unwrap(), None, None);
    let error = refused
        .err()
        .expect("a store whose staging folder cannot be read is refused");
    fs::set_permissions(&tmp, original).unwrap();
    assert_eq!(error.code, "unsafe_path", "{}", error.message);
    assert!(error.message.contains("tmp"), "the folder is named: {}", error.message);
    assert!(!store.join("release").exists(), "no release marker is written");
    assert_eq!(walk(&store), before, "the store is left as it was");
    fs::remove_dir_all(&base).unwrap();
}

/// A backup that does not say it holds a version-1 store is refused before anything changes.
#[test]
fn a_backup_from_an_unreleased_test_build_is_refused() {
    let base = temp_dir("review-unreleased-backup");
    let store = base.join("store");
    let backups = base.join("backups");
    {
        let engine = open(&store);
        record(&engine, vec![obs(T0, 10.0)]);
        call(&engine, "maintain", json!({ "nowMs": now_ms() + 2 * DAY as u64 }));
        let made = call(
            &engine,
            "backup",
            json!({ "roots": [backups.to_str().unwrap()], "withRedb": true }),
        );
        assert!(made["id"].is_string());
        engine.close().unwrap();
    }
    let set = fs::read_dir(backups.join("sets"))
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    let mut manifest: Json = serde_json::from_str(&fs::read_to_string(set.join("backup.json")).unwrap()).unwrap();
    assert_eq!(manifest["storeRelease"], 1);
    manifest.as_object_mut().unwrap().remove("storeRelease");
    fs::write(set.join("backup.json"), manifest.to_string()).unwrap();
    let before = walk(&store);
    let error = restore(&store, &set).expect_err("a backup without its release is refused");
    assert!(error.starts_with("unreleased_store: "), "{error}");
    assert_eq!(walk(&store), before);
    fs::remove_dir_all(&base).unwrap();
}

/// The non-zero bytes of the file a SIGKILL left while redb was creating `aac.redb` (recheck of
/// 1225bf52, `evidence/killed-create-aac.redb`; the rebuild kill left the same file). It is
/// 1,056,768 bytes long and zero everywhere else: redb writes its magic number last.
const KILLED_CREATE: &[(usize, u8)] = &[
    (9, 0x04),
    (13, 0x10),
    (22, 0x10),
    (28, 0x01),
    (29, 0x01),
    (64, 0x03),
    (176, 0x1a),
    (177, 0x6a),
    (178, 0xb5),
    (179, 0xef),
    (180, 0x61),
    (181, 0xd1),
    (182, 0x80),
    (183, 0x8d),
    (184, 0x07),
    (185, 0x2c),
    (186, 0x03),
    (187, 0x93),
    (188, 0x86),
    (189, 0xfb),
    (190, 0xbc),
    (191, 0x3f),
    (192, 0x03),
    (304, 0x1a),
    (305, 0x6a),
    (306, 0xb5),
    (307, 0xef),
    (308, 0x61),
    (309, 0xd1),
    (310, 0x80),
    (311, 0x8d),
    (312, 0x07),
    (313, 0x2c),
    (314, 0x03),
    (315, 0x93),
    (316, 0x86),
    (317, 0xfb),
    (318, 0xbc),
    (319, 0x3f),
];

fn killed_create_redb() -> Vec<u8> {
    let mut bytes = vec![0u8; 1_056_768];
    for &(at, byte) in KILLED_CREATE {
        bytes[at] = byte;
    }
    bytes
}

/// A redb file that was never finished (a kill mid-creation, or an empty file) is a derived
/// file: it is moved to `quarantine/`, a new one is made, and both logs are replayed, for a new
/// store and for a rebuild alike. It must never leave the store refusing to open.
#[test]
fn an_unfinished_redb_is_quarantined_and_rebuilt() {
    let base = temp_dir("review-killed-create");
    let full = base.join("full");
    let (starts, before) = {
        let engine = open(&full);
        record(&engine, (0..5).map(|i| obs(T0 + i * HOUR, 10.0 + i as f64)).collect());
        let starts = raw_starts(&engine);
        let before = call(
            &engine,
            "seriesPoints",
            json!({ "fromMs": T0 - DAY, "toMs": T0 + DAY, "resolution": "day" }),
        );
        engine.close().unwrap();
        (starts, before)
    };
    assert_eq!(starts.len(), 5);
    // A new store: the release marker is written before redb, so only the marker and the file.
    let fresh = base.join("fresh");
    fs::create_dir_all(&fresh).unwrap();
    fs::write(fresh.join("release"), "1").unwrap();
    for (name, bytes) in [("killed", killed_create_redb()), ("empty", Vec::new())] {
        for (store, expect) in [(&full, starts.len()), (&fresh, 0)] {
            fs::write(store.join("aac.redb"), &bytes).unwrap();
            let quarantined = fs::read_dir(store.join("quarantine")).map(|d| d.count()).unwrap_or(0);
            let engine = ops::open_engine(store.to_str().unwrap(), None, None)
                .unwrap_or_else(|e| panic!("{name} {}: {}: {}", store.display(), e.code, e.message));
            assert!(
                kinds(&engine).iter().any(|k| k == "redb_quarantined"),
                "{name}: {:?}",
                kinds(&engine)
            );
            assert_eq!(raw_starts(&engine).len(), expect, "{name}: every reading replayed");
            if expect > 0 {
                assert_eq!(
                    call(
                        &engine,
                        "seriesPoints",
                        json!({ "fromMs": T0 - DAY, "toMs": T0 + DAY, "resolution": "day" })
                    ),
                    before,
                    "{name}: rollups rebuilt"
                );
            }
            engine.close().unwrap();
            drop(engine);
            assert_eq!(
                fs::read_dir(store.join("quarantine")).unwrap().count(),
                quarantined + 1,
                "{name}: the unfinished file is kept in quarantine, not deleted"
            );
            // And it stays open: the next open is clean.
            let engine = open(store);
            assert!(
                !kinds(&engine).iter().any(|k| k == "redb_quarantined"),
                "{name}: {:?}",
                kinds(&engine)
            );
            assert_eq!(raw_starts(&engine).len(), expect);
            engine.close().unwrap();
        }
    }
    fs::remove_dir_all(&base).unwrap();
}

/// A new redb is made under `tmp/` and renamed into place after its first commit, so a kill
/// mid-creation leaves only a temporary file; the next open removes it.
#[test]
fn a_new_redb_is_made_aside_and_leftovers_are_removed() {
    let dir = temp_dir("review-redb-aside");
    fs::create_dir_all(dir.join("tmp")).unwrap();
    fs::write(dir.join("release"), "1").unwrap();
    let leftover = dir.join("tmp").join("aac.redb.0123456789abcdef");
    fs::write(&leftover, killed_create_redb()).unwrap();
    let engine = open(&dir);
    assert!(!leftover.exists(), "the leftover from a killed create is removed");
    assert!(dir.join("aac.redb").exists());
    assert_eq!(
        fs::read_dir(dir.join("tmp")).unwrap().count(),
        0,
        "nothing left under tmp/"
    );
    assert!(!kinds(&engine).iter().any(|k| k == "redb_quarantined"));
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(&dir).unwrap();
}

/// Meta values from TypeScript are persisted strings too: a credential is refused, ordinary
/// values (such as the backfill markers) are stored.
#[test]
fn set_meta_refuses_credentials() {
    let dir = temp_dir("review-meta-secret");
    let engine = open(&dir);
    for value in [
        "Bearer sk-ant-api03-SYNTHETIC_SECRET_1234567890",
        "{\"file\":\"ghp_SYNTHETICSECRETabcdefghijklmnopqrstuvwxyz\",\"records\":1}",
        "api_key=SYNTHETIC_SECRET",
        "line\nbreak",
        "",
    ] {
        let refused = ops::call(
            &engine,
            "setMeta",
            &json!({ "key": "ts:probe", "value": value }).to_string(),
        );
        assert_eq!(refused.err().map(|e| e.code), Some("invalid"), "{value:?}");
    }
    // A key is a persisted string too: credential-shaped or oversized keys are refused and
    // nothing is written.
    for key in [
        "ts:sk-ant-api03-SYNTHETIC_SECRET_1234567890",
        &format!("ts:{}", "k".repeat(200)),
    ] {
        let refused = ops::call(&engine, "setMeta", &json!({ "key": key, "value": "ok" }).to_string());
        assert_eq!(refused.err().map(|e| e.code), Some("invalid"), "{key:?}");
    }
    assert_eq!(
        call(
            &engine,
            "getMeta",
            json!({ "key": "ts:sk-ant-api03-SYNTHETIC_SECRET_1234567890" })
        ),
        Json::Null
    );
    assert_eq!(call(&engine, "getMeta", json!({ "key": "ts:probe" })), Json::Null);
    let marker = "{\"file\":\"usage-history.jsonl\",\"records\":120,\"at\":1793000000000}";
    call(&engine, "setMeta", json!({ "key": "ts:backfill:abc", "value": marker }));
    call(
        &engine,
        "setMeta",
        json!({ "key": "ts:last_redb_backup_ms", "value": "1793000000000" }),
    );
    assert_eq!(
        call(&engine, "getMeta", json!({ "key": "ts:backfill:abc" })),
        json!(marker)
    );
    engine.close().unwrap();
    drop(engine);
    for (path, bytes) in walk(&dir) {
        assert!(
            !bytes.windows(b"SYNTHETIC".len()).any(|w| w == b"SYNTHETIC"),
            "{path} holds a synthetic credential"
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn final_review_burn_stays_unknown_after_retention_prunes_the_baseline() {
    // Astra max 28e75e2d R1: maintenance pruned the reading before the span's start while the
    // hourly rollup kept the delta that crossed it, turning an unknown burn into a measured one.
    let dir = temp_dir("final-burn-retention");
    let engine = ops::open_engine(dir.to_str().unwrap(), None, Some(7)).unwrap();
    let base = {
        let b = now_ms() as i64 - 8 * DAY;
        b - b % HOUR
    };
    let end = base + 7 * DAY + 55 * MIN;
    let now = base + 7 * DAY + 59 * MIN;
    // One reset time for every reading, after the last one, so no reading looks like a reset.
    let at = |n: u32, t: i64, used: f64| {
        obs_with(t, used, |o| {
            o["account"]["identity"] = json!(format!("{:064x}", n));
            o["account"]["account_id"] = json!(format!("claude:a{n}"));
            o["windows"][0]["reset_at_ms"] = json!(end + 4 * HOUR);
        })
    };
    // 1: the witness. 10% just before the start, 55% after a gap, then unchanged.
    let mut readings = vec![at(1, base + 55 * MIN, 10.0)];
    let mut t = base + 100 * MIN;
    while t <= end {
        readings.push(at(1, t, 55.0));
        t += 5 * MIN;
    }
    // 2: a series that began inside the span: measured, nothing earlier to lose.
    readings.push(at(2, base + 2 * HOUR, 10.0));
    let mut t = base + 2 * HOUR + 5 * MIN;
    while t <= end {
        readings.push(at(2, t, 20.0));
        t += 5 * MIN;
    }
    // 3: an old series, unchanged across the start: watched, no change, survives pruning (never unknown).
    let mut t = base + 30 * MIN;
    while t <= end {
        readings.push(at(3, t, 55.0));
        t += 5 * MIN;
    }
    readings.sort_by_key(|o| o["sampled_at_ms"].as_i64().unwrap());
    record(&engine, readings);
    let burn = |engine: &Engine| {
        let args = json!({
            "series": (1..=3).map(|n| json!({"identity": format!("{:064x}", n), "window": "[\"five_hour\",\"rate_limit\",null]"})).collect::<Vec<_>>(),
            "spansMs": [7 * DAY], "nowMs": now
        });
        call(engine, "burnLong", args)
    };
    let check = |b: &Json, when: &str| {
        assert!(b[0]["spans"][0]["consumed"].is_null(), "witness {when}: {b}");
        assert!(b[0]["spans"][0]["rate"].is_null(), "witness {when}: {b}");
        assert_eq!(b[0]["spans"][0]["state"], "unknown", "witness {when}: {b}");
        assert_eq!(b[1]["spans"][0]["consumed"], 10.0, "began inside the span, {when}: {b}");
        assert!(
            b[2]["spans"][0]["consumed"].is_null(),
            "unchanged old series, {when}: {b}"
        );
        assert_eq!(
            b[2]["spans"][0]["state"], "watched",
            "unchanged old series, {when}: {b}"
        );
    };
    check(&burn(&engine), "before maintenance");
    for _ in 0..3 {
        call(&engine, "maintain", json!({ "nowMs": now as u64 }));
    }
    let early = call(
        &engine,
        "seriesPoints",
        json!({ "fromMs": base, "toMs": base + 59 * MIN, "resolution": "raw", "identities": [format!("{:064x}", 1)] }),
    );
    let early_points: usize = early["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["points"].as_array().unwrap().len())
        .sum();
    assert_eq!(
        early_points, 0,
        "retention removed the reading before the start: {early}"
    );
    check(&burn(&engine), "after maintenance");
}

#[test]
fn final_review_burn_excludes_consumption_before_partial_hour() {
    let dir = temp_dir("final-burn-boundary");
    let engine = open(&dir);
    let mut readings: Vec<Json> = (0..=115)
        .step_by(5)
        .map(|m| obs(T0 + m * MIN, m.min(55) as f64))
        .collect();
    readings.push(obs(T0 + 119 * MIN, 55.0));
    record(&engine, readings);
    let burn = call(
        &engine,
        "burnLong",
        json!({
            "series": [{"identity": format!("{:064x}", 1), "window": "[\"five_hour\",\"rate_limit\",null]"}],
            "spansMs": [HOUR], "nowMs": T0 + 119 * MIN
        }),
    );
    let span = &burn[0]["spans"][0];
    assert_eq!(span["state"], "watched", "{burn}");
    assert!(span["consumed"].is_null(), "never a zero: {burn}");
    assert_eq!(span["coverage"], 0.93, "{burn}");
    record(
        &engine,
        [55, 60, 65]
            .into_iter()
            .map(|m| {
                obs_with(T0 + m * MIN, m as f64, |o| {
                    o["account"]["identity"] = json!(format!("{:064x}", 2));
                    o["account"]["account_id"] = json!("claude:a2");
                })
            })
            .collect(),
    );
    let boundary = call(
        &engine,
        "burnLong",
        json!({
            "series": [{"identity": format!("{:064x}", 2), "window": "[\"five_hour\",\"rate_limit\",null]"}],
            "spansMs": [HOUR], "nowMs": T0 + 119 * MIN
        }),
    );
    assert_eq!(boundary[0]["spans"][0]["coverage"], 0.1, "{boundary}");
    assert!(
        boundary[0]["spans"][0]["consumed"].is_null(),
        "a change crossing the lower bound is unknown: {boundary}"
    );

    let interior = call(
        &engine,
        "burnLong",
        json!({
            "series": [{"identity": format!("{:064x}", 2), "window": "[\"five_hour\",\"rate_limit\",null]"}],
            "spansMs": [2 * HOUR], "nowMs": T0 + 179 * MIN
        }),
    );
    assert!(
        interior[0]["spans"][0]["consumed"].is_null(),
        "a crossing change cannot enter the interior bucket: {interior}"
    );
    record(
        &engine,
        [55, 100]
            .into_iter()
            .map(|m| {
                obs_with(T0 + m * MIN, m as f64, |o| {
                    o["account"]["identity"] = json!(format!("{:064x}", 3));
                    o["account"]["account_id"] = json!("claude:a3");
                })
            })
            .collect(),
    );
    let gap = call(
        &engine,
        "burnLong",
        json!({
            "series": [{"identity": format!("{:064x}", 3), "window": "[\"five_hour\",\"rate_limit\",null]"}],
            "spansMs": [2 * HOUR], "nowMs": T0 + 179 * MIN
        }),
    );
    assert!(
        gap[0]["spans"][0]["consumed"].is_null(),
        "no measured baseline across a gap: {gap}"
    );
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(dir).unwrap();
}

fn final_review_corrupt_backup(compressed: bool) {
    let base = temp_dir("final-backup-corrupt");
    let dir = base.join("store");
    let primary = base.join("primary");
    let mirror = base.join("mirror");
    let engine = open(&dir);
    record(
        &engine,
        vec![obs(T0, 10.0), obs(T0 + 5 * MIN, 20.0), obs(T0 + 10 * MIN, 30.0)],
    );
    engine.close().unwrap();
    drop(engine);
    let engine = open(&dir);
    if compressed {
        engine.seal_and_compress(now_ms() + 2 * DAY as u64).unwrap();
    }
    let backup = call(
        &engine,
        "backup",
        json!({"roots": [primary, mirror], "withRedb": false}),
    );
    assert_eq!(backup["mirrors"][0]["ok"], true);
    let suffix = if compressed { ".seglog.zst" } else { ".seglog" };
    let segment = find(&dir.join("log/readings"), suffix).remove(0);
    let name = segment.file_name().unwrap();
    let pooled = primary.join("pool/readings").join(name);
    let mirrored = mirror.join("pool/readings").join(name);
    let good = fs::read(&pooled).unwrap();
    let mut bad = fs::read(&segment).unwrap();
    let at = bad.len() / 2;
    bad[at] ^= 1;
    fs::write(&segment, bad).unwrap();
    let result = ops::call(
        &engine,
        "backup",
        &json!({"roots": [primary, mirror], "withRedb": false}).to_string(),
    );
    assert_eq!(result.err().map(|e| e.code), Some("backup_unverified"));
    assert_eq!(fs::read(pooled).unwrap(), good);
    assert_eq!(fs::read(mirrored).unwrap(), good);
    engine.close().unwrap();
    drop(engine);
    for (i, root) in [primary, mirror].iter().enumerate() {
        let restored = base.join(format!("restore-{i}"));
        restore(&restored, &root.join("sets").join(backup["id"].as_str().unwrap())).unwrap();
        let engine = open(&restored);
        assert_eq!(raw_starts(&engine).len(), 3);
        engine.close().unwrap();
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn final_review_damage_before_seal_is_disclosed_after_restore() {
    // Sol max 28e75e2d M1: a byte flipped in the active log before the daily seal was hashed into
    // the seal, so the backup verified it and a log-only restore lost a reading while ready.
    let base = temp_dir("final-seal-damaged");
    let dir = base.join("store");
    let primary = base.join("primary");
    let engine = open(&dir);
    record(
        &engine,
        (0..5).map(|i| obs(T0 + i * MIN, 10.0 + 2.0 * i as f64)).collect(),
    );
    let active = find(&dir.join("log/readings"), ".active").remove(0);
    let mut bytes = fs::read(&active).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    fs::write(&active, bytes).unwrap();
    engine.seal_and_compress(now_ms() + 2 * DAY as u64).unwrap();
    assert!(
        find(&dir.join("log/readings"), ".active").is_empty(),
        "the damaged active log sealed"
    );
    let backup = call(&engine, "backup", json!({"roots": [primary], "withRedb": false}));
    engine.close().unwrap();
    drop(engine);
    let restored = base.join("restore");
    restore(&restored, &primary.join("sets").join(backup["id"].as_str().unwrap())).unwrap();
    let engine = open(&restored);
    let status = call(&engine, "status", json!({}));
    assert_eq!(status["state"], "degraded", "a lost reading is disclosed: {status}");
    assert!(raw_starts(&engine).len() < 5, "the damaged frame is gone");
    engine.close().unwrap();
    fs::remove_dir_all(base).unwrap();
}

fn final_review_truncated_before_seal(keep_frames: usize) {
    // Astra max 7609cd4d R2: the active log shortened at a frame boundary before its seal walks
    // cleanly, so a log-only restore lost the tail while ready.
    let base = temp_dir("final-seal-truncated");
    let dir = base.join("store");
    let primary = base.join("primary");
    let engine = open(&dir);
    record(
        &engine,
        (0..5).map(|i| obs(T0 + i * MIN, 10.0 + 2.0 * i as f64)).collect(),
    );
    let active = find(&dir.join("log/readings"), ".active").remove(0);
    let bytes = fs::read(&active).unwrap();
    let scanned = aac_store::log::scan(&bytes);
    assert_eq!(scanned.frames.len(), 5);
    let cut = scanned.frames.get(keep_frames).map_or(bytes.len(), |f| f.offset);
    fs::write(&active, &bytes[..cut]).unwrap();
    engine.seal_and_compress(now_ms() + 2 * DAY as u64).unwrap();
    assert!(
        find(&dir.join("log/readings"), ".active").is_empty(),
        "the shortened active log sealed"
    );
    let check = call(&engine, "maintain", json!({ "verify": true }));
    assert!(
        check.to_string().contains("damaged or incomplete"),
        "the live check discloses the short segment: {check}"
    );
    let backup = call(&engine, "backup", json!({"roots": [primary], "withRedb": false}));
    engine.close().unwrap();
    drop(engine);
    let restored = base.join("restore");
    restore(&restored, &primary.join("sets").join(backup["id"].as_str().unwrap())).unwrap();
    let engine = open(&restored);
    let status = call(&engine, "status", json!({}));
    assert_eq!(status["state"], "degraded", "the lost tail is disclosed: {status}");
    assert_eq!(raw_starts(&engine).len(), keep_frames);
    engine.close().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn final_review_truncated_to_three_frames_before_seal_is_disclosed() {
    final_review_truncated_before_seal(3);
}
#[test]
fn final_review_truncated_to_nothing_before_seal_is_disclosed() {
    final_review_truncated_before_seal(0);
}

#[test]
fn final_review_interior_frame_removed_before_seal_is_disclosed() {
    // Sol max 8069c9fb M3: one whole interior frame removed from the live log before the daily
    // seal keeps both endpoints. A sequence gap with the acknowledged length stays valid.
    let base = temp_dir("final-seal-interior");
    let dir = base.join("store");
    let primary = base.join("primary");
    let engine = open(&dir);
    record(
        &engine,
        (0..5).map(|i| obs(T0 + i * MIN, 10.0 + 2.0 * i as f64)).collect(),
    );
    let active = find(&dir.join("log/readings"), ".active").remove(0);
    let bytes = fs::read(&active).unwrap();
    let scanned = aac_store::log::scan(&bytes);
    assert_eq!(scanned.frames.len(), 5);
    assert!(scanned.stop.is_none());
    let dropped = &scanned.frames[2];
    let mut shortened = Vec::with_capacity(bytes.len() - dropped.len);
    shortened.extend_from_slice(&bytes[..dropped.offset]);
    shortened.extend_from_slice(&bytes[dropped.offset + dropped.len..]);
    fs::write(&active, &shortened).unwrap();
    engine.seal_and_compress(now_ms() + 2 * DAY as u64).unwrap();
    assert!(
        find(&dir.join("log/readings"), ".active").is_empty(),
        "the shortened active log sealed"
    );
    let backup = call(&engine, "backup", json!({"roots": [primary], "withRedb": false}));
    engine.close().unwrap();
    drop(engine);
    let restored = base.join("restore");
    restore(&restored, &primary.join("sets").join(backup["id"].as_str().unwrap())).unwrap();
    let engine = open(&restored);
    let status = call(&engine, "status", json!({}));
    assert_eq!(status["state"], "degraded", "the lost reading is disclosed: {status}");
    let check = call(&engine, "maintain", json!({ "verify": true }));
    let findings = check["verified"]["findings"].as_array().unwrap();
    assert!(
        findings.iter().any(|f| {
            f["kind"] == "segment_degraded" && f["detail"].as_str().unwrap_or("").contains("acknowledged length")
        }),
        "the check is not OK: {check}"
    );
    let starts = raw_starts(&engine);
    assert_eq!(starts.len(), 4, "the removed reading stays gone: {starts:?}");
    assert!(!starts.contains(&(T0 + 2 * MIN)));
    engine.close().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn final_review_raw_backup_preserves_older_sets() {
    final_review_corrupt_backup(false);
}
#[test]
fn final_review_zstd_backup_preserves_older_sets() {
    final_review_corrupt_backup(true);
}

#[test]
fn final_review_unreadable_rebuild_and_repeated_check_disclose_loss() {
    let dir = temp_dir("final-unreadable");
    let engine = open(&dir);
    record(
        &engine,
        vec![obs(T0, 10.0), obs(T0 + MIN, 20.0), obs(T0 + 2 * MIN, 30.0)],
    );
    engine.close().unwrap();
    drop(engine);
    let engine = open(&dir);
    engine.seal_and_compress(now_ms() + 2 * DAY as u64).unwrap();
    engine.close().unwrap();
    drop(engine);
    let segment = find(&dir.join("log/readings"), ".zst").remove(0);
    fs::write(segment, b"corrupt zstd").unwrap();
    fs::remove_file(dir.join("aac.redb")).unwrap();
    let engine = open(&dir);
    let status = engine.status().unwrap();
    assert_eq!(status["state"], "degraded", "{status}");
    assert!(
        status["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "segment_unreadable" && f["start_seq"] == 1 && f["end_seq"] == 3),
        "{status}"
    );
    engine.verify().unwrap();
    assert!(!engine.verify().unwrap()["findings"].as_array().unwrap().is_empty());
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(dir).unwrap();
}

/// Row 35: a read-path loss already in findings must not be re-logged by its first verification.
/// The loss stays disclosed, once in the live status and once in the ledger.
#[test]
fn verify_after_a_read_path_loss_does_not_double_log() {
    let dir = temp_dir("review-verify-once");
    {
        let engine = open(&dir);
        record(
            &engine,
            vec![obs(T0, 10.0), obs(T0 + 5 * MIN, 20.0), obs(T0 + 10 * MIN, 30.0)],
        );
        engine.close().unwrap();
    }
    // Corrupt the sealed copy: the next open discloses the loss on the read path.
    let sealed = find(&dir.join("log/readings"), ".seglog").pop().unwrap();
    let mut bytes = fs::read(&sealed).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    fs::write(&sealed, &bytes).unwrap();
    let engine = open(&dir);
    let opened = engine.status().unwrap();
    assert_eq!(
        opened["state"], "degraded",
        "the read-path loss is disclosed at open: {opened}"
    );
    let before = integrity_events(&dir);
    assert!(
        before
            .iter()
            .any(|(log, kind)| log == "readings" && kind == "segment_degraded"),
        "the readings loss is ledgered at open: {before:?}"
    );
    // The first and later checks report the loss but do not ledger it again.
    for _ in 0..2 {
        let check = engine.verify().unwrap();
        assert!(
            check["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["log"] == "readings" && f["kind"] == "segment_degraded"),
            "the loss stays disclosed: {check}"
        );
    }
    let after = integrity_events(&dir);
    assert_eq!(
        after.len(),
        before.len(),
        "verify re-ledgered a known finding: before={before:?} after={after:?}"
    );
    let status = engine.status().unwrap();
    assert_eq!(status["state"], "degraded", "{status}");
    let degraded_readings = status["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["log"] == "readings" && f["kind"] == "segment_degraded")
        .count();
    assert_eq!(degraded_readings, 1, "the live status shows the loss once: {status}");
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(dir).unwrap();
}

/// Row 35, reviewer's two-log case: readings and ledger number their sequences independently,
/// so a ledger corruption with the same bounds as a known readings loss is a distinct detection
/// and must get its own integrity event (2 -> 3 events, not 2 -> 2 or 2 -> 4).
#[test]
fn distinct_log_corruptions_at_the_same_bounds_log_separately() {
    let dir = temp_dir("review-distinct-logs");
    {
        let engine = open(&dir);
        record(&engine, vec![obs(T0, 10.0)]);
        engine.close().unwrap();
    }
    // One recorded observation seals a 1..1 segment in each log.
    let reading = find(&dir.join("log/readings"), ".seglog").pop().unwrap();
    let ledger = find(&dir.join("log/ledger"), ".seglog").pop().unwrap();
    let corrupt = |p: &Path| {
        let mut b = fs::read(p).unwrap();
        let n = b.len();
        b[n - 1] ^= 1;
        fs::write(p, b).unwrap();
    };
    corrupt(&reading);
    let engine = open(&dir);
    let before = integrity_events(&dir);
    assert!(
        before
            .iter()
            .any(|(log, kind)| log == "readings" && kind == "segment_degraded"),
        "the readings loss is disclosed and ledgered: {before:?}"
    );
    corrupt(&ledger);
    let check = engine.verify().unwrap();
    let after = integrity_events(&dir);
    let by_log = |v: &[(String, String)], log: &str| v.iter().filter(|(l, _)| l == log).count();
    assert_eq!(
        by_log(&after, "readings"),
        by_log(&before, "readings"),
        "the known readings loss is not re-logged: before={before:?} after={after:?}"
    );
    assert_eq!(
        by_log(&after, "ledger"),
        by_log(&before, "ledger") + 1,
        "the ledger corruption at the same bounds is logged exactly once: before={before:?} after={after:?} check={check}"
    );
    let status = engine.status().unwrap();
    assert_eq!(status["state"], "degraded", "{status}");
    assert!(
        status["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["log"] == "ledger" && f["kind"] == "segment_degraded"),
        "the ledger loss stays disclosed: {status}"
    );
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(dir).unwrap();
}

/// store-reopen-flake-T1: a child that another test thread forks holds a copy of every open
/// descriptor until it execs (`a_kill_while_ledgering_many_findings_recovers` spawns them). The
/// engine's drop must still release the store lock at once, so a reopen right after the drop is
/// never refused as `lock_held`. The child here waits in its pre-exec hook while the store is
/// dropped and reopened, which holds that window open on purpose.
#[cfg(target_os = "linux")]
#[test]
fn a_reopen_right_after_drop_succeeds_while_a_forked_child_holds_descriptor_copies() {
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    let dir = temp_dir("review-reopen-fork");
    let engine = open(&dir);
    record(&engine, vec![obs(T0, 10.0)]);
    engine.close().unwrap();
    let (mut forked, tell) = std::io::pipe().unwrap();
    let spawner = std::thread::spawn(move || {
        let mut command = std::process::Command::new("true");
        // SAFETY: the hook runs in the forked child before exec and only writes one byte to a
        // pipe and sleeps (write and nanosleep are async-signal-safe); it allocates nothing.
        unsafe {
            command.pre_exec(move || {
                let _ = (&tell).write(b"f");
                std::thread::sleep(std::time::Duration::from_millis(1_500));
                Ok(())
            });
        }
        command.status().unwrap()
    });
    let mut byte = [0u8; 1];
    // The child exists now and holds copies of this process's descriptors, store.lock among them.
    forked.read_exact(&mut byte).unwrap();
    drop(engine);
    let reopened = ops::open_engine(dir.to_str().unwrap(), None, Some(90));
    let code = reopened.as_ref().err().map(|e| e.code);
    assert_eq!(code, None, "the reopen right after the drop was refused");
    let engine = reopened.unwrap();
    assert_eq!(raw_starts(&engine), vec![T0]);
    engine.close().unwrap();
    drop(engine);
    assert!(spawner.join().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}

/// D3 = C: a healthy flat (unchanged) span is *watched, no change*, never a zero and never unknown; a span with
/// no reading stays unknown, and a span with movement keeps its number. The hourly points carry the same word.
#[test]
fn a_flat_watched_span_says_watched_and_never_invents_a_zero() {
    let dir = temp_dir("watched-no-change");
    let engine = open(&dir);
    let at = |n: u32, t: i64, used: f64| {
        obs_with(t, used, |o| {
            o["account"]["identity"] = json!(format!("{:064x}", n));
            o["account"]["account_id"] = json!(format!("claude:a{n}"));
            // A reset after the span, so the 40 -> 55 move is consumption, not a reset.
            o["windows"][0]["reset_at_ms"] = json!(T0 + 12 * HOUR);
        })
    };
    let mut readings = Vec::new();
    let mut t = T0 + 2 * HOUR;
    while t <= T0 + 8 * HOUR {
        readings.push(at(1, t, 40.0));
        t += 5 * MIN;
    }
    readings.push(at(3, T0 + 2 * HOUR, 40.0));
    readings.push(at(3, T0 + 6 * HOUR, 55.0));
    record(&engine, readings);
    let now = T0 + 8 * HOUR;
    let burn = call(
        &engine,
        "burnLong",
        json!({
            "series": (1..=3).map(|n| json!({"identity": format!("{:064x}", n), "window": "[\"five_hour\",\"rate_limit\",null]"})).collect::<Vec<_>>(),
            "spansMs": [6 * HOUR], "nowMs": now
        }),
    );
    let span = |n: usize| &burn[n]["spans"][0];
    assert_eq!(span(0)["state"], "watched", "flat and covered: {burn}");
    assert!(span(0)["consumed"].is_null(), "never a zero: {burn}");
    assert!(span(0)["rate"].is_null(), "never a rate: {burn}");
    assert_eq!(span(1)["state"], "unknown", "no reading at all: {burn}");
    assert_eq!(span(2)["state"], "measured", "a real move keeps its number: {burn}");
    assert_eq!(span(2)["consumed"], 15.0, "{burn}");
    let points = call(
        &engine,
        "seriesPoints",
        json!({
            "identities": [format!("{:064x}", 1)],
            "fromMs": T0 + 2 * HOUR, "toMs": now, "resolution": "hour"
        }),
    );
    assert_eq!(points["columns"].as_array().unwrap().last().unwrap(), &json!("state"));
    let rows = points["series"][0]["points"].as_array().unwrap();
    assert!(rows.len() >= 5, "{points}");
    for point in rows {
        assert_eq!(point[9], "watched", "{point}");
        assert!(point[1].is_null(), "a watched hour has no zero: {point}");
    }
}

/// REVIEW-r15b M4: the measured/watched decision is the exact delta, never its two-decimal
/// display (a measured 0.003pp is a move, not "watched, no change"), and a balance-only credit
/// movement measures credits while percentage consumption stays unknown rather than a measured
/// zero.
#[test]
fn an_exact_sub_display_move_is_measured_and_credits_alone_never_measure_zero_percent() {
    let dir = temp_dir("exact-delta-and-credits");
    let engine = open(&dir);
    let claude = |t: i64, used: f64| {
        obs_with(t, used, |o| {
            o["windows"][0]["reset_at_ms"] = json!(T0 + 12 * HOUR);
        })
    };
    record(&engine, vec![claude(T0, 10.0), claude(T0 + 5 * MIN, 10.003)]);
    let balance = |t: i64, remaining: f64| {
        json!({
            "account": {
                "identity": format!("{:064x}", 4), "provider": "claude", "account_id": "claude:a4",
                "plan": "max", "platform": "ubuntu", "source": "test source", "status": "ok",
                "is_active": true,
            },
            "sampled_at_ms": t, "observed_at_ms": t,
            "windows": [{
                "identity": "[\"credits\",\"balance\",null]", "key": "credits", "label": "Credits",
                "kind": "balance", "remaining": remaining, "unit": "USD",
            }],
        })
    };
    record(
        &engine,
        vec![
            balance(T0, 1.0),
            balance(T0 + 5 * MIN, 0.997),
            balance(T0 + 10 * MIN, 1.0),
        ],
    );
    let now = T0 + 6 * HOUR;
    let burn = call(
        &engine,
        "burnLong",
        json!({
            "series": [{"identity": format!("{:064x}", 1), "window": "[\"five_hour\",\"rate_limit\",null]"}],
            "spansMs": [6 * HOUR], "nowMs": now
        }),
    );
    let span = &burn[0]["spans"][0];
    assert_eq!(span["state"], "measured", "0.003pp is a move: {burn}");
    assert!(
        span["consumed"].as_f64().is_some_and(|n| n > 0.0),
        "a measured move is never zero: {burn}"
    );
    let points = call(
        &engine,
        "seriesPoints",
        json!({"identities": [format!("{:064x}", 1)], "fromMs": T0, "toMs": now, "resolution": "hour"}),
    );
    let point = &points["series"][0]["points"][0];
    assert_eq!(point[9], "measured", "{points}");
    assert!(
        point[1].as_f64().is_some_and(|n| n > 0.0),
        "the hour carries the move: {points}"
    );
    let credits = call(
        &engine,
        "seriesPoints",
        json!({"identities": [format!("{:064x}", 4)], "fromMs": T0, "toMs": now, "resolution": "hour"}),
    );
    let point = &credits["series"][0]["points"][0];
    assert_eq!(
        point[9], "unknown",
        "credit movement alone is not a percentage measurement: {credits}"
    );
    assert!(
        point[1].is_null(),
        "percentage consumption is unknown, never a measured zero: {credits}"
    );
    let periods = call(
        &engine,
        "periods",
        json!({
            "series": [{"identity": format!("{:064x}", 1), "window": "[\"five_hour\",\"rate_limit\",null]"}],
            "fromMs": T0, "toMs": now
        }),
    );
    let period = &periods[0]["periods"][0];
    assert_eq!(period["startUsed"], 10.0, "{period}");
    assert_eq!(period["endUsed"], 10.003, "{period}");
    let is_sub_display_delta = |value: &Json| value.as_f64().is_some_and(|n| (n - 0.003).abs() < 1e-8);
    assert!(
        is_sub_display_delta(&period["consumed"]) && is_sub_display_delta(&point[7]) && is_sub_display_delta(&point[8]),
        "period consumption and balance changes must all preserve the 0.003 movement: {period}; {point}"
    );
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(dir).unwrap();
}

/// A reading can move without adding consumption. Exercise complete and partial buckets,
/// including a correction too small for the persisted f32 percentage extrema to distinguish.
#[test]
fn zero_consumption_can_come_from_changed_readings() {
    let dir = temp_dir("zero-consumption-movement");
    let engine = open(&dir);
    let before = T0 + HOUR - 5 * MIN;
    let after = T0 + HOUR + 5 * MIN;
    let reset_at = T0 + HOUR;
    let cases = [
        (1, 39.0, false, "measured", Some(0.0)),
        (2, 0.0, true, "measured", Some(0.0)),
        (3, 40.0, false, "watched", None),
        (4, 41.0, false, "measured", Some(1.0)),
        (5, 40.0 - 1e-8, false, "measured", Some(0.0)),
    ];
    for (id, used, reset, _, _) in cases {
        let reading = |at, used, reset_at| {
            obs_with(at, used, |o| {
                o["account"]["identity"] = json!(format!("{id:064x}"));
                o["account"]["account_id"] = json!(format!("claude:a{id}"));
                o["windows"][0]["reset_at_ms"] = json!(reset_at);
            })
        };
        let upcoming = T0 + 6 * HOUR;
        record(
            &engine,
            vec![
                reading(before, 40.0, if reset { reset_at } else { upcoming }),
                reading(after, used, upcoming),
            ],
        );
    }
    let verify = |engine: &Engine, phase: &str| {
        let mut mismatches = Vec::new();
        for (id, _, reset, state, consumed) in cases {
            let identity = format!("{id:064x}");
            for resolution in ["hour", "day"] {
                let points = call(
                    engine,
                    "seriesPoints",
                    json!({"identities": [&identity], "fromMs": T0 + HOUR, "toMs": after,
                           "resolution": resolution}),
                );
                let point = &points["series"][0]["points"][0];
                if point[9] != state || point[1] != json!(consumed) || point[6] != u32::from(reset) {
                    mismatches.push(format!("series {id}, {resolution}: {point}"));
                }
            }
            for now in [after, T0 + 3 * HOUR] {
                let reply = call(
                    engine,
                    "burnLong",
                    json!({
                        "series": [{"identity": &identity, "window": "[\"five_hour\",\"rate_limit\",null]"}],
                        "spansMs": [now - before], "nowMs": now
                    }),
                );
                let span = &reply[0]["spans"][0];
                if span["state"] != state || span["consumed"] != json!(consumed) {
                    mismatches.push(format!("series {id}, burn ending at {now}: {span}"));
                }
            }
        }
        assert!(mismatches.is_empty(), "{phase}: {}", mismatches.join("\n"));
    };
    verify(&engine, "open day");
    let close_at = T0 - T0 % DAY + DAY + 3 * HOUR;
    aac_store::usage::close_days(&engine, close_at as u64).expect("archive the fixture day");
    engine.close().unwrap();
    drop(engine);
    fs::remove_file(dir.join("aac.redb")).unwrap();
    let engine = open(&dir);
    verify(&engine, "rebuilt from the logs");
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(dir).unwrap();
}
