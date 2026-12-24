mod common;

use aac_store::engine::Engine;
use aac_store::ops;
use aac_store::runs;
use common::{OpensButCannotBeRead, Unreadable, find, temp_dir};
use redb::{ReadableDatabase, ReadableTable};
use serde_json::{Value as Json, json};
use std::fs;
use std::path::{Path, PathBuf};

const DAY: u64 = 86_400_000;
const T0: u64 = 1_793_491_200_000;

fn open(dir: &Path) -> Engine {
    ops::open_engine(dir.to_str().unwrap(), None, None).unwrap()
}

fn call(engine: &Engine, method: &str, args: Json) -> Json {
    ops::call(engine, method, &args.to_string()).unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let (y, m, d) = aac_store::engine::civil_from_days(days);
    let rem = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn models_json() -> String {
    json!({ "schema": "catalog-models@1", "models": [
        { "model": "anthropic/claude-opus-5-5", "label": "Opus 5.5", "family": "Claude", "runtimes": ["claude-code"], "efforts": ["high", "xhigh", "max"] },
        { "model": "openai/gpt-6.1-sol", "label": "Sol 6.1", "family": "GPT-6", "runtimes": ["codex"], "efforts": ["medium", "high", "max"] },
        { "model": "alibaba/qwen3.8-max", "label": "Qwen 3.8 Max", "family": "Qwen", "runtimes": [], "efforts": [] },
        { "model": "google/gemini-4-argon", "label": "Gemini 4 Argon", "family": "Gemini", "runtimes": ["antigravity"], "efforts": ["high"] }
    ]})
    .to_string()
}

fn aliases_json(extra: &[(&str, &str)]) -> String {
    let mut aliases = serde_json::Map::new();
    for (k, v) in [
        ("gpt-6.1-sol", "openai/gpt-6.1-sol"),
        ("claude-opus-5-5", "anthropic/claude-opus-5-5"),
        ("qwen3.8-max", "alibaba/qwen3.8-max"),
    ]
    .iter()
    .chain(extra.iter())
    {
        aliases.insert(k.to_string(), json!(v));
    }
    json!({ "schema": "agent-reports/model-aliases@1", "effortSuffixes": ["-low", "-medium", "-high", "-xhigh", "-max"], "aliases": aliases })
        .to_string()
}

struct Share {
    root: PathBuf,
}

impl Share {
    fn new(name: &str) -> Share {
        let root = temp_dir(name);
        let catalog = root.join("v1").join("catalog");
        fs::create_dir_all(&catalog).unwrap();
        fs::write(catalog.join("models.json"), models_json()).unwrap();
        fs::write(catalog.join("model-aliases.json"), aliases_json(&[])).unwrap();
        Share { root }
    }

    fn set_aliases(&self, extra: &[(&str, &str)]) {
        fs::write(self.root.join("v1/catalog/model-aliases.json"), aliases_json(extra)).unwrap();
    }

    fn thread(&self, writer: &str, t3: &str) {
        let dir = self.root.join("v1/writers").join(writer);
        fs::create_dir_all(&dir).unwrap();
        let doc = json!({ "schema": "agent-reports/thread@1", "writer": writer, "seq": 1, "writtenAt": "2026-11-01T00:00:00Z",
            "agent": { "name": "x", "harness": "codex", "machine": writer.split('.').next().unwrap(), "t3Thread": t3 } });
        fs::write(dir.join("thread.json"), doc.to_string()).unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        writer: &str,
        local: &str,
        seq: u64,
        ended: u64,
        model: &str,
        effort: Option<&str>,
        harness: Option<&str>,
        task_type: Option<&str>,
    ) -> String {
        let day = &iso(ended)[..10];
        let dir = self.root.join("v1/writers").join(writer).join("runs").join(day);
        fs::create_dir_all(&dir).unwrap();
        let id = format!("{writer}--{local}");
        let doc = json!({
            "schema": "agent-reports/run@1", "id": id, "writer": writer, "seq": seq,
            "writtenAt": iso(ended), "source": "observed", "project": "proj", "stream": null,
            "task": { "id": format!("node:delegated-task:command%3A{local}"), "type": task_type, "title": format!("Task {local}") },
            "model": { "id": model, "provider": "openai", "harness": harness, "effort": effort },
            "startedAt": iso(ended - 60_000), "endedAt": iso(ended), "wallSeconds": 60, "outcome": "done",
            "cost": null, "scope": {}, "review": null, "flags": [], "evidence": []
        });
        let text = serde_json::to_string_pretty(&doc).unwrap();
        fs::write(dir.join(format!("{id}.json")), text).unwrap();
        format!("writers/{writer}/runs/{day}/{id}.json")
    }
}

fn pass(engine: &Engine, share: &Share, now: u64, budget: usize, full: bool) -> (Json, Json) {
    let scan = call(
        engine,
        "runsScan",
        json!({ "root": share.root, "budget": budget, "full": full }),
    );
    let record = call(
        engine,
        "runsRecord",
        json!({
            "files": scan["files"], "refused": scan["refused"], "threads": scan["threads"],
            "catalog": scan["catalog"], "nowMs": now,
        }),
    );
    (scan, record)
}

fn query(engine: &Engine, args: Json) -> Vec<Json> {
    call(engine, "runsQuery", args)["runs"].as_array().unwrap().clone()
}

fn ledger_last(engine: &Engine) -> u64 {
    call(engine, "status", json!({}))["logs"]["ledger"]["lastSequence"]
        .as_u64()
        .unwrap_or(0)
}

#[cfg(windows)]
#[test]
fn held_sealed_segments_keep_the_clean_close_shortcut_and_query() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
    let share = Share::new("held-segments-share");
    for index in 0..5u64 {
        share.run(
            "vm.lead",
            &format!("r{index}"),
            index + 1,
            T0 + index * 1000,
            "gpt-6.1-sol",
            None,
            Some("codex"),
            Some("build"),
        );
    }
    let store = temp_dir("held-segments-store");
    let engine = open(&store);
    let (_, recorded) = pass(&engine, &share, T0 + DAY, 100, true);
    assert_eq!(recorded["recorded"], json!(5));
    let before = query(&engine, json!({}));
    engine.close().unwrap();
    drop(engine);
    let mut files = Vec::new();
    for base in [store.join("log/ledger"), store.join("log/readings")] {
        files.extend(find(&base, ".seglog"));
        files.extend(find(&base, ".seglog.zst"));
    }
    assert!(!files.is_empty(), "sealed segment files exist");
    for share_mode in [
        0,
        FILE_SHARE_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    ] {
        let held: Vec<fs::File> = files
            .iter()
            .map(|path| {
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(share_mode)
                    .open(path)
                    .unwrap()
            })
            .collect();
        let engine = open(&store);
        assert_eq!(
            call(&engine, "status", json!({}))["integrity"]["openCheck"]["ledger"],
            json!("clean_close"),
            "share mode {share_mode}"
        );
        assert_eq!(query(&engine, json!({})), before, "share mode {share_mode}");
        engine.close().unwrap();
        drop(held);
        drop(engine);
    }
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn scoreboard_input_schema_reopens_without_changing_run_history() {
    use redb::TableDefinition;
    const INPUTS: TableDefinition<&str, &[u8]> = TableDefinition::new("scoreboard_inputs_v1");

    let share = Share::new("scoreboard-inputs-share");
    share.run(
        "vm.lead",
        "first",
        1,
        T0,
        "gpt-6.1-sol",
        None,
        Some("codex"),
        Some("build"),
    );
    let dir = temp_dir("scoreboard-inputs-store");
    let engine = open(&dir);
    let (_, recorded) = pass(&engine, &share, T0, 100, true);
    assert_eq!(recorded["recorded"], json!(1));
    let original = call(&engine, "runsQuery", json!({}));
    assert_eq!(original["runs"].as_array().unwrap().len(), 1);
    engine
        .with_db(|db| {
            let read = db.begin_read()?;
            assert!(read.open_table(INPUTS)?.get("synthetic/catalog")?.is_none());
            let write = aac_store::engine::begin(db)?;
            write
                .open_table(INPUTS)?
                .insert("synthetic/catalog", b"fixture".as_slice())?;
            write.commit()?;
            Ok(())
        })
        .unwrap();

    engine.close().unwrap();
    drop(engine);
    let engine = open(&dir);
    let (_, replay) = pass(&engine, &share, T0, 100, true);
    assert_eq!(replay["recorded"], json!(0));
    engine
        .with_db(|db| {
            let read = db.begin_read()?;
            let meta = read.open_table(aac_store::db::META)?;
            assert_eq!(meta.get("store_schema_version")?.unwrap().value(), b"2");
            assert_eq!(
                read.open_table(INPUTS)?.get("synthetic/catalog")?.unwrap().value(),
                b"fixture"
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(call(&engine, "runsQuery", json!({}))["runs"], original["runs"]);
}

fn dump(engine: &Engine) -> Vec<(String, Vec<u8>, Vec<u8>)> {
    engine
        .with_db(|db| {
            let read = db.begin_read()?;
            let mut out = Vec::new();
            for (name, def) in [
                ("run_dict", runs::RUN_DICT),
                ("run_head", runs::RUN_HEAD),
                ("run_rev", runs::RUN_REV),
                ("run_payload", runs::RUN_PAYLOAD),
                ("run_file", runs::RUN_FILE),
                ("run_catalog", runs::RUN_CATALOG),
            ] {
                for item in read.open_table(def)?.iter()? {
                    let (k, v) = item?;
                    out.push((name.to_string(), k.value().to_vec(), v.value().to_vec()));
                }
            }
            for item in read.open_table(runs::RUN_BY_TIME)?.iter()? {
                let (k, _) = item?;
                out.push(("run_by_time".into(), k.value().to_vec(), Vec::new()));
            }
            Ok(out)
        })
        .unwrap()
}

#[test]
fn a_pass_stores_every_run_with_ids_identity_and_the_original_text() {
    let share = Share::new("runs-basic");
    share.thread("vm.lead", "thread:delegated-task:command%3Amcp%3Aabc");
    let path = share.run(
        "vm.lead",
        "r1",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("X-High"),
        Some("claude-code"),
        Some("review"),
    );
    share.run("vm.lead", "r2", 1, T0 + 2 * DAY, "qwen3.8-max", None, Some("omp"), None);
    share.run(
        "windows.solo",
        "r3",
        1,
        T0 + 3 * DAY,
        "google/gemini-4-argon-high",
        None,
        None,
        Some("build"),
    );
    let store = temp_dir("runs-basic-store");
    let engine = open(&store);
    let (scan, record) = pass(&engine, &share, T0 + 10 * DAY, 100, false);
    assert_eq!(scan["files"].as_array().unwrap().len(), 3);
    assert_eq!(record["recorded"], json!(3));
    let all = query(&engine, json!({}));
    assert_eq!(all.len(), 3);
    let sol = &all[0];
    assert_eq!(sol["file"], json!(path));
    assert_eq!(sol["doc"]["model"]["id"], json!("openai/gpt-6.1-sol"));
    assert_eq!(sol["doc"]["model"]["effort"], json!("xhigh"));
    assert_eq!(sol["identity"]["harness"], json!("codex"));
    assert_eq!(sol["identity"]["harnessSource"], json!("corrected"));
    assert_eq!(sol["identity"]["harnessRaw"], json!("claude-code"));
    assert_eq!(sol["identity"]["effortRaw"], json!("X-High"));
    assert_eq!(sol["identity"]["modelFamily"], json!("openai"));
    assert_eq!(sol["ids"]["computer"], json!("ubuntu"));
    assert_eq!(sol["ids"]["machine"], json!("vm"));
    assert_eq!(
        sol["ids"]["t3ThreadId"]["value"],
        json!("thread:delegated-task:command%3Amcp%3Aabc")
    );
    assert_eq!(sol["ids"]["t3ThreadId"]["confidence"], json!("inferred"));
    assert_eq!(
        sol["ids"]["t3TaskId"]["value"],
        json!("node:delegated-task:command%3Ar1")
    );
    assert_eq!(
        sol["ids"]["projectId"],
        json!({ "source": "agent-report", "id": "proj" })
    );
    assert_eq!(sol["ids"]["accountKey"], Json::Null);
    let qwen = &all[1];
    assert_eq!(qwen["doc"]["model"]["id"], json!("alibaba/qwen3.8-max"));
    assert_eq!(qwen["doc"]["model"]["effort"], Json::Null);
    let gemini = &all[2];
    assert_eq!(gemini["doc"]["model"]["id"], json!("google/gemini-4-argon"));
    assert_eq!(gemini["doc"]["model"]["effort"], json!("high"));
    assert_eq!(gemini["identity"]["harness"], json!("antigravity"));
    assert_eq!(gemini["ids"]["computer"], json!("windows"));
    let original = call(&engine, "runOriginal", json!({ "runId": "vm.lead--r1" }));
    assert_eq!(
        original.as_str().unwrap(),
        fs::read_to_string(share.root.join("v1").join(&path)).unwrap()
    );
    let status = call(&engine, "runsStatus", json!({}));
    assert_eq!(status["runs"], json!(3));
    assert!(status["catalogHash"].as_str().unwrap().len() == 64);
}

#[test]
fn ingest_is_idempotent_and_dedupes_by_run_id_and_content() {
    let share = Share::new("runs-idem");
    share.run(
        "vm.lead",
        "r1",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    let store = temp_dir("runs-idem-store");
    let engine = open(&store);
    pass(&engine, &share, T0 + 10 * DAY, 100, false);
    let after_first = ledger_last(&engine);
    let tables = dump(&engine);
    let (scan, record) = pass(&engine, &share, T0 + 11 * DAY, 100, true);
    assert_eq!(
        scan["files"].as_array().unwrap().len(),
        0,
        "unchanged files are not read again"
    );
    assert_eq!(record["recorded"], json!(0));
    assert_eq!(ledger_last(&engine), after_first);
    assert_eq!(dump(&engine), tables);
    let text = fs::read_to_string(
        share
            .root
            .join("v1/writers/vm.lead/runs")
            .join(&iso(T0 + DAY)[..10])
            .join("vm.lead--r1.json"),
    )
    .unwrap();
    let path = format!("writers/vm.lead/runs/{}/vm.lead--r1.json", &iso(T0 + DAY)[..10]);
    let twice = call(
        &engine,
        "runsRecord",
        json!({ "files": [
        { "path": path, "text": text, "size": text.len(), "mtimeMs": 1 },
        { "path": path, "text": text, "size": text.len(), "mtimeMs": 1 },
    ], "nowMs": T0 + 12 * DAY }),
    );
    assert_eq!(twice["recorded"], json!(0));
    assert_eq!(twice["known"], json!(2));
    assert_eq!(ledger_last(&engine), after_first);
    let copy = format!("writers/vm.lead/runs/{}/vm.lead--r1.json", &iso(T0 + 2 * DAY)[..10]);
    let copied = call(
        &engine,
        "runsRecord",
        json!({ "files": [{ "path": copy, "text": text, "size": text.len(), "mtimeMs": 2 }], "nowMs": T0 + 12 * DAY }),
    );
    assert_eq!(copied["recorded"], json!(0));
    assert_eq!(call(&engine, "runsStatus", json!({}))["revisions"], json!(1));
    assert_eq!(call(&engine, "runsStatus", json!({}))["files"], json!(2));
}

#[test]
fn a_newer_seq_wins_across_day_folders_and_every_revision_is_kept() {
    let share = Share::new("runs-seq");
    share.run(
        "vm.lead",
        "r1",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    let store = temp_dir("runs-seq-store");
    let engine = open(&store);
    pass(&engine, &share, T0 + 10 * DAY, 100, false);
    share.run(
        "vm.lead",
        "r1",
        2,
        T0 + 2 * DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    pass(&engine, &share, T0 + 11 * DAY, 100, false);
    let all = query(&engine, json!({}));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["doc"]["seq"], json!(2));
    assert_eq!(all[0]["doc"]["model"]["effort"], json!("max"));
    let history = call(&engine, "runHistory", json!({ "runId": "vm.lead--r1" }));
    assert_eq!(history.as_array().unwrap().len(), 2);
    let old = history[0]["sha256"].as_str().unwrap().to_string();
    let original = call(&engine, "runOriginal", json!({ "runId": "vm.lead--r1", "sha256": old }));
    assert!(original.as_str().unwrap().contains("\"high\""));
    pass(&engine, &share, T0 + 12 * DAY, 100, true);
    assert_eq!(query(&engine, json!({}))[0]["doc"]["seq"], json!(2));
    assert_eq!(query(&engine, json!({ "toMs": T0 + DAY + 1 })).len(), 0);
}

#[test]
fn backfill_reads_everything_in_passes_with_no_cap() {
    let share = Share::new("runs-backfill");
    let n = 2_000u64;
    for i in 0..n {
        let writer = format!("vm.w{}", i % 37);
        share.run(
            &writer,
            &format!("r{i}"),
            1,
            T0 + (i % 40) * DAY + i,
            "claude-opus-5-5",
            Some("xhigh"),
            Some("claude-code"),
            Some("build"),
        );
    }
    let store = temp_dir("runs-backfill-store");
    let engine = open(&store);
    let mut passes = 0;
    loop {
        let (scan, record) = pass(&engine, &share, T0 + 50 * DAY, 300, false);
        passes += 1;
        assert!(record["recorded"].as_u64().unwrap() <= 300);
        if !scan["more"].as_bool().unwrap() {
            break;
        }
        assert!(passes < 20, "backfill must finish");
    }
    assert!(passes >= 7, "a budget of 300 needs at least 7 passes for 2,000 files");
    let status = call(&engine, "runsStatus", json!({}));
    assert_eq!(status["runs"], json!(n));
    let mut seen = 0;
    let mut cursor = Json::Null;
    loop {
        let page = call(&engine, "runsQuery", json!({ "limit": 450, "after": cursor }));
        seen += page["runs"].as_array().unwrap().len();
        cursor = page["next"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(seen as u64, n);
    assert!(status["payloadBlocks"]["compressed"].as_u64().unwrap() >= 60);
}

#[cfg(unix)]
#[test]
fn an_unreadable_writer_runs_folder_is_named_and_a_missing_one_is_not() {
    use std::os::unix::fs::PermissionsExt;
    let share = Share::new("runs-sb3-folder");
    share.run(
        "vm.lead",
        "r1",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    share.thread("mac.reviews", "thread:delegated-task:command%3Areview%3A1");
    let store = temp_dir("runs-sb3-folder-store");
    let engine = open(&store);
    let named = |scan: &Json| -> Vec<String> {
        scan["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["file"].as_str().unwrap().to_string())
            .collect()
    };
    let (scan, _) = pass(&engine, &share, T0 + 10 * DAY, 100, true);
    assert!(
        named(&scan).is_empty(),
        "a writer with no runs folder is not a problem: {}",
        scan["problems"]
    );
    let runs = share.root.join("v1/writers/vm.lead/runs");
    let original = fs::metadata(&runs).unwrap().permissions();
    fs::set_permissions(&runs, fs::Permissions::from_mode(0o000)).unwrap();
    let (scan, _) = pass(&engine, &share, T0 + 11 * DAY, 100, true);
    fs::set_permissions(&runs, original).unwrap();
    assert_eq!(
        named(&scan),
        vec!["writers/vm.lead/runs".to_string()],
        "the unlistable folder is named: {}",
        scan["problems"]
    );
    assert_eq!(scan["problems"][0]["reason"], json!("folder could not be listed"));
    assert_eq!(query(&engine, json!({})).len(), 1);
    let (scan, _) = pass(&engine, &share, T0 + 12 * DAY, 100, true);
    assert_eq!(scan["state"], json!("ok"));
}

#[test]
fn runs_are_kept_forever_and_a_rebuild_gives_the_same_tables() {
    let share = Share::new("runs-forever");
    for i in 0..70u64 {
        share.run(
            "vm.lead",
            &format!("r{i}"),
            1,
            T0 + i * 3_600_000,
            "gpt-6.1-sol",
            Some("max"),
            Some("codex"),
            Some("review"),
        );
    }
    let store = temp_dir("runs-forever-store");
    let tables;
    {
        let engine = open(&store);
        pass(&engine, &share, T0 + DAY, 1000, false);
        call(
            &engine,
            "maintain",
            json!({ "nowMs": T0 + 3650 * DAY, "compact": true }),
        );
        assert_eq!(call(&engine, "runsStatus", json!({}))["runs"], json!(70));
        assert_eq!(query(&engine, json!({})).len(), 70);
        tables = dump(&engine);
        engine.close().unwrap();
    }
    fs::remove_file(store.join("aac.redb")).unwrap();
    let engine = open(&store);
    assert_eq!(dump(&engine), tables);
}

#[test]
fn a_new_alias_rekeys_only_the_affected_runs_and_keeps_the_earlier_identity() {
    let share = Share::new("runs-rekey");
    share.run(
        "vm.lead",
        "r1",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    share.run(
        "vm.lead",
        "r2",
        1,
        T0 + 2 * DAY,
        "sol-preview",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    let store = temp_dir("runs-rekey-store");
    let engine = open(&store);
    let (_, first) = pass(&engine, &share, T0 + 10 * DAY, 100, false);
    let audit = call(&engine, "runsAudit", json!({}));
    assert_eq!(audit["unmapped"], json!([{ "modelRaw": "sol-preview", "runs": 1 }]));
    share.set_aliases(&[("sol-preview", "openai/gpt-6.1-sol")]);
    let (_, second) = pass(&engine, &share, T0 + 11 * DAY, 100, false);
    assert_eq!(second["catalogChanged"], json!(true));
    assert_eq!(second["rekeyed"], json!(1));
    assert_ne!(first["catalogHash"], second["catalogHash"]);
    let all = query(&engine, json!({}));
    assert_eq!(all[1]["doc"]["model"]["id"], json!("openai/gpt-6.1-sol"));
    assert_eq!(all[1]["identity"]["modelCatalogHash"], second["catalogHash"]);
    assert_eq!(all[0]["identity"]["modelCatalogHash"], first["catalogHash"]);
    fs::write(share.root.join("v1/catalog/model-aliases.json"), "{ broken").unwrap();
    let (_, third) = pass(&engine, &share, T0 + 12 * DAY, 100, false);
    assert_eq!(third["catalogChanged"], json!(false));
    assert_eq!(third["rekeyed"], json!(0));
    engine.close().unwrap();
    drop(engine);
    fs::remove_file(store.join("aac.redb")).unwrap();
    let engine = open(&store);
    assert_eq!(
        query(&engine, json!({}))[1]["doc"]["model"]["id"],
        json!("openai/gpt-6.1-sol")
    );
}

#[test]
fn queries_filter_by_date_source_and_task_type() {
    let share = Share::new("runs-filter");
    share.run(
        "vm.lead",
        "a",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    share.run(
        "vm.lead",
        "b",
        1,
        T0 + 5 * DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("review"),
    );
    share.run(
        "vm.lead",
        "c",
        1,
        T0 + 9 * DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("review"),
    );
    let path = share.run(
        "vm.lead",
        "d",
        1,
        T0 + 9 * DAY + 1,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("review"),
    );
    let file = share.root.join("v1").join(&path);
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("\"observed\"", "\"benchmark\"");
    fs::write(&file, text).unwrap();
    let store = temp_dir("runs-filter-store");
    let engine = open(&store);
    pass(&engine, &share, T0 + 20 * DAY, 100, false);
    let ids = |args: Json| -> Vec<String> {
        query(&engine, args)
            .iter()
            .map(|r| r["doc"]["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        ids(json!({ "fromMs": T0 + 2 * DAY, "toMs": T0 + 8 * DAY })),
        vec!["vm.lead--b"]
    );
    assert_eq!(
        ids(json!({ "taskType": "review", "source": "observed" })),
        vec!["vm.lead--b", "vm.lead--c"]
    );
    assert_eq!(ids(json!({ "source": "benchmark" })), vec!["vm.lead--d"]);
    assert_eq!(ids(json!({ "taskType": "no-such-type" })), Vec::<String>::new());
    assert_eq!(
        ids(json!({ "fromMs": T0 + 30 * DAY, "toMs": T0 })),
        Vec::<String>::new()
    );
    assert_eq!(
        ids(json!({ "reviewsOnly": true })),
        Vec::<String>::new(),
        "no run here has a review block"
    );
}

#[test]
fn refused_files_are_recorded_once_and_named() {
    let share = Share::new("runs-refused");
    share.run(
        "vm.lead",
        "ok",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        None,
        Some("codex"),
        Some("build"),
    );
    let dir = share.root.join("v1/writers/vm.lead/runs").join(&iso(T0 + DAY)[..10]);
    fs::write(dir.join("vm.lead--bad.json"), "{\"schema\":\"agent-reports/run@1\"}").unwrap();
    fs::write(dir.join("vm.lead--big.json"), "x".repeat(40 * 1024)).unwrap();
    let store = temp_dir("runs-refused-store");
    let engine = open(&store);
    let (_, record) = pass(&engine, &share, T0 + 10 * DAY, 100, false);
    assert_eq!(record["recorded"], json!(1));
    assert_eq!(record["refused"], json!(2));
    let refused = call(&engine, "runsRefused", json!({}));
    let reasons: Vec<&str> = refused
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["reason"].as_str().unwrap())
        .collect();
    assert!(reasons.contains(&"larger than the 32 KB cap"));
    assert!(reasons.contains(&"writer does not match its folder"));
    let before = ledger_last(&engine);
    let (scan, again) = pass(&engine, &share, T0 + 11 * DAY, 100, true);
    assert_eq!(
        scan["files"].as_array().unwrap().len(),
        0,
        "a refused file is not read again until it changes"
    );
    assert_eq!(again["refused"], json!(0));
    assert_eq!(ledger_last(&engine), before);
}

#[test]
fn identity_table_orders_families_and_efforts() {
    let share = Share::new("runs-identity");
    let store = temp_dir("runs-identity-store");
    let engine = open(&store);
    pass(&engine, &share, T0, 100, false);
    let table = call(&engine, "runsIdentity", json!({}));
    let families: Vec<&str> = table["families"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(families, vec!["anthropic", "openai", "google", "qwen"]);
    assert_eq!(table["models"]["openai/gpt-6.1-sol"]["family"], json!("openai"));
    assert_eq!(table["efforts"][5], json!("xhigh"));
}

const WITNESS: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123";

fn store_holds(dir: &Path, needle: &[u8]) -> Vec<String> {
    let mut hits = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        for entry in fs::read_dir(&at).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let mut bytes = fs::read(&path).unwrap();
            if path.extension().is_some_and(|e| e == "zst") {
                bytes = zstd::stream::decode_all(bytes.as_slice()).unwrap();
            }
            if bytes.windows(needle.len()).any(|w| w == needle) {
                hits.push(path.display().to_string());
            }
        }
    }
    hits
}

#[test]
fn a_refused_file_keeps_no_name_and_no_credential_reaches_the_db_or_the_ledger() {
    let share = Share::new("runs-h1");
    let day = &iso(T0 + DAY)[..10];
    let dir = share.root.join("v1/writers/vm.lead/runs").join(day);
    fs::create_dir_all(&dir).unwrap();
    let mut doc = json!({
        "schema": "agent-reports/run@1", "id": format!("vm.lead--{WITNESS}"), "writer": "vm.lead", "seq": 1,
        "writtenAt": iso(T0 + DAY), "source": "observed",
        "task": { "id": "t", "type": "build", "title": "plain" },
        "model": { "id": "gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + DAY), "outcome": "done"
    });
    fs::write(dir.join(format!("{WITNESS}.json")), doc.to_string()).unwrap();
    doc["id"] = json!("vm.lead--plain-1");
    doc["task"]["title"] = json!(format!("uses {WITNESS}"));
    fs::write(dir.join("vm.lead--plain-1.json"), doc.to_string()).unwrap();
    share.run(
        "vm.lead",
        "ok-1",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    let store = temp_dir("runs-h1-store");
    {
        let engine = open(&store);
        let (_, record) = pass(&engine, &share, T0 + 10 * DAY, 100, true);
        assert_eq!(
            (record["recorded"].as_u64(), record["refused"].as_u64()),
            (Some(1), Some(2))
        );
        let refused = call(&engine, "runsRefused", json!({}));
        assert!(!refused.to_string().contains(WITNESS), "{refused}");
        let rows = refused.as_array().unwrap();
        assert!(
            rows.iter()
                .all(|r| r.get("writer").is_none() && r["pathHash"].as_str().unwrap().len() == 32)
        );
        let reasons: Vec<&str> = rows.iter().map(|r| r["reason"].as_str().unwrap()).collect();
        assert!(reasons.contains(&"refused: its file name looks like a credential"));
        assert!(reasons.contains(&"refused: it contains what looks like a credential"));
        let (scan, again) = pass(&engine, &share, T0 + 11 * DAY, 100, true);
        assert_eq!(scan["files"].as_array().unwrap().len(), 0);
        assert_eq!(again["refused"], json!(0));
        call(&engine, "maintain", json!({ "nowMs": T0 + 12 * DAY }));
        engine.close().unwrap();
    }
    assert_eq!(
        store_holds(&store, WITNESS.as_bytes()),
        Vec::<String>::new(),
        "after sealing and close"
    );
    {
        let engine = open(&store);
        assert!(!call(&engine, "runsRefused", json!({})).to_string().contains(WITNESS));
        engine.close().unwrap();
    }
    fs::remove_file(store.join("aac.redb")).unwrap();
    {
        let engine = open(&store);
        assert_eq!(call(&engine, "runsRefused", json!({})).as_array().unwrap().len(), 2);
        engine.close().unwrap();
    }
    assert_eq!(
        store_holds(&store, WITNESS.as_bytes()),
        Vec::<String>::new(),
        "after a rebuild"
    );
    assert!(!store_holds(&share.root, WITNESS.as_bytes()).is_empty());
}

#[test]
fn a_sequence_past_u32_keeps_the_highest_correction() {
    let share = Share::new("runs-m1");
    let store = temp_dir("runs-m1-store");
    let big = 1u64 << 32;
    let engine = open(&store);
    share.run(
        "vm.lead",
        "r1",
        big + 1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    pass(&engine, &share, T0 + 10 * DAY, 100, false);
    let path = share.run(
        "vm.lead",
        "r1",
        big,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    let file = share.root.join("v1").join(&path);
    let text = fs::read_to_string(&file).unwrap().replace("\"done\"", "\"failed\"");
    fs::write(&file, text).unwrap();
    pass(&engine, &share, T0 + 11 * DAY, 100, true);
    let winner = |engine: &Engine| {
        let all = query(engine, json!({}));
        assert_eq!(all.len(), 1);
        (
            all[0]["doc"]["seq"].as_u64().unwrap(),
            all[0]["doc"]["outcome"].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(winner(&engine), (big + 1, "done".to_string()));
    let history = call(&engine, "runHistory", json!({ "runId": "vm.lead--r1" }));
    let seqs: Vec<u64> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, vec![big + 1, big]);
    engine.close().unwrap();
    drop(engine);
    let engine = open(&store);
    assert_eq!(winner(&engine), (big + 1, "done".to_string()), "after reopen");
    engine.close().unwrap();
    drop(engine);
    fs::remove_file(store.join("aac.redb")).unwrap();
    let engine = open(&store);
    assert_eq!(winner(&engine), (big + 1, "done".to_string()), "after a rebuild");
}

#[test]
fn a_copy_at_a_greater_path_keeps_the_typescript_winner() {
    let share = Share::new("runs-m2");
    let store = temp_dir("runs-m2-store");
    let engine = open(&store);
    let write = |ended: u64, outcome: &str| -> String {
        let path = share.run(
            "vm.lead",
            "r1",
            1,
            ended,
            "gpt-6.1-sol",
            Some("max"),
            Some("codex"),
            Some("build"),
        );
        let file = share.root.join("v1").join(&path);
        let doc = fs::read_to_string(&file)
            .unwrap()
            .replace(&iso(ended), &iso(T0 + DAY))
            .replace("\"done\"", &format!("\"{outcome}\""));
        fs::write(&file, doc).unwrap();
        path
    };
    let first = write(T0 + DAY, "done");
    pass(&engine, &share, T0 + 10 * DAY, 100, false);
    let later = first.replace(&iso(T0 + DAY)[..10], &iso(T0 + 3 * DAY)[..10]);
    let later_file = share.root.join("v1").join(&later);
    fs::create_dir_all(later_file.parent().unwrap()).unwrap();
    fs::copy(share.root.join("v1").join(&first), &later_file).unwrap();
    let (_, copy) = pass(&engine, &share, T0 + 11 * DAY, 100, false);
    assert_eq!((copy["recorded"].as_u64(), copy["known"].as_u64()), (Some(0), Some(1)));
    let middle = write(T0 + 2 * DAY, "failed");
    pass(&engine, &share, T0 + 12 * DAY, 100, false);
    assert!(first < middle && middle < later);
    let winner = |engine: &Engine| {
        let all = query(engine, json!({}));
        assert_eq!(all.len(), 1);
        (
            all[0]["file"].as_str().unwrap().to_string(),
            all[0]["doc"]["outcome"].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(winner(&engine), (later.clone(), "done".to_string()));
    assert_eq!(call(&engine, "runsStatus", json!({}))["revisions"], json!(2));
    engine.close().unwrap();
    drop(engine);
    fs::remove_file(store.join("aac.redb")).unwrap();
    let engine = open(&store);
    assert_eq!(winner(&engine), (later.clone(), "done".to_string()), "after a rebuild");
    let fresh = temp_dir("runs-m2-fresh");
    let other = open(&fresh);
    pass(&other, &share, T0 + 13 * DAY, 100, true);
    assert_eq!(winner(&other), (later, "done".to_string()), "fresh ingest");
}

#[test]
fn a_refusal_reason_never_quotes_the_writer_folder() {
    let share = Share::new("runs-reason");
    let day = &iso(T0 + DAY)[..10];
    let dir = share.root.join("v1/writers/vm.lead/runs").join(day);
    fs::create_dir_all(&dir).unwrap();
    let doc = json!({
        "schema": "agent-reports/run@1", "id": "vm.other--x", "writer": "vm.lead", "seq": 1,
        "writtenAt": iso(T0 + DAY), "source": "observed",
        "task": { "id": "t", "type": "build", "title": "plain" },
        "model": { "id": "gpt-6.1-sol" }, "endedAt": iso(T0 + DAY), "outcome": "done"
    });
    fs::write(dir.join("vm.lead--x.json"), doc.to_string()).unwrap();
    let store = temp_dir("runs-reason-store");
    let engine = open(&store);
    pass(&engine, &share, T0 + 10 * DAY, 100, true);
    let refused = call(&engine, "runsRefused", json!({}));
    assert_eq!(
        refused[0]["reason"],
        json!("id does not name its writer: it must start with \"<writer>--\"")
    );
    assert!(refused[0].get("writer").is_none());
    call(&engine, "maintain", json!({ "nowMs": T0 + 12 * DAY }));
    engine.close().unwrap();
    drop(engine);
    assert!(store_holds(&store, b"vm.lead").is_empty());
}

const WRITER_KEY: &str = "sk-abcdefghijklmnopqrstuvwx";
const USERINFO: &str = "synthetic-password123";
const BASIC: &str = "c3ludGhldGljOnBhc3N3b3JkMTIz";

#[test]
fn the_shared_policy_keeps_the_recheck_witnesses_out_of_the_db_and_the_ledger() {
    let share = Share::new("runs-h2");
    let writer_key = format!("vm.{WRITER_KEY}");
    share.run(
        &writer_key,
        "a",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    share.thread(&writer_key, "thread-plain-0");
    let path = share.run(
        "vm.synthetic",
        "url",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    let file = share.root.join("v1").join(&path);
    let mut doc: Json = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    doc["task"]["title"] = json!(format!("https://agent:{USERINFO}@localhost/path"));
    fs::write(&file, doc.to_string()).unwrap();
    share.thread("vm.synthetic", &format!("Basic {BASIC}"));
    share.run(
        "vm.synthetic",
        "clean",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    share.thread("vm.plain", "thread-plain-1");
    share.run(
        "vm.plain",
        "clean",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    let needles = [WRITER_KEY, USERINFO, BASIC];
    let store = temp_dir("runs-h2-store");
    {
        let engine = open(&store);
        let (scan, record) = pass(&engine, &share, T0 + 10 * DAY, 100, true);
        assert_eq!(scan["files"].as_array().unwrap().len(), 4);
        assert_eq!(scan["threads"].as_object().unwrap().len(), 3);
        assert_eq!(
            (record["recorded"].as_u64(), record["refused"].as_u64()),
            (Some(2), Some(2)),
            "{record}"
        );
        let runs = query(&engine, json!({}));
        let thread_of = |writer: &str| {
            runs.iter()
                .find(|r| r["doc"]["writer"] == json!(writer))
                .map(|r| r["ids"]["t3ThreadId"].clone())
                .unwrap()
        };
        assert_eq!(thread_of("vm.synthetic"), Json::Null);
        assert_eq!(thread_of("vm.plain")["value"], json!("thread-plain-1"));
        let refused = call(&engine, "runsRefused", json!({}));
        let reasons: Vec<&str> = refused
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["reason"].as_str().unwrap())
            .collect();
        assert!(
            reasons.contains(&"refused: its file name looks like a credential"),
            "{refused}"
        );
        assert!(
            reasons.contains(&"refused: it contains what looks like a credential"),
            "{refused}"
        );
        for needle in needles {
            assert!(!json!([runs, refused]).to_string().contains(needle), "{needle}");
        }
        call(&engine, "maintain", json!({ "nowMs": T0 + 12 * DAY }));
        engine.close().unwrap();
    }
    for needle in needles {
        assert_eq!(
            store_holds(&store, needle.as_bytes()),
            Vec::<String>::new(),
            "{needle} after sealing"
        );
    }
    {
        let engine = open(&store);
        assert_eq!(query(&engine, json!({})).len(), 2, "reopened");
        engine.close().unwrap();
    }
    fs::remove_file(store.join("aac.redb")).unwrap();
    {
        let engine = open(&store);
        let runs = query(&engine, json!({}));
        assert_eq!(runs.len(), 2, "replayed from the ledger");
        assert_eq!(call(&engine, "runsRefused", json!({})).as_array().unwrap().len(), 2);
        engine.close().unwrap();
    }
    for needle in needles {
        assert_eq!(
            store_holds(&store, needle.as_bytes()),
            Vec::<String>::new(),
            "{needle} after a rebuild"
        );
        assert!(
            !store_holds(&share.root, needle.as_bytes()).is_empty(),
            "{needle} in the share"
        );
    }
}

#[test]
fn a_catalog_text_the_policy_refuses_is_never_stored() {
    let share = Share::new("runs-h2-catalog");
    share.run(
        "vm.lead",
        "a",
        1,
        T0 + DAY,
        "gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    let store = temp_dir("runs-h2-catalog-store");
    let engine = open(&store);
    pass(&engine, &share, T0 + 10 * DAY, 100, true);
    let before = call(&engine, "runsStatus", json!({}))["catalogHash"].clone();
    let alias = format!("https://agent:{USERINFO}@localhost/model");
    share.set_aliases(&[(alias.as_str(), "openai/gpt-6.1-sol")]);
    let (_, record) = pass(&engine, &share, T0 + 11 * DAY, 100, true);
    assert_eq!(record["catalogChanged"], json!(false), "{record}");
    assert_eq!(call(&engine, "runsStatus", json!({}))["catalogHash"], before);
    call(&engine, "maintain", json!({ "nowMs": T0 + 12 * DAY }));
    engine.close().unwrap();
    drop(engine);
    assert_eq!(store_holds(&store, USERINFO.as_bytes()), Vec::<String>::new());
}

#[test]
fn correction_fixture_resolves_before_native_query_filters() {
    let fixture: Json = serde_json::from_str(include_str!("../../../tests/fixtures/run-corrections.json")).unwrap();
    let share = Share::new("run-corrections-share");
    for doc in fixture["runs"].as_array().unwrap() {
        let dir = share
            .root
            .join("v1/writers")
            .join(doc["writer"].as_str().unwrap())
            .join("runs/2026-11-06");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{}.json", doc["id"].as_str().unwrap())),
            doc.to_string(),
        )
        .unwrap();
    }
    let db = temp_dir("run-corrections-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + 10 * DAY, 1000, true);
    let mut ids: Vec<_> = query(&engine, json!({}))
        .iter()
        .map(|r| r["doc"]["id"].clone())
        .collect();
    ids.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    assert_eq!(json!(ids), fixture["ids"]);
    assert_eq!(call(&engine, "runsStatus", json!({}))["runs"], 7);
    assert_eq!(call(&engine, "runsAudit", json!({}))["runs"], 7);
    let page = call(&engine, "runsQuery", json!({"taskType":"build","limit":2}));
    assert_eq!(page["runs"].as_array().unwrap().len(), 2);
    assert_eq!(page["problems"].as_array().unwrap().len(), 5);
    let next = call(
        &engine,
        "runsQuery",
        json!({"taskType":"build","limit":2,"after":page["next"]}),
    );
    assert_eq!(next["runs"].as_array().unwrap().len(), 2);
    let before = query(&engine, json!({"toMs": T0 + 5 * DAY}));
    assert!(before.is_empty());
    let reviews = query(&engine, json!({"reviewsOnly":true}));
    assert_eq!(reviews.len(), 2);
    assert!(
        reviews
            .iter()
            .any(|r| r["doc"]["review"]["of"] == "vm.corrections--build-new")
    );
    let original = share.run(
        "vm.corrections",
        "filter-old",
        1,
        T0 + DAY,
        "openai/gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    let original = share.root.join("v1").join(original);
    let mut corrected: Json = serde_json::from_str(&fs::read_to_string(&original).unwrap()).unwrap();
    corrected["id"] = json!("vm.corrections--filter-new");
    corrected["corrects"] = json!("vm.corrections--filter-old");
    corrected["endedAt"] = json!(iso(T0 + 7 * DAY));
    corrected["writtenAt"] = json!(iso(T0 + 7 * DAY));
    corrected["task"]["type"] = json!("fix");
    fs::write(
        original.with_file_name("vm.corrections--filter-new.json"),
        corrected.to_string(),
    )
    .unwrap();
    pass(&engine, &share, T0 + 11 * DAY, 1000, true);
    assert!(
        query(&engine, json!({"toMs":T0 + 2 * DAY})).is_empty(),
        "a correction outside the date filter suppresses its original"
    );
    assert!(
        !query(&engine, json!({"taskType":"build"}))
            .iter()
            .any(|r| r["doc"]["id"] == "vm.corrections--filter-old")
    );
    assert_eq!(query(&engine, json!({"taskType":"fix"})).len(), 1);
    let receipts = call(&engine, "runsQuery", json!({"includeReceipts":true}));
    assert!(
        receipts["accepted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["doc"]["id"] == "vm.corrections--void")
    );
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn correction_history_resolves_once_across_five_pages_and_invalidates() {
    let share = Share::new("runcorr-cache-share");
    for i in 0..20_001 {
        share.run(
            "vm.probe",
            &format!("page-{i:05}"),
            1,
            T0 + DAY,
            "gpt-6.1-sol",
            Some("high"),
            Some("codex"),
            Some("build"),
        );
    }
    let first = share
        .root
        .join("v1/writers/vm.probe/runs/2026-11-02/vm.probe--page-00000.json");
    let mut correction: Json = serde_json::from_str(&fs::read_to_string(&first).unwrap()).unwrap();
    correction["id"] = json!("vm.probe--replacement");
    correction["corrects"] = json!("vm.probe--page-00000");
    fs::write(
        first.with_file_name("vm.probe--replacement.json"),
        correction.to_string(),
    )
    .unwrap();
    let db = temp_dir("runcorr-cache-store");
    let engine = std::sync::Arc::new(open(&db));
    loop {
        let (scan, _) = pass(&engine, &share, T0 + 3 * DAY, 30_000, true);
        if scan["more"] != true {
            break;
        }
    }
    assert_eq!(runs::correction_resolution_count(&engine), 0);
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let engine = std::sync::Arc::clone(&engine);
            std::thread::spawn(move || call(&engine, "runsQuery", json!({"limit":1})))
        })
        .collect();
    for reader in readers {
        assert_eq!(reader.join().unwrap()["runs"].as_array().unwrap().len(), 1);
    }
    assert_eq!(
        runs::correction_resolution_count(&engine),
        1,
        "concurrent cold queries share one resolution"
    );
    let mut after = Json::Null;
    let mut ids = std::collections::HashSet::new();
    let mut pages = 0;
    loop {
        let page = call(&engine, "runsQuery", json!({"after":after}));
        pages += 1;
        for row in page["runs"].as_array().unwrap() {
            assert!(ids.insert(row["doc"]["id"].as_str().unwrap().to_owned()));
        }
        after = page["next"].clone();
        if after.is_null() {
            break;
        }
    }
    assert_eq!(pages, 5);
    assert_eq!(ids.len(), 20_001);
    assert!(!ids.contains("vm.probe--page-00000"));
    assert!(ids.contains("vm.probe--replacement"));
    assert_eq!(
        runs::correction_resolution_count(&engine),
        1,
        "one resolution for all five pages"
    );
    call(&engine, "runsStatus", json!({}));
    call(&engine, "runsAudit", json!({}));
    query(&engine, json!({"taskType":"review"}));
    assert_eq!(
        runs::correction_resolution_count(&engine),
        1,
        "status, audit and filters reuse the same snapshot"
    );
    share.set_aliases(&[("probe-alias", "openai/gpt-6.1-sol")]);
    pass(&engine, &share, T0 + 4 * DAY, 30_000, true);
    query(&engine, json!({"limit":1}));
    assert_eq!(
        runs::correction_resolution_count(&engine),
        2,
        "catalog identity invalidates"
    );
    share.run(
        "vm.probe",
        "added",
        2,
        T0 + 5 * DAY,
        "gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    pass(&engine, &share, T0 + 6 * DAY, 30_000, true);
    query(&engine, json!({"limit":1}));
    assert_eq!(
        runs::correction_resolution_count(&engine),
        3,
        "new run generation invalidates"
    );
    engine.close().unwrap();
    assert!(
        runs::query(&engine, &runs::QueryArgs::default()).is_err(),
        "closed engine cannot serve a stale snapshot"
    );
    drop(engine);
    let reopened = open(&db);
    assert_eq!(runs::correction_resolution_count(&reopened), 0);
    query(&reopened, json!({"limit":1}));
    assert_eq!(
        runs::correction_resolution_count(&reopened),
        1,
        "reopen owns a fresh cache"
    );
    drop(reopened);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn native_store_keeps_nanosecond_newer_sol_correction() {
    let fixture: Json =
        serde_json::from_str(include_str!("../../../tests/fixtures/run-corrections-precision.json")).unwrap();
    let share = Share::new("runcorr-precision-share");
    let dir = share.root.join("v1/writers/vm.probe/runs/2026-11-06");
    fs::create_dir_all(&dir).unwrap();
    for doc in fixture["runs"].as_array().unwrap() {
        fs::write(
            dir.join(format!("{}.json", doc["id"].as_str().unwrap())),
            doc.to_string(),
        )
        .unwrap();
    }
    let db = temp_dir("runcorr-precision-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + 10 * DAY, 1000, true);
    let rows = query(&engine, json!({}));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["doc"]["id"], "vm.probe--a-newer");
    assert_eq!(rows[0]["doc"]["model"]["id"], "openai/gpt-6.1-sol");
    assert_eq!(rows[0]["doc"]["writtenAt"], "2026-11-06T16:00:00.0002Z");
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[allow(clippy::too_many_arguments)]
fn write_correction(
    share: &Share,
    writer: &str,
    local: &str,
    target: &str,
    ended: u64,
    model: &str,
    effort: &str,
    harness: &str,
) {
    let rel = share.run(
        writer,
        local,
        2,
        ended,
        model,
        Some(effort),
        Some(harness),
        Some("build"),
    );
    let path = share.root.join("v1").join(rel);
    let mut doc: Json = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    doc["corrects"] = json!(format!("{writer}--{target}"));
    fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
}

#[test]
fn every_page_names_its_snapshot_and_an_ingest_between_pages_changes_it() {
    let share = Share::new("runcorr-page-key");
    for i in 0..4u64 {
        share.run(
            "vm.probe",
            &format!("b{i}"),
            1,
            T0 + i * 1000,
            "openai/gpt-6.1-sol",
            Some("max"),
            Some("codex"),
            Some("build"),
        );
    }
    write_correction(
        &share,
        "vm.probe",
        "b3-fix",
        "b3",
        T0 + 3 * 1000,
        "openai/gpt-6.1-sol",
        "max",
        "codex",
    );
    let db = temp_dir("runcorr-page-key-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + DAY, 1000, true);
    let ids = |page: &Json| -> Vec<String> {
        page["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["doc"]["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let first = call(&engine, "runsQuery", json!({"limit":2}));
    assert_eq!(ids(&first), vec!["vm.probe--b0", "vm.probe--b1"]);
    assert_eq!(first["generation"], json!(runs::generation(&engine).unwrap()));
    assert_eq!(
        first["catalogHash"],
        call(&engine, "runsStatus", json!({}))["catalogHash"]
    );
    write_correction(
        &share,
        "vm.probe",
        "b0-fix",
        "b0",
        T0 + 5 * 1000,
        "anthropic/claude-opus-5-5",
        "high",
        "claude-code",
    );
    pass(&engine, &share, T0 + 2 * DAY, 1000, true);
    let second = call(&engine, "runsQuery", json!({"limit":2,"after":first["next"]}));
    assert!(
        second["generation"].as_u64().unwrap() > first["generation"].as_u64().unwrap(),
        "the later page names the new snapshot, not the cursor's"
    );
    let third = call(&engine, "runsQuery", json!({"limit":2,"after":second["next"]}));
    assert_eq!(third["generation"], second["generation"]);
    let mut mixed = ids(&first);
    mixed.extend(ids(&second));
    mixed.extend(ids(&third));
    assert!(
        mixed.contains(&"vm.probe--b0".to_owned()) && mixed.contains(&"vm.probe--b0-fix".to_owned()),
        "the race this key prevents: {mixed:?}"
    );
    let fresh = call(&engine, "runsQuery", json!({}));
    assert_eq!(
        ids(&fresh),
        vec!["vm.probe--b1", "vm.probe--b2", "vm.probe--b3-fix", "vm.probe--b0-fix"]
    );
    let mut restarted: Vec<String> = Vec::new();
    let mut after = Json::Null;
    let mut key = Json::Null;
    loop {
        let page = call(&engine, "runsQuery", json!({"limit":2,"after":after}));
        let page_key = json!([page["generation"], page["catalogHash"]]);
        if after.is_null() {
            key = page_key;
        } else if page_key != key {
            restarted.clear();
            after = Json::Null;
            continue;
        }
        restarted.extend(ids(&page));
        if page["next"].is_null() {
            break;
        }
        after = page["next"].clone();
    }
    assert_eq!(restarted, ids(&fresh));
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn uncorrected_pages_name_their_snapshot_too() {
    let share = Share::new("runcorr-raw-page-key");
    for i in 0..3u64 {
        share.run(
            "vm.probe",
            &format!("r{i}"),
            1,
            T0 + i * 1000,
            "openai/gpt-6.1-sol",
            Some("max"),
            Some("codex"),
            Some("build"),
        );
    }
    let db = temp_dir("runcorr-raw-page-key-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + DAY, 1000, true);
    let first = call(&engine, "runsQuery", json!({"limit":2}));
    assert_eq!(first["correctionsResolved"], Json::Null, "the raw indexed path");
    assert_eq!(first["generation"], json!(runs::generation(&engine).unwrap()));
    assert_eq!(
        first["catalogHash"],
        call(&engine, "runsStatus", json!({}))["catalogHash"]
    );
    share.run(
        "vm.probe",
        "r3",
        1,
        T0 + 3 * 1000,
        "openai/gpt-6.1-sol",
        Some("max"),
        Some("codex"),
        Some("build"),
    );
    pass(&engine, &share, T0 + 2 * DAY, 1000, true);
    let second = call(&engine, "runsQuery", json!({"limit":2,"after":first["next"]}));
    assert!(
        second["generation"].as_u64().unwrap() > first["generation"].as_u64().unwrap(),
        "a run recorded between pages moves the raw path's key too"
    );
    share.set_aliases(&[("raw-alias", "openai/gpt-6.1-sol")]);
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);
    let third = call(&engine, "runsQuery", json!({"limit":2}));
    assert_ne!(third["catalogHash"], first["catalogHash"]);
    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn scoreboard_aggregates_update_atomically_and_migrate_from_existing_runs() {
    use aac_store::scoreboard_agg::{self, ScoreboardFilter};

    let share = Share::new("sb-agg-lifecycle");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.agg/runs").join(day);
    fs::create_dir_all(&dir).unwrap();

    let rev_early = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--rev-1",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 60_000),
        "source": "observed",
        "task": { "id": "t-rev-1", "type": "review", "title": "Review target-1" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 60_000),
        "outcome": "done",
        "review": {
            "of": "vm.agg--target-1",
            "verdict": "pass",
            "findings": { "high": 0, "medium": 0, "low": 0 },
            "overturned": false,
            "disputed": false
        }
    });
    fs::write(dir.join("vm.agg--rev-1.json"), rev_early.to_string()).unwrap();

    let db = temp_dir("sb-agg-lifecycle-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);

    let target = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--target-1",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY),
        "source": "observed",
        "task": { "id": "t-1", "type": "build", "title": "Build 1", "size": { "tasks": 1 } },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY),
        "wallSeconds": 42,
        "outcome": "done",
        "cost": { "credits": 2.5, "usd": 0.4 }
    });
    fs::write(dir.join("vm.agg--target-1.json"), target.to_string()).unwrap();
    let target2 = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--target-2",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 1000),
        "source": "observed",
        "task": { "id": "t-2", "type": "build", "title": "Build 2" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 1000),
        "outcome": "failed"
    });
    let target2_fix = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--target-2-fix",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 2000),
        "source": "observed",
        "corrects": "vm.agg--target-2",
        "task": { "id": "t-2", "type": "build", "title": "Build 2 fixed" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 2000),
        "outcome": "done"
    });
    let target3 = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--target-3",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 3000),
        "source": "observed",
        "task": { "id": "t-3", "type": "build", "title": "Build 3" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 3000),
        "outcome": "done"
    });
    let target3_void = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--target-3-void",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 4000),
        "source": "observed",
        "corrects": "vm.agg--target-3",
        "void": { "reason": "duplicate" },
        "task": { "id": "t-3", "type": "build", "title": "Void 3" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 4000),
        "outcome": "done"
    });
    let bad_corr = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.agg--bad-corr",
        "writer": "vm.agg",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 5000),
        "source": "observed",
        "corrects": "vm.agg--missing-target",
        "task": { "id": "t-bad", "type": "build", "title": "Missing target" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 5000),
        "outcome": "done"
    });
    for (name, doc) in [
        ("vm.agg--target-2.json", target2),
        ("vm.agg--target-2-fix.json", target2_fix),
        ("vm.agg--target-3.json", target3),
        ("vm.agg--target-3-void.json", target3_void),
        ("vm.agg--bad-corr.json", bad_corr),
    ] {
        fs::write(dir.join(name), doc.to_string()).unwrap();
    }
    pass(&engine, &share, T0 + 4 * DAY, 1000, true);

    assert_eq!(call(&engine, "runsStatus", json!({}))["runs"], json!(3));
    let before = scoreboard_agg::read_for_scoreboard(
        &engine,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    assert_eq!(
        runs::correction_resolution_count(&engine),
        0,
        "status + aggregate read must never build ResolvedHistory"
    );
    assert!(before.used_precomputed_buckets);
    assert_eq!(before.effective_runs_total, 3);
    assert_eq!(before.correction_problems.len(), 1);
    assert_eq!(before.correction_problems[0].reason, "corrects names a missing run");
    let build_bucket = before
        .buckets
        .iter()
        .find(|(k, _)| k.task_type == "build")
        .expect("build bucket");
    assert_eq!(build_bucket.1.n, 2);
    assert_eq!(build_bucket.1.outcome_done, 2);
    assert_eq!(build_bucket.1.joined_reviews.len(), 1);
    assert_eq!(build_bucket.1.joined_reviews[0].review_id, "vm.agg--rev-1");

    engine
        .with_db(|db_ref| {
            let txn = aac_store::engine::begin(db_ref)?;
            scoreboard_agg::delete_tables(&txn)?;
            scoreboard_agg::create_tables(&txn)?;
            {
                let mut meta = txn.open_table(runs::RUN_META)?;
                meta.remove("sb_agg_version")?;
                meta.remove("sb_agg_seq")?;
                meta.remove("sb_agg_effective_count")?;
            }
            txn.commit()?;
            Ok(())
        })
        .unwrap();
    engine.close().unwrap();
    drop(engine);

    let migrated = open(&db);
    let after = scoreboard_agg::read_for_scoreboard(
        &migrated,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    assert_eq!(after.effective_runs_total, before.effective_runs_total);
    assert_eq!(
        after.buckets, before.buckets,
        "migrated buckets must match incremental buckets"
    );
    assert_eq!(after.correction_problems.len(), before.correction_problems.len());

    let seq_after = migrated
        .with_db(|db_ref| {
            let read = db_ref.begin_read()?;
            let meta = read.open_table(runs::RUN_META)?;
            let ver = meta
                .get("sb_agg_version")?
                .map(|v| String::from_utf8_lossy(v.value()).into_owned());
            let seq = meta
                .get("sb_agg_seq")?
                .map(|v| String::from_utf8_lossy(v.value()).into_owned());
            Ok((ver, seq))
        })
        .unwrap();
    let want_ver = scoreboard_agg::SB_AGG_VERSION.to_string();
    assert_eq!(seq_after.0.as_deref(), Some(want_ver.as_str()));
    assert_eq!(
        seq_after.1.as_deref().and_then(|s| s.parse::<u64>().ok()),
        Some(runs::generation(&migrated).unwrap())
    );
    migrated.close().unwrap();
    drop(migrated);

    let reopened = open(&db);
    let after2 = scoreboard_agg::read_for_scoreboard(
        &reopened,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    assert_eq!(after2.buckets, before.buckets);
    reopened.close().unwrap();
    drop(reopened);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn h1_removing_or_retargeting_correction_or_review_keeps_aggregate_in_sync() {
    use aac_store::scoreboard_agg::{self, ScoreboardFilter};

    let share = Share::new("sb-agg-h1");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.h1/runs").join(day);
    fs::create_dir_all(&dir).unwrap();
    let db = temp_dir("sb-agg-h1-store");
    let engine = open(&db);

    let make_build = |id: &str, seq: u64, ts_off: u64, corrects: Option<&str>| {
        let mut doc = json!({
            "schema": "agent-reports/run@1",
            "id": id,
            "writer": "vm.h1",
            "seq": seq,
            "writtenAt": iso(T0 + 2 * DAY + ts_off),
            "source": "observed",
            "task": { "id": format!("t-{id}"), "type": "build", "title": format!("Build {id}") },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
            "endedAt": iso(T0 + 2 * DAY + ts_off),
            "outcome": "done"
        });
        if let Some(target) = corrects {
            doc["corrects"] = json!(target);
        }
        doc
    };

    let assert_matches_full = |eng: &Engine, label: &str| {
        let resolved = runs::resolved_history_snapshot(eng).unwrap();
        let agg = scoreboard_agg::read_for_scoreboard(
            eng,
            &ScoreboardFilter::default(),
            &[],
            &std::collections::HashMap::new(),
        )
        .unwrap();
        let expected_eff = resolved.facts().len() as u64;
        assert_eq!(agg.effective_runs_total, expected_eff, "{label}: effective_runs_total");
        let bucket_n: u64 = agg.buckets.iter().map(|(_, b)| b.n).sum();
        assert_eq!(bucket_n, expected_eff, "{label}: sum of bucket n");
        let resolved_build_n = resolved
            .facts()
            .iter()
            .filter(|r| r.task_type.as_deref() == Some("build"))
            .count() as u64;
        let agg_build_n: u64 = agg
            .buckets
            .iter()
            .filter(|(k, _)| k.task_type == "build")
            .map(|(_, b)| b.n)
            .sum();
        assert_eq!(agg_build_n, resolved_build_n, "{label}: build bucket n");
    };

    fs::write(dir.join("a.json"), make_build("vm.h1--a", 1, 1000, None).to_string()).unwrap();
    fs::write(
        dir.join("b.json"),
        make_build("vm.h1--b", 1, 2000, Some("vm.h1--a")).to_string(),
    )
    .unwrap();
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);
    assert_matches_full(&engine, "after B corrects A");
    assert_eq!(call(&engine, "runsStatus", json!({}))["runs"], json!(1));

    fs::write(dir.join("b.json"), make_build("vm.h1--b", 2, 3000, None).to_string()).unwrap();
    pass(&engine, &share, T0 + 3 * DAY + 5000, 1000, true);
    assert_matches_full(&engine, "after removing corrects from B");
    assert_eq!(call(&engine, "runsStatus", json!({}))["runs"], json!(2));

    fs::write(dir.join("c.json"), make_build("vm.h1--c", 1, 4000, None).to_string()).unwrap();
    fs::write(
        dir.join("b.json"),
        make_build("vm.h1--b", 3, 5000, Some("vm.h1--c")).to_string(),
    )
    .unwrap();
    pass(&engine, &share, T0 + 3 * DAY + 10_000, 1000, true);
    assert_matches_full(&engine, "after retargeting B to correct C");
    assert_eq!(call(&engine, "runsStatus", json!({}))["runs"], json!(2));

    fs::write(dir.join("d.json"), make_build("vm.h1--d", 1, 6000, None).to_string()).unwrap();
    let make_rev = |seq: u64, ts_off: u64, target: &str| {
        json!({
            "schema": "agent-reports/run@1",
            "id": "vm.h1--rev",
            "writer": "vm.h1",
            "seq": seq,
            "writtenAt": iso(T0 + 2 * DAY + ts_off),
            "source": "observed",
            "task": { "id": "t-rev", "type": "review", "title": "Review" },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
            "endedAt": iso(T0 + 2 * DAY + ts_off),
            "outcome": "done",
            "review": {
                "of": target,
                "verdict": "pass",
                "findings": { "high": 0, "medium": 0, "low": 0 },
                "overturned": false,
                "disputed": false
            }
        })
    };
    fs::write(dir.join("rev.json"), make_rev(1, 7000, "vm.h1--c").to_string()).unwrap();
    pass(&engine, &share, T0 + 3 * DAY + 15_000, 1000, true);
    assert_matches_full(&engine, "after review targeting C in correction chain");

    fs::write(dir.join("rev.json"), make_rev(2, 8000, "vm.h1--d").to_string()).unwrap();
    pass(&engine, &share, T0 + 3 * DAY + 20_000, 1000, true);
    assert_matches_full(&engine, "after retargeting review off correction chain to D");
    let agg_after = scoreboard_agg::read_for_scoreboard(
        &engine,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    let build_bucket = agg_after
        .buckets
        .iter()
        .find(|(k, _)| k.task_type == "build")
        .expect("build bucket");
    assert_eq!(build_bucket.1.joined_reviews.len(), 1);
    assert_eq!(build_bucket.1.joined_reviews[0].target_id, "vm.h1--d");
    assert_eq!(build_bucket.1.joined_reviews[0].review_id, "vm.h1--rev");

    engine.close().unwrap();
    drop(engine);
    let reopened = open(&db);
    assert_matches_full(&reopened, "after reopen");
    reopened.close().unwrap();
    drop(reopened);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn h2_replay_after_rollback_with_pending_ledger_tail_rebuilds_aggregates() {
    use aac_store::scoreboard_agg::{self, ScoreboardFilter};
    use redb::ReadableTable;

    let share = Share::new("sb-agg-h2");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.h2/runs").join(day);
    fs::create_dir_all(&dir).unwrap();
    let db = temp_dir("sb-agg-h2-store");

    let write_run = |name: &str, id: &str, ts_off: u64| {
        let doc = json!({
            "schema": "agent-reports/run@1",
            "id": id,
            "writer": "vm.h2",
            "seq": 1,
            "writtenAt": iso(T0 + 2 * DAY + ts_off),
            "source": "observed",
            "task": { "id": format!("t-{id}"), "type": "build", "title": format!("Build {id}") },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
            "endedAt": iso(T0 + 2 * DAY + ts_off),
            "outcome": "done"
        });
        fs::write(dir.join(name), doc.to_string()).unwrap();
    };

    let engine = open(&db);
    write_run("a.json", "vm.h2--a", 1000);
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);

    let saved_after_a = engine
        .with_db(|db_ref| {
            let read = db_ref.begin_read()?;
            let dump_bytes =
                |def: redb::TableDefinition<&[u8], &[u8]>| -> aac_store::error::Result<Vec<(Vec<u8>, Vec<u8>)>> {
                    let t = read.open_table(def)?;
                    t.iter()?
                        .map(|i| {
                            let (k, v) = i?;
                            Ok((k.value().to_vec(), v.value().to_vec()))
                        })
                        .collect()
                };
            let dump_idx = |def: redb::TableDefinition<&[u8], ()>| -> aac_store::error::Result<Vec<Vec<u8>>> {
                let t = read.open_table(def)?;
                t.iter()?.map(|i| Ok(i?.0.value().to_vec())).collect()
            };
            let meta_tbl = read.open_table(runs::RUN_META)?;
            let mut sb_meta = Vec::new();
            for item in meta_tbl.iter()? {
                let (k, v) = item?;
                if k.value().starts_with("sb_agg_") {
                    sb_meta.push((k.value().to_string(), v.value().to_vec()));
                }
            }
            Ok((
                dump_bytes(scoreboard_agg::RUN_SB_FACT)?,
                dump_bytes(scoreboard_agg::RUN_SB_BUCKET)?,
                dump_bytes(scoreboard_agg::RUN_SB_CORRECTION_REFUSED)?,
                dump_idx(scoreboard_agg::RUN_SB_REVIEWS_BY_TARGET)?,
                dump_idx(scoreboard_agg::RUN_SB_CORRECTIONS)?,
                dump_idx(scoreboard_agg::RUN_SB_PATH_RUNS)?,
                dump_idx(scoreboard_agg::RUN_SB_BY_WRITER_DAY)?,
                sb_meta,
            ))
        })
        .unwrap();

    write_run("b.json", "vm.h2--b", 2000);
    pass(&engine, &share, T0 + 3 * DAY + 5000, 1000, true);
    engine
        .with_db(|db_ref| {
            let txn = aac_store::engine::begin(db_ref)?;
            scoreboard_agg::delete_tables(&txn)?;
            scoreboard_agg::create_tables(&txn)?;
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_FACT)?;
                for (k, v) in &saved_after_a.0 {
                    t.insert(k.as_slice(), v.as_slice())?;
                }
            }
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_BUCKET)?;
                for (k, v) in &saved_after_a.1 {
                    t.insert(k.as_slice(), v.as_slice())?;
                }
            }
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_CORRECTION_REFUSED)?;
                for (k, v) in &saved_after_a.2 {
                    t.insert(k.as_slice(), v.as_slice())?;
                }
            }
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_REVIEWS_BY_TARGET)?;
                for k in &saved_after_a.3 {
                    t.insert(k.as_slice(), ())?;
                }
            }
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_CORRECTIONS)?;
                for k in &saved_after_a.4 {
                    t.insert(k.as_slice(), ())?;
                }
            }
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_PATH_RUNS)?;
                for k in &saved_after_a.5 {
                    t.insert(k.as_slice(), ())?;
                }
            }
            {
                let mut t = txn.open_table(scoreboard_agg::RUN_SB_BY_WRITER_DAY)?;
                for k in &saved_after_a.6 {
                    t.insert(k.as_slice(), ())?;
                }
            }
            {
                let mut meta = txn.open_table(runs::RUN_META)?;
                let old_keys: Vec<String> = meta
                    .iter()?
                    .map(|i| Ok(i?.0.value().to_string()))
                    .collect::<aac_store::error::Result<_>>()?;
                for k in old_keys {
                    if k.starts_with("sb_agg_") {
                        meta.remove(k.as_str())?;
                    }
                }
                for (k, v) in &saved_after_a.7 {
                    meta.insert(k.as_str(), v.as_slice())?;
                }
            }
            txn.commit()?;
            Ok(())
        })
        .unwrap();
    engine.close().unwrap();
    drop(engine);

    let saved_redb = db.join("aac.redb.post-b-old-bin");
    fs::copy(db.join("aac.redb"), &saved_redb).unwrap();

    let engine2 = open(&db);
    write_run("c.json", "vm.h2--c", 3000);
    pass(&engine2, &share, T0 + 3 * DAY + 10_000, 1000, true);
    engine2.close().unwrap();
    drop(engine2);
    fs::rename(&saved_redb, db.join("aac.redb")).unwrap();

    let upgraded = open(&db);
    let agg = scoreboard_agg::read_for_scoreboard(
        &upgraded,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    let resolved = runs::resolved_history_snapshot(&upgraded).unwrap();
    assert_eq!(resolved.facts().len(), 3, "primary history has A, B, C");
    assert_eq!(
        agg.effective_runs_total, 3,
        "rebuilt aggregate after rollback + replay tail must include A, B, and C"
    );
    let build_n: u64 = agg.buckets.iter().map(|(_, b)| b.n).sum();
    assert_eq!(build_n, 3, "bucket count must include B, not omit it");

    upgraded
        .with_db(|db_ref| {
            let txn = aac_store::engine::begin(db_ref)?;
            txn.open_table(scoreboard_agg::RUN_SB_BUCKET)?;
            txn.delete_table(scoreboard_agg::RUN_SB_BUCKET)?;
            txn.open_table(scoreboard_agg::RUN_SB_BUCKET)?;
            txn.open_table(runs::RUN_META)?.insert(
                "sb_agg_head_digest",
                b"0000000000000000000000000000000000000000000000000000000000000000".as_slice(),
            )?;
            txn.commit()?;
            Ok(())
        })
        .unwrap();
    let repaired = scoreboard_agg::read_for_scoreboard(
        &upgraded,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    assert_eq!(repaired.effective_runs_total, 3);
    let repaired_n: u64 = repaired.buckets.iter().map(|(_, b)| b.n).sum();
    assert_eq!(repaired_n, 3, "pre-serve trust mismatch must trigger rebuild");

    upgraded
        .with_db(|db_ref| {
            const LEGACY_PATH: redb::TableDefinition<&[u8], &[u8]> = redb::TableDefinition::new("run_sb_path_hash");
            const LEGACY_MEMBERS: redb::TableDefinition<&[u8], ()> =
                redb::TableDefinition::new("run_sb_bucket_members");
            let txn = aac_store::engine::begin(db_ref)?;
            txn.open_table(LEGACY_PATH)?
                .insert([0u8; 16].as_slice(), [0u8; 4].as_slice())?;
            txn.open_table(LEGACY_MEMBERS)?.insert([0u8; 8].as_slice(), ())?;
            txn.open_table(runs::RUN_META)?
                .insert("sb_agg_version", b"1".as_slice())?;
            txn.commit()?;
            Ok(())
        })
        .unwrap();
    upgraded.close().unwrap();
    drop(upgraded);
    let migrated_v2 = open(&db);
    let agg_v2 = scoreboard_agg::read_for_scoreboard(
        &migrated_v2,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    assert_eq!(agg_v2.effective_runs_total, 3);
    assert_eq!(agg_v2.buckets.iter().map(|(_, b)| b.n).sum::<u64>(), 3);
    migrated_v2.close().unwrap();
    drop(migrated_v2);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn property_random_sequence_of_runs_corrections_reviews_refusals_matches_full_resolver() {
    use aac_store::scoreboard_agg::{self, ScoreboardFilter};
    use std::collections::{BTreeMap, BTreeSet};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn pick(&mut self, n: usize) -> usize {
            (self.next() as usize) % n
        }
    }

    let mut rng = Rng(0x5eed_cafe_beef_1234);
    let share = Share::new("sb-agg-prop");
    let writers = ["vm.p1", "vm.p2"];
    let models = ["openai/gpt-6.1-sol", "anthropic/claude-opus-5-5", "raw-alias"];
    let task_types = ["build", "test", "fix"];
    let day = &iso(T0 + 2 * DAY)[..10];
    for w in writers {
        fs::create_dir_all(share.root.join("v1/writers").join(w).join("runs").join(day)).unwrap();
    }

    let db = temp_dir("sb-agg-prop-store");
    let mut engine = open(&db);

    #[derive(Clone)]
    struct KnownRun {
        id: String,
        writer: String,
        path: String,
        seq: u64,
        ended_ms: u64,
        is_review: bool,
    }
    let mut known: Vec<KnownRun> = Vec::new();
    let mut next_id = 0usize;
    let mut clock = T0 + 3 * DAY;

    let assert_agg_equals_resolver = |eng: &Engine, step: usize| {
        let resolved = runs::resolved_history_snapshot(eng).unwrap();
        let all_rows = resolved.facts();
        let filters = [
            ("all", ScoreboardFilter::default()),
            (
                "observed",
                ScoreboardFilter {
                    source_benchmark: Some(false),
                    ..Default::default()
                },
            ),
            (
                "benchmark",
                ScoreboardFilter {
                    source_benchmark: Some(true),
                    ..Default::default()
                },
            ),
            (
                "build",
                ScoreboardFilter {
                    task_type: Some("build".to_string()),
                    ..Default::default()
                },
            ),
            (
                "review",
                ScoreboardFilter {
                    task_type: Some("review".to_string()),
                    ..Default::default()
                },
            ),
            (
                "narrow-window",
                ScoreboardFilter {
                    from_ms: Some(T0 + 2 * DAY + 100_000),
                    to_ms: Some(T0 + 2 * DAY + 500_000),
                    ..Default::default()
                },
            ),
        ];

        for (fname, filter) in &filters {
            let agg = scoreboard_agg::read_for_scoreboard(eng, filter, &[], &std::collections::HashMap::new()).unwrap();
            assert_eq!(
                agg.effective_runs_total,
                all_rows.len() as u64,
                "step {step} ({fname}): effective_runs_total"
            );

            let matched: Vec<_> = all_rows
                .iter()
                .filter(|r| {
                    filter.from_ms.is_none_or(|f| r.cursor.0 >= f)
                        && filter.to_ms.is_none_or(|t| r.cursor.0 <= t)
                        && filter.source_benchmark.is_none_or(|b| r.source.is_benchmark() == b)
                        && filter
                            .task_type
                            .as_deref()
                            .is_none_or(|tt| r.task_type.as_deref() == Some(tt))
                })
                .collect();

            let agg_n: u64 = agg.buckets.iter().map(|(_, b)| b.n).sum();
            assert_eq!(agg_n, matched.len() as u64, "step {step} ({fname}): filtered n");

            let res_done: u64 = matched.iter().filter(|r| &*r.outcome == "done").count() as u64;
            let agg_done: u64 = agg.buckets.iter().map(|(_, b)| b.outcome_done).sum();
            assert_eq!(agg_done, res_done, "step {step} ({fname}): done count");

            let mut matched_sorted: Vec<&runs::RunFact> = matched.iter().map(|r| r.as_ref()).collect();
            matched_sorted.sort_by(|a, b| a.cursor.0.cmp(&b.cursor.0).then_with(|| a.id.cmp(&b.id)));
            let matched_docs = runs::load_run_docs(eng, &matched_sorted).unwrap();
            let mut res_credits = 0.0f64;
            let mut res_credit_n = 0u64;
            for doc_opt in &matched_docs {
                if let Some(c) = doc_opt.as_ref().and_then(|d| d["cost"]["credits"].as_f64()) {
                    res_credits += c;
                    res_credit_n += 1;
                }
            }
            let mut agg_samples: Vec<_> = agg.buckets.iter().flat_map(|(_, b)| b.cost_samples.iter()).collect();
            agg_samples.sort_by(|a, b| a.cursor_ms.cmp(&b.cursor_ms).then_with(|| a.run_id.cmp(&b.run_id)));
            let mut agg_credits = 0.0f64;
            let mut agg_credit_n = 0u64;
            for s in agg_samples {
                if let Some(c) = s.cost.credits {
                    agg_credits += c;
                    agg_credit_n += 1;
                }
            }
            assert_eq!(agg_credit_n, res_credit_n, "step {step} ({fname}): credit n");
            assert_eq!(
                agg_credits.to_bits(),
                res_credits.to_bits(),
                "step {step} ({fname}): IEEE-754 credit sum mismatch ({agg_credits} vs {res_credits})"
            );

            let matched_ids: BTreeSet<&str> = matched.iter().map(|r| r.id.as_ref()).collect();
            let mut res_joins: BTreeMap<(String, String), usize> = BTreeMap::new();
            for r in all_rows {
                if let Some(target) = r.review().map(|rev| rev.of.as_ref())
                    && matched_ids.contains(target)
                {
                    *res_joins.entry((target.to_string(), r.id.to_string())).or_insert(0) += 1;
                }
            }
            let mut agg_joins: BTreeMap<(String, String), usize> = BTreeMap::new();
            for (_, b) in &agg.buckets {
                for jr in &b.joined_reviews {
                    *agg_joins
                        .entry((jr.target_id.clone(), jr.review_id.clone()))
                        .or_insert(0) += 1;
                }
            }
            assert_eq!(agg_joins, res_joins, "step {step} ({fname}): joined reviews");

            let res_probs: BTreeSet<(String, String)> = resolved
                .problems()
                .iter()
                .map(|p| {
                    (
                        p["file"].as_str().unwrap_or_default().to_string(),
                        p["reason"].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect();
            let agg_probs: BTreeSet<(String, String)> = agg
                .correction_problems
                .iter()
                .map(|p| (p.file.clone(), p.reason.clone()))
                .collect();
            assert_eq!(agg_probs, res_probs, "step {step} ({fname}): correction problems");

            let retained_by_hash: BTreeMap<String, String> = all_rows
                .iter()
                .map(|r| {
                    use sha2::{Digest, Sha256};
                    let d = Sha256::digest(format!("aac-run-path-v1:{}", r.file).as_bytes());
                    let h: String = d.iter().take(16).map(|b| format!("{b:02x}")).collect();
                    (h, r.file.to_string())
                })
                .collect();
            for rf in &agg.refused {
                assert_eq!(
                    rf.retained_file.as_deref(),
                    retained_by_hash.get(&rf.path_hash).map(String::as_str),
                    "step {step} ({fname}): refused retained_file for {}",
                    rf.path_hash
                );
            }
        }
    };

    for step in 0..70usize {
        clock += 2000;
        let op = if known.len() < 4 { 0 } else { rng.pick(10) };
        match op {
            0..=3 => {
                let w = writers[rng.pick(writers.len())];
                let id = format!("{w}--run-{next_id}");
                next_id += 1;
                let ended_ms = T0 + 2 * DAY + (rng.pick(800) as u64) * 1000;
                let source = if rng.pick(5) == 0 { "benchmark" } else { "observed" };
                let tt = task_types[rng.pick(task_types.len())];
                let model = models[rng.pick(models.len())];
                let outcome = if rng.pick(4) == 0 { "failed" } else { "done" };
                let path = format!("v1/writers/{w}/runs/{day}/{id}.json");
                let mut doc = json!({
                    "schema": "agent-reports/run@1",
                    "id": id,
                    "writer": w,
                    "seq": 1,
                    "writtenAt": iso(ended_ms),
                    "source": source,
                    "task": { "id": format!("t-{next_id}"), "type": tt, "title": "Prop", "size": { "tasks": 1 } },
                    "model": { "id": model, "provider": "openai", "harness": "codex", "effort": "high" },
                    "endedAt": iso(ended_ms),
                    "outcome": outcome,
                    "cost": { "credits": ((rng.pick(500) + 1) as f64) * 0.00015 }
                });
                if source == "benchmark" {
                    doc["benchmark"] = json!("bench-a");
                }
                fs::write(share.root.join(&path), doc.to_string()).unwrap();
                known.push(KnownRun {
                    id,
                    writer: w.to_string(),
                    path,
                    seq: 1,
                    ended_ms,
                    is_review: false,
                });
            }
            4 => {
                let w = writers[rng.pick(writers.len())];
                let id = format!("{w}--rev-{next_id}");
                next_id += 1;
                let target_id = if rng.pick(4) == 0 {
                    format!("{w}--run-{}", next_id + 1)
                } else {
                    known[rng.pick(known.len())].id.clone()
                };
                let ended_ms = T0 + 2 * DAY + (rng.pick(800) as u64) * 1000 + 500;
                let path = format!("v1/writers/{w}/runs/{day}/{id}.json");
                let doc = json!({
                    "schema": "agent-reports/run@1",
                    "id": id,
                    "writer": w,
                    "seq": 1,
                    "writtenAt": iso(ended_ms),
                    "source": "observed",
                    "task": { "id": format!("tr-{next_id}"), "type": "review", "title": "Rev" },
                    "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
                    "endedAt": iso(ended_ms),
                    "outcome": "done",
                    "review": {
                        "of": target_id,
                        "verdict": if rng.pick(3) == 0 { "fail" } else { "pass" },
                        "findings": { "high": 0, "medium": 0, "low": 0 },
                        "overturned": rng.pick(4) == 0,
                        "disputed": rng.pick(5) == 0
                    }
                });
                fs::write(share.root.join(&path), doc.to_string()).unwrap();
                known.push(KnownRun {
                    id,
                    writer: w.to_string(),
                    path,
                    seq: 1,
                    ended_ms,
                    is_review: true,
                });
            }
            5 => {
                let target = known[rng.pick(known.len())].clone();
                let w = if rng.pick(4) == 0 {
                    writers[rng.pick(writers.len())].to_string()
                } else {
                    target.writer.clone()
                };
                let id = format!("{w}--corr-{next_id}");
                next_id += 1;
                let corr_target = if rng.pick(5) == 0 {
                    format!("{w}--missing-{next_id}")
                } else {
                    target.id.clone()
                };
                let ended_ms = target.ended_ms + 1000;
                let path = format!("v1/writers/{w}/runs/{day}/{id}.json");
                let mut doc = json!({
                    "schema": "agent-reports/run@1",
                    "id": id,
                    "writer": w,
                    "seq": 1,
                    "writtenAt": iso(ended_ms),
                    "source": "observed",
                    "corrects": corr_target,
                    "task": { "id": format!("tc-{next_id}"), "type": "build", "title": "Corr", "size": { "tasks": 1 } },
                    "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
                    "endedAt": iso(ended_ms),
                    "outcome": "done",
                    "cost": { "credits": 0.01 }
                });
                if rng.pick(3) == 0 {
                    doc["void"] = json!({ "reason": "duplicate" });
                }
                fs::write(share.root.join(&path), doc.to_string()).unwrap();
                known.push(KnownRun {
                    id,
                    writer: w,
                    path,
                    seq: 1,
                    ended_ms,
                    is_review: false,
                });
            }
            6 => {
                let idx = rng.pick(known.len());
                let mut entry = known[idx].clone();
                entry.seq += 1;
                let new_ended = entry.ended_ms + 500;
                let mut doc = json!({
                    "schema": "agent-reports/run@1",
                    "id": entry.id,
                    "writer": entry.writer,
                    "seq": entry.seq,
                    "writtenAt": iso(new_ended),
                    "source": "observed",
                    "task": {
                        "id": format!("trev-{}", entry.seq),
                        "type": if entry.is_review { "review" } else { "build" },
                        "title": "Revised",
                        "size": { "tasks": 1 }
                    },
                    "model": { "id": "anthropic/claude-opus-5-5", "provider": "anthropic", "harness": "claude-code", "effort": "high" },
                    "endedAt": iso(new_ended),
                    "outcome": "done",
                    "cost": { "credits": 0.002 }
                });
                if entry.is_review {
                    let new_target = known[rng.pick(known.len())].id.clone();
                    doc["review"] = json!({
                        "of": new_target,
                        "verdict": "pass",
                        "findings": { "high": 0, "medium": 0, "low": 0 },
                        "overturned": false,
                        "disputed": false
                    });
                } else if rng.pick(2) == 0 {
                    let cand = known[rng.pick(known.len())].clone();
                    if cand.id != entry.id && cand.writer == entry.writer {
                        doc["corrects"] = json!(cand.id);
                    }
                }
                fs::write(share.root.join(&entry.path), doc.to_string()).unwrap();
                entry.ended_ms = new_ended;
                known[idx] = entry;
            }
            7 => {
                let victim = known[rng.pick(known.len())].clone();
                let id = format!("{}--samepath-{next_id}", victim.writer);
                next_id += 1;
                let ended_ms = T0 + 2 * DAY + (rng.pick(800) as u64) * 1000;
                let tt = task_types[rng.pick(task_types.len())];
                let doc = json!({
                    "schema": "agent-reports/run@1",
                    "id": id,
                    "writer": victim.writer,
                    "seq": 1,
                    "writtenAt": iso(ended_ms),
                    "source": "observed",
                    "task": { "id": format!("tsp-{next_id}"), "type": tt, "title": "Same path", "size": { "tasks": 1 } },
                    "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
                    "endedAt": iso(ended_ms),
                    "outcome": "done"
                });
                fs::write(share.root.join(&victim.path), doc.to_string()).unwrap();
                known.push(KnownRun {
                    id,
                    writer: victim.writer,
                    path: victim.path,
                    seq: 1,
                    ended_ms,
                    is_review: false,
                });
            }
            8 => {
                if rng.pick(2) == 0 {
                    let victim = &known[rng.pick(known.len())];
                    fs::write(share.root.join(&victim.path), "{not-valid-json").unwrap();
                } else {
                    let w = writers[rng.pick(writers.len())];
                    let path = format!("v1/writers/{w}/runs/{day}/bad-{next_id}.json");
                    next_id += 1;
                    fs::write(share.root.join(&path), "{bad").unwrap();
                }
            }
            _ => {
                let target = if step % 2 == 0 {
                    "openai/gpt-6.1-sol"
                } else {
                    "anthropic/claude-opus-5-5"
                };
                share.set_aliases(&[("raw-alias", target)]);
            }
        }

        pass(&engine, &share, clock, 1000, true);
        assert_agg_equals_resolver(&engine, step);

        if step == 35 {
            engine.close().unwrap();
            drop(engine);
            engine = open(&db);
            assert_agg_equals_resolver(&engine, step);
        }
    }

    engine.close().unwrap();
    drop(engine);
    let final_eng = open(&db);
    assert_agg_equals_resolver(&final_eng, 999);
    final_eng.close().unwrap();
    drop(final_eng);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn run_facts_are_typed_compact_and_load_documents_on_demand() {
    use std::sync::Arc;

    assert!(
        std::mem::size_of::<runs::RunFact>() <= 384,
        "RunFact inline size must stay compact (got {} bytes)",
        std::mem::size_of::<runs::RunFact>()
    );

    let share = Share::new("run-facts-typed");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.facts/runs").join(day);
    fs::create_dir_all(&dir).unwrap();

    let big_detail = "detailed-finding-prose-".repeat(35);
    let big_evidence: Vec<Json> = (0..12)
        .map(|i| {
            json!({
                "label": format!("artifact-{i}-{}", "x".repeat(80)),
                "path": format!("/mnt/Cursor/share/example/artifact-{i}-{}.md", "y".repeat(120))
            })
        })
        .collect();
    let orig = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.facts--target-1",
        "writer": "vm.facts",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 1_000),
        "source": "observed",
        "project": "aac",
        "stream": "PERF",
        "task": {
            "id": "task-1",
            "type": "build",
            "title": "Heavy prose build run",
            "size": { "records": 120, "files": 7, "items": 3, "words": 4200, "tasks": 2 }
        },
        "model": { "id": "gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
        "process": { "id": "phase4", "version": "1.2" },
        "startedAt": iso(T0 + 2 * DAY),
        "endedAt": iso(T0 + 2 * DAY + 1_000),
        "wallSeconds": 42.5,
        "outcome": "failed",
        "imported": { "from": "legacy.jsonl", "at": iso(T0 + 2 * DAY + 500) },
        "flags": [{ "kind": "shortcut", "detail": big_detail, "evidence": "/tmp/e.txt", "reportedBy": "vm.rev" }],
        "evidence": big_evidence
    });
    let fix = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.facts--target-1-fix",
        "writer": "vm.facts",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 2_000),
        "source": "observed",
        "corrects": "vm.facts--target-1",
        "project": "aac",
        "stream": "PERF",
        "task": {
            "id": "task-1",
            "type": "build",
            "title": "Heavy prose build run fixed",
            "size": { "records": 120, "files": 7, "items": 3, "words": 4200, "tasks": 2 }
        },
        "model": { "id": "gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
        "process": { "id": "phase4", "version": "1.2" },
        "startedAt": iso(T0 + 2 * DAY),
        "endedAt": iso(T0 + 2 * DAY + 2_000),
        "wallSeconds": 42.5,
        "outcome": "done",
        "imported": { "from": "legacy.jsonl", "at": iso(T0 + 2 * DAY + 500) },
        "flags": [{ "kind": "shortcut", "detail": big_detail, "evidence": "/tmp/e.txt", "reportedBy": "vm.rev" }],
        "evidence": big_evidence
    });
    let rev = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.facts--rev-1",
        "writer": "vm.facts",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 3_000),
        "source": "benchmark",
        "benchmark": "bench-suite",
        "task": { "id": "task-rev-1", "type": "review", "title": "Review target-1" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max" },
        "endedAt": iso(T0 + 2 * DAY + 3_000),
        "outcome": "done",
        "review": {
            "of": "vm.facts--target-1",
            "verdict": "pass",
            "findings": { "high": 0, "medium": 1, "low": 2 },
            "overturned": true,
            "disputed": false
        }
    });
    fs::write(dir.join("vm.facts--target-1.json"), orig.to_string()).unwrap();
    fs::write(dir.join("vm.facts--target-1-fix.json"), fix.to_string()).unwrap();
    fs::write(dir.join("vm.facts--rev-1.json"), rev.to_string()).unwrap();

    let db = temp_dir("run-facts-typed-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);

    let snap = runs::resolved_history_snapshot(&engine).unwrap();
    assert_eq!(
        snap.facts().len(),
        2,
        "target-1 is superseded; target-1-fix and rev-1 survive"
    );
    assert_eq!(snap.accepted_facts().len(), 3, "all 3 non-refused runs are accepted");

    let fix_fact: &Arc<runs::RunFact> = snap
        .facts()
        .iter()
        .find(|f| &*f.id == "vm.facts--target-1-fix")
        .expect("fix fact");
    assert!(
        fix_fact.estimated_bytes() <= 640,
        "prose-heavy run fact must stay ~0.5 KB, not hold doc text (got {} bytes)",
        fix_fact.estimated_bytes()
    );
    assert_eq!(&*fix_fact.writer, "vm.facts");
    assert_eq!(fix_fact.model_id.as_deref(), Some("openai/gpt-6.1-sol"));
    assert_eq!(fix_fact.model_raw.as_deref(), Some("gpt-6.1-sol"));
    assert_eq!(fix_fact.effort.as_deref(), Some("high"));
    assert_eq!(fix_fact.harness.as_deref(), Some("codex"));
    assert_eq!(fix_fact.task_type.as_deref(), Some("build"));
    assert_eq!(fix_fact.task_size(), [Some(120), Some(7), Some(3), Some(4200), Some(2)]);
    assert_eq!(&*fix_fact.outcome, "done");
    assert_eq!(fix_fact.started_at_ms(), Some(T0 + 2 * DAY));
    assert_eq!(fix_fact.ended_at_ms, T0 + 2 * DAY + 2_000);
    assert_eq!(fix_fact.wall_seconds(), Some(42.5));
    assert_eq!(fix_fact.project.as_deref(), Some("aac"));
    assert_eq!(fix_fact.stream.as_deref(), Some("PERF"));
    assert_eq!(fix_fact.process(), Some(("phase4", Some("1.2"))));
    assert_eq!(fix_fact.corrects(), Some("vm.facts--target-1"));
    assert!(fix_fact.imported());
    assert!(!fix_fact.has_void());
    assert!(!fix_fact.has_review());

    let rev_fact = snap
        .facts()
        .iter()
        .find(|f| &*f.id == "vm.facts--rev-1")
        .expect("review fact");
    assert_eq!(rev_fact.source, runs::RunSource::Benchmark);
    assert_eq!(rev_fact.benchmark(), Some("bench-suite"));
    let link = rev_fact.review().expect("review link");
    assert_eq!(&*link.orig_of, "vm.facts--target-1");
    assert_eq!(&*link.of, "vm.facts--target-1-fix", "retargeted through correction");
    assert_eq!(&*link.verdict, "pass");
    assert!(link.overturned);
    assert!(!link.disputed);

    let loaded_fix = runs::load_run_doc(&engine, fix_fact).unwrap().expect("fix doc");
    assert_eq!(loaded_fix["flags"][0]["detail"], json!(big_detail));
    assert_eq!(loaded_fix["evidence"].as_array().unwrap().len(), 12);
    assert_eq!(loaded_fix["model"]["id"], json!("openai/gpt-6.1-sol"));
    assert_eq!(loaded_fix["model"]["provider"], Json::Null);

    let batch_refs: Vec<&runs::RunFact> = snap.facts().iter().map(Arc::as_ref).collect();
    let batch_docs = runs::load_run_docs(&engine, &batch_refs).unwrap();
    assert_eq!(batch_docs.len(), 2);
    let rev_pos = snap.facts().iter().position(|f| &*f.id == "vm.facts--rev-1").unwrap();
    let rev_doc = batch_docs[rev_pos].as_ref().expect("rev doc");
    assert_eq!(rev_doc["review"]["of"], json!("vm.facts--target-1-fix"));

    let mut fix_v2 = fix.clone();
    fix_v2["seq"] = json!(2);
    fix_v2["task"]["title"] = json!("Revised v2 title");
    fs::write(dir.join("vm.facts--target-1-fix.json"), fix_v2.to_string()).unwrap();
    pass(&engine, &share, T0 + 4 * DAY, 1000, true);
    let old_doc_still = runs::load_run_doc(&engine, fix_fact).unwrap().expect("old rev doc");
    assert_eq!(old_doc_still["task"]["title"], json!("Heavy prose build run fixed"));
    let snap2 = runs::resolved_history_snapshot(&engine).unwrap();
    let new_fix_fact = snap2
        .facts()
        .iter()
        .find(|f| &*f.id == "vm.facts--target-1-fix")
        .unwrap();
    let new_doc = runs::load_run_doc(&engine, new_fix_fact).unwrap().expect("new rev doc");
    assert_eq!(new_doc["task"]["title"], json!("Revised v2 title"));

    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn run_facts_share_arcs_across_generations_and_avoid_whole_table_reads() {
    use aac_store::scoreboard_agg;
    use std::collections::HashMap;
    use std::sync::Arc;

    let share = Share::new("run-facts-share");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.share/runs").join(day);
    fs::create_dir_all(&dir).unwrap();

    for i in 0..40u64 {
        share.run(
            "vm.share",
            &format!("plain-{i:03}"),
            1,
            T0 + 2 * DAY + i * 1_000,
            if i == 0 { "custom-alias" } else { "openai/gpt-6.1-sol" },
            Some("high"),
            Some("codex"),
            Some("build"),
        );
    }
    let fix = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.share--plain-001-fix",
        "writer": "vm.share",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 50_000),
        "source": "observed",
        "corrects": "vm.share--plain-001",
        "task": { "id": "t-fix", "type": "build", "title": "Fix 1" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
        "endedAt": iso(T0 + 2 * DAY + 50_000),
        "outcome": "done"
    });
    let rev = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.share--rev-001",
        "writer": "vm.share",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 60_000),
        "source": "observed",
        "task": { "id": "t-rev", "type": "review", "title": "Rev 1" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
        "endedAt": iso(T0 + 2 * DAY + 60_000),
        "outcome": "done",
        "review": {
            "of": "vm.share--plain-001",
            "verdict": "pass",
            "findings": { "high": 0, "medium": 0, "low": 0 },
            "overturned": false,
            "disputed": false
        }
    });
    fs::write(dir.join("vm.share--plain-001-fix.json"), fix.to_string()).unwrap();
    fs::write(dir.join("vm.share--rev-001.json"), rev.to_string()).unwrap();

    let db = temp_dir("run-facts-share-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);

    let gen1 = runs::resolved_history_snapshot(&engine).unwrap();
    assert_eq!(
        runs::history_payload_read_count(&engine),
        0,
        "cold build with verified RUN_SB_FACT must not decompress RUN_PAYLOAD"
    );
    assert_eq!(gen1.facts().len(), 41);
    assert_eq!(gen1.accepted_facts().len(), 42);

    let acc1_by_id: HashMap<&str, &Arc<runs::RunFact>> = gen1.accepted_facts().iter().map(|f| (&*f.id, f)).collect();
    for fact in gen1.facts() {
        if fact.review().is_none_or(|r| r.of == r.orig_of) {
            assert!(
                Arc::ptr_eq(fact, acc1_by_id[&*fact.id]),
                "effective run {} must share Arc between facts() and accepted_facts()",
                fact.id
            );
        }
    }
    assert!(Arc::ptr_eq(&gen1.facts()[2].writer, &gen1.facts()[3].writer));
    assert!(Arc::ptr_eq(
        gen1.facts()[2].model_id.as_ref().unwrap(),
        gen1.facts()[3].model_id.as_ref().unwrap()
    ));

    share.run(
        "vm.share",
        "plain-040",
        1,
        T0 + 2 * DAY + 70_000,
        "openai/gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    pass(&engine, &share, T0 + 4 * DAY, 1000, true);
    let gen2 = runs::resolved_history_snapshot(&engine).unwrap();
    assert!(gen2.generation() > gen1.generation());
    assert_eq!(gen2.facts().len(), 42);
    assert_eq!(
        runs::history_payload_read_count(&engine),
        1,
        "adding 1 run must decode at most 1 payload doc, not whole table"
    );
    let g1_by_id: HashMap<&str, &Arc<runs::RunFact>> = gen1.facts().iter().map(|f| (&*f.id, f)).collect();
    let g2_by_id: HashMap<&str, &Arc<runs::RunFact>> = gen2.facts().iter().map(|f| (&*f.id, f)).collect();
    for (id, f1) in &g1_by_id {
        let f2 = g2_by_id[id];
        assert!(
            Arc::ptr_eq(f1, f2),
            "unchanged run {id} must share the exact same Arc<RunFact> across generations"
        );
    }

    share.set_aliases(&[("custom-alias", "openai/gpt-6.1-sol")]);
    pass(&engine, &share, T0 + 5 * DAY, 1000, true);
    let gen3 = runs::resolved_history_snapshot(&engine).unwrap();
    assert_eq!(
        runs::history_payload_read_count(&engine),
        1,
        "catalog rekey must update identity from Head+Dict without decompressing RUN_PAYLOAD"
    );
    let g3_by_id: HashMap<&str, &Arc<runs::RunFact>> = gen3.facts().iter().map(|f| (&*f.id, f)).collect();
    assert_eq!(
        g3_by_id["vm.share--plain-000"].model_id.as_deref(),
        Some("openai/gpt-6.1-sol")
    );
    assert!(!Arc::ptr_eq(
        g2_by_id["vm.share--plain-000"],
        g3_by_id["vm.share--plain-000"]
    ));
    for (id, f2) in &g2_by_id {
        if *id == "vm.share--plain-000" {
            continue;
        }
        assert!(
            Arc::ptr_eq(f2, g3_by_id[id]),
            "non-rekeyed run {id} must keep sharing Arc<RunFact> across catalog change"
        );
    }

    let q = call(&engine, "runsQuery", json!({ "includeReceipts": true }));
    assert_eq!(q["runs"].as_array().unwrap().len(), 42);
    assert_eq!(q["accepted"].as_array().unwrap().len(), 43);
    drop((gen1, gen2, gen3));

    let trusted_snapshot = runs::resolved_history_snapshot(&engine).unwrap();
    let trusted_facts: Vec<runs::RunFact> = trusted_snapshot.facts().iter().map(|f| (**f).clone()).collect();
    let trusted_accepted: Vec<runs::RunFact> = trusted_snapshot
        .accepted_facts()
        .iter()
        .map(|f| (**f).clone())
        .collect();
    drop(trusted_snapshot);
    engine.close().unwrap();
    drop(engine);

    let reopened = open(&db);
    reopened
        .with_db(|db_ref| {
            let txn = aac_store::engine::begin(db_ref)?;
            scoreboard_agg::delete_tables(&txn)?;
            scoreboard_agg::create_tables(&txn)?;
            {
                let mut meta = txn.open_table(runs::RUN_META)?;
                meta.remove("sb_agg_version")?;
            }
            txn.commit()?;
            Ok(())
        })
        .unwrap();
    assert_eq!(runs::history_payload_read_count(&reopened), 0);
    let gen_fallback = runs::resolved_history_snapshot(&reopened).unwrap();
    assert_eq!(
        runs::history_payload_read_count(&reopened),
        43,
        "cold untrusted fallback must decode all 43 heads from RUN_PAYLOAD (M4)"
    );
    assert_eq!(gen_fallback.facts().len(), 42);
    assert_eq!(gen_fallback.accepted_facts().len(), 43);
    let fallback_facts: Vec<runs::RunFact> = gen_fallback.facts().iter().map(|f| (**f).clone()).collect();
    let fallback_accepted: Vec<runs::RunFact> = gen_fallback.accepted_facts().iter().map(|f| (**f).clone()).collect();
    assert_eq!(
        fallback_facts, trusted_facts,
        "cold payload fallback facts must match trusted RUN_SB_FACT facts"
    );
    assert_eq!(
        fallback_accepted, trusted_accepted,
        "cold payload fallback accepted receipts must match trusted path"
    );
    let rev_fb = gen_fallback
        .facts()
        .iter()
        .find(|f| &*f.id == "vm.share--rev-001")
        .unwrap();
    assert_eq!(&*rev_fb.review().unwrap().of, "vm.share--plain-001-fix");

    reopened.close().unwrap();
    drop(reopened);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn deep_h6_upgraded_store_handles_legacy_null_corrects_and_never_acks_unprojected_heads() {
    use aac_store::engine::LogId;
    use aac_store::event::Event;
    use aac_store::msgpack;
    use aac_store::scoreboard_agg;

    let make_recorded_event = |run_id: &str, path: &str, doc_text: &str, ended_ms: u64| -> Event {
        let sha = runs::sha256(doc_text.as_bytes());
        let sha_hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
        let payload = json!({
            "eventId": format!("agent-report:run:{run_id}:{sha_hex}"),
            "path": path,
            "size": doc_text.len() as u64,
            "mtimeMs": ended_ms,
            "sha256": sha_hex,
            "ingestedAtMs": ended_ms + 1_000,
            "doc": doc_text,
            "ids": {
                "runId": run_id,
                "writer": "vm.upgrade",
                "machine": "vm",
                "computer": "ubuntu",
                "taskId": "task-up",
                "taskType": "build",
                "t3ThreadId": null,
                "t3ThreadSource": null,
                "t3TaskId": null,
                "projectId": "aac",
                "streamId": null,
                "provider": "openai",
                "accountRaw": null,
                "eventAtMs": ended_ms,
                "observedAtMs": ended_ms,
                "startedAtMs": null,
                "wallMs": 60000,
                "seq": 1,
                "outcome": "done",
                "source": "observed",
                "benchmark": null,
                "reviewVerdict": null,
                "overturned": false,
                "disputed": false,
                "imported": false,
                "unknownModel": false
            },
            "identity": {
                "modelRaw": "openai/gpt-6.1-sol",
                "modelId": "openai/gpt-6.1-sol",
                "modelSource": "canonical",
                "modelFamily": "openai",
                "effortRaw": "high",
                "effort": "high",
                "effortSource": "written",
                "effortConflict": false,
                "harnessRaw": "codex",
                "harness": "codex",
                "harnessSource": "written",
                "modelCatalogHash": "0".repeat(64)
            }
        });
        let mut e = Event::new("run.recorded", ended_ms + 1_000, msgpack::from_json(&payload).unwrap());
        e.idempotency_key = Some(format!("agent-report:run:{run_id}:{sha_hex}"));
        e
    };

    let db_a = temp_dir("deep-h6-legacy-null-corrects");
    {
        let eng = open(&db_a);
        let legacy_doc = json!({
            "schema": "agent-reports/run@1",
            "id": "vm.upgrade--legacy-1",
            "writer": "vm.upgrade",
            "seq": 1,
            "writtenAt": iso(T0 + DAY),
            "source": "observed",
            "project": "aac",
            "task": { "id": "t-1", "type": "build", "title": "Legacy run" },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
            "endedAt": iso(T0 + DAY),
            "wallSeconds": 60,
            "outcome": "done",
            "corrects": null
        })
        .to_string();
        let ev = make_recorded_event(
            "vm.upgrade--legacy-1",
            "writers/vm.upgrade/runs/2026-11-02/vm.upgrade--legacy-1.json",
            &legacy_doc,
            T0 + DAY,
        );
        eng.commit(LogId::Ledger, |batch| {
            batch.push(ev)?;
            Ok(())
        })
        .unwrap();
        eng.close().unwrap();
    }
    fs::remove_file(db_a.join("aac.redb")).unwrap();
    {
        let upgraded = open(&db_a);
        let sb = scoreboard_agg::read_for_scoreboard(
            &upgraded,
            &scoreboard_agg::ScoreboardFilter::default(),
            &[],
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert_eq!(
            sb.effective_runs_total, 1,
            "upgraded pre-a23d1f47c run with corrects:null must stay projected, not drop to 0"
        );
        let hist = runs::resolved_history_snapshot(&upgraded).unwrap();
        assert_eq!(hist.facts().len(), 1);
        assert_eq!(hist.skipped(), 0);
        let (_, receipts) = scoreboard_agg::accepted_receipts(&upgraded).unwrap();
        assert_eq!(receipts.len(), 1);
        upgraded.close().unwrap();
    }
    fs::remove_dir_all(db_a).unwrap();

    let db_b = temp_dir("deep-h6-unprojected-head");
    {
        let eng = open(&db_b);
        let unparseable_doc = json!({
            "schema": "agent-reports/run@1",
            "id": "vm.upgrade--broken-1",
            "writer": "vm.upgrade",
            "seq": 1,
            "writtenAt": iso(T0 + DAY),
            "source": "observed",
            "task": { "id": "t-b", "type": "build", "title": "Broken outcome type" },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
            "endedAt": iso(T0 + DAY),
            "outcome": 12345
        })
        .to_string();
        let ev = make_recorded_event(
            "vm.upgrade--broken-1",
            "writers/vm.upgrade/runs/2026-11-02/vm.upgrade--broken-1.json",
            &unparseable_doc,
            T0 + DAY,
        );
        eng.commit(LogId::Ledger, |batch| {
            batch.push(ev)?;
            Ok(())
        })
        .unwrap();
        eng.close().unwrap();
    }
    fs::remove_file(db_b.join("aac.redb")).unwrap();
    {
        let upgraded = open(&db_b);
        let sb = scoreboard_agg::read_for_scoreboard(
            &upgraded,
            &scoreboard_agg::ScoreboardFilter::default(),
            &[],
            &std::collections::HashMap::new(),
        )
        .unwrap();
        assert_eq!(sb.effective_runs_total, 0);
        assert!(
            !sb.correction_problems.is_empty(),
            "an unprojected head must disclose a projection problem instead of staying silent"
        );
        let (_, receipts) = scoreboard_agg::accepted_receipts(&upgraded).unwrap();
        assert!(
            receipts.is_empty(),
            "an unprojected head must NEVER be acknowledged as accepted: {receipts:?}"
        );
        upgraded.close().unwrap();
    }
    fs::remove_dir_all(db_b).unwrap();
}

#[test]
fn deep_h8_corrected_history_query_never_mixes_revisions_across_transactions() {
    use std::sync::Arc;

    let share = Share::new("deep-h8-torn-page");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.race/runs").join(day);
    fs::create_dir_all(&dir).unwrap();

    share.run(
        "vm.race",
        "c-orig",
        1,
        T0 + 2 * DAY + 1_000,
        "openai/gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );
    let c_fix = json!({
        "schema": "agent-reports/run@1",
        "id": "vm.race--c-fix",
        "writer": "vm.race",
        "seq": 1,
        "writtenAt": iso(T0 + 2 * DAY + 2_000),
        "source": "observed",
        "corrects": "vm.race--c-orig",
        "task": { "id": "t-c", "type": "build", "title": "Fix" },
        "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
        "endedAt": iso(T0 + 2 * DAY + 2_000),
        "outcome": "done"
    });
    fs::write(dir.join("vm.race--c-fix.json"), c_fix.to_string()).unwrap();

    share.run(
        "vm.race",
        "target",
        1,
        T0 + 2 * DAY + 5_000,
        "openai/gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("build"),
    );

    let db = temp_dir("deep-h8-store");
    let engine = Arc::new(open(&db));
    pass(&engine, &share, T0 + 3 * DAY, 1000, true);
    let gen_before = runs::generation(&engine).unwrap();

    let eng_hook = Arc::clone(&engine);
    let share_root = share.root.clone();
    engine.set_before_query_meta_read_hook(Box::new(move || {
        let rev2 = json!({
            "schema": "agent-reports/run@1",
            "id": "vm.race--target",
            "writer": "vm.race",
            "seq": 2,
            "writtenAt": iso(T0 + 2 * DAY + 6_000),
            "source": "observed",
            "project": "proj",
            "task": { "id": "node:delegated-task:command%3Atarget", "type": "fix", "title": "Task target seq2" },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
            "startedAt": iso(T0 + 2 * DAY + 5_000 - 60_000),
            "endedAt": iso(T0 + 2 * DAY + 5_000),
            "wallSeconds": 60,
            "outcome": "done"
        });
        let day_dir = share_root
            .join("v1/writers/vm.race/runs")
            .join(&iso(T0 + 2 * DAY)[..10]);
        fs::write(day_dir.join("vm.race--target.json"), rev2.to_string()).unwrap();
        let scan = call(
            &eng_hook,
            "runsScan",
            json!({ "root": share_root, "budget": 1000, "full": true }),
        );
        call(
            &eng_hook,
            "runsRecord",
            json!({
                "files": scan["files"],
                "refused": scan["refused"],
                "threads": scan["threads"],
                "catalog": scan["catalog"],
                "nowMs": T0 + 4 * DAY
            }),
        );
    }));

    let page = call(&engine, "runsQuery", json!({}));
    let target_row = page["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["doc"]["id"].as_str() == Some("vm.race--target"))
        .expect("target row");
    assert_eq!(
        target_row["doc"]["task"]["type"], target_row["ids"]["taskType"],
        "doc.task.type and ids.taskType must come from the same revision (page gen={}, before={gen_before}): {target_row}",
        page["generation"]
    );
    assert_eq!(
        target_row["doc"]["seq"],
        json!(2),
        "retried page must reflect the committed seq=2 revision coherently"
    );
    assert!(
        page["generation"].as_u64().unwrap() > gen_before,
        "retried page must label itself with the newer generation"
    );

    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn deep_m1_history_interner_evicts_strings_from_retired_revisions() {
    let share = Share::new("deep-m1-intern");
    let day = &iso(T0 + 2 * DAY)[..10];
    let dir = share.root.join("v1/writers/vm.intern/runs").join(day);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vm.intern--r1.json");

    let db = temp_dir("deep-m1-store");
    let engine = open(&db);

    let mut base_pool_len = 0usize;
    for seq in 1..=120u64 {
        let doc = json!({
            "schema": "agent-reports/run@1",
            "id": "vm.intern--r1",
            "writer": "vm.intern",
            "seq": seq,
            "writtenAt": iso(T0 + 2 * DAY + seq * 1_000),
            "source": "observed",
            "task": { "id": "t-m1", "type": "scout", "title": "Intern test" },
            "model": { "id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high" },
            "process": { "id": "scout-proc", "version": format!("ver-{seq:04}") },
            "endedAt": iso(T0 + 2 * DAY),
            "outcome": "done"
        });
        fs::write(&path, doc.to_string()).unwrap();
        pass(&engine, &share, T0 + 3 * DAY + seq * 1_000, 1000, true);
        let snap = runs::resolved_history_snapshot(&engine).unwrap();
        assert_eq!(snap.facts().len(), 1);
        drop(snap);
        if seq == 1 {
            base_pool_len = runs::history_intern_pool_len(&engine);
        }
    }
    let final_pool_len = runs::history_intern_pool_len(&engine);
    assert_eq!(
        final_pool_len, base_pool_len,
        "retired process.version strings leaked in HistoryCache::intern: final={final_pool_len}, base={base_pool_len}"
    );

    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn regular_scan_detects_in_place_corrupted_run_without_full_flag() {
    let share = Share::new("runs-in-place-corrupt");
    let rel = share.run(
        "vm.lead",
        "r1",
        1,
        T0 + 2 * DAY,
        "openai/gpt-6.1-sol",
        Some("high"),
        Some("codex"),
        Some("worknode-build"),
    );
    let abs = share.root.join("v1").join(&rel);
    let original = fs::read(&abs).unwrap();

    let db = temp_dir("runs-in-place-store");
    let engine = open(&db);

    let (_, rec0) = pass(&engine, &share, T0 + 3 * DAY, 100, false);
    assert_eq!(rec0["recorded"], json!(1));
    assert_eq!(rec0["refused"], json!(0));

    fs::write(&abs, b"{\"schema\":\0\0\0").unwrap();
    let (scan1, rec1) = pass(&engine, &share, T0 + 3 * DAY + 120_000, 100, false);
    assert_eq!(
        scan1["refused"].as_array().unwrap().len(),
        1,
        "non-full scan must detect in-place damaged file: {scan1}"
    );
    assert_eq!(
        rec1["refused"],
        json!(1),
        "damaged file must be recorded refused: {rec1}"
    );

    fs::write(&abs, &original).unwrap();
    let (scan2, _) = pass(&engine, &share, T0 + 3 * DAY + 240_000, 100, false);
    assert_eq!(
        scan2["files"].as_array().unwrap().len(),
        1,
        "non-full scan must detect in-place repair: {scan2}"
    );
    let refused_after = call(&engine, "runsRefused", json!({}));
    assert_eq!(
        refused_after.as_array().unwrap().len(),
        0,
        "repaired file must clear refusal: {refused_after}"
    );

    engine.close().unwrap();
    drop(engine);
    fs::remove_dir_all(db).unwrap();
    fs::remove_dir_all(share.root).unwrap();
}

#[test]
fn two_acp_surfaces_of_one_model_stay_two_buckets() {
    use aac_store::scoreboard_agg::{self, ScoreboardFilter};

    let share = Share::new("sb-agg-acp-surface");
    let ended = T0 + DAY;
    for (local, provider) in [("vibe", "mistral-vibe"), ("devin", "devin")] {
        let rel = share.run(
            "vm.acp",
            local,
            1,
            ended,
            "openai/gpt-6.1-sol",
            Some("high"),
            Some("acp"),
            Some("build"),
        );
        let path = share.root.join("v1").join(&rel);
        let mut doc: Json = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        doc["model"]["provider"] = json!(provider);
        fs::write(&path, doc.to_string()).unwrap();
    }
    let db = temp_dir("sb-agg-acp-surface-store");
    let engine = open(&db);
    pass(&engine, &share, T0 + 2 * DAY, 1000, true);

    let read = scoreboard_agg::read_for_scoreboard(
        &engine,
        &ScoreboardFilter::default(),
        &[],
        &std::collections::HashMap::new(),
    )
    .unwrap();
    let acp: Vec<(&str, &str)> = read
        .buckets
        .iter()
        .filter(|(key, _)| key.harness == "acp")
        .map(|(key, _)| (key.provider.as_str(), key.harness.as_str()))
        .collect();
    let mut providers: Vec<&str> = acp.iter().map(|(provider, _)| *provider).collect();
    providers.sort();
    assert_eq!(
        providers,
        vec!["devin", "mistral-vibe"],
        "one bucket per surface: {acp:?}"
    );
}

fn history(name: &str) -> (PathBuf, Vec<Json>) {
    let share = Share::new(&format!("{name}-share"));
    let store = temp_dir(name);
    for session in 0..3u64 {
        for at in [session * 2, session * 2 + 1] {
            share.run(
                "vm.lead",
                &format!("r{at}"),
                at + 1,
                T0 + at * 1000,
                "gpt-6.1-sol",
                None,
                Some("codex"),
                Some("build"),
            );
        }
        let engine = open(&store);
        assert_eq!(pass(&engine, &share, T0 + DAY, 100, true).1["recorded"], json!(2));
        engine.close().unwrap();
    }
    let engine = open(&store);
    let before = query(&engine, json!({}));
    assert_eq!(before.len(), 6);
    engine.close().unwrap();
    fs::remove_dir_all(share.root).unwrap();
    (store, before)
}

fn sealed(store: &Path) -> Vec<PathBuf> {
    let files = find(&store.join("log/ledger"), ".seglog");
    assert!(files.len() >= 4, "{files:?}");
    files
}

fn ledger_check(engine: &Engine) -> Json {
    engine.status().unwrap()["integrity"]["openCheck"]["ledger"].clone()
}

fn finding_kinds(engine: &Engine) -> Vec<String> {
    engine.status().unwrap()["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap().to_string())
        .collect()
}

fn state(engine: &Engine) -> Json {
    engine.status().unwrap()["state"].clone()
}

fn file_name(path: &Path) -> &str {
    path.file_name().unwrap().to_str().unwrap()
}

fn refusal(store: &Path) -> aac_store::error::Error {
    match ops::open_engine(store.to_str().unwrap(), None, None) {
        Ok(_) => panic!("the store opened"),
        Err(error) => error,
    }
}

fn checkpoints(store: &Path) -> Vec<(String, Vec<u8>)> {
    let database = redb::Database::open(store.join("aac.redb")).unwrap();
    let read = database.begin_read().unwrap();
    let table = read.open_table(aac_store::db::CHECKPOINT).unwrap();
    table
        .iter()
        .unwrap()
        .map(|item| item.map(|(k, v)| (k.value().to_owned(), v.value().to_vec())).unwrap())
        .collect()
}

#[test]
fn a_check_that_cannot_read_a_segment_keeps_the_tables_and_the_next_start_checks_again() {
    for (name, held) in [("one", 1..2), ("all", 0..4)] {
        let (store, before) = history(&format!("segment-not-read-{name}"));
        let held = Unreadable::hold(&sealed(&store)[held]);
        for _ in 0..2 {
            let engine = open(&store);
            assert_eq!(query(&engine, json!({})), before, "{name}");
            assert_eq!(ledger_check(&engine), json!("undecided"), "{name}");
            assert_eq!(engine.status().unwrap()["state"], "degraded", "{name}");
            let kinds = finding_kinds(&engine);
            assert!(kinds.iter().any(|k| k == "segment_not_read"), "{name}: {kinds:?}");
            assert!(!kinds.iter().any(|k| k.contains("project")), "{name}: {kinds:?}");
            engine.close().unwrap();
        }
        let share = Share::new("segment-not-read-writes");
        share.run(
            "vm.lead",
            "later",
            9,
            T0 + 9000,
            "gpt-6.1-sol",
            None,
            Some("codex"),
            Some("build"),
        );
        let engine = open(&store);
        assert_eq!(
            pass(&engine, &share, T0 + DAY, 100, true).1["recorded"],
            json!(1),
            "{name}"
        );
        let grown = query(&engine, json!({}));
        assert_eq!(grown.len(), 7, "{name}");
        drop(held);
        engine.close().unwrap();
        drop(engine);
        for check in ["full", "clean_close"] {
            let engine = open(&store);
            assert_eq!(ledger_check(&engine), json!(check), "{name}");
            assert_eq!(query(&engine, json!({})), grown, "{name}");
            assert_eq!(
                engine.status().unwrap()["state"],
                "ready",
                "{name}: {:?}",
                finding_kinds(&engine)
            );
            engine.close().unwrap();
        }
        fs::remove_dir_all(share.root).unwrap();
        fs::remove_dir_all(store).unwrap();
    }
}

#[test]
fn tables_that_must_be_filled_wait_until_every_segment_can_be_read() {
    let new_database = |store: &Path| fs::remove_file(store.join("aac.redb")).unwrap();
    let new_version = |store: &Path| {
        let database = redb::Database::open(store.join("aac.redb")).unwrap();
        let txn = database.begin_write().unwrap();
        let mut checkpoint = {
            let table = txn.open_table(aac_store::db::CHECKPOINT).unwrap();
            aac_store::db::read_checkpoint(&table, "runs/ledger").unwrap().unwrap()
        };
        checkpoint.projector_schema_version += 1;
        aac_store::db::write_checkpoint(&txn, "runs/ledger", &checkpoint).unwrap();
        txn.commit().unwrap();
    };
    let proven_mismatch = |store: &Path| {
        let engine = open(store);
        let reading = json!({
            "account": { "identity": format!("{:064x}", 1), "provider": "claude", "account_id": "claude:a1",
                "platform": "ubuntu", "source": "test source", "status": "ok", "is_active": true },
            "sampled_at_ms": T0, "observed_at_ms": T0,
            "windows": [{ "identity": "[\"five_hour\",\"rate_limit\",null]", "key": "five_hour", "label": "5 hour",
                "kind": "rate_limit", "used_pct": 10.0, "remaining_pct": 90.0 }],
        });
        assert_eq!(
            call(&engine, "record", json!({ "observations": [reading] }))["sampled"],
            json!(1)
        );
        engine.close().unwrap();
        let segment = find(&store.join("log/readings"), ".seglog").pop().unwrap();
        let mut bytes = fs::read(&segment).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&segment, bytes).unwrap();
    };
    type Change<'a> = &'a dyn Fn(&Path);
    let changes: [(&str, Change<'_>); 3] = [
        ("new-database", &new_database),
        ("new-version", &new_version),
        ("proven-mismatch", &proven_mismatch),
    ];
    for (name, change) in changes {
        let (store, before) = history(&format!("fill-waits-{name}"));
        change(&store);
        let kept = store.join("aac.redb").exists().then(|| checkpoints(&store));
        let segment = sealed(&store)[1].clone();
        let refused = |how: &str| {
            let error = refusal(&store);
            assert_eq!(error.code, "unreadable", "{name}, {how}: {error}");
            assert!(error.message.starts_with(file_name(&segment)), "{name}, {how}: {error}");
            if let Some(kept) = &kept {
                assert_eq!(&checkpoints(&store), kept, "{name}, {how}: the tables were touched");
            }
        };
        let held = Unreadable::hold(std::slice::from_ref(&segment));
        refused("held");
        refused("still held");
        drop(held);
        let held = OpensButCannotBeRead::hold(&segment);
        refused("opens but cannot be read");
        drop(held);
        let engine = open(&store);
        assert_eq!(query(&engine, json!({})), before, "{name}");
        let kinds = finding_kinds(&engine);
        assert!(!kinds.iter().any(|k| k == "unclean_shutdown"), "{name}: {kinds:?}");
        engine.close().unwrap();
        fs::remove_dir_all(store).unwrap();
    }
}

#[test]
fn a_segment_that_is_gone_leaves_the_rest_usable_and_counts_again_when_it_is_back() {
    let (store, before) = history("segment-gone");
    let segment = sealed(&store)[1].clone();
    let aside = store.join("tmp-segment");
    fs::rename(&segment, &aside).unwrap();
    for _ in 0..2 {
        let engine = open(&store);
        assert_eq!(query(&engine, json!({})).len(), 4);
        assert!(finding_kinds(&engine).iter().any(|k| k == "segment_missing"));
        engine.close().unwrap();
    }
    fs::rename(&aside, &segment).unwrap();
    for check in ["full", "clean_close", "full"] {
        let engine = open(&store);
        assert_eq!(ledger_check(&engine), json!(check));
        assert_eq!(query(&engine, json!({})), before);
        assert_eq!(engine.status().unwrap()["logs"]["ledger"]["degraded"], json!([]));
        assert_eq!(state(&engine), "ready", "{check}: {:?}", finding_kinds(&engine));
        engine.close().unwrap();
        drop(engine);
        if check == "clean_close" {
            fs::remove_file(store.join("aac.redb")).unwrap();
        }
    }
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn a_loss_that_is_still_there_stays_on_the_status_when_another_file_returns() {
    let (store, _) = history("one-of-two-returns");
    let gone = [sealed(&store)[1].clone(), sealed(&store)[3].clone()];
    let aside = store.join("tmp-segment");
    fs::rename(&gone[0], &aside).unwrap();
    fs::remove_file(&gone[1]).unwrap();
    let engine = open(&store);
    assert_eq!(query(&engine, json!({})).len(), 2);
    engine.close().unwrap();
    drop(engine);
    fs::rename(&aside, &gone[0]).unwrap();
    for _ in 0..2 {
        let engine = open(&store);
        assert_eq!(query(&engine, json!({})).len(), 4);
        assert_eq!(state(&engine), "degraded");
        let kinds = finding_kinds(&engine);
        assert!(kinds.iter().any(|k| k == "projection_missing_events"), "{kinds:?}");
        engine.close().unwrap();
    }
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn a_returned_file_that_cannot_be_read_yet_is_not_called_damaged() {
    let (store, before) = history("returned-held");
    let segment = sealed(&store)[1].clone();
    let aside = store.join("tmp-segment");
    fs::rename(&segment, &aside).unwrap();
    let engine = open(&store);
    assert_eq!(query(&engine, json!({})).len(), 4);
    engine.close().unwrap();
    drop(engine);
    fs::rename(&aside, &segment).unwrap();
    let held = Unreadable::hold(std::slice::from_ref(&segment));
    for _ in 0..2 {
        let engine = open(&store);
        assert_eq!(ledger_check(&engine), json!("undecided"));
        assert_eq!(query(&engine, json!({})).len(), 4);
        assert_eq!(engine.status().unwrap()["logs"]["ledger"]["degraded"], json!([]));
        let kinds = finding_kinds(&engine);
        assert!(kinds.iter().any(|k| k == "segment_not_read"), "{kinds:?}");
        assert!(!kinds.iter().any(|k| k == "segment_degraded"), "{kinds:?}");
        engine.close().unwrap();
    }
    drop(held);
    for check in ["full", "clean_close"] {
        let engine = open(&store);
        assert_eq!(ledger_check(&engine), json!(check));
        assert_eq!(query(&engine, json!({})), before);
        assert_eq!(state(&engine), "ready", "{check}: {:?}", finding_kinds(&engine));
        engine.close().unwrap();
    }
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn compressed_segments_are_kept_and_waited_for_like_the_others() {
    let (store, before) = history("compressed-not-read");
    let engine = open(&store);
    engine.seal_and_compress(aac_store::engine::now_ms() + 2 * DAY).unwrap();
    engine.close().unwrap();
    drop(engine);
    let compressed = find(&store.join("log/ledger"), ".zst");
    assert!(compressed.len() >= 4, "{compressed:?}");
    let held = Unreadable::hold(&compressed);
    let engine = open(&store);
    assert_eq!(ledger_check(&engine), json!("undecided"));
    assert_eq!(query(&engine, json!({})), before);
    engine.close().unwrap();
    drop(engine);
    fs::remove_file(store.join("aac.redb")).unwrap();
    let error = refusal(&store);
    assert_eq!(error.code, "unreadable", "{error}");
    assert!(error.message.starts_with(file_name(&compressed[0])), "{error}");
    drop(held);
    let engine = open(&store);
    assert_eq!(query(&engine, json!({})), before);
    assert_eq!(state(&engine), "ready", "{:?}", finding_kinds(&engine));
    engine.close().unwrap();
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn the_file_being_written_is_waited_for_when_it_cannot_be_read() {
    let (store, before) = history("active-not-read");
    let share = Share::new("active-not-read-writes");
    share.run(
        "vm.lead",
        "later",
        9,
        T0 + 9000,
        "gpt-6.1-sol",
        None,
        Some("codex"),
        Some("build"),
    );
    let engine = open(&store);
    assert_eq!(pass(&engine, &share, T0 + DAY, 100, true).1["recorded"], json!(1));
    let grown = query(&engine, json!({}));
    assert_eq!(grown.len(), before.len() + 1);
    drop(engine);
    let active = find(&store.join("log/ledger"), ".active");
    let held = Unreadable::hold(&active);
    for _ in 0..2 {
        let error = refusal(&store);
        assert_eq!(error.code, "unreadable", "{error}");
        assert!(error.message.starts_with(file_name(&active[0])), "{error}");
    }
    drop(held);
    let engine = open(&store);
    assert_eq!(query(&engine, json!({})), grown);
    let kinds = finding_kinds(&engine);
    assert!(kinds.iter().any(|k| k == "unclean_shutdown"), "{kinds:?}");
    assert_eq!(state(&engine), "ready", "{kinds:?}");
    engine.close().unwrap();
    fs::remove_dir_all(share.root).unwrap();
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn a_backup_calls_a_held_file_held_and_uses_the_copy_it_already_has() {
    let (store, before) = history("backup-held");
    let backups = temp_dir("backup-held-sets");
    let segment = sealed(&store)[1].clone();
    let engine = open(&store);
    let backup = || {
        ops::call(
            &engine,
            "backup",
            &json!({ "roots": [backups], "withRedb": false }).to_string(),
        )
    };
    let held = Unreadable::hold(std::slice::from_ref(&segment));
    let error = backup().unwrap_err();
    assert_eq!(error.code, "unreadable", "{error}");
    assert!(error.message.starts_with(file_name(&segment)), "{error}");
    drop(held);
    backup().unwrap();
    let held = Unreadable::hold(std::slice::from_ref(&segment));
    let made = backup().unwrap();
    drop(held);
    let restored = temp_dir("backup-held-restored").join("store");
    let set = backups.join("sets").join(made["id"].as_str().unwrap());
    ops::dispatch(
        &ops::Slot::new(None),
        "restore",
        &json!({ "dir": restored, "backupDir": set }).to_string(),
    )
    .unwrap();
    let copy = open(&restored);
    assert_eq!(query(&copy, json!({})), before);
    copy.close().unwrap();

    let mut damaged = fs::read(&segment).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&segment, damaged).unwrap();
    let error = backup().unwrap_err();
    assert_eq!(error.message, "live segment does not match its sealed hash");
    fs::remove_file(&segment).unwrap();
    let error = backup().unwrap_err();
    assert_eq!(error.message, "live segment is missing");
    engine.close().unwrap();
    fs::remove_dir_all(restored.parent().unwrap()).unwrap();
    fs::remove_dir_all(backups).unwrap();
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn the_weekly_check_says_a_file_is_gone_until_a_check_reads_it_again() {
    let (store, before) = history("weekly-gone");
    let segment = sealed(&store)[1].clone();
    let aside = store.join("tmp-segment");
    let engine = open(&store);
    fs::rename(&segment, &aside).unwrap();
    for _ in 0..2 {
        let found = engine.verify().unwrap()["findings"].clone();
        assert_eq!(found[0]["kind"], "segment_missing", "{found}");
        assert_eq!(found[0]["detail"], json!(file_name(&segment)));
        assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
        assert_eq!(state(&engine), "degraded");
        assert_eq!(engine.get_meta("last_verify_ms").unwrap(), None);
    }
    fs::rename(&aside, &segment).unwrap();
    assert_eq!(engine.verify().unwrap()["findings"], json!([]));
    assert_eq!(state(&engine), "ready", "{:?}", finding_kinds(&engine));
    assert!(engine.get_meta("last_verify_ms").unwrap().is_some());
    engine.close().unwrap();
    drop(engine);
    for check in ["full", "clean_close"] {
        let engine = open(&store);
        assert_eq!(ledger_check(&engine), json!(check));
        assert_eq!(query(&engine, json!({})), before);
        assert_eq!(state(&engine), "ready", "{check}: {:?}", finding_kinds(&engine));
        engine.close().unwrap();
    }
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn the_weekly_check_marks_a_damaged_segment_and_not_one_it_cannot_read() {
    let (store, before) = history("weekly-not-read");
    let segment = sealed(&store)[1].clone();
    let engine = open(&store);
    let marked = |engine: &Engine| {
        engine.status().unwrap()["logs"]["ledger"]["degraded"]
            .as_array()
            .unwrap()
            .len()
    };
    let held = Unreadable::hold(std::slice::from_ref(&segment));
    let found = engine.verify().unwrap()["findings"].clone();
    assert_eq!(found[0]["kind"], "segment_not_read", "{found}");
    assert_eq!(marked(&engine), 0);
    assert_eq!(state(&engine), "degraded");
    assert_eq!(engine.get_meta("last_verify_ms").unwrap(), None);
    engine.close().unwrap();
    drop(engine);
    let engine = open(&store);
    assert_eq!(ledger_check(&engine), json!("undecided"));
    let kinds = finding_kinds(&engine);
    assert!(kinds.iter().any(|k| k == "segment_not_read"), "{kinds:?}");
    drop(held);
    assert_eq!(engine.verify().unwrap()["findings"], json!([]));
    assert_eq!(state(&engine), "ready", "{:?}", finding_kinds(&engine));
    assert!(engine.get_meta("last_verify_ms").unwrap().is_some());

    let whole = fs::read(&segment).unwrap();
    let mut damaged = whole.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&segment, damaged).unwrap();
    assert_eq!(engine.verify().unwrap()["findings"][0]["kind"], "segment_degraded");
    assert_eq!(marked(&engine), 1);
    engine.close().unwrap();
    drop(engine);
    fs::write(&segment, whole).unwrap();
    let engine = open(&store);
    assert_eq!(marked(&engine), 0, "a segment that matches its hash again is whole");
    assert_eq!(state(&engine), "ready", "{:?}", finding_kinds(&engine));
    assert_eq!(query(&engine, json!({})), before);
    engine.close().unwrap();
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn a_manifest_or_database_that_cannot_be_read_now_is_not_replaced() {
    let (store, before) = history("file-not-read");
    for file in ["log/ledger/manifest.v1.msgpack", "aac.redb"] {
        let path = store.join(file);
        let held = Unreadable::hold(std::slice::from_ref(&path));
        let error = refusal(&store);
        assert_eq!(error.code, "unreadable", "{file}: {error}");
        assert!(
            error.message.starts_with(path.file_name().unwrap().to_str().unwrap()),
            "{file}: {error}"
        );
        drop(held);
        let engine = open(&store);
        let kinds = finding_kinds(&engine);
        assert!(
            !kinds
                .iter()
                .any(|k| k == "manifest_rebuilt" || k == "redb_quarantined" || k == "unclean_shutdown"),
            "{file}: {kinds:?}"
        );
        assert_eq!(
            ledger_check(&engine),
            json!("clean_close"),
            "{file}: the last close still counts"
        );
        assert_eq!(query(&engine, json!({})), before, "{file}");
        engine.close().unwrap();
    }
    assert_eq!(fs::read_dir(store.join("quarantine")).unwrap().count(), 0);
    fs::remove_dir_all(store).unwrap();
}

#[test]
fn a_clean_close_by_an_older_version_is_checked_in_full_once() {
    let (store, before) = history("older-close");
    {
        let database = redb::Database::open(store.join("aac.redb")).unwrap();
        let txn = database.begin_write().unwrap();
        let key = aac_store::engine::VERIFIED_GENERATION_META;
        let mut record: Json = serde_json::from_str(&aac_store::db::get_meta(&txn, key).unwrap().unwrap()).unwrap();
        record.as_object_mut().unwrap().remove("rule").unwrap();
        aac_store::db::set_meta(&txn, key, &record.to_string()).unwrap();
        txn.commit().unwrap();
    }
    for check in ["full", "clean_close"] {
        let engine = open(&store);
        assert_eq!(ledger_check(&engine), json!(check));
        assert_eq!(query(&engine, json!({})), before);
        engine.close().unwrap();
    }
    fs::remove_dir_all(store).unwrap();
}
