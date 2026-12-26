//! `aac-xtask reimport-hours`: additive-only per-message re-import and hour-cell comparison.
//! Dry runs use a read-only snapshot (creating no files, working on read-only stores, and
//! running beside a live writer); applies add only missing messages without ever deleting,
//! clearing, lowering, or overwriting stored cells or messages. Every store and home here is
//! temporary; never the real one.

use serde_json::json;
use std::path::Path;

const H: u64 = 3_600_000;
const D: u64 = 86_400_000;
const T0: u64 = 1_754_006_400_000;
const SESSION_A: &str = "0123456789abcdef";

fn iso(ms: u64) -> String {
    aac_store::usage::iso(ms as i64)
}

fn open(dir: &Path) -> aac_store::engine::Engine {
    aac_store::ops::open_engine(dir.to_str().expect("utf8 dir"), None, None).expect("open store")
}

fn seed(store: &Path, read: u64, hours: &[u64]) {
    let engine = open(store);
    let from = (read - 31 * D) / H * H;
    let cells: Vec<_> = hours.iter().map(|&hour| {
        json!({
            "hour": iso(hour), "sessionKey": SESSION_A, "route": "", "modelRaw": "gpt-6",
            "inputTokens": 150, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
            "costUsd": 0.0, "fallbackCostUsd": 0.0, "events": 2,
        })
    }).collect();
    let messages: Vec<_> = hours.iter().flat_map(|&hour| [
        json!({"at": iso(hour + 60_000), "key": "aaaaaaaaaaaaaaaa", "sessionKey": SESSION_A,
               "route": "", "modelRaw": "gpt-6", "inputTokens": 100, "outputTokens": 10,
               "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.0}),
        json!({"at": iso(hour + 120_000), "key": "bbbbbbbbbbbbbbbb", "sessionKey": SESSION_A,
               "route": "", "modelRaw": "gpt-6", "inputTokens": 50, "outputTokens": 5,
               "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.0}),
    ]).collect();
    let report = json!({
        "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "codex",
        "readAt": iso(read), "state": "ok", "complete": true, "coverFrom": iso(from),
        "cells": cells, "messages": messages,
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

fn run_cli(cli_args: &[String]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
        .arg("reimport-hours")
        .args(cli_args)
        .env_remove("CODEX_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .output()
        .expect("run aac-xtask reimport-hours")
}

fn seed_cells_only(store: &Path, read: u64, hours: &[u64]) {
    let engine = open(store);
    let from = (read - 31 * D) / H * H;
    let cells: Vec<_> = hours
        .iter()
        .map(|&hour| {
            json!({
                "hour": iso(hour), "sessionKey": SESSION_A, "route": "", "modelRaw": "gpt-6",
                "inputTokens": 150, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
                "costUsd": 0.0, "fallbackCostUsd": 0.0, "events": 2,
            })
        })
        .collect();
    let report = json!({
        "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "codex",
        "readAt": iso(read), "state": "ok", "complete": true, "coverFrom": iso(from),
        "cells": cells, "messages": [],
    });
    let answer = aac_store::ops::call(
        &engine,
        "activityIngest",
        &json!({ "reports": [report] }).to_string(),
    )
    .expect("seed cells-only ingest");
    assert_eq!(answer["accepted"], 1, "{answer}");
    engine.close().expect("close");
}

#[test]
fn reimport_hours_backfills_messages_and_reports_hour_diffs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    std::fs::create_dir_all(&store).expect("store dir");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed_cells_only(&store, read, &[hour]);
    assert_eq!(totals(&store, hour), (1, 150, 0));
    let cells_before = stored_bytes(&store).0;
    let db = store.join("aac.redb");
    let db_before = std::fs::read(&db).expect("read db");

    let answer = answer_file(tmp.path(), hour);
    let dry = run_cli(&args(&ccs, &store, &answer, hour, true));
    assert!(
        dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let dry_out = String::from_utf8_lossy(&dry.stdout);
    assert!(
        dry_out.contains("would re-import codex")
            && dry_out.contains("cells 1 (tokens 150, unchanged)")
            && dry_out.contains("messages 0 -> 1 (added 1, unchanged 0, conflicts 0)")
            && dry_out.contains("lower: stored 1 cells (150 tokens), re-read 1 cells (110 tokens)"),
        "{dry_out}"
    );
    assert_eq!(std::fs::read(&db).expect("read db"), db_before);
    assert_eq!(
        totals(&store, hour),
        (1, 150, 0),
        "a dry run writes nothing"
    );

    let apply = run_cli(&args(&ccs, &store, &answer, hour, false));
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let apply_out = String::from_utf8_lossy(&apply.stdout);
    assert!(
        apply_out.contains("re-imported codex")
            && apply_out.contains("messages 0 -> 1 (added 1, unchanged 0, conflicts 0)")
            && apply_out.contains("events 1"),
        "{apply_out}"
    );
    assert_eq!(
        totals(&store, hour),
        (1, 150, 1),
        "backfill adds the missing message and leaves stored cells unchanged"
    );
    assert_eq!(stored_bytes(&store).0, cells_before);

    let db_after = std::fs::read(&db).expect("read db");
    let rerun = run_cli(&args(&ccs, &store, &answer, hour, false));
    assert!(
        rerun.status.success(),
        "{}",
        String::from_utf8_lossy(&rerun.stderr)
    );
    assert_eq!(std::fs::read(&db).expect("read db"), db_after);
}

#[test]
fn reimport_hours_with_empty_reread_keeps_store_byte_identical() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    std::fs::create_dir_all(&store).expect("store dir");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed(&store, read, &[hour]);
    let before = stored_bytes(&store);
    let db = store.join("aac.redb");
    let db_before = std::fs::read(&db).expect("read db");

    let empty = json!({
        "version": 2, "truncated": false, "reader": {"name": "aac-usage-scan"},
        "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
        "rows": [], "srows": [], "messages": [], "discovery": {},
    });
    let answer = tmp.path().join("empty.json");
    std::fs::write(&answer, empty.to_string()).expect("write answer");
    for dry in [true, false] {
        let out = run_cli(&args(&ccs, &store, &answer, hour, dry));
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("missing_in_reread") && stdout.contains(&iso(hour)),
            "{stdout}"
        );
        assert_eq!(std::fs::read(&db).expect("read db"), db_before);
    }
    assert_eq!(stored_bytes(&store), before);
    assert_eq!(totals(&store, hour), (1, 150, 2));
}

fn stored_bytes(store: &Path) -> (Vec<u8>, Vec<u8>) {
    let engine = open(store);
    let cells = aac_store::activity::dump_cells(&engine).expect("stored cells");
    let messages = aac_store::activity::dump_messages(&engine).expect("stored messages");
    engine.close().expect("close");
    (
        serde_json::to_vec(&cells).expect("cell bytes"),
        serde_json::to_vec(&messages).expect("message bytes"),
    )
}

#[test]
fn reimport_hours_same_key_conflict_keeps_stored_record_and_reports_conflict() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed(&store, read, &[hour]);
    let before = stored_bytes(&store);
    let db = store.join("aac.redb");
    let db_before = std::fs::read(&db).expect("read db");
    let label = {
        let text = iso(hour);
        format!("{} {}", &text[..10], &text[11..13])
    };

    let conflict_only = json!({
        "version": 2, "truncated": false, "reader": {"name": "aac-usage-scan"},
        "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
        "rows": [{"k":"codex","f":"file-a","m":"gpt-6","h":label,"i":150,"o":0,"cr":0,"cw":0,"c":0.0,"n":2}],
        "srows": [{"k":"codex","f":"file-a","s":SESSION_A,"m":"gpt-6","a":hour,"z":hour + 60_000,"i":150,"o":0,"cr":0,"cw":0,"c":0.0,"n":2}],
        "messages": [{"k":"codex","f":"file-a","key":"aaaaaaaaaaaaaaaa","at":hour + 60_000,
                      "s":SESSION_A,"m":"gpt-6","p":null,"i":100,"o":99,"cr":0,"cw":0,"c":0.0}],
        "discovery": {},
    });
    let conflict_path = tmp.path().join("conflict.json");
    std::fs::write(&conflict_path, conflict_only.to_string()).expect("write conflict");
    for dry in [true, false] {
        let out = run_cli(&args(&ccs, &store, &conflict_path, hour, dry));
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("added 0, unchanged 0, conflicts 1"),
            "{stdout}"
        );
        assert_eq!(std::fs::read(&db).expect("read db"), db_before);
    }
    assert_eq!(stored_bytes(&store), before);

    let mixed = json!({
        "version": 2, "truncated": false, "reader": {"name": "aac-usage-scan"},
        "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
        "rows": [{"k":"codex","f":"file-a","m":"gpt-6","h":label,"i":150,"o":0,"cr":0,"cw":0,"c":0.0,"n":2}],
        "srows": [{"k":"codex","f":"file-a","s":SESSION_A,"m":"gpt-6","a":hour,"z":hour + 180_000,"i":150,"o":0,"cr":0,"cw":0,"c":0.0,"n":2}],
        "messages": [
            {"k":"codex","f":"file-a","key":"aaaaaaaaaaaaaaaa","at":hour + 60_000,
             "s":SESSION_A,"m":"gpt-6","p":null,"i":100,"o":99,"cr":0,"cw":0,"c":0.0},
            {"k":"codex","f":"file-a","key":"cccccccccccccccc","at":hour + 180_000,
             "s":SESSION_A,"m":"gpt-6","p":null,"i":25,"o":3,"cr":0,"cw":0,"c":0.0},
        ],
        "discovery": {},
    });
    let mixed_path = tmp.path().join("mixed.json");
    std::fs::write(&mixed_path, mixed.to_string()).expect("write mixed");
    let out = run_cli(&args(&ccs, &store, &mixed_path, hour, false));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("added 1, unchanged 0, conflicts 1"),
        "{stdout}"
    );
    assert_eq!(totals(&store, hour), (1, 150, 3));
    let engine = open(&store);
    let kept = aac_store::activity::dump_messages(&engine).expect("dump msgs");
    engine.close().expect("close");
    let a = kept
        .iter()
        .find(|(_, _, m)| m.k == "aaaaaaaaaaaaaaaa")
        .expect("key a");
    assert_eq!(a.2.o, 10, "stored record must survive same-key conflict");
    assert!(kept.iter().any(|(_, _, m)| m.k == "cccccccccccccccc"));
}

#[test]
fn reimport_dry_run_creates_no_files_when_store_absent() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("missing-ccs");
    let store = tmp.path().join("missing-store");
    let hour = T0 + 40 * D - 5 * H;
    let answer = answer_file(tmp.path(), hour);

    let out = run_cli(&args(&ccs, &store, &answer, hour, true));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("would re-import codex")
            && stdout.contains(
                "messages 0 -> 0 (added 0, unchanged 0, conflicts 0, skipped_no_cells 1)"
            )
            && stdout.contains("missing_in_store"),
        "{stdout}"
    );
    assert!(!ccs.exists(), "dry run must not create --ccs-home");
    assert!(!store.exists(), "dry run must not create --store");
}

#[cfg(unix)]
#[test]
fn reimport_dry_run_works_on_read_only_store() {
    use std::os::unix::fs::PermissionsExt as _;

    struct RestorePerms(std::path::PathBuf, std::path::PathBuf);
    impl Drop for RestorePerms {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::set_permissions(&self.1, std::fs::Permissions::from_mode(0o644));
        }
    }

    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed(&store, read, &[hour]);
    let db = store.join("aac.redb");
    let before = std::fs::read(&db).expect("read db");
    let answer = answer_file(tmp.path(), hour);

    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o444)).expect("chmod db");
    std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o555)).expect("chmod dir");
    let _guard = RestorePerms(store.clone(), db.clone());

    let out = run_cli(&args(&ccs, &store, &answer, hour, true));
    assert!(
        out.status.success(),
        "dry run on read-only store failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("would re-import codex")
            && stdout.contains("cells 1 (tokens 150, unchanged)")
            && stdout.contains("lower: stored 1 cells (150 tokens), re-read 1 cells (110 tokens)"),
        "{stdout}"
    );
    assert_eq!(std::fs::read(&db).expect("read db"), before);
}

#[test]
fn reimport_dry_run_keeps_the_live_store_files_unchanged() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let read = T0 + 40 * D;
    let hour = read - 5 * H;
    seed(&store, read, &[hour]);
    let owner = open(&store);
    let before = std::fs::read(store.join("aac.redb")).expect("read store");
    let answer = answer_file(tmp.path(), hour);

    let output = run_cli(&args(&ccs, &store, &answer, hour, true));
    assert!(
        output.status.success(),
        "dry run alongside the live store owner: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("cells 1 (tokens 150, unchanged)")
            && stdout.contains("messages 2 -> 2 (added 0, unchanged 0, conflicts 1)")
            && stdout.contains("lower: stored 1 cells (150 tokens), re-read 1 cells (110 tokens)"),
        "{stdout}"
    );

    assert_eq!(
        std::fs::read(store.join("aac.redb")).expect("read store"),
        before
    );
    owner.close().expect("close");

    let intent = store.join("restore.intent.json");
    std::fs::write(&intent, "{}").expect("write restore intent");
    let pending = run_cli(&args(&ccs, &store, &answer, hour, true));
    assert!(
        !pending.status.success(),
        "pending restore must refuse dry run"
    );
    assert!(
        String::from_utf8_lossy(&pending.stderr).contains("restore"),
        "{}",
        String::from_utf8_lossy(&pending.stderr)
    );
    std::fs::remove_file(&intent).expect("remove restore intent");

    std::fs::remove_file(store.join("aac.redb")).expect("remove redb");
    let missing_db = run_cli(&args(&ccs, &store, &answer, hour, true));
    assert!(
        !missing_db.status.success(),
        "missing aac.redb beside log/ must refuse"
    );
    assert!(
        !store.join("aac.redb").exists(),
        "dry run must not create aac.redb"
    );
}

fn real_scan_bin() -> &'static std::path::PathBuf {
    static BIN: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(path) = std::env::var_os("AAC_USAGE_SCAN").map(std::path::PathBuf::from)
            && path.is_file()
        {
            return path;
        }
        let root = aac_xtask::find_repo_root().expect("repo root");
        let target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(|dir| std::path::PathBuf::from(dir).join("aac-usage-scan"))
            .unwrap_or_else(|| root.join("target").join("aac-usage-scan"));
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let status = std::process::Command::new(cargo)
            .args(["build", "--locked", "--manifest-path"])
            .arg(root.join("native/aac-usage/Cargo.toml"))
            .args(["--bin", "aac-usage-scan", "--target-dir"])
            .arg(&target_dir)
            .status()
            .expect("build aac-usage-scan");
        assert!(status.success(), "building aac-usage-scan failed: {status}");
        target_dir
            .join("debug")
            .join(format!("aac-usage-scan{}", std::env::consts::EXE_SUFFIX))
    })
}

fn run_real_scanner(home: &Path, request: &serde_json::Value) -> serde_json::Value {
    use std::io::Write as _;
    let cache = tempfile::tempdir().expect("scanner cache dir");
    let mut cmd = std::process::Command::new(real_scan_bin());
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .env("CCS_HOME", cache.path())
        .env_remove("CODEX_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, home);
    let mut child = cmd.spawn().expect("spawn aac-usage-scan");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(request.to_string().as_bytes())
        .expect("write scanner request");
    let output = child.wait_with_output().expect("wait scanner");
    assert!(
        output.status.success(),
        "aac-usage-scan failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("parse scanner answer")
}

struct TestPricing {
    resolver: std::sync::Mutex<aac_views::pricing::Resolver>,
}

impl TestPricing {
    fn new(ccs_home: &Path) -> Self {
        Self {
            resolver: std::sync::Mutex::new(aac_views::pricing::Resolver::new(ccs_home)),
        }
    }
}

impl aac_store::collect::Pricing for TestPricing {
    fn resolve(
        &self,
        model: &str,
        provider: Option<&str>,
    ) -> aac_store::collect::PricingResolution {
        let mut resolver = self.resolver.lock().unwrap_or_else(|p| p.into_inner());
        let resolution = resolver.get_model_pricing_with_source(model, provider, None);
        let rates = |rates: aac_views::pricing::Rates| aac_store::collect::Rates {
            input: rates.input_per_million,
            output: rates.output_per_million,
            cache_creation: rates.cache_creation_per_million,
            cache_read: rates.cache_read_per_million,
        };
        let mut first = None;
        let mut later = Vec::new();
        for (from, found) in resolution.pricing.holdings() {
            match from {
                None => first = Some(rates(found)),
                Some(from) => later.push((from, rates(found))),
            }
        }
        aac_store::collect::PricingResolution {
            price: aac_store::collect::Price::new(
                first.expect("a price states its first rate"),
                later,
            ),
            source: resolution.source.as_str().to_string(),
        }
    }
}

fn ingest_real_answer(
    ccs: &Path,
    store: &Path,
    computer: &str,
    tool: &str,
    answer: &serde_json::Value,
    read_at: i64,
) {
    use aac_store::scan_row::{Interner, ScanMessage, ScanRow};
    let mut interner = Interner::default();
    let rows_all: Vec<ScanRow> = answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| ScanRow::from_value(row, &mut interner))
        .collect();
    let srows_all: Vec<ScanRow> = answer["srows"]
        .as_array()
        .expect("srows")
        .iter()
        .map(|row| ScanRow::from_value(row, &mut interner))
        .collect();
    let msgs_all: Vec<ScanMessage> = answer["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|msg| ScanMessage::from_value(msg, &mut interner))
        .collect();
    let rows: Vec<_> = rows_all
        .iter()
        .filter(|r| &*r.kind == tool && !r.file.is_empty())
        .collect();
    let srows: Vec<_> = srows_all.iter().filter(|r| &*r.kind == tool).collect();
    let msgs: Vec<_> = msgs_all
        .iter()
        .filter(|m| &*m.kind == tool && !m.file.is_empty())
        .collect();
    let pricing = TestPricing::new(ccs);
    let mut worker =
        aac_store::collect::worker_from_rows(&rows, &srows, computer, read_at, &pricing);
    let (list, future) = aac_store::collect::report_messages(&msgs, read_at, &pricing);
    assert_eq!(future, 0);
    if !list.is_empty() {
        worker["reportMessages"] = serde_json::Value::Array(list);
    }
    let value = aac_store::report::rows_report(&aac_store::report::RowsReportArgs {
        computer,
        tool,
        data: &[worker],
        kind: "backfill",
        read_at,
        complete: true,
        unreadable_records: None,
        cause: None,
        now: read_at,
    });
    let reports = aac_store::report::contract_reports(&[value]).expect("contract report");
    let engine = open(store);
    let res = aac_store::activity::ingest(&engine, &reports).expect("ingest");
    assert_eq!(res.accepted, 1, "refused: {:?}", res.refused);
    engine.close().expect("close");
}

fn totals_for(store: &Path, computer: &str, tool: &str, hour: u64) -> (usize, u64, usize) {
    let engine = open(store);
    let totals = aac_store::activity::hour_totals(
        &engine,
        computer,
        tool,
        (hour / H) as u32,
        (hour / H) as u32,
    )
    .expect("totals");
    engine.close().expect("close");
    (totals.cells, totals.tokens, totals.messages)
}

fn scan_args(
    tool: &str,
    ccs: &Path,
    store: &Path,
    home: &Path,
    hour: u64,
    dry: bool,
) -> Vec<String> {
    let mut out = vec![
        "--computer".into(),
        "ubuntu".into(),
        "--tool".into(),
        tool.into(),
        "--from".into(),
        iso(hour),
        "--to".into(),
        iso(hour),
        "--ccs-home".into(),
        ccs.to_string_lossy().into_owned(),
        "--store".into(),
        store.to_string_lossy().into_owned(),
        "--scan-bin".into(),
        real_scan_bin().to_string_lossy().into_owned(),
        "--home".into(),
        home.to_string_lossy().into_owned(),
    ];
    if dry {
        out.push("--dry-run".into());
    }
    out
}

fn claude_assistant_line(
    ts: &str,
    session: &str,
    id: &str,
    model: &str,
    input: u64,
    output: u64,
) -> String {
    json!({
        "type": "assistant",
        "timestamp": ts,
        "sessionId": session,
        "cwd": "/home/u/proj",
        "requestId": format!("req-{id}"),
        "message": {
            "id": id,
            "model": model,
            "usage": {
                "input_tokens": input,
                "output_tokens": output,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0
            }
        }
    })
    .to_string()
        + "\n"
}

fn codex_rollout_lines(session: &str, turns: &[(&str, u64, u64, u64, u64)]) -> String {
    let mut lines = vec![
        json!({
            "timestamp": turns[0].0,
            "type": "session_meta",
            "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/proj"}
        })
        .to_string(),
        json!({
            "timestamp": turns[0].0,
            "type": "turn_context",
            "payload": {"model": "gpt-5.3-codex"}
        })
        .to_string(),
    ];
    for &(ts, tot_in, tot_out, last_in, last_out) in turns {
        lines.push(
            json!({
                "timestamp": ts,
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "total_token_usage": {
                            "input_tokens": tot_in,
                            "cached_input_tokens": 0,
                            "output_tokens": tot_out,
                            "reasoning_output_tokens": 0
                        },
                        "last_token_usage": {
                            "input_tokens": last_in,
                            "cached_input_tokens": 0,
                            "output_tokens": last_out,
                            "reasoning_output_tokens": 0
                        }
                    }
                }
            })
            .to_string(),
        );
    }
    lines.join("\n") + "\n"
}

#[test]
fn reimport_deleted_claude_subagent_leaves_hour_unchanged_and_byte_identical() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let home = tmp.path().join("home");
    let proj = home.join(".claude/projects/demo-proj");
    std::fs::create_dir_all(&proj).expect("claude proj dir");

    let hour = aac_store::contract::parse_iso("2025-09-09T23:00:00Z").expect("hour");
    let session = "shared-claude-session-0001";
    let parent = proj.join("parent.jsonl");
    let subagent = proj.join("agent-sub1.jsonl");
    std::fs::write(
        &parent,
        claude_assistant_line(
            "2025-09-09T23:05:00.000Z",
            session,
            "msg_parent_1",
            "claude-opus-4-6",
            1000,
            100,
        ),
    )
    .expect("write parent");
    std::fs::write(
        &subagent,
        claude_assistant_line(
            "2025-09-09T23:06:00.000Z",
            session,
            "msg_sub_1",
            "claude-haiku-4-5",
            5000,
            500,
        ),
    )
    .expect("write subagent");

    let scan1 = run_real_scanner(
        &home,
        &json!({"kinds": ["claude"], "minDateMs": hour, "messages": true, "cwd": true, "deadlineMs": 60_000, "presence": true}),
    );
    ingest_real_answer(
        &ccs,
        &store,
        "ubuntu",
        "claude",
        &scan1,
        (hour + 2 * H) as i64,
    );
    assert_eq!(totals_for(&store, "ubuntu", "claude", hour), (2, 6600, 2));

    let before = stored_bytes(&store);
    let db = store.join("aac.redb");
    let db_before = std::fs::read(&db).expect("read db");

    std::fs::remove_file(&subagent).expect("remove subagent");

    for dry in [true, false] {
        let out = run_cli(&scan_args("claude", &ccs, &store, &home, hour, dry));
        assert!(
            out.status.success(),
            "additive reimport with deleted subagent must succeed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("added 0, unchanged 1, conflicts 0")
                && stdout
                    .contains("lower: stored 2 cells (6600 tokens), re-read 1 cells (1100 tokens)"),
            "{stdout}"
        );
        assert_eq!(std::fs::read(&db).expect("read db"), db_before);
    }
    assert_eq!(totals_for(&store, "ubuntu", "claude", hour), (2, 6600, 2));
    assert_eq!(stored_bytes(&store), before);
}

#[test]
fn reimport_incremental_answer_with_msg_through_only_grows_messages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let home = tmp.path().join("home");
    let dir = home.join(".codex/sessions/2025/09/09");
    std::fs::create_dir_all(&dir).expect("codex dir");

    let hour = aac_store::contract::parse_iso("2025-09-09T23:00:00Z").expect("hour");
    let session = "11111111-2222-3333-4444-555555555555";
    let rollout = dir.join(format!("rollout-2025-09-09T23-00-00-{session}.jsonl"));
    std::fs::write(
        &rollout,
        codex_rollout_lines(
            session,
            &[
                ("2025-09-09T23:01:00.000Z", 200, 30, 200, 30),
                ("2025-09-09T23:02:00.000Z", 300, 50, 100, 20),
            ],
        ),
    )
    .expect("write rollout pass 1");

    let pass1 = run_real_scanner(
        &home,
        &json!({"kinds": ["codex"], "minDateMs": hour, "messages": true, "cwd": true, "deadlineMs": 60_000, "presence": true}),
    );
    assert_eq!(pass1["messages"].as_array().expect("pass1 msgs").len(), 2);
    ingest_real_answer(
        &ccs,
        &store,
        "ubuntu",
        "codex",
        &pass1,
        (hour + 2 * H) as i64,
    );
    assert_eq!(totals_for(&store, "ubuntu", "codex", hour), (1, 350, 2));
    let cells_before = stored_bytes(&store).0;

    std::fs::write(
        &rollout,
        codex_rollout_lines(
            session,
            &[
                ("2025-09-09T23:01:00.000Z", 200, 30, 200, 30),
                ("2025-09-09T23:02:00.000Z", 300, 50, 100, 20),
                ("2025-09-09T23:03:00.000Z", 350, 55, 50, 5),
            ],
        ),
    )
    .expect("write rollout pass 2");
    let pass2 = run_real_scanner(
        &home,
        &json!({
            "kinds": ["codex"],
            "minDateMs": hour,
            "messages": true,
            "cwd": true,
            "deadlineMs": 60_000,
            "presence": true,
            "fingerprints": {"codex": pass1["kinds"]["codex"]["fingerprints"]},
        }),
    );
    assert_eq!(
        pass2["messages"].as_array().expect("pass2 msgs").len(),
        1,
        "incremental pass with msgThrough cursor should emit only the 3rd message: {pass2}"
    );
    let pass2_path = tmp.path().join("pass2.json");
    std::fs::write(&pass2_path, pass2.to_string()).expect("write pass2");

    let db = store.join("aac.redb");
    let db_before = std::fs::read(&db).expect("read db");
    let dry = run_cli(&args(&ccs, &store, &pass2_path, hour, true));
    assert!(
        dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let dry_out = String::from_utf8_lossy(&dry.stdout);
    assert!(
        dry_out.contains("messages 2 -> 3 (added 1, unchanged 0, conflicts 0)")
            && dry_out
                .contains("higher: stored 1 cells (350 tokens), re-read 1 cells (405 tokens)"),
        "{dry_out}"
    );
    assert_eq!(std::fs::read(&db).expect("read db"), db_before);

    let apply = run_cli(&args(&ccs, &store, &pass2_path, hour, false));
    assert!(
        apply.status.success(),
        "{}",
        String::from_utf8_lossy(&apply.stderr)
    );
    assert_eq!(
        totals_for(&store, "ubuntu", "codex", hour),
        (1, 350, 3),
        "incremental answer must keep stored cells and earlier messages and add only the new message"
    );
    assert_eq!(stored_bytes(&store).0, cells_before);

    let db_after_first = std::fs::read(&db).expect("read db");
    let rerun = run_cli(&args(&ccs, &store, &pass2_path, hour, false));
    assert!(
        rerun.status.success(),
        "{}",
        String::from_utf8_lossy(&rerun.stderr)
    );
    assert_eq!(std::fs::read(&db).expect("read db"), db_after_first);
}

#[test]
fn reimport_mid_line_truncated_codex_and_claude_jsonl_leaves_store_byte_identical() {
    let hour = aac_store::contract::parse_iso("2025-09-09T23:00:00Z").expect("hour");

    {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ccs = tmp.path().join("ccs");
        let store = ccs.join("store");
        let home = tmp.path().join("home");
        let dir = home.join(".codex/sessions/2025/09/09");
        std::fs::create_dir_all(&dir).expect("codex dir");

        let session = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let rollout = dir.join(format!("rollout-2025-09-09T23-00-00-{session}.jsonl"));
        let full = codex_rollout_lines(
            session,
            &[
                ("2025-09-09T23:01:00.000Z", 200, 30, 200, 30),
                ("2025-09-09T23:02:00.000Z", 300, 50, 100, 20),
            ],
        );
        std::fs::write(&rollout, &full).expect("write full codex");
        let scan1 = run_real_scanner(
            &home,
            &json!({"kinds": ["codex"], "minDateMs": hour, "messages": true, "cwd": true, "deadlineMs": 60_000, "presence": true}),
        );
        ingest_real_answer(
            &ccs,
            &store,
            "ubuntu",
            "codex",
            &scan1,
            (hour + 2 * H) as i64,
        );
        assert_eq!(totals_for(&store, "ubuntu", "codex", hour), (1, 350, 2));

        let before = stored_bytes(&store);
        let db = store.join("aac.redb");
        let db_before = std::fs::read(&db).expect("read db");

        std::fs::write(&rollout, &full[..full.len() - 30]).expect("truncate codex mid-line");
        for dry in [true, false] {
            let out = run_cli(&scan_args("codex", &ccs, &store, &home, hour, dry));
            assert!(
                out.status.success(),
                "truncated codex reimport must succeed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("added 0, unchanged 1, conflicts 0")
                    && stdout.contains(
                        "lower: stored 1 cells (350 tokens), re-read 1 cells (230 tokens)"
                    ),
                "{stdout}"
            );
            assert_eq!(std::fs::read(&db).expect("read db"), db_before);
        }
        assert_eq!(totals_for(&store, "ubuntu", "codex", hour), (1, 350, 2));
        assert_eq!(stored_bytes(&store), before);
    }

    {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ccs = tmp.path().join("ccs");
        let store = ccs.join("store");
        let home = tmp.path().join("home");
        let proj = home.join(".claude/projects/demo-proj");
        std::fs::create_dir_all(&proj).expect("claude proj dir");

        let transcript = proj.join("session.jsonl");
        let full = format!(
            "{}{}",
            claude_assistant_line(
                "2025-09-09T23:05:00.000Z",
                "claude-trunc-1",
                "msg_1",
                "claude-opus-4-6",
                1000,
                100
            ),
            claude_assistant_line(
                "2025-09-09T23:06:00.000Z",
                "claude-trunc-1",
                "msg_2",
                "claude-opus-4-6",
                1000,
                100
            ),
        );
        std::fs::write(&transcript, &full).expect("write full claude");
        let scan1 = run_real_scanner(
            &home,
            &json!({"kinds": ["claude"], "minDateMs": hour, "messages": true, "cwd": true, "deadlineMs": 60_000, "presence": true}),
        );
        ingest_real_answer(
            &ccs,
            &store,
            "ubuntu",
            "claude",
            &scan1,
            (hour + 2 * H) as i64,
        );
        assert_eq!(totals_for(&store, "ubuntu", "claude", hour), (1, 2200, 2));

        let before = stored_bytes(&store);
        let db = store.join("aac.redb");
        let db_before = std::fs::read(&db).expect("read db");

        std::fs::write(&transcript, &full[..full.len() - 30]).expect("truncate claude mid-line");
        for dry in [true, false] {
            let out = run_cli(&scan_args("claude", &ccs, &store, &home, hour, dry));
            assert!(
                out.status.success(),
                "truncated claude reimport must succeed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("added 0, unchanged 1, conflicts 0")
                    && stdout.contains(
                        "lower: stored 1 cells (2200 tokens), re-read 1 cells (1100 tokens)"
                    ),
                "{stdout}"
            );
            assert_eq!(std::fs::read(&db).expect("read db"), db_before);
        }
        assert_eq!(totals_for(&store, "ubuntu", "claude", hour), (1, 2200, 2));
        assert_eq!(stored_bytes(&store), before);
    }
}

#[test]
fn reimport_hours_reports_all_four_hour_diff_kinds_without_changing_cells() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let read = T0 + 40 * D;
    let h_equal = read - 6 * H;
    let h_higher = read - 5 * H;
    let h_lower = read - 4 * H;
    let h_missing_store = read - 3 * H;
    let h_missing_reread = read - 2 * H;
    seed_cells_only(
        &store,
        read,
        &[h_equal, h_higher, h_lower, h_missing_reread],
    );
    let cells_before = stored_bytes(&store).0;

    let label = |hour: u64| {
        let text = iso(hour);
        format!("{} {}", &text[..10], &text[11..13])
    };
    let answer = json!({
        "version": 2, "truncated": false, "reader": {"name": "aac-usage-scan"},
        "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
        "rows": [
            {"k":"codex","f":"f1","m":"gpt-6","h":label(h_equal),"i":150,"o":0,"cr":0,"cw":0,"c":0.0,"n":2},
            {"k":"codex","f":"f2","m":"gpt-6","h":label(h_higher),"i":200,"o":0,"cr":0,"cw":0,"c":0.0,"n":2},
            {"k":"codex","f":"f3","m":"gpt-6","h":label(h_lower),"i":100,"o":0,"cr":0,"cw":0,"c":0.0,"n":1},
            {"k":"codex","f":"f4","m":"gpt-6","h":label(h_missing_store),"i":80,"o":0,"cr":0,"cw":0,"c":0.0,"n":1},
        ],
        "srows": [
            {"k":"codex","f":"f1","s":SESSION_A,"m":"gpt-6","a":h_equal,"z":h_equal + 60_000,"i":150,"o":0,"cr":0,"cw":0,"c":0.0,"n":2},
            {"k":"codex","f":"f2","s":SESSION_A,"m":"gpt-6","a":h_higher,"z":h_higher + 60_000,"i":200,"o":0,"cr":0,"cw":0,"c":0.0,"n":2},
            {"k":"codex","f":"f3","s":SESSION_A,"m":"gpt-6","a":h_lower,"z":h_lower + 60_000,"i":100,"o":0,"cr":0,"cw":0,"c":0.0,"n":1},
            {"k":"codex","f":"f4","s":SESSION_A,"m":"gpt-6","a":h_missing_store,"z":h_missing_store + 60_000,"i":80,"o":0,"cr":0,"cw":0,"c":0.0,"n":1},
        ],
        "messages": [
            {"k":"codex","f":"f2","key":"cccccccccccccccc","at":h_higher + 60_000,
             "s":SESSION_A,"m":"gpt-6","p":null,"i":200,"o":0,"cr":0,"cw":0,"c":0.0},
            {"k":"codex","f":"f4","key":"dddddddddddddddd","at":h_missing_store + 60_000,
             "s":SESSION_A,"m":"gpt-6","p":null,"i":80,"o":0,"cr":0,"cw":0,"c":0.0},
        ],
        "discovery": {},
    });
    let answer_path = tmp.path().join("diffs.json");
    std::fs::write(&answer_path, answer.to_string()).expect("write diffs answer");
    let mut cli_args = args(&ccs, &store, &answer_path, h_equal, false);
    let to_idx = cli_args.iter().position(|a| a == "--to").expect("--to");
    cli_args[to_idx + 1] = iso(h_missing_reread);

    let out = run_cli(&cli_args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("messages 0 -> 1 (added 1, unchanged 0, conflicts 0, skipped_no_cells 1)"),
        "{stdout}"
    );
    assert!(stdout.contains("hour cell differences: 4"), "{stdout}");
    assert!(
        !stdout.contains(&iso(h_equal)),
        "matching hour must not be listed as a diff: {stdout}"
    );
    assert!(
        stdout.contains(&format!("{} higher:", iso(h_higher))),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("{} lower:", iso(h_lower))),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("{} missing_in_store:", iso(h_missing_store))),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("{} missing_in_reread:", iso(h_missing_reread))),
        "{stdout}"
    );
    assert_eq!(
        stored_bytes(&store).0,
        cells_before,
        "cells must remain untouched"
    );
    assert_eq!(totals(&store, h_higher), (1, 150, 1));
    assert_eq!(totals(&store, h_missing_store), (0, 0, 0));
}

#[test]
fn reimport_dry_run_recovers_one_older_hour_when_newer_messages_exceed_the_cap() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let home = tmp.path().join("home");
    let sessions = home.join(".codex/sessions");
    std::fs::create_dir_all(&sessions).expect("Codex sessions");
    let older = "2026-12-01T08:00:00.000Z";
    let hour = aac_store::contract::parse_iso(older).expect("older hour");
    let newer = aac_store::contract::parse_iso("2026-12-02T08:00:00.000Z").expect("newer hour");
    seed_cells_only(&store, newer + H, &[hour]);

    let at_end = iso(hour + H);
    let newer_times: Vec<_> = (0..20_001).map(|offset| iso(newer + offset)).collect();
    let mut turns = vec![(older, 100, 10, 100, 10), (&at_end, 101, 11, 1, 1)];
    turns.extend(
        newer_times
            .iter()
            .zip(1..)
            .map(|(at, index)| (at.as_str(), 101 + index, 11 + index, 1, 1)),
    );
    std::fs::write(
        sessions.join("rollout-2026-12-01T08-00-00-older-hour.jsonl"),
        codex_rollout_lines(SESSION_A, &turns),
    )
    .expect("write rollout");

    let unbounded = run_real_scanner(
        &home,
        &json!({"kinds": ["codex"], "minDateMs": hour, "messages": true, "deadlineMs": 120_000}),
    );
    assert_eq!(unbounded["messagesCut"], true);
    assert_eq!(
        unbounded["messages"].as_array().expect("messages").len(),
        20_000
    );

    let out = run_cli(&scan_args("codex", &ccs, &store, &home, hour, true));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("messages 0 -> 1 (added 1, unchanged 0, conflicts 0)"),
        "{stdout}"
    );
    assert_eq!(totals(&store, hour), (1, 150, 0));

    let bounded = run_real_scanner(
        &home,
        &json!({"kinds": ["codex"], "minDateMs": hour, "messagesBeforeMs": hour + H, "messages": true, "deadlineMs": 120_000}),
    );
    assert_ne!(bounded["messagesCut"], true);
    let messages = bounded["messages"].as_array().expect("bounded messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["at"], hour);

    let crowded = run_cli(&scan_args("codex", &ccs, &store, &home, newer, true));
    assert!(!crowded.status.success());
    let stderr = String::from_utf8_lossy(&crowded.stderr);
    assert!(
        stderr.contains("cannot verify coverage of the requested hour"),
        "{stderr}"
    );
}

const COPIES: &str = "ssh-01234567-89ab-cdef-0123-456789abcdef";

#[test]
fn a_copied_claude_session_is_refilled_only_where_it_counts() {
    let hour = aac_store::contract::parse_iso("2025-09-09T23:00:00Z").expect("hour");
    let turn = |minute: u32, id: &str| {
        let at = format!("2025-09-09T23:{minute:02}:00.000Z");
        claude_assistant_line(&at, "s-1", id, "claude-opus-4-6", 100, 10)
    };
    let short = turn(5, "msg_1");
    let whole = short.clone() + &turn(6, "msg_2");
    for (case, folder, counted_on, added) in [
        ("the original", "demo-proj", Some("ubuntu"), 1),
        ("a copy that counts here", COPIES, Some("ubuntu"), 1),
        ("a copy no other computer has", COPIES, None, 1),
        (
            "a copy of a session on another computer",
            COPIES,
            Some("mac"),
            0,
        ),
    ] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ccs = tmp.path().join("ccs");
        let store = ccs.join("store");
        let home = tmp.path().join("home");
        let log = home.join(".claude/projects").join(folder).join("s-1.jsonl");
        std::fs::create_dir_all(log.parent().expect("folder")).expect("claude folder");
        let scan = || {
            run_real_scanner(
                &home,
                &json!({"kinds": ["claude"], "minDateMs": hour, "messages": true, "cwd": true, "deadlineMs": 60_000, "presence": true}),
            )
        };
        std::fs::write(&log, &short).expect("write the first turn");
        let answer = scan();
        let prints = answer["kinds"]["claude"]["fingerprints"]
            .as_object()
            .expect("prints");
        let print = prints.values().next().expect("one session");
        assert_eq!(print["claudeMirror"], folder == COPIES, "{case}");
        let name = print["claudeName"]
            .as_str()
            .expect("session name")
            .to_owned();
        ingest_real_answer(
            &ccs,
            &store,
            "ubuntu",
            "claude",
            &answer,
            (hour + 2 * H) as i64,
        );
        if let Some(computer) = counted_on {
            let engine = open(&store);
            aac_store::analytics_cache::put(
                &engine,
                "live/claude-mirror-owners",
                json!({ name: computer }).to_string().as_bytes(),
            )
            .expect("the live pass's list");
            engine.close().expect("close");
        }
        std::fs::write(&log, &whole).expect("write both turns");
        for (dry, messages_after) in [(true, 1), (false, 1 + added), (false, 1 + added)] {
            let out = run_cli(&scan_args("claude", &ccs, &store, &home, hour, dry));
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success(),
                "{case}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                stdout.contains("counted on another computer: 2"),
                added == 0,
                "{case}: {stdout}"
            );
            assert_eq!(
                totals_for(&store, "ubuntu", "claude", hour),
                (1, 110, messages_after),
                "{case}: {stdout}"
            );
        }
    }
}

#[test]
fn a_claude_answer_without_its_session_list_is_refused() {
    let hour = aac_store::contract::parse_iso("2025-09-09T23:00:00Z").expect("hour");
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    let store = ccs.join("store");
    let home = tmp.path().join("home");
    let folder = home.join(".claude/projects").join(COPIES);
    std::fs::create_dir_all(&folder).expect("claude folder");
    let line = claude_assistant_line(
        "2025-09-09T23:05:00.000Z",
        "s-1",
        "msg_1",
        "claude-opus-4-6",
        100,
        10,
    );
    std::fs::write(folder.join("s-1.jsonl"), line).expect("write the session");
    let request = json!({"kinds": ["claude"], "minDateMs": hour, "messages": true, "cwd": true, "deadlineMs": 60_000, "presence": true});
    let mut bounded = request.clone();
    bounded["messagesBeforeMs"] = json!(hour + H);
    for (request, understood) in [(request, true), (bounded, false)] {
        let answer = tmp.path().join("answer.json");
        std::fs::write(&answer, run_real_scanner(&home, &request).to_string())
            .expect("save the answer");
        let mut args = scan_args("claude", &ccs, &store, &home, hour, true);
        args.extend(["--answer".into(), answer.to_string_lossy().into_owned()]);
        let out = run_cli(&args);
        let refused = String::from_utf8_lossy(&out.stderr)
            .contains("does not say which Claude sessions are copies");
        assert_eq!(
            (out.status.success(), refused),
            (understood, !understood),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn a_backfill_over_a_price_change_prices_each_hour_at_its_own_price() {
    use aac_store::scan_row::{Interner, ScanRow};
    let tmp = tempfile::tempdir().expect("tempdir");
    let ccs = tmp.path().join("ccs");
    std::fs::create_dir_all(&ccs).expect("ccs dir");
    let change = 1_798_790_400_000u64;
    let hours = [change - H, change];
    let label = |hour: u64| {
        let text = iso(hour);
        format!("{} {}", &text[..10], &text[11..13])
    };
    let answer = json!({
        "rows": hours
            .iter()
            .map(|&hour| json!({"k":"antigravity","f":"file-a","m":"gemini-3.8-flash","h":label(hour),
                                "i":1_000_000,"o":0,"cr":0,"cw":0,"c":0.0,"n":1}))
            .collect::<Vec<_>>(),
    });
    let mut interner = Interner::default();
    let rows_all: Vec<ScanRow> = answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| ScanRow::from_value(row, &mut interner))
        .collect();
    let rows: Vec<&ScanRow> = rows_all.iter().collect();
    let worker = aac_store::collect::worker_from_rows(
        &rows,
        &[],
        "ubuntu",
        (change + 30 * D) as i64,
        &TestPricing::new(&ccs),
    );
    let mut costs: Vec<f64> = worker["cells"]
        .as_array()
        .expect("cells")
        .iter()
        .map(|cell| cell["costUsd"].as_f64().expect("a finite cost"))
        .collect();
    costs.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    assert_eq!(costs, vec![0.75, 1.5]);
}
