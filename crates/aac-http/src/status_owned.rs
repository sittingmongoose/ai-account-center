use crate::compact_share::check::CompactReadersCheckWriter;
use crate::compact_share::primitives::CompactSha;
use crate::compact_share::quota::CompactQuotaReader;
use crate::compact_share::registry::{CompactRegistryReader, CompactRegistrySnapshot};
use crate::compact_share::reports::{CompactAgentReportsReader, CompactAgentReportsState};
use crate::compact_share::status_docs::{CompactStatusDocsReader, CompactStatusDocsState};
use crate::feed::Feeds;
use crate::store_host::StoreHost;
use aac_files::registry::{Owners, Role};
use aac_status::produce::pin_lists::OwnedPins;
use aac_status::share::NodeFs;
use aac_status::share::reports::Limits;
use aac_status::share::status_docs;
use indexmap::IndexMap;
use serde_json::{Value as Json, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub(crate) const SCAN_EVERY_MS: u64 = 10_000;
const REGISTRY_EVERY_PASSES: u64 = 3;

struct Readers {
    reports: CompactAgentReportsReader,
    quota: CompactQuotaReader,
    registry: CompactRegistryReader,
    docs: CompactStatusDocsReader,
}

struct OwnedState {
    generation: u64,
    reports_rows: Option<Arc<CompactAgentReportsState>>,
    quota: Arc<Json>,
    registry: Arc<CompactRegistrySnapshot>,
    docs_rows: Option<Arc<CompactStatusDocsState>>,
    times: ScanTimes,
    last_pins_generation: Option<String>,
}

#[cfg(test)]
pub(crate) struct Scan {
    pub reports: CompactAgentReportsState,
    pub docs: CompactStatusDocsState,
    pub quota: Json,
    pub registry: CompactRegistrySnapshot,
}

struct Outcome {
    changed: bool,
    times: ScanTimes,
    reports: Arc<CompactAgentReportsState>,
    docs: Arc<CompactStatusDocsState>,
    quota: Arc<Json>,
    registry: Arc<CompactRegistrySnapshot>,
}

#[derive(Clone, Default)]
pub(crate) struct ScanTimes {
    pub(crate) reports: Arc<AtomicU64>,
    pub(crate) registry: Arc<AtomicU64>,
}

pub(crate) struct StatusOwned {
    readers: Mutex<Readers>,
    check: Arc<Mutex<CompactReadersCheckWriter>>,
    state: Mutex<OwnedState>,
    accepted: Mutex<IndexMap<Box<str>, CompactSha>>,
    store: Option<Arc<StoreHost>>,
    feeds: Feeds,
    owners: Owners,
    flushing: Arc<AtomicBool>,
    generation_clock: AtomicU64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl StatusOwned {
    pub(crate) fn new(
        reports_root: PathBuf,
        registry_dir: PathBuf,
        store: Option<Arc<StoreHost>>,
        feeds: Feeds,
        owners: Owners,
        check: Arc<Mutex<CompactReadersCheckWriter>>,
        flushing: Arc<AtomicBool>,
    ) -> Arc<Self> {
        Arc::new(Self {
            check,
            flushing,
            readers: Mutex::new(Readers {
                reports: CompactAgentReportsReader::new(reports_root.clone(), Limits::default()),
                quota: CompactQuotaReader::new(reports_root.clone()),
                registry: CompactRegistryReader::new(registry_dir),
                docs: CompactStatusDocsReader::new(reports_root, status_docs::STATUS_DOCS_LIMITS),
            }),
            state: Mutex::new(OwnedState {
                registry: Arc::new(CompactRegistrySnapshot::initial()),
                reports_rows: None,
                quota: Arc::new(Json::Null),
                docs_rows: None,
                generation: 0,
                times: ScanTimes::default(),
                last_pins_generation: None,
            }),
            accepted: Mutex::new(IndexMap::new()),
            store,
            feeds,
            owners,
            generation_clock: AtomicU64::new(0),
        })
    }

    fn next_generation(&self, now: u64) -> u64 {
        let mut last = self.generation_clock.load(Ordering::Relaxed);
        loop {
            let next = (last + 1).max(now.saturating_mul(1000));
            match self.generation_clock.compare_exchange(
                last,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(held) => last = held,
            }
        }
    }

    fn scan_blocking(&self, now: u64, registry_due: bool) -> Option<Outcome> {
        let fs = NodeFs;
        let mut readers = self.readers.lock().unwrap_or_else(|p| p.into_inner());
        let reports_changed = readers.reports.scan(&fs, now);
        let quota_changed = readers.quota.scan(&fs, now);
        let docs_changed = readers.docs.scan(&fs, now);
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let first = state.reports_rows.is_none();
        let reports_changed = reports_changed
            || state
                .reports_rows
                .as_ref()
                .is_some_and(|held| held.complete != readers.reports.complete());

        let mut registry_changed = false;
        if registry_due {
            match readers.registry.scan_changes(&fs, now) {
                Ok(changed) => {
                    registry_changed =
                        changed || state.registry.has_error() || state.registry.as_of.is_none();
                    if registry_changed {
                        state.registry = Arc::new(readers.registry.snapshot(now));
                        state.times.registry = Arc::new(AtomicU64::new(now));
                    } else {
                        state.times.registry.store(now, Ordering::Release);
                    }
                }
                Err(reason) => {
                    if state.registry.error_reason() != Some(reason) {
                        let last_good = state.times.registry.load(Ordering::Acquire);
                        state.registry = Arc::new(state.registry.failed(reason, now, last_good));
                        registry_changed = true;
                    }
                }
            }
        }
        let stamp = readers.reports.scanned_at().unwrap_or(0);
        if first || reports_changed {
            state.reports_rows = Some(Arc::new(readers.reports.snapshot()));
            state.times.reports = Arc::new(AtomicU64::new(stamp));
        } else {
            state.times.reports.store(stamp, Ordering::Release);
        }
        if first || docs_changed {
            state.docs_rows = Some(Arc::new(readers.docs.snapshot()));
        }
        if first || quota_changed {
            state.quota = Arc::new(readers.quota.state_json());
        }
        let changed = reports_changed || quota_changed || docs_changed || registry_changed;
        if !first && !changed {
            return None;
        }
        Some(Outcome {
            changed,
            times: state.times.clone(),
            reports: state.reports_rows.clone()?,
            docs: state.docs_rows.clone()?,
            quota: state.quota.clone(),
            registry: state.registry.clone(),
        })
    }

    async fn scan_pass(self: &Arc<Self>, registry_due: bool) -> Option<(Outcome, u64)> {
        let now = now_ms();
        let owner = Arc::clone(self);
        let outcome = tokio::task::spawn_blocking(move || owner.scan_blocking(now, registry_due))
            .await
            .unwrap_or(None)?;
        let generation = self.next_generation(now);
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .generation = generation;
        if outcome.changed {
            self.feeds.publish_event(json!({
                "event": "status-changed",
                "generation": generation,
            }));
        }
        Some((outcome, now))
    }

    async fn finish_pass(self: &Arc<Self>, outcome: Outcome, now: u64) {
        self.capture(&outcome.reports, &outcome.docs).await;
        let owner = Arc::clone(self);
        let reports = outcome.reports;
        let docs = outcome.docs;
        let _ = tokio::task::spawn_blocking(move || owner.flush_check(&reports, &docs, now)).await;
    }

    pub(crate) fn inputs(&self) -> Json {
        let (generation, reports_rows, quota, registry, docs_rows, times) = {
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            (
                state.generation,
                state.reports_rows.clone(),
                state.quota.clone(),
                state.registry.clone(),
                state.docs_rows.clone(),
                state.times.clone(),
            )
        };
        let mut reports = reports_rows
            .as_deref()
            .map(|r| r.state_json(None))
            .unwrap_or(Json::Null);
        if reports.is_object() {
            let stamp = times.reports.load(Ordering::Acquire);
            reports["scannedAt"] = if stamp == 0 { Json::Null } else { json!(stamp) };
        }
        let stamp = times.registry.load(Ordering::Acquire);
        let registry = registry.to_json((stamp != 0).then_some(stamp));
        let docs = docs_rows
            .as_deref()
            .map(CompactStatusDocsState::to_state_json)
            .unwrap_or(Json::Null);
        json!({
            "generation": generation,
            "reports": reports,
            "quota": Json::clone(&quota),
            "registry": registry,
            "docs": docs,
        })
    }

    fn flush_check(
        &self,
        reports: &CompactAgentReportsState,
        docs: &CompactStatusDocsState,
        now: u64,
    ) -> bool {
        if self.owners.owner("readers-check") != Some(Role::RustService) {
            return false;
        }
        let latest = self.feeds.latest("owned-pins").ok();
        let pins_gen = latest.as_ref().map(|generation| generation.id.clone());
        let pins = latest
            .and_then(|generation| serde_json::from_str::<OwnedPins>(generation.data_text()?).ok());
        let mut check = self.check.lock().unwrap_or_else(|p| p.into_inner());
        let collected = pins.is_some();
        check.record_status_scan_known(reports, docs, &pins.unwrap_or_default());
        if self.flushing.swap(true, Ordering::Relaxed) {
            return false;
        }
        let ok = check.flush(&self.owners, now);
        self.flushing.store(false, Ordering::Relaxed);
        if ok && collected {
            self.state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .last_pins_generation = pins_gen;
        }
        ok
    }

    fn pins_changed(&self) -> bool {
        if self.owners.owner("readers-check") != Some(Role::RustService) {
            return false;
        }
        let Ok(latest) = self.feeds.latest("owned-pins") else {
            return false;
        };
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.reports_rows.is_some()
            && state.docs_rows.is_some()
            && state.last_pins_generation.as_deref() != Some(latest.id.as_str())
    }

    pub(crate) fn flush_if_pins_changed(&self, now: u64) -> bool {
        if !self.pins_changed() {
            return false;
        }
        let (reports, docs) = {
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            (state.reports_rows.clone(), state.docs_rows.clone())
        };
        let (Some(reports), Some(docs)) = (reports, docs) else {
            return false;
        };
        self.flush_check(&reports, &docs, now)
    }

    async fn capture(&self, reports: &CompactAgentReportsState, docs: &CompactStatusDocsState) {
        let Some(store) = &self.store else {
            return;
        };
        let (captures, keys, shas) = {
            let accepted = self.accepted.lock().unwrap_or_else(|p| p.into_inner());
            let mut captures: Vec<Json> = Vec::new();
            let mut keys: Vec<Box<str>> = Vec::new();
            let mut shas: Vec<CompactSha> = Vec::new();
            let mut key_buf = String::new();
            let mut push_if_new =
                |kind: &str,
                 kind_tag: char,
                 writer: &str,
                 object_id: &str,
                 written_at_ms: i64,
                 first_seen_at: u64,
                 sha: &CompactSha,
                 materialize_doc: &mut dyn FnMut() -> Json| {
                    key_buf.clear();
                    key_buf.push(kind_tag);
                    key_buf.push('\0');
                    key_buf.push_str(writer);
                    if kind == "card" {
                        key_buf.push('\0');
                        key_buf.push_str(object_id);
                    }
                    if accepted.get(key_buf.as_str()) == Some(sha) {
                        return;
                    }
                    let mut doc = materialize_doc();
                    let agent = doc
                        .get("agent")
                        .filter(|a| a.is_object())
                        .cloned()
                        .unwrap_or(json!({}));
                    let machine = writer.split('.').next().unwrap_or_default();
                    let t3_thread = doc
                        .get("t3Thread")
                        .filter(|v| !v.is_null())
                        .or_else(|| agent.get("t3Thread").filter(|v| !v.is_null()))
                        .cloned()
                        .unwrap_or(Json::Null);
                    let project = doc
                        .get("project")
                        .filter(|v| v.is_string())
                        .map(|v| json!({"source": "agent-report", "id": v}));
                    let stream = doc
                        .get("stream")
                        .filter(|v| v.is_string())
                        .map(|v| json!({"source": "agent-report", "id": v}));
                    if let Some(object) = doc.as_object_mut() {
                        object.insert(
                            "schema".to_string(),
                            json!(format!("agent-reports/{kind}@1")),
                        );
                    }
                    let sha_hex = sha.to_hex_string();
                    captures.push(json!({
                    "kind": kind,
                    "writer": writer,
                    "objectId": object_id,
                    "seq": doc["seq"],
                    "writtenAtMs": written_at_ms,
                    "observedAtMs": first_seen_at,
                    "sourceSha256": sha_hex,
                    "ids": {
                        "computer": if machine == "vm" { "ubuntu" } else { machine },
                        "writer": writer,
                        "t3ThreadId": t3_thread,
                        "t3EnvironmentId": null,
                        "t3TaskId": null,
                        "runId": null,
                        "cardId": if kind == "card" { doc["id"].clone() } else { Json::Null },
                        "projectId": project.unwrap_or(Json::Null),
                        "streamId": stream.unwrap_or(Json::Null),
                        "modelRaw": agent.get("model").filter(|v| !v.is_null()).cloned().unwrap_or(Json::Null),
                        "effort": agent.get("effort").filter(|v| !v.is_null()).cloned().unwrap_or(Json::Null),
                        "identitySource": "reported",
                    },
                    "doc": doc,
                }));
                    keys.push(key_buf.as_str().into());
                    shas.push(sha.clone());
                };
            for row in &reports.threads {
                let mut make = || row.doc.to_json();
                push_if_new(
                    "thread",
                    '0',
                    &row.writer,
                    &row.writer,
                    row.written_at_ms,
                    row.first_seen_at,
                    &row.sha256,
                    &mut make,
                );
            }
            for row in &reports.tasks {
                let mut make = || row.doc.to_json();
                push_if_new(
                    "tasks",
                    '1',
                    &row.writer,
                    &row.writer,
                    row.written_at_ms,
                    row.first_seen_at,
                    &row.sha256,
                    &mut make,
                );
            }
            for row in &reports.cards {
                let id = row.card_id().unwrap_or_default();
                let mut make = || row.doc.to_json();
                push_if_new(
                    "card",
                    '2',
                    &row.writer,
                    id,
                    row.written_at_ms,
                    row.first_seen_at,
                    &row.sha256,
                    &mut make,
                );
            }
            for row in &docs.docs {
                let mut make = || row.doc.to_json();
                push_if_new(
                    "status",
                    '3',
                    &row.writer,
                    &row.writer,
                    row.written_at_ms,
                    row.first_seen_at,
                    &row.sha256,
                    &mut make,
                );
            }
            (captures, keys, shas)
        };
        const BATCH: usize = 64;
        let mut index = 0;
        while index < captures.len() {
            let end = captures.len().min(index + BATCH);
            let batch: Vec<Json> = captures[index..end].to_vec();
            let batch_keys = &keys[index..end];
            let batch_shas = &shas[index..end];
            index = end;
            let args = Json::Array(batch.clone()).to_string();
            match store.call("captureReports".to_string(), args).await {
                Ok(_) => acknowledge(&self.accepted, batch_keys, batch_shas),
                Err(error) => {
                    if error_code(&error) != "invalid" {
                        break;
                    }
                    if batch.len() == 1 {
                        continue;
                    }
                    for ((row, key), sha) in batch.iter().zip(batch_keys).zip(batch_shas) {
                        if store
                            .call(
                                "captureReports".to_string(),
                                Json::Array(vec![row.clone()]).to_string(),
                            )
                            .await
                            .is_ok()
                        {
                            acknowledge(
                                &self.accepted,
                                std::slice::from_ref(key),
                                std::slice::from_ref(sha),
                            );
                        }
                    }
                }
            }
        }
        let mut accepted = self.accepted.lock().unwrap_or_else(|p| p.into_inner());
        while accepted.len() > 5000 {
            accepted.shift_remove_index(0);
        }
    }
}

fn acknowledge(
    accepted: &Mutex<IndexMap<Box<str>, CompactSha>>,
    keys: &[Box<str>],
    shas: &[CompactSha],
) {
    let mut accepted = accepted.lock().unwrap_or_else(|p| p.into_inner());
    for (key, sha) in keys.iter().zip(shas) {
        accepted.insert(key.clone(), sha.clone());
    }
}

fn error_code(error: &str) -> &str {
    let code = error.split(": ").next().unwrap_or("");
    if !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
        code
    } else {
        "unknown"
    }
}

pub(crate) async fn jobs(
    owner: Arc<StatusOwned>,
    produce: Option<Arc<crate::status_produce::Produce>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    let mut tick: u64 = 0;
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let registry_due = tick.is_multiple_of(REGISTRY_EVERY_PASSES);
        if let Some((outcome, now)) = owner.scan_pass(registry_due).await {
            let emit_hint = tick == 0 || outcome.changed;
            if let Some(produce) = &produce {
                produce
                    .after_scan_shared(
                        Arc::clone(&outcome.reports),
                        Arc::clone(&outcome.docs),
                        outcome.quota.clone(),
                        outcome.registry.clone(),
                        emit_hint,
                        outcome.times.clone(),
                    )
                    .await;
            }
            if tick == 0 || outcome.changed {
                owner.finish_pass(outcome, now).await;
            }
        } else {
            if owner.pins_changed() {
                let owner_pins = Arc::clone(&owner);
                let now = now_ms();
                let _ = tokio::task::spawn_blocking(move || owner_pins.flush_if_pins_changed(now))
                    .await;
            }
            if registry_due && let Some(produce) = &produce {
                produce.poll_answers();
            }
        }
        tick = tick.wrapping_add(1);
        tokio::time::sleep(std::time::Duration::from_millis(SCAN_EVERY_MS)).await;
    }
}

pub(crate) async fn initialize_reports(root: std::path::PathBuf) {
    let _ = tokio::task::spawn_blocking(move || {
        use std::fs;
        if !root.is_dir() {
            return;
        }
        let v1 = root.join("v1");
        let _ = fs::create_dir(&v1);
        if !fs::symlink_metadata(&v1).is_ok_and(|meta| meta.is_dir()) {
            return;
        }
        for leaf in ["writers", "answers", "keys", "schemas", "catalog", "readers"] {
            let directory = v1.join(leaf);
            #[cfg(unix)]
            if leaf == "writers" {
                use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
                if fs::DirBuilder::new().mode(0o777).create(&directory).is_ok() {
                    let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o777));
                }
                continue;
            }
            let _ = fs::create_dir(directory);
        }
        let target = v1.join("schemas");
        if !fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_dir()) {
            return;
        }
        let Some(package) = crate::agent_transport::package_root() else {
            return;
        };
        let Ok(files) = fs::read_dir(package.join("docs/agent-reports/schemas")) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some((name, stem)) = name.to_str().and_then(|name| name.strip_suffix(".json").map(|stem| (name, stem))) else {
                continue;
            };
            if !stem.starts_with(|c: char| c.is_ascii_lowercase())
                || !stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                continue;
            }
            let Ok(mut bytes) = fs::read_to_string(file.path()) else {
                continue;
            };
            let Ok(mut schema) = serde_json::from_str::<Json>(&bytes) else {
                continue;
            };
            let ids = aac_status::computers::machine_ids();
            let mut changed = false;
            if let Some(writer) = schema.pointer_mut("/properties/writer") {
                writer["pattern"] = json!(format!(
                    r"^(?!.*--)({})\.[a-z0-9][a-z0-9.-]{{0,62}}$",
                    ids.join("|")
                ));
                changed = true;
            }
            if let Some(machine) = schema.pointer_mut("/properties/agent/properties/machine") {
                machine["enum"] = Json::Array(ids.iter().map(|id| json!(id)).chain([Json::Null]).collect());
                changed = true;
            }
            if changed && let Ok(body) = serde_json::to_string_pretty(&schema) {
                bytes = body + "\n";
            }
            let policy = aac_files::read::ReadPolicy::capped(bytes.len() as u64);
            if matches!(aac_files::read::read(&target.join(name), &policy), aac_files::read::Read::Bytes(current, _) if current == bytes.as_bytes()) {
                continue;
            }
            let _ = aac_files::share::write_atomically(&target, name, &bytes, 0o644);
        }
    }).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_pass_shares_the_registry_arc() {
        let root = tempfile::tempdir().expect("share");
        let reports_root = root.path().join("reports");
        let registry_dir = root.path().join("registry");
        std::fs::create_dir_all(&reports_root).expect("reports root");
        std::fs::create_dir_all(&registry_dir).expect("registry dir");
        let rows = aac_files::registry::rows().expect("registry rows");
        let owner = StatusOwned::new(
            reports_root.clone(),
            registry_dir,
            None,
            Feeds::new(),
            Owners::defaults(rows),
            Arc::new(Mutex::new(CompactReadersCheckWriter::new(reports_root))),
            Arc::new(AtomicBool::new(false)),
        );
        let first = owner
            .scan_blocking(1_790_000_000_000, true)
            .expect("first pass");
        assert!(owner.scan_blocking(1_790_000_010_000, true).is_none());
        let state = owner.state.lock().unwrap_or_else(|p| p.into_inner());
        assert!(Arc::ptr_eq(&state.registry, &first.registry));
        assert!(Arc::ptr_eq(
            state
                .reports_rows
                .as_ref()
                .expect("the first scan set the reports snapshot"),
            &first.reports
        ));
        assert_eq!(
            first.times.reports.load(Ordering::Acquire),
            1_790_000_010_000
        );
        assert_eq!(
            first.times.registry.load(Ordering::Acquire),
            1_790_000_010_000
        );
    }

    #[test]
    fn uncollected_pins_omit_pin_field_and_collected_pins_re_flush_readers_check() {
        let root = tempfile::tempdir().expect("share");
        let reports_root = root.path().join("reports");
        let registry_dir = root.path().join("registry");
        let writer_dir = reports_root.join("v1/writers/vm.aac-status-lead");
        std::fs::create_dir_all(&writer_dir).expect("writer dir");
        std::fs::create_dir_all(&registry_dir).expect("registry dir");
        let thread_doc = json!({
            "schema": "agent-reports/thread@1",
            "writer": "vm.aac-status-lead",
            "seq": 1,
            "writtenAt": "2026-11-29T02:00:00.000Z",
            "project": "aac",
            "stream": "status",
            "state": "working",
            "doing": "Unraid pins lead",
            "blockedOn": null,
            "ttlSeconds": 3600,
            "links": [],
            "agent": {
                "harness": "claude-code",
                "machine": "vm",
                "name": "aac-status-lead",
                "t3Thread": "8a4a1848-6fd0-46c4-b738-1179bd002b58"
            }
        });
        std::fs::write(
            writer_dir.join("thread.json"),
            serde_json::to_vec(&thread_doc).expect("serialize thread fixture"),
        )
        .expect("write thread fixture");

        let owners = owners_that_write_the_check();
        let feeds = Feeds::new();
        let owner = StatusOwned::new(
            reports_root.clone(),
            registry_dir,
            None,
            feeds.clone(),
            owners,
            Arc::new(Mutex::new(CompactReadersCheckWriter::new(
                reports_root.clone(),
            ))),
            Arc::new(AtomicBool::new(false)),
        );

        let first = owner
            .scan_blocking(1_795_831_688_000, true)
            .expect("first scan");
        owner.flush_check(&first.reports, &first.docs, 1_795_831_688_000);
        let check_path = reports_root.join("v1/readers/aac/vm.aac-status-lead.json");
        let before: Json =
            serde_json::from_str(&std::fs::read_to_string(&check_path).expect("read before check"))
                .expect("parse before check");
        let row = &before["files"][0];
        assert_eq!(row["file"], "thread.json");
        assert_eq!(row["result"], "accepted");
        assert!(
            row.get("pin").is_none(),
            "before pins are collected, `pin` must be omitted rather than null: {row}"
        );

        let body = r#"{"generation":"1795831690000000","data":{"answered":["vm"],"everyComputer":false,"pins":[{"id":"8a4a1848-6fd0-46c4-b738-1179bd002b58","title":"AAC Status Lead"}]},"facts":null}"#;
        feeds
            .put("owned-pins", body.as_bytes())
            .expect("put owned-pins");
        assert!(
            owner.scan_blocking(1_795_831_698_000, false).is_none(),
            "report files did not change"
        );
        assert!(
            owner.flush_if_pins_changed(1_795_831_698_000),
            "quiet tick must re-flush readers-check when owned-pins updated"
        );
        let after: Json =
            serde_json::from_str(&std::fs::read_to_string(&check_path).expect("read after check"))
                .expect("parse after check");
        assert_eq!(
            after["files"][0]["pin"],
            json!({
                "t3Thread": "8a4a1848-6fd0-46c4-b738-1179bd002b58",
                "title": "AAC Status Lead"
            })
        );
        assert!(!owner.flush_if_pins_changed(1_795_831_708_000));

        let empty = r#"{"generation":"1795831710000000","data":{"answered":["vm"],"everyComputer":false,"pins":[]},"facts":null}"#;
        feeds
            .put("owned-pins", empty.as_bytes())
            .expect("put empty owned-pins");
        assert!(owner.flush_if_pins_changed(1_795_831_718_000));
        let unpinned: Json = serde_json::from_str(
            &std::fs::read_to_string(&check_path).expect("read unpinned check"),
        )
        .expect("parse unpinned check");
        assert_eq!(unpinned["files"][0].get("pin"), Some(&Json::Null));
    }

    fn owners_that_write_the_check() -> Owners {
        let rows = aac_files::registry::rows().expect("registry rows");
        let files: std::collections::BTreeMap<String, String> = rows
            .iter()
            .map(|row| {
                let role = if row.id == "readers-check" {
                    Role::RustService
                } else {
                    row.owner
                };
                (row.id.clone(), role.word().to_owned())
            })
            .collect();
        Owners::from_boot(rows, &files).expect("owners")
    }

    fn write_thread(reports_root: &std::path::Path, writer: &str, machine: &str, t3_thread: &str) {
        let directory = reports_root.join("v1/writers").join(writer);
        std::fs::create_dir_all(&directory).expect("writer dir");
        let thread = json!({
            "schema": "agent-reports/thread@1",
            "writer": writer,
            "seq": 1,
            "writtenAt": "2026-11-29T02:00:00.000Z",
            "project": "aac",
            "stream": "status",
            "state": "working",
            "doing": "Read the pins of a computer",
            "blockedOn": null,
            "ttlSeconds": 3600,
            "links": [],
            "agent": {
                "harness": "claude-code",
                "machine": machine,
                "name": writer,
                "t3Thread": t3_thread
            }
        });
        std::fs::write(directory.join("thread.json"), thread.to_string()).expect("write thread");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_check_file_calls_a_thread_unpinned_only_after_its_own_computer_answered() {
        use crate::status_produce::start_fixture::{Dashboard, answer, pin, pins_read, saved_file};
        let now = now_ms();
        let pinned = "8a4a1848-6fd0-46c4-b738-1179bd002b58";
        let unpinned = "1a4a1848-6fd0-46c4-b738-1179bd002b58";
        let elsewhere = "2a4a1848-6fd0-46c4-b738-1179bd002b58";
        let saved = saved_file(&[("nas1", now - 60_000, &[pin(elsewhere, "a0")])]);
        let dashboard = Dashboard::started_with(now, Some(&saved));
        let writers = [
            ("vm.pinned", "vm", pinned),
            ("vm.unpinned", "vm", unpinned),
            ("mac.waiting", "mac", unpinned),
            ("vm.runs-on-the-mac", "mac", unpinned),
            ("nas1.saved", "nas1", elsewhere),
        ];
        for (writer, machine, thread) in writers {
            write_thread(&dashboard.reports, writer, machine, thread);
        }
        let registry_dir = dashboard.ccs.join("registry");
        std::fs::create_dir_all(&registry_dir).expect("registry dir");
        let owner = StatusOwned::new(
            dashboard.reports.clone(),
            registry_dir,
            None,
            dashboard.feeds.clone(),
            owners_that_write_the_check(),
            Arc::new(Mutex::new(CompactReadersCheckWriter::new(
                dashboard.reports.clone(),
            ))),
            Arc::new(AtomicBool::new(false)),
        );
        let scan = owner.scan_blocking(now, true).expect("first scan");
        let pin_on_disk = |writer: &str| {
            let path = dashboard_check(&dashboard.reports, writer);
            let text = std::fs::read_to_string(path).expect("read the check file");
            let check: Json = serde_json::from_str(&text).expect("parse the check file");
            assert_eq!(check["files"][0]["result"], "accepted", "{check}");
            check["files"][0].get("pin").cloned()
        };
        assert!(owner.flush_check(&scan.reports, &scan.docs, now));
        for (writer, _, _) in writers {
            assert_eq!(pin_on_disk(writer), None, "{writer} before any answer");
        }

        let mut senders = dashboard.pins_answer_when_told();
        let pass = dashboard.collect_pins();
        answer(&mut senders, "vm", Ok(pins_read(&[pin(pinned, "a0")])));
        answer(&mut senders, "nas1", Err("did_not_answer".to_owned()));
        answer(&mut senders, "mac", Err("did_not_answer".to_owned()));
        for machine in senders.keys().cloned().collect::<Vec<_>>() {
            answer(&mut senders, &machine, Ok(pins_read(&[])));
        }
        pass.await.expect("the pin pass finishes");
        assert!(owner.flush_if_pins_changed(now + 10_000));
        let matched = json!({"t3Thread": pinned, "title": format!("Thread {pinned}")});
        assert_eq!(pin_on_disk("vm.pinned"), Some(matched));
        assert_eq!(pin_on_disk("vm.unpinned"), Some(Json::Null));
        for writer in ["mac.waiting", "vm.runs-on-the-mac", "nas1.saved"] {
            assert_eq!(pin_on_disk(writer), None, "{writer}'s computer is unread");
        }

        dashboard.pins_answer(Arc::new(|_| Box::pin(async { Ok(pins_read(&[])) })));
        dashboard.produce.collect_pins().await;
        assert!(owner.flush_if_pins_changed(now + 20_000));
        for (writer, _, _) in writers {
            assert_eq!(pin_on_disk(writer), Some(Json::Null), "{writer} at last");
        }
    }

    fn dashboard_check(reports_root: &std::path::Path, writer: &str) -> std::path::PathBuf {
        reports_root
            .join("v1/readers/aac")
            .join(format!("{writer}.json"))
    }
}
