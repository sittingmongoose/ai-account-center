#![cfg(test)]
#![allow(clippy::unwrap_used)]

use super::catalog::CompactCatalogReader;
use super::check::CompactReadersCheckWriter;
use super::quota::CompactQuotaReader;
use super::registry::{CompactRegistryReader, CompactRegistrySnapshot};
use super::reports::{CompactAgentReportsReader, CompactAgentReportsState};
use super::status_docs::CompactStatusDocsReader;
use crate::status_compose::{
    FactsSource, OwnedReportsView, RegistryInput, ReportsInput, collate_fast, compose_compact,
    spend_by_stream_compact,
};
use aac_files::read::Stat;
use aac_files::registry::{self, Owners};
use aac_status::answers_engine::{HistoryEntry, StepState, closing_card_versions};
use aac_status::produce::answers_feed::AnswersFeed;
use aac_status::produce::facts::ZoneFacts;
use aac_status::produce::sources::{self, Readings};
use aac_status::produce::usage::UsageInput;
use aac_status::read_context::{Date, Presentation};
use aac_status::read_status::{self, ReportView};
use aac_status::share::check::{ReadersCheckWriter, RunRow};
use aac_status::share::reports::{AgentReportsState, Limits, SeenReport};
use aac_status::share::status_docs::STATUS_DOCS_LIMITS;
use aac_status::share::{Dirent, NodeFs, Problem, ReadError, ShareFs, js_text};
use aac_views::js_json::Writer;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Deserialize)]
struct Node {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    mtime: Option<f64>,
    #[serde(default)]
    ino: Option<u64>,
    #[serde(default)]
    ctime: Option<f64>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    target: Option<String>,
}

#[derive(Deserialize)]
struct StepLimits {
    writers: Option<usize>,
    cards: Option<usize>,
    bytes: Option<u64>,
}

#[derive(Deserialize)]
struct DocsLimits {
    writers: Option<usize>,
    retained: Option<usize>,
}

#[derive(Deserialize)]
struct Expect {
    reports: String,
    #[serde(rename = "reportsChanged")]
    reports_changed: bool,
    quota: String,
    #[serde(rename = "quotaChanged")]
    quota_changed: bool,
    registry: Json,
    docs: Option<String>,
    #[serde(rename = "docsChanged")]
    docs_changed: Option<bool>,
    catalog: String,
}

#[derive(Deserialize)]
struct Step {
    name: String,
    now: u64,
    tree: Vec<(String, Node)>,
    errors: Json,
    limits: Option<StepLimits>,
    #[serde(rename = "docsLimits")]
    docs_limits: Option<DocsLimits>,
    expect: Expect,
}

#[derive(Deserialize)]
struct Corpus {
    root: String,
    #[serde(rename = "registryDir")]
    registry_dir: String,
    steps: Vec<Step>,
}

struct MemFs {
    tree: indexmap::IndexMap<String, Node>,
    errors: Json,
}

fn injected(errors: &Json, path: &str, op: &str) -> Option<io::Error> {
    let code = errors.get(path)?.get(op)?.as_str()?;
    Some(match code {
        "ENOENT" => io::Error::from_raw_os_error(2),
        "ENOTDIR" => io::Error::from_raw_os_error(20),
        "ESTALE" => io::Error::from_raw_os_error(116),
        "EACCES" => io::Error::from_raw_os_error(13),
        other => io::Error::other(other.to_string()),
    })
}

impl MemFs {
    fn node(&self, path: &str) -> Option<&Node> {
        self.tree.get(path)
    }

    fn resolve(&self, path: &str) -> Option<&Node> {
        let node = self.node(path)?;
        if node.kind == "link" {
            return self.resolve(node.target.as_deref()?);
        }
        Some(node)
    }
}

impl ShareFs for MemFs {
    fn list(&self, dir: &Path) -> io::Result<Vec<Dirent>> {
        let dir = dir.to_string_lossy().replace('\\', "/");
        if let Some(error) = injected(&self.errors, &dir, "list") {
            return Err(error);
        }
        let node = self
            .node(&dir)
            .ok_or_else(|| io::Error::from_raw_os_error(2))?;
        if node.kind != "dir" {
            return Err(io::Error::from_raw_os_error(20));
        }
        let prefix = format!("{dir}/");
        let mut out = Vec::new();
        for (key, node) in &self.tree {
            let Some(rest) = key.strip_prefix(&prefix) else {
                continue;
            };
            if rest.contains('/') {
                continue;
            }
            out.push(Dirent {
                name: rest.to_string(),
                is_dir: node.kind == "dir",
                is_file: node.kind == "file",
            });
        }
        Ok(out)
    }

    fn stat(&self, file: &Path) -> io::Result<Stat> {
        let file = file.to_string_lossy().replace('\\', "/");
        if let Some(error) = injected(&self.errors, &file, "stat") {
            return Err(error);
        }
        let node = self
            .resolve(&file)
            .ok_or_else(|| io::Error::from_raw_os_error(2))?;
        Ok(Stat {
            size: node
                .size
                .unwrap_or_else(|| node.content.as_deref().unwrap_or_default().len() as u64),
            mtime_ms: node.mtime.unwrap_or(0.0),
            ctime_ms: node.ctime.or(node.mtime).unwrap_or(0.0),
            device: 1,
            inode: node.ino.unwrap_or(0),
            file: node.kind == "file",
            dir: node.kind == "dir",
        })
    }

    fn read(&self, file: &Path, cap: usize) -> Result<Vec<u8>, ReadError> {
        let file = file.to_string_lossy().replace('\\', "/");
        if let Some(error) = injected(&self.errors, &file, "read") {
            return Err(ReadError::Io(error));
        }
        let node = self
            .node(&file)
            .ok_or_else(|| ReadError::Io(io::Error::from_raw_os_error(2)))?;
        match node.kind.as_str() {
            "file" => {
                let bytes = node.content.as_deref().unwrap_or_default().as_bytes();
                Ok(bytes[..bytes.len().min(cap + 1)].to_vec())
            }
            "link" => Err(ReadError::Io(io::Error::other("ELOOP"))),
            _ => Err(ReadError::Io(io::Error::other("ENOTREG"))),
        }
    }
}

fn same(step: &str, member: &str, want: &str, got: String) {
    if want != got {
        let at = want
            .bytes()
            .zip(got.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(want.len().min(got.len()));
        let from = at.saturating_sub(100);
        panic!(
            "{step}: {member} differs at byte {at}\nwant: ...{}\ngot:  ...{}",
            &want[from..want.len().min(at + 140)],
            &got[from..got.len().min(at + 140)]
        );
    }
}

#[test]
fn compact_readers_match_typescript_corpus_step_for_step() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/spec/share/cases.json");
    let text = std::fs::read_to_string(&file).expect("share parity corpus");
    let corpus: Corpus = serde_json::from_str(&text).expect("corpus parses");
    assert!(
        corpus.steps.len() >= 33,
        "share parity corpus has {} steps, expected at least 33",
        corpus.steps.len()
    );
    let root = PathBuf::from(&corpus.root);
    let regdir = PathBuf::from(&corpus.registry_dir);

    let mut reports = CompactAgentReportsReader::new(root.clone(), Limits::default());
    let mut quota = CompactQuotaReader::new(root.clone());
    let mut registry = CompactRegistryReader::new(regdir);
    let mut docs = CompactStatusDocsReader::new(root.clone(), STATUS_DOCS_LIMITS);
    let mut catalog = CompactCatalogReader::new(root.clone());

    for step in &corpus.steps {
        let fs = MemFs {
            tree: step.tree.iter().cloned().collect(),
            errors: step.errors.clone(),
        };
        let mut limited_reports;
        let reports_reader = if let Some(limits) = &step.limits {
            let base = Limits::default();
            limited_reports = CompactAgentReportsReader::new(
                root.clone(),
                Limits {
                    writers: limits.writers.unwrap_or(base.writers),
                    cards: limits.cards.unwrap_or(base.cards),
                    bytes: limits.bytes.unwrap_or(base.bytes),
                },
            );
            &mut limited_reports
        } else {
            &mut reports
        };
        let mut limited_docs;
        let docs_reader = if let Some(limits) = &step.docs_limits {
            let base = STATUS_DOCS_LIMITS;
            limited_docs = CompactStatusDocsReader::new(
                root.clone(),
                aac_status::share::status_docs::Limits {
                    writers: limits.writers.unwrap_or(base.writers),
                    retained: limits.retained.unwrap_or(base.retained),
                },
            );
            &mut limited_docs
        } else {
            &mut docs
        };

        let reports_changed = reports_reader.scan(&fs, step.now);
        let quota_changed = quota.scan(&fs, step.now);
        let docs_changed = docs_reader.scan(&fs, step.now);
        let registry_answer = match registry.scan_changes(&fs, step.now) {
            Ok(changed) => {
                let snap = registry.snapshot(step.now);
                let threads: Vec<Json> = snap
                    .data
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|row| row.to_json())
                    .collect();
                let problems: Vec<Json> = snap
                    .problems
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|p| p.to_json())
                    .collect();
                json!({
                    "threads": threads,
                    "problems": problems,
                    "changed": changed,
                })
            }
            Err(message) => json!({"error": message}),
        };
        let _catalog_changed = catalog.scan(&fs, step.now);

        let name = &step.name;
        same(
            name,
            "reports",
            &step.expect.reports,
            js_text(&reports_reader.snapshot().state_json(None)),
        );
        same(
            name,
            "quota",
            &step.expect.quota,
            js_text(&quota.state_json()),
        );
        assert_eq!(
            reports_changed, step.expect.reports_changed,
            "{name}: reports changed flag"
        );
        assert_eq!(
            quota_changed, step.expect.quota_changed,
            "{name}: quota changed flag"
        );
        same(
            name,
            "registry",
            &js_text(&step.expect.registry),
            js_text(&registry_answer),
        );
        same(
            name,
            "catalog",
            &step.expect.catalog,
            js_text(&catalog.snapshot_json()),
        );
        if let Some(want) = &step.expect.docs {
            assert_eq!(
                Some(docs_changed),
                step.expect.docs_changed,
                "{name}: docs changed flag"
            );
            same(
                name,
                "docs",
                want,
                js_text(&docs_reader.snapshot().to_state_json()),
            );
        }
    }
}

fn rust_owns_readers_check() -> Owners {
    let source = include_str!("../../../../config/private-files.json").replace(
        r#""id": "readers-check", "root": "share", "path": "v1/readers/aac/*.json", "class": "state", "maxBytes": 1048576, "mode": "0644", "owner": "ts", "agent": false, "movesWith": null"#,
        r#""id": "readers-check", "root": "share", "path": "v1/readers/aac/*.json", "class": "state", "maxBytes": 1048576, "mode": "0644", "owner": "ts", "agent": false, "movesWith": "status""#,
    );
    let rows = registry::parse(&source).unwrap();
    let files: BTreeMap<String, String> = rows
        .iter()
        .map(|row| {
            let word = if row.id == "readers-check" {
                "rust-service"
            } else {
                row.owner.word()
            };
            (row.id.clone(), word.to_owned())
        })
        .collect();
    Owners::from_boot(&rows, &files).unwrap()
}

fn read_check_files(root: &Path) -> BTreeMap<String, String> {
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
fn compact_readers_check_files_match_ts_vectors_and_dirty_flush() {
    let v: Json = serde_json::from_str(include_str!(
        "../../../../tests/spec/readers-check-vectors.json"
    ))
    .unwrap();
    let now = v["now"].as_u64().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (rel, content) in v["share"].as_object().unwrap() {
        let file = root.join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, content.as_str().unwrap()).unwrap();
    }
    let mut reports = CompactAgentReportsReader::new(root.clone(), Limits::default());
    reports.scan(&NodeFs, now);
    let docs = CompactStatusDocsReader::new(root.clone(), STATUS_DOCS_LIMITS);
    let pins: Vec<(String, String)> = v["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p[0].as_str().unwrap().to_owned(),
                p[1].as_str().unwrap().to_owned(),
            )
        })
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

    let owners = rust_owns_readers_check();
    let mut writer = CompactReadersCheckWriter::new(root.clone());
    writer.record_status_scan(&reports.snapshot(), &docs.snapshot(), &pins);
    writer.record_runs(&runs, &problems);
    writer.flush(&owners, now);

    let first = read_check_files(&root);
    let want: BTreeMap<String, String> = v["check"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, val)| {
            (
                k.strip_prefix("v1/readers/aac/").unwrap().to_owned(),
                val.as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        first, want,
        "compact check files must match TS vectors byte-for-byte"
    );

    writer.record_status_scan(&reports.snapshot(), &docs.snapshot(), &pins);
    writer.record_runs(&runs, &problems);
    writer.flush(&owners, now + 60_000);
    assert_eq!(
        read_check_files(&root),
        first,
        "unchanged rows rewrite nothing"
    );

    let mut more: Vec<RunRow> = runs
        .iter()
        .map(|r| RunRow {
            file: r.file.clone(),
            seq: r.seq,
            sha256: r.sha256.clone(),
            first_seen_at: r.first_seen_at,
        })
        .collect();
    more.push(RunRow {
        file: "writers/vm.lead/runs/2026-11-07/r2.json".to_string(),
        seq: 2,
        sha256: "0".repeat(64),
        first_seen_at: now,
    });
    writer.record_runs(&more, &problems);
    writer.flush(&owners, now + 120_000);
    let third = read_check_files(&root);
    assert_eq!(third["mac.worker.json"], first["mac.worker.json"]);
    assert_ne!(third["vm.lead.json"], first["vm.lead.json"]);
    assert!(third["vm.lead.json"].contains("runs/2026-11-07/r2.json"));
}

#[test]
fn collate_fast_matches_aac_num_collate_on_all_edge_cases() {
    let words = [
        "",
        " ",
        "_",
        "-",
        "~",
        "0",
        "9",
        "a",
        "A",
        "a ",
        "A ",
        "ab",
        "aB",
        "Ab",
        "AB",
        "a_1",
        "a-1",
        "a-b",
        "vm.lead",
        "vm.Lead",
        "vm.lead-1",
        "vm.lead_1",
        "Claude and GPT models \u{b7} 5-hour \u{b7} In T3",
        "Claude and GPT models \u{b7} Weekly \u{b7} In T3",
        "é",
        "e",
        "café",
        "cafe",
        "模型",
        "model",
        "a\tb",
        "a\nb",
        "🚀",
    ];
    for a in words {
        for b in words {
            assert_eq!(
                collate_fast(a, b),
                aac_num::intl::collate(a, b),
                "collate_fast({a:?}, {b:?})"
            );
        }
    }
}

fn history_entry(value: &Json) -> HistoryEntry {
    let state = |v: &Json| StepState {
        state: v["state"].as_str().unwrap_or("").to_owned(),
        at: v["at"].as_str().map(str::to_owned),
        detail: v["detail"].as_str().map(str::to_owned),
        attempts: v["attempts"].as_u64().unwrap_or(0),
    };
    HistoryEntry {
        id: value["id"].as_str().unwrap_or("").to_owned(),
        send_id: value["sendId"].as_str().map(str::to_owned),
        shared_only: value["sharedOnly"] == true,
        answer: value["answer"].clone(),
        card: value["card"].clone(),
        share: state(&value["share"]),
        doorbell: state(&value["doorbell"]),
    }
}

fn reports_state_from_wire(wire: &Json) -> AgentReportsState {
    let rows = |key: &str| -> Vec<Arc<SeenReport>> {
        wire[key]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                Arc::new(SeenReport {
                    file: r["file"].as_str().unwrap_or_default().to_owned(),
                    writer: r["writer"].as_str().unwrap_or_default().to_owned(),
                    doc: Arc::new(r["doc"].clone()),
                    sha256: r["sha256"].as_str().unwrap_or_default().to_owned(),
                    first_seen_at: r["firstSeenAt"].as_u64().unwrap_or(0),
                    written_at_ms: r["writtenAtMs"].as_i64().unwrap_or(0),
                    problem: r["problem"].as_object().map(|p| Problem {
                        file: p["file"].as_str().unwrap_or_default().to_owned(),
                        reason: p["reason"].as_str().unwrap_or_default().to_owned(),
                        since: p["since"].as_u64().unwrap_or(0),
                    }),
                })
            })
            .collect()
    };
    let problems = wire["problems"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|p| Problem {
            file: p["file"].as_str().unwrap_or_default().to_owned(),
            reason: p["reason"].as_str().unwrap_or_default().to_owned(),
            since: p["since"].as_u64().unwrap_or(0),
        })
        .collect();
    AgentReportsState {
        root: wire["root"].as_str().unwrap_or_default().to_owned(),
        state: match wire["state"].as_str().unwrap_or("missing") {
            "ok" => "ok",
            "error" => "error",
            _ => "missing",
        },
        scanned_at: wire["scannedAt"].as_u64(),
        complete: wire["complete"] == true,
        threads: rows("threads"),
        tasks: rows("tasks"),
        cards: rows("cards"),
        problems,
        boards: wire["boards"].as_object().cloned().unwrap_or_default(),
    }
}

fn render_view(view: &Json) -> (Vec<u8>, Vec<u8>) {
    let mut writer = Writer::with_capacity(256 * 1024);
    writer.value(view);
    writer.finish()
}

#[test]
fn compact_status_compose_matches_legacy_oracle_byte_for_byte_on_produce_vectors() {
    compose_status_vector(None);
}

#[cfg(unix)]
#[test]
fn status_payload_keeps_the_work_and_names_from_a_card_file() {
    const CARD: &str = "vm.lead--Q99";
    let root = tempfile::tempdir().expect("temporary reports share");
    let dir = root.path().join("v1/writers/vm.lead/cards");
    std::fs::create_dir_all(&dir).expect("writer cards directory");
    std::fs::write(
        dir.join(format!("{CARD}.json")),
        json!({
            "schema": "agent-reports/card@1", "id": CARD, "writer": "vm.lead", "seq": 2,
            "writtenAt": "2026-09-21T14:12:20.000Z", "project": "aac", "stream": "status",
            "title": "Review the usage chart", "kind": "action", "about": "Usage history labels",
            "streamLabel": "Card label overrides the board"
        })
        .to_string(),
    )
    .expect("write card fixture");
    let composed = compose_status_vector(Some((root.path(), CARD)));
    for (path, view) in ["legacy compose", "owned compose", "snapshot route"]
        .into_iter()
        .zip(composed)
    {
        let card = view["cards"]["open"]
            .as_array()
            .expect("open cards")
            .iter()
            .find(|card| card["id"] == CARD)
            .expect("card file appears in the composed view");
        assert_eq!(card["about"], "Usage history labels", "{path}");
        assert_eq!(
            card["streamName"], "Card label overrides the board",
            "{path}"
        );
        assert_eq!(card["projectName"], "AAC", "{path}");
        assert_eq!(card["computerName"], "Ubuntu VM", "{path}");
    }
}

fn compose_status_vector(card_file: Option<(&Path, &str)>) -> [Json; 3] {
    let vectors: Json = serde_json::from_str(include_str!(
        "../../../../tests/spec/status-produce-vectors.json"
    ))
    .unwrap();
    let input = &vectors["input"];
    let zone_json = &vectors["zone"];
    let zone = ZoneFacts {
        from: zone_json["from"].as_i64().unwrap(),
        to: zone_json["to"].as_i64().unwrap(),
        offsets: zone_json["offsets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| [row[0].as_i64().unwrap(), row[1].as_i64().unwrap()])
            .collect(),
    }
    .zone()
    .unwrap();
    let now = vectors["now"].as_i64().unwrap();
    let tz = vectors["timeZone"].as_str().unwrap();
    let offset = zone.offset_minutes(now).unwrap();
    let (clock, day) = zone.words(now).unwrap();

    let answers = AnswersFeed {
        answers: input["answers"]
            .as_array()
            .unwrap()
            .iter()
            .map(history_entry)
            .collect(),
        sends: Vec::new(),
        problem: input["answerHistoryProblem"].as_str().map(str::to_owned),
    };
    let usage = (!input["usage"].is_null()).then(|| UsageInput::parse(&input["usage"]).unwrap());
    let closed = closing_card_versions(&answers.answers);

    let mut full_machines = input["machines"].clone();
    if let (Some(map), Some(sample)) = (
        full_machines.as_object_mut(),
        input["machines"].get("mac").cloned(),
    ) {
        let ids: Vec<String> = vectors["sources"]["status-facts"]["data"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Json>(s).ok())
            .and_then(|d| d["machineIds"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        for id in ids {
            map.entry(id).or_insert_with(|| sample.clone());
        }
    }

    let mut legacy_state = reports_state_from_wire(&input["reports"]);
    if let Some((root, id)) = card_file {
        let mut reader = aac_status::share::reports::AgentReportsReader::new(
            root.to_path_buf(),
            Limits::default(),
        );
        assert!(reader.scan(
            &NodeFs,
            u64::try_from(now).expect("nonnegative fixture time")
        ));
        let card = reader
            .snapshot()
            .cards
            .into_iter()
            .find(|card| card.doc["id"] == id)
            .expect("valid fixture card in reports scan");
        legacy_state.cards.push(card);
    }
    let legacy_state = Arc::new(legacy_state);
    let legacy_report_view = ReportView::new(Arc::clone(&legacy_state), &closed, None);
    let legacy_sources = sources::build(&Readings {
        reports: sources::Reports::Native(&legacy_report_view),
        quota: &input["quota"],
        pinned: &input["pinned"],
        registry: &input["registry"],
        machines: &full_machines,
        browsers: &input["browsers"],
        simlock: &input["simlock"],
        usage: usage.as_ref(),
        answers: &answers,
        time_zone: tz,
        now,
        offset_minutes: offset,
        zone: &zone,
    })
    .unwrap();
    let legacy_quota: Json = serde_json::from_str(&legacy_sources.quota).unwrap();
    let legacy_pinned: Json = serde_json::from_str(&legacy_sources.pinned).unwrap();
    let legacy_collected: Json = serde_json::from_str(&legacy_sources.collected).unwrap();
    let legacy_answers: Json = serde_json::from_str(&legacy_sources.answers).unwrap();
    let legacy_facts_data: Json = serde_json::from_str(&legacy_sources.facts_data).unwrap();
    let legacy_pres: Arc<Presentation> =
        Arc::new(serde_json::from_str(&legacy_sources.facts).unwrap());
    let now_val = Json::from(now);
    let mut legacy_parts: Vec<(&str, &Json)> = vec![("now", &now_val)];
    for obj in [
        &legacy_quota,
        &legacy_pinned,
        &legacy_collected,
        &legacy_answers,
        &legacy_facts_data,
    ] {
        for (k, v) in obj.as_object().unwrap() {
            legacy_parts.push((k.as_str(), v));
        }
    }
    let (legacy_view, _) = read_status::compose_with_reports(
        legacy_parts,
        Some(&legacy_report_view),
        Arc::clone(&legacy_pres),
        (now, Date::of_now(now, clock.clone(), day.clone()).unwrap()),
        [None, None],
    )
    .unwrap();
    let (legacy_bytes, legacy_identity) = render_view(&legacy_view);

    let compact_reports = Arc::new(CompactAgentReportsState::from_agent_reports_state(
        &legacy_state,
    ));
    let owned_reports = OwnedReportsView::new(Arc::clone(&compact_reports), &closed);
    let compact_registry = CompactRegistrySnapshot::from_json(&input["registry"]);
    let compact_spend_panel = spend_by_stream_compact(
        &input["quota"],
        &compact_reports.tasks,
        &zone,
        now,
        offset,
        usage
            .as_ref()
            .map(UsageInput::account_order)
            .unwrap_or_default(),
    )
    .unwrap();
    assert_eq!(
        js_text(&compact_spend_panel),
        js_text(&legacy_quota["spendByStream"]),
        "spendByStream panel must be byte-identical"
    );

    let compact_quota = json!({
        "quota": input["quota"],
        "spendByStream": compact_spend_panel,
    });
    let mut compact_parts: Vec<(&str, &Json)> = vec![
        ("now", &now_val),
        ("quota", &compact_quota["quota"]),
        ("spendByStream", &compact_quota["spendByStream"]),
        ("pinned", &legacy_pinned["pinned"]),
        ("machines", &legacy_collected["machines"]),
        ("browsers", &legacy_collected["browsers"]),
        ("simlock", &legacy_collected["simlock"]),
        ("usage", &legacy_collected["usage"]),
        ("answers", &legacy_answers["answers"]),
        ("sends", &legacy_answers["sends"]),
        (
            "answerHistoryProblem",
            &legacy_answers["answerHistoryProblem"],
        ),
    ];
    for (k, v) in legacy_facts_data.as_object().unwrap() {
        compact_parts.push((k.as_str(), v));
    }

    let (compact_view_zone, _) = compose_compact(
        compact_parts.clone(),
        ReportsInput::Compact(&owned_reports),
        RegistryInput::Compact(&compact_registry),
        &FactsSource::OwnedZone(zone.clone()),
        now,
        clock.clone(),
        day.clone(),
        [None, None],
    )
    .unwrap();
    #[cfg(unix)]
    if let Some((root, id)) = card_file {
        let mut snapshot = legacy_view.clone();
        snapshot["cards"]["open"]
            .as_array_mut()
            .expect("open snapshot cards")
            .iter_mut()
            .filter(|card| card["id"] == id)
            .for_each(|card| {
                let row = card.as_object_mut().expect("card object");
                for key in ["streamName", "projectName", "computerName"] {
                    row.remove(key);
                }
            });
        let body = json!({"snapshot": snapshot}).to_string();
        let routed = crate::read_routes::answer(
            crate::table::Handler::Status,
            "/api/status",
            false,
            root,
            body.as_bytes(),
            None,
        )
        .expect("status snapshot route");
        return [legacy_view, compact_view_zone, routed];
    }
    let (compact_bytes_zone, compact_id_zone) = render_view(&compact_view_zone);
    assert_eq!(
        String::from_utf8_lossy(&compact_bytes_zone),
        String::from_utf8_lossy(&legacy_bytes),
        "OwnedZone compact Status bytes must equal legacy oracle byte-for-byte"
    );
    assert_eq!(compact_id_zone, legacy_identity, "ETag identity must match");

    let (compact_view_wire, _) = compose_compact(
        compact_parts,
        ReportsInput::Compact(&owned_reports),
        RegistryInput::Compact(&compact_registry),
        &FactsSource::Wire(legacy_pres),
        now,
        clock,
        day,
        [None, None],
    )
    .unwrap();
    let (compact_bytes_wire, compact_id_wire) = render_view(&compact_view_wire);
    assert_eq!(compact_bytes_wire, legacy_bytes);
    assert_eq!(compact_id_wire, legacy_identity);
    [legacy_view, compact_view_zone, compact_view_wire]
}

#[test]
fn live_scale_compact_status_and_check_are_byte_identical_and_fast() {
    let now: i64 = 1_795_000_000_000;
    let now_u64 = now as u64;
    let zone = ZoneFacts {
        from: now - 30 * 86_400_000,
        to: now + 30 * 86_400_000,
        offsets: vec![[now - 30 * 86_400_000, -300]],
    }
    .zone()
    .unwrap();
    let (clock, day) = zone.words(now).unwrap();
    let recent_iso = aac_num::ecma::to_iso_string(now - 120_000).unwrap();
    let old_iso = aac_num::ecma::to_iso_string(now - 90_000_000).unwrap();

    let mut threads = Vec::with_capacity(1_000);
    let mut tasks = Vec::with_capacity(200);
    let mut cards = Vec::with_capacity(400);
    let mut registry_rows = Vec::with_capacity(5_000);

    for idx in 0..1_000usize {
        let machine = ["vm", "mac", "windows", "nas1"][idx % 4];
        let writer = format!("{machine}.worker-{idx:04}");
        let state = ["working", "waiting", "blocked", "idle", "done"][idx % 5];
        let seen_ms = if idx < 800 {
            now - (idx as i64 * 1_000)
        } else {
            now - 100_000_000
        };
        let doc = json!({
            "writer": writer,
            "seq": (idx as u64) + 1,
            "writtenAt": if idx < 800 { &recent_iso } else { &old_iso },
            "ttlSeconds": if idx % 3 == 0 { Json::Null } else { json!(3600) },
            "agent": {
                "name": format!("worker-{idx:04}"),
                "harness": "claude-code",
                "model": "claude-opus-4-7",
                "effort": "high",
                "account": "acct-1",
                "machine": machine,
                "t3Thread": format!("t3-{idx:04}"),
                "parent": null
            },
            "project": format!("proj-{}", idx % 12),
            "stream": format!("stream-{}", idx % 30),
            "state": state,
            "doing": format!("Working on task {idx}"),
            "blockedOn": if state == "blocked" {
                json!({
                    "kind": if idx % 10 == 0 { "owner" } else { "review" },
                    "what": format!("Card Q{idx}: waiting"),
                    "since": &recent_iso,
                    "short": null,
                    "until": null,
                    "card": if idx % 10 == 0 { json!(format!("Q{idx}")) } else { Json::Null }
                })
            } else {
                Json::Null
            },
            "progress": {"done": idx % 10, "total": 10, "unit": "tasks"},
            "links": if idx % 20 == 0 {
                json!([{"label": "Board", "path": format!("/share/boards/b-{idx}.md")}])
            } else {
                json!([])
            }
        });
        let sha = format!("{idx:064x}");
        threads.push(Arc::new(SeenReport {
            file: format!("writers/{writer}/thread.json"),
            writer: writer.clone(),
            doc: Arc::new(doc),
            sha256: sha,
            first_seen_at: seen_ms as u64,
            written_at_ms: seen_ms,
            problem: None,
        }));
    }

    for idx in 0..200usize {
        let writer = format!("vm.lead-{idx:03}");
        let item_states = ["todo", "working", "review", "blocked", "landed", "done"];
        let items: Vec<Json> = (0..10usize)
            .map(|j| {
                let state = item_states[j % 6];
                json!({
                    "id": format!("T-{idx}-{j}"),
                    "title": format!("Item {j} on stream {idx}"),
                    "state": state,
                    "owner": format!("worker-{}", j % 5),
                    "branch": format!("feat/t-{idx}-{j}"),
                    "head": format!("{:07x}", idx * 100 + j),
                    "reviews": [],
                    "landed": null,
                    "blockedOn": null,
                    "note": null,
                    "why": null,
                    "updatedAt": &recent_iso
                })
            })
            .collect();
        let doc = json!({
            "writer": writer,
            "seq": 5,
            "writtenAt": &recent_iso,
            "project": format!("proj-{}", idx % 12),
            "projectLabel": format!("Project {}", idx % 12),
            "stream": format!("stream-{idx}"),
            "streamLabel": format!("Stream {idx}"),
            "owner": format!("lead-{idx:03}"),
            "goal": format!("Deliver stream {idx}"),
            "board": format!("/share/boards/tasks-{idx}.md"),
            "items": items
        });
        tasks.push(Arc::new(SeenReport {
            file: format!("writers/{writer}/tasks.json"),
            writer: writer.clone(),
            doc: Arc::new(doc),
            sha256: format!("{:064x}", 10_000 + idx),
            first_seen_at: (now - 60_000) as u64,
            written_at_ms: now - 60_000,
            problem: None,
        }));
    }

    for idx in 0..400usize {
        let writer = format!("vm.worker-{:04}", idx % 100);
        let id = format!("{writer}--Q{idx}");
        let is_open = idx < 10;
        let urgency = ["now", "today", "this-week", "whenever"][idx % 4];
        let doc = json!({
            "id": id,
            "writer": writer,
            "seq": 1,
            "writtenAt": &recent_iso,
            "project": format!("proj-{}", idx % 12),
            "stream": format!("stream-{}", idx % 30),
            "askedBy": "worker",
            "state": if is_open { "open" } else { "withdrawn" },
            "label": format!("Q{idx}"),
            "title": format!("Question {idx}"),
            "now": "Context text for card.",
            "nowAsOf": null,
            "oldAnswer": null,
            "whatChanged": null,
            "options": [
                {"key": "A", "label": "Yes", "gets": "Fast", "costs": null, "media": [], "sections": [], "stance": null},
                {"key": "B", "label": "No", "gets": null, "costs": "Slow", "media": [], "sections": [], "stance": null}
            ],
            "recommendation": null,
            "multiple": false,
            "urgency": urgency,
            "blocks": null,
            "sections": [],
            "batch": null,
            "kind": "question",
            "askedAt": &recent_iso
        });
        cards.push(Arc::new(SeenReport {
            file: format!("writers/{writer}/cards/{id}.json"),
            writer,
            doc: Arc::new(doc),
            sha256: format!("{:064x}", 20_000 + idx),
            first_seen_at: (now - 30_000) as u64,
            written_at_ms: now - 30_000,
            problem: None,
        }));
    }

    for idx in 0..5_000usize {
        let recent = idx < 250;
        let machine = ["vm", "mac", "windows", "nas1"][idx % 4];
        registry_rows.push(json!({
            "name": format!("reg-thread-{idx:05}"),
            "kind": "agent",
            "machine": machine,
            "about": format!("Agent {idx} doing work"),
            "lastSeen": if recent { &recent_iso } else { &old_iso },
            "readAt": now_u64 - 5_000,
            "problem": null
        }));
    }

    let registry_json = json!({
        "data": registry_rows,
        "asOf": now_u64 - 5_000,
        "error": null,
        "problems": []
    });
    let mut boards = serde_json::Map::new();
    for idx in 0..200usize {
        boards.insert(
            format!("/share/boards/tasks-{idx}.md"),
            json!((now - 45_000) as f64 + 0.25),
        );
    }

    let legacy_reports_state = Arc::new(AgentReportsState {
        root: "/share/reports".to_owned(),
        state: "ok",
        scanned_at: Some(now_u64 - 2_000),
        complete: true,
        threads,
        tasks,
        cards,
        problems: Vec::new(),
        boards,
    });
    let compact_reports_state = Arc::new(CompactAgentReportsState::from_agent_reports_state(
        &legacy_reports_state,
    ));
    let compact_registry = CompactRegistrySnapshot::from_json(&registry_json);
    let closed: HashSet<String> = HashSet::new();

    let machines: serde_json::Map<String, Json> = aac_status::computers::machine_ids()
        .into_iter()
        .map(|id| {
            (
                id.to_owned(),
                json!({"data": null, "asOf": null, "error": null}),
            )
        })
        .collect();
    let mut machines_json = Json::Object(machines);
    machines_json["mac"]["error"] = json!({"reason": "ssh failed", "since": now - 60_000});
    let browsers_json = json!({
        "data": [{
            "machine": "vm",
            "label": "Ubuntu VM",
            "browsers": {"running": 0, "max": 4},
            "recordings": {"running": 0, "max": 2},
            "gpuPct": null,
            "memGb": 16.0,
            "sessions": [],
            "error": null,
            "readAt": now - 5_000,
            "problem": null
        }],
        "asOf": now - 5_000,
        "error": null,
        "problems": [],
        "waiting": ["mac", "nas1"]
    });
    let simlock_json = json!({"data": null, "asOf": null, "error": null});
    let pinned_json = json!({"unavailable": "not read"});
    let quota_json = Json::Null;
    let answers = AnswersFeed {
        answers: Vec::new(),
        sends: Vec::new(),
        problem: None,
    };

    let legacy_rv = ReportView::new(Arc::clone(&legacy_reports_state), &closed, None);
    let legacy_sources = sources::build(&Readings {
        reports: sources::Reports::Native(&legacy_rv),
        quota: &quota_json,
        pinned: &pinned_json,
        registry: &registry_json,
        machines: &machines_json,
        browsers: &browsers_json,
        simlock: &simlock_json,
        usage: None,
        answers: &answers,
        time_zone: "America/New_York",
        now,
        offset_minutes: -300,
        zone: &zone,
    })
    .unwrap();
    let legacy_quota: Json = serde_json::from_str(&legacy_sources.quota).unwrap();
    let legacy_pinned: Json = serde_json::from_str(&legacy_sources.pinned).unwrap();
    let legacy_collected: Json = serde_json::from_str(&legacy_sources.collected).unwrap();
    let legacy_answers: Json = serde_json::from_str(&legacy_sources.answers).unwrap();
    let legacy_facts_data: Json = serde_json::from_str(&legacy_sources.facts_data).unwrap();
    let legacy_pres: Arc<Presentation> =
        Arc::new(serde_json::from_str(&legacy_sources.facts).unwrap());
    let now_val = Json::from(now);
    let mut legacy_parts: Vec<(&str, &Json)> = vec![("now", &now_val)];
    for obj in [
        &legacy_quota,
        &legacy_pinned,
        &legacy_collected,
        &legacy_answers,
        &legacy_facts_data,
    ] {
        for (k, v) in obj.as_object().unwrap() {
            legacy_parts.push((k.as_str(), v));
        }
    }

    let t0 = std::time::Instant::now();
    let (legacy_view, _) = read_status::compose_with_reports(
        legacy_parts.clone(),
        Some(&legacy_rv),
        Arc::clone(&legacy_pres),
        (now, Date::of_now(now, clock.clone(), day.clone()).unwrap()),
        [None, None],
    )
    .unwrap();
    let legacy_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (legacy_bytes, legacy_id) = render_view(&legacy_view);
    let source_state = |id: &str| {
        legacy_view["sources"]
            .as_array()
            .and_then(|sources| sources.iter().find(|source| source["id"] == id))
            .map(|source| source["state"].clone())
    };
    assert_eq!(source_state("browsers"), Some(json!("waiting")));
    assert_eq!(source_state("machines"), Some(json!("stale")));

    let owned_reports = OwnedReportsView::new(Arc::clone(&compact_reports_state), &closed);
    let mut compact_parts: Vec<(&str, &Json)> = vec![
        ("now", &now_val),
        ("quota", &legacy_quota["quota"]),
        ("spendByStream", &legacy_quota["spendByStream"]),
        ("pinned", &legacy_pinned["pinned"]),
        ("machines", &legacy_collected["machines"]),
        ("browsers", &legacy_collected["browsers"]),
        ("simlock", &legacy_collected["simlock"]),
        ("usage", &legacy_collected["usage"]),
        ("answers", &legacy_answers["answers"]),
        ("sends", &legacy_answers["sends"]),
        (
            "answerHistoryProblem",
            &legacy_answers["answerHistoryProblem"],
        ),
    ];
    for (k, v) in legacy_facts_data.as_object().unwrap() {
        compact_parts.push((k.as_str(), v));
    }

    let t1 = std::time::Instant::now();
    let (compact_view, _) = compose_compact(
        compact_parts.clone(),
        ReportsInput::Compact(&owned_reports),
        RegistryInput::Compact(&compact_registry),
        &FactsSource::OwnedZone(zone.clone()),
        now,
        clock.clone(),
        day.clone(),
        [None, None],
    )
    .unwrap();
    let compact_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let (compact_bytes, compact_id) = render_view(&compact_view);

    assert_eq!(
        compact_bytes, legacy_bytes,
        "live-scale Status JSON must be byte-identical"
    );
    assert_eq!(compact_id, legacy_id, "live-scale ETag identity must match");
    eprintln!(
        "live-scale Status compose: legacy={legacy_ms:.2}ms compact={compact_ms:.2}ms bytes={}",
        compact_bytes.len()
    );
    let (mut legacy_min, mut compact_min) = (f64::MAX, f64::MAX);
    for _ in 0..3 {
        let started = std::time::Instant::now();
        let _ = read_status::compose_with_reports(
            legacy_parts.clone(),
            Some(&legacy_rv),
            Arc::clone(&legacy_pres),
            (now, Date::of_now(now, clock.clone(), day.clone()).unwrap()),
            [None, None],
        )
        .unwrap();
        legacy_min = legacy_min.min(started.elapsed().as_secs_f64() * 1000.0);
        let owned = OwnedReportsView::new(Arc::clone(&compact_reports_state), &closed);
        let started = std::time::Instant::now();
        let _ = compose_compact(
            compact_parts.clone(),
            ReportsInput::Compact(&owned),
            RegistryInput::Compact(&compact_registry),
            &FactsSource::OwnedZone(zone.clone()),
            now,
            clock.clone(),
            day.clone(),
            [None, None],
        )
        .unwrap();
        compact_min = compact_min.min(started.elapsed().as_secs_f64() * 1000.0);
    }
    assert!(
        compact_min <= legacy_min * 2.0 + 5.0,
        "the compact compose must stay within twice the legacy one: compact={compact_min:.2}ms \
         legacy={legacy_min:.2}ms"
    );

    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let root_a = dir_a.path().canonicalize().unwrap();
    let root_b = dir_b.path().canonicalize().unwrap();
    let owners = rust_owns_readers_check();
    let empty_legacy_docs = aac_status::share::status_docs::StatusDocsState {
        state: "ok",
        scanned_at: Some(now_u64),
        docs: Vec::new(),
        problems: Vec::new(),
    };
    let empty_compact_docs = super::status_docs::CompactStatusDocsState::empty();
    let pins = vec![("t3-0000".to_owned(), "Pinned Zero".to_owned())];
    let sample_runs: Vec<RunRow> = (0..50usize)
        .map(|i| RunRow {
            file: format!("writers/vm.worker-{:04}/runs/2026-11-26/r-{i}.json", i % 20),
            seq: (i + 1) as u64,
            sha256: format!("{:064x}", 50_000 + i),
            first_seen_at: now_u64,
        })
        .collect();
    let mut legacy_check = ReadersCheckWriter::new(root_a.clone());
    let mut compact_check = CompactReadersCheckWriter::new(root_b.clone());
    let mut small_legacy = (*legacy_reports_state).clone();
    small_legacy.threads.truncate(40);
    small_legacy.tasks.truncate(10);
    small_legacy.cards.truncate(20);
    let small_compact = CompactAgentReportsState::from_agent_reports_state(&small_legacy);
    legacy_check.record_status_scan(&small_legacy, &empty_legacy_docs, &pins);
    legacy_check.record_runs(&sample_runs, &[]);
    legacy_check.flush(&owners, now_u64);

    compact_check.record_status_scan(&small_compact, &empty_compact_docs, &pins);
    compact_check.record_runs(&sample_runs, &[]);
    compact_check.flush(&owners, now_u64);

    assert_eq!(
        read_check_files(&root_b),
        read_check_files(&root_a),
        "CompactReadersCheckWriter files must match ReadersCheckWriter byte-for-byte"
    );
}

pub(super) fn compose_status_for_test(
    reports_state: Arc<CompactAgentReportsState>,
    quota_json: &Json,
    now: i64,
) -> Json {
    let now_u64 = now as u64;
    let zone = ZoneFacts {
        from: now - 30 * 86_400_000,
        to: now + 30 * 86_400_000,
        offsets: vec![[now - 30 * 86_400_000, -300]],
    }
    .zone()
    .unwrap();
    let (clock, day) = zone.words(now).unwrap();
    let recent_iso = aac_num::ecma::to_iso_string(now - 5_000).unwrap();
    let machine_ids: Vec<&'static str> = aac_status::computers::machine_ids();
    let machine_labels: serde_json::Map<String, Json> = machine_ids
        .iter()
        .map(|id| {
            let label = aac_status::computers::computer(id)
                .and_then(|row| row["machineLabel"].as_str())
                .unwrap_or(id);
            ((*id).to_owned(), json!(label))
        })
        .collect();
    let machines: serde_json::Map<String, Json> = machine_ids
        .iter()
        .map(|id| {
            (
                (*id).to_owned(),
                json!({
                    "data": {
                        "cores": 8,
                        "load1": 1.0,
                        "busyPct": 12,
                        "memAvailableBytes": 16.0 * 1024.0 * 1024.0 * 1024.0,
                        "memTotalBytes": 32.0 * 1024.0 * 1024.0 * 1024.0,
                        "disk": {
                            "mount": "/",
                            "freeBytes": 200.0 * 1024.0 * 1024.0 * 1024.0,
                            "totalBytes": 500.0 * 1024.0 * 1024.0 * 1024.0
                        },
                        "cpuReadAt": now - 5_000,
                        "diskReadAt": now - 5_000,
                        "memoryReadAt": now - 5_000
                    },
                    "asOf": now - 5_000,
                    "error": null,
                    "problems": []
                }),
            )
        })
        .collect();
    let machines_json = Json::Object(machines);
    let browser_rows: Vec<Json> = machine_ids
        .iter()
        .map(|id| {
            json!({
                "machine": id,
                "label": id,
                "browsers": {"running": 0, "max": 4},
                "recordings": {"running": 0, "max": 2},
                "gpuPct": null,
                "memGb": 16.0,
                "sessions": [],
                "error": null,
                "readAt": now - 5_000,
                "problem": null
            })
        })
        .collect();
    let browsers_json = json!({
        "data": browser_rows,
        "asOf": now - 5_000,
        "error": null,
        "problems": []
    });
    let simlock_json = json!({
        "data": {"capacity": [], "leases": [], "problems": []},
        "asOf": now - 5_000,
        "error": null,
        "problems": []
    });
    let usage_json = json!({
        "sampledAt": recent_iso,
        "staleAfterSeconds": 300,
        "accounts": []
    });
    let registry_json = json!({
        "data": [],
        "asOf": now_u64 - 5_000,
        "error": null,
        "problems": []
    });
    let compact_registry = CompactRegistrySnapshot::from_json(&registry_json);
    let pinned_json = json!({
        "asOfMs": now - 5_000,
        "head": "0 pinned in T3",
        "counts": {"pinned": 0},
        "machineProblems": [],
        "statusProblems": [],
        "updates": []
    });
    let spend_by_stream = spend_by_stream_compact(
        quota_json,
        &reports_state.tasks,
        &zone,
        now,
        -300,
        Vec::new(),
    )
    .unwrap();
    let owned_reports = OwnedReportsView::new(reports_state, &HashSet::new());
    let now_val = Json::from(now);
    let machine_ids_json = json!(machine_ids);
    let machine_labels_json = Json::Object(machine_labels);
    let empty_arr = json!([]);
    let null_val = Json::Null;
    let hidden_names = json!(["aac-answers"]);
    let parts: Vec<(&str, &Json)> = vec![
        ("now", &now_val),
        ("quota", quota_json),
        ("spendByStream", &spend_by_stream),
        ("pinned", &pinned_json),
        ("machines", &machines_json),
        ("browsers", &browsers_json),
        ("simlock", &simlock_json),
        ("usage", &usage_json),
        ("answers", &empty_arr),
        ("sends", &empty_arr),
        ("answerHistoryProblem", &null_val),
        ("machineIds", &machine_ids_json),
        ("machineLabels", &machine_labels_json),
        ("hiddenThreadNames", &hidden_names),
    ];
    let (view, _) = compose_compact(
        parts,
        ReportsInput::Compact(&owned_reports),
        RegistryInput::Compact(&compact_registry),
        &FactsSource::OwnedZone(zone),
        now,
        clock,
        day,
        [None, None],
    )
    .unwrap();
    view
}

#[test]
fn tasks_with_spaces_in_project_or_stream_are_accepted_while_invalid_files_stay_problems() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let writers = root.join("v1/writers");
    for (writer, doc) in [
        (
            "vm.wizard-gaps",
            json!({
                "schema": "agent-reports/tasks@1",
                "writer": "vm.wizard-gaps",
                "seq": 3,
                "writtenAt": "2026-11-29T20:41:57Z",
                "project": "puppet-master",
                "stream": "Planning Wizard",
                "owner": "wizard-gaps",
                "items": [
                    {"id": "W-1", "title": "Fix wizard gap", "state": "in_progress"}
                ]
            }),
        ),
        (
            "vm.c-fix79-reg-tmo",
            json!({
                "schema": "agent-reports/tasks@1",
                "writer": "vm.c-fix79-reg-tmo",
                "seq": 2,
                "writtenAt": "2026-11-26T06:41:16Z",
                "project": "Puppet Master",
                "stream": "Closure audit",
                "owner": "c-fix79-reg-tmo",
                "items": [
                    {"id": "C-1", "title": "Audit closure", "state": "done"}
                ]
            }),
        ),
        (
            "vm.broken",
            json!({
                "schema": "agent-reports/tasks@1",
                "writer": "vm.broken",
                "seq": 1,
                "writtenAt": "2026-11-29T20:00:00Z",
                "project": "",
                "stream": "S",
                "items": []
            }),
        ),
    ] {
        let wdir = writers.join(writer);
        std::fs::create_dir_all(&wdir).unwrap();
        std::fs::write(wdir.join("tasks.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    }

    let mut reader = CompactAgentReportsReader::new(root.to_path_buf(), Limits::default());
    let now = 1_795_985_000_000_u64;
    assert!(reader.scan(&NodeFs, now));
    let snap = reader.snapshot();
    assert_eq!(
        snap.tasks.len(),
        2,
        "schema-valid tasks.json with spaces in project/stream must be accepted: problems={:?}",
        snap.problems
    );
    let streams: Vec<&str> = snap
        .tasks
        .iter()
        .filter_map(|row| row.tasks().map(|t| t.stream.as_ref()))
        .collect();
    assert!(streams.contains(&"Planning Wizard"), "{streams:?}");
    assert!(streams.contains(&"Closure audit"), "{streams:?}");
    assert_eq!(snap.problems.len(), 1, "{:?}", snap.problems);
    assert_eq!(
        snap.problems[0].file.as_ref(),
        "writers/vm.broken/tasks.json"
    );
}

#[test]
fn unreadable_files_from_other_threads_keep_agent_reports_current_and_listed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let good_dir = root.join("v1/writers/vm.good-lead");
    let bad_dir = root.join("v1/writers/windows.bad-worker");
    std::fs::create_dir_all(&good_dir).unwrap();
    std::fs::create_dir_all(&bad_dir).unwrap();
    std::fs::write(
        good_dir.join("thread.json"),
        serde_json::to_vec(&json!({
            "schema": "agent-reports/thread@1",
            "writer": "vm.good-lead",
            "seq": 1,
            "writtenAt": "2026-11-29T20:40:00.000Z",
            "ttlSeconds": 1800,
            "agent": {"name": "good-lead", "machine": "vm"},
            "project": "aac",
            "stream": "status",
            "state": "working",
            "doing": "Checking status"
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(bad_dir.join("tasks.json"), "{not-valid-json").unwrap();

    let now: i64 = 1_795_985_000_000;
    let mut reader = CompactAgentReportsReader::new(root.to_path_buf(), Limits::default());
    reader.scan(&NodeFs, (now - 5_000) as u64);
    let snap = Arc::new(reader.snapshot());
    assert_eq!(snap.threads.len(), 1);
    assert_eq!(snap.problems.len(), 1);

    let view = compose_status_for_test(Arc::clone(&snap), &Json::Null, now);
    let reports_src = view["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "agent-reports")
        .unwrap();
    assert_eq!(
        reports_src["state"], "ok",
        "bad file from another thread must not mark agent-reports not current: {reports_src}"
    );
    assert_eq!(view["headline"]["counts"]["staleSources"], 0);
    let probs = view["reportProblems"].as_array().unwrap();
    assert_eq!(probs.len(), 1);
    assert_eq!(probs[0]["file"], "writers/windows.bad-worker/tasks.json");

    let only_bad = tempfile::tempdir().unwrap();
    let only_bad_dir = only_bad.path().join("v1/writers/windows.only-bad");
    std::fs::create_dir_all(&only_bad_dir).unwrap();
    std::fs::write(only_bad_dir.join("tasks.json"), "{broken").unwrap();
    let mut reader2 =
        CompactAgentReportsReader::new(only_bad.path().to_path_buf(), Limits::default());
    reader2.scan(&NodeFs, (now - 5_000) as u64);
    let view2 = compose_status_for_test(Arc::new(reader2.snapshot()), &Json::Null, now);
    let reports_src2 = view2["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "agent-reports")
        .unwrap();
    assert_eq!(reports_src2["state"], "unreadable");
    assert_eq!(view2["headline"]["counts"]["staleSources"], 1);
}

#[test]
fn quota_bad_unattributed_row_is_skipped_and_counted_without_rejecting_report() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let qdir = root.join("v1/quota");
    std::fs::create_dir_all(&qdir).unwrap();
    let report = json!({
        "schema": "quota-report@1",
        "writer": "vm.quota-watch",
        "seq": 42,
        "writtenAt": "2026-11-29T20:39:16.000Z",
        "generatedAt": "2026-11-29T20:39:16.000Z",
        "estimate": true,
        "methodId": "token-share-at-list-price",
        "method": "Each meter is split by token share.",
        "streamEstimates": {
            "day": {
                "period": "day-2026-11-29",
                "start": "2026-11-29T05:00:00.000Z",
                "end": "2026-11-29T20:39:16.000Z",
                "coverage": 0.9,
                "rows": [
                    {
                        "stream": "STATUS",
                        "account": "claude:me",
                        "meter": "seven_day",
                        "unit": "percent",
                        "value": 2.5,
                        "estimate": true
                    }
                ]
            },
            "week": null,
            "window": null
        },
        "budgetRows": [
            {
                "stream": "STATUS",
                "desc": "Claude weekly",
                "accounts": ["claude:me"],
                "unit": "percent",
                "meter": "seven_day",
                "per": "week",
                "limit": 50,
                "use": 12.0,
                "known": true,
                "percent": 24,
                "period": "week-2026-11-23",
                "coverage": 0.9
            },
            {
                "stream": "",
                "desc": "Malformed budget row",
                "accounts": ["claude:me"],
                "unit": "percent",
                "meter": "seven_day",
                "known": true
            }
        ],
        "unattributedRows": [
            {
                "account": "codex:gmail",
                "meter": "seven_day",
                "unit": "percent",
                "amount": 1.0,
                "reason": "(no stream)",
                "why": "threads no stream rule claims",
                "estimate": true
            },
            {
                "account": null,
                "provider": "claude",
                "meter": null,
                "unit": "weight",
                "amount": null,
                "weight": 0.05871512,
                "reason": "(account unknown)",
                "why": "sessions whose account couldn't be told are in no account's split",
                "estimate": true
            }
        ],
        "machinesNotScanned": []
    });
    std::fs::write(
        qdir.join("report.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();

    let now: i64 = 1_795_985_000_000;
    let mut reader = CompactQuotaReader::new(root.to_path_buf());
    assert!(reader.scan(&NodeFs, (now - 5_000) as u64));
    let state = reader.state_json();
    assert_eq!(state["state"], "ok");
    assert!(
        state["problem"].is_null(),
        "bad row must be skipped, not reject the report: {state}"
    );
    assert_eq!(
        state["good"]["doc"]["unattributed"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(state["good"]["doc"]["budgets"].as_array().unwrap().len(), 1);
    assert_eq!(state["good"]["skippedRows"], 2);

    let empty_reports = Arc::new(CompactAgentReportsState::from_agent_reports_state(
        &AgentReportsState {
            root: "/fixture".into(),
            state: "ok",
            scanned_at: Some((now - 5_000) as u64),
            complete: true,
            threads: Vec::new(),
            tasks: Vec::new(),
            cards: Vec::new(),
            problems: Vec::new(),
            boards: serde_json::Map::new(),
        },
    ));
    let view = compose_status_for_test(empty_reports, &state, now);
    let quota_src = view["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "quota-watch")
        .unwrap();
    assert_eq!(quota_src["state"], "ok", "{quota_src}");
    assert!(
        quota_src["detail"]
            .as_str()
            .unwrap()
            .contains("2 invalid rows skipped"),
        "{quota_src}"
    );
    assert_eq!(view["spend"]["skippedRows"], 2);
    assert_eq!(view["headline"]["counts"]["staleSources"], 0);

    let broken_header = json!({
        "schema": "quota-report@999",
        "writer": "vm.quota-watch",
        "seq": 43,
        "writtenAt": "2026-11-29T20:49:16.000Z",
        "estimate": true
    });
    std::fs::write(
        qdir.join("report.json"),
        serde_json::to_vec(&broken_header).unwrap(),
    )
    .unwrap();
    assert!(reader.scan(&NodeFs, now as u64));
    let refused = reader.state_json();
    assert_eq!(
        refused["problem"]["reason"],
        "schema is missing or not valid"
    );
    assert_eq!(refused["good"]["doc"]["seq"], 42);
}

#[test]
fn a_stale_tasks_stream_stays_listed_and_out_of_every_headline_count() {
    let now: i64 = 1_795_985_000_000;
    let iso = |at: i64| aac_num::ecma::to_iso_string(at).unwrap();
    let day = 86_400_000_i64;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fresh_dir = root.join("v1/writers/vm.fresh-scout");
    let stale_dir = root.join("v1/writers/vm.stale-scout");
    std::fs::create_dir_all(&fresh_dir).unwrap();
    std::fs::create_dir_all(&stale_dir).unwrap();
    let item = |id: &str, title: &str, state: &str, at: i64| json!({"id": id, "title": title, "state": state, "updatedAt": iso(at)});
    let fresh = json!({
        "schema": "agent-reports/tasks@1",
        "writer": "vm.fresh-scout",
        "seq": 1,
        "writtenAt": iso(now - 60_000),
        "project": "aac",
        "projectLabel": "AAC",
        "stream": "fresh",
        "streamLabel": "Fresh",
        "owner": "fresh-scout",
        "goal": "Keep the numbers current",
        "board": null,
        "items": [
            item("a1", "Landed one", "landed", now - 60_000),
            item("a2", "Landed two", "landed", now - 60_000),
            item("a3", "Landed three", "landed", now - 60_000),
            item("a4", "Done one", "done", now - 60_000),
            item("a5", "To do one", "todo", now - 60_000),
            item("a6", "Working one", "working", now - 60_000)
        ]
    });
    let stale = json!({
        "schema": "agent-reports/tasks@1",
        "writer": "vm.stale-scout",
        "seq": 1,
        "writtenAt": iso(now - 2 * day),
        "project": "aac",
        "projectLabel": "AAC",
        "stream": "behind",
        "streamLabel": "Behind",
        "owner": "stale-scout",
        "goal": null,
        "board": null,
        "items": [
            item("b1", "Blocked in a stale stream", "blocked", now - 2 * day),
            item("b2", "Blocked in a stale stream", "blocked", now - 2 * day),
            item("b3", "Blocked in a stale stream", "blocked", now - 2 * day),
            item("b4", "Landed before the stream fell behind", "landed", now - 2 * day)
        ]
    });
    std::fs::write(
        fresh_dir.join("tasks.json"),
        serde_json::to_vec(&fresh).unwrap(),
    )
    .unwrap();
    std::fs::write(
        stale_dir.join("tasks.json"),
        serde_json::to_vec(&stale).unwrap(),
    )
    .unwrap();
    let mut reader = CompactAgentReportsReader::new(root.to_path_buf(), Limits::default());
    assert!(reader.scan(&NodeFs, (now - 5_000) as u64));
    let view = compose_status_for_test(Arc::new(reader.snapshot()), &Json::Null, now);

    let behind = view["projects"][0]["streams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|stream| stream["id"] == "behind")
        .expect("the stale stream stays listed");
    assert_eq!(behind["stale"], true);
    assert_eq!(behind["label"], "Behind");
    assert_eq!(behind["counts"]["blocked"], 3);

    assert_eq!(view["headline"]["counts"]["blockedItems"], 0);
    let runs: String = view["headline"]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["text"].as_str().unwrap_or_default())
        .collect();
    assert!(
        runs.contains("4 of 6 items landed"),
        "the completion leaves the stale stream out: {runs:?}"
    );
    assert!(
        !runs.contains("3 blocked"),
        "no headline sentence says them: {runs:?}"
    );

    let stem = |strip: &Json, key: &str| {
        strip["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["key"] == key)
            .cloned()
    };
    let compact = &view["headline"]["strip"];
    let shared = aac_status::read_status::headline_strip(&view).expect("the shared strip composes");
    for key in ["blocked", "done"] {
        assert_eq!(
            stem(compact, key),
            stem(&shared, key),
            "both composers agree on {key}"
        );
    }
    assert!(
        stem(compact, "blocked").is_none(),
        "the stale stream's blocked items are not headline news"
    );
    assert_eq!(
        stem(compact, "done").expect("the done item")["value"],
        "4/6"
    );
}

#[test]
fn a_first_listing_that_fails_for_a_moment_is_not_waited_for_for_ever() {
    let fs = MemFs {
        tree: indexmap::IndexMap::new(),
        errors: json!({"/reports/v1/writers": {"list": "ESTALE"}}),
    };
    let mut reader = CompactAgentReportsReader::new(PathBuf::from("/reports"), Limits::default());
    assert!(reader.scan(&fs, 1_000));
    let first = reader.snapshot();
    assert_eq!((first.state, first.scanned_at), ("error", Some(1_000)));
    assert!(
        !reader.scan(&fs, 11_000),
        "a later moment keeps what is held"
    );
}
