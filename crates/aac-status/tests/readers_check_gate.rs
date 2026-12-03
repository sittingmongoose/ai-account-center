use aac_files::registry::{self, Owners};
use aac_status::share::check::{ReadersCheckWriter, RunRow};
use aac_status::share::reports::{AgentReportsReader, Limits};
use aac_status::share::status_docs::{STATUS_DOCS_LIMITS, StatusDocsReader};
use aac_status::share::{NodeFs, Problem};
use serde_json::Value;
use std::collections::BTreeMap;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../../tests/spec/readers-check-vectors.json")).unwrap()
}

fn rust_owns_readers_check() -> (Vec<registry::Row>, Owners) {
    let rows = registry::parse(include_str!("../../../config/private-files.json")).unwrap();
    let row = rows
        .iter()
        .find(|row| row.id == "readers-check")
        .expect("the shipped registry carries the readers-check row");
    assert_eq!(
        row.moves_with.as_deref(),
        Some("status"),
        "the shipped registry must hand the readers-check row to the Rust service"
    );
    let files: BTreeMap<String, String> = rows
        .iter()
        .map(|row| {
            let word = if row.id == "readers-check" {
                registry::Role::RustService.word()
            } else {
                row.owner.word()
            };
            (row.id.clone(), word.to_owned())
        })
        .collect();
    let owners = Owners::from_boot(&rows, &files).unwrap();
    (rows, owners)
}

#[test]
fn the_rust_check_files_equal_the_ts_ones() {
    let v = vectors();
    let now = v["now"].as_u64().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (rel, content) in v["share"].as_object().unwrap() {
        let file = root.join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, content.as_str().unwrap()).unwrap();
    }
    let mut reports = AgentReportsReader::new(root.clone(), Limits::default());
    reports.scan(&NodeFs, now);
    let docs = StatusDocsReader::new(root.clone(), STATUS_DOCS_LIMITS);
    let pins: Vec<(String, String)> = v["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].as_str().unwrap().to_owned(), p[1].as_str().unwrap().to_owned()))
        .collect();
    let runs: Vec<RunRow> = v["runs"]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| RunRow {
            file: r["file"].as_str().unwrap().into(),
            seq: r["doc"]["seq"].as_u64().unwrap(),
            sha256: r["sha256"].as_str().unwrap().into(),
            first_seen_at: r["firstSeenAt"].as_u64().unwrap(),
        })
        .collect();
    let problems: Vec<Problem> = v["runs"]["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| Problem {
            file: p["file"].as_str().unwrap().into(),
            reason: p["reason"].as_str().unwrap().into(),
            since: p["since"].as_u64().unwrap(),
        })
        .collect();
    let mut writer = ReadersCheckWriter::new(root.clone());
    writer.record_status_scan(&reports.snapshot(), &docs.snapshot(), &pins);
    writer.record_runs(&runs, &problems);
    let (_rows, owners) = rust_owns_readers_check();
    writer.flush(&owners, now);

    let check = root.join("v1").join("readers").join("aac");
    let mut got = BTreeMap::new();
    for entry in std::fs::read_dir(&check).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if name.ends_with(".json") {
            got.insert(
                format!("v1/readers/aac/{name}"),
                std::fs::read_to_string(entry.path()).unwrap(),
            );
        }
    }
    let want: BTreeMap<String, String> = v["check"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
        .collect();
    assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>());
    for (name, body) in &want {
        assert_eq!(&got[name], body, "{name}");
    }
}

fn read_check_files(root: &std::path::Path) -> BTreeMap<String, String> {
    let check = root.join("v1").join("readers").join("aac");
    let mut got = BTreeMap::new();
    for entry in std::fs::read_dir(&check).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if name.ends_with(".json") {
            got.insert(name, std::fs::read_to_string(entry.path()).unwrap());
        }
    }
    got
}

#[test]
fn a_flush_rewrites_only_the_writers_whose_rows_changed() {
    let v = vectors();
    let now = v["now"].as_u64().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (rel, content) in v["share"].as_object().unwrap() {
        let file = root.join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, content.as_str().unwrap()).unwrap();
    }
    let mut reports = AgentReportsReader::new(root.clone(), Limits::default());
    reports.scan(&NodeFs, now);
    let docs = StatusDocsReader::new(root.clone(), STATUS_DOCS_LIMITS);
    let runs: Vec<RunRow> = v["runs"]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| RunRow {
            file: r["file"].as_str().unwrap().into(),
            seq: r["doc"]["seq"].as_u64().unwrap(),
            sha256: r["sha256"].as_str().unwrap().into(),
            first_seen_at: r["firstSeenAt"].as_u64().unwrap(),
        })
        .collect();
    let (_rows, owners) = rust_owns_readers_check();
    let mut writer = ReadersCheckWriter::new(root.clone());
    writer.record_status_scan(&reports.snapshot(), &docs.snapshot(), &[]);
    writer.record_runs(&runs, &[]);
    writer.flush(&owners, now);
    let first = read_check_files(&root);
    assert_eq!(first.len(), 2, "{first:?}");

    writer.record_status_scan(&reports.snapshot(), &docs.snapshot(), &[]);
    writer.record_runs(&runs, &[]);
    writer.flush(&owners, now + 60_000);
    assert_eq!(read_check_files(&root), first, "unchanged rows rewrite nothing");

    let mut more = runs
        .iter()
        .map(|r| RunRow {
            file: r.file.clone(),
            seq: r.seq,
            sha256: r.sha256.clone(),
            first_seen_at: r.first_seen_at,
        })
        .collect::<Vec<_>>();
    more.push(RunRow {
        file: "writers/vm.lead/runs/2026-11-07/r2.json".to_string(),
        seq: 2,
        sha256: "0".repeat(64),
        first_seen_at: now,
    });
    writer.record_runs(&more, &[]);
    writer.flush(&owners, now + 120_000);
    let third = read_check_files(&root);
    assert_eq!(
        third["mac.worker.json"], first["mac.worker.json"],
        "the untouched writer keeps its file"
    );
    assert_ne!(third["vm.lead.json"], first["vm.lead.json"]);
    assert!(
        third["vm.lead.json"].contains("runs/2026-11-07/r2.json"),
        "{}",
        third["vm.lead.json"]
    );
}
