//! R4 (DESIGN-M3-COMPLETE 1.4): the owned Scoreboard. The service scans the catalog every
//! 30 s, ingests the share's runs into the hosted store (a pass every two minutes, every
//! second while a backfill has more, a full pass every fifteen minutes), and answers
//! `GET /api/scoreboard` from the store in process: the paged snapshot read with its restart
//! budget, the catalog it holds, the display model resolution, and the existing composer
//! (`read_scoreboard::compose`, by-model and groups in process). The view cache keeps the
//! composed view per (filters, generation) for 60 s, as the TypeScript service does; a hit
//! fills only `cacheAgeSeconds` (a stale serve also marks itself refreshing and ages
//! its sources). The front door forwards only the filters and the clock: the snapshot
//! and its presentation facts stay here, computed once per snapshot. Anything unproven
//! declines and today's handler answers.
//!
//! When the store is off or a store read is declined (the lock held), the owner still answers
//! from a bounded, validated share scan: history filters stay off, and the runs state names
//! that share read.

use crate::compact_share::catalog::CompactCatalogReader;
use crate::compact_share::check::{CompactReadersCheckWriter, CompactRunReceipt};
use crate::compact_share::primitives::CompactSha;
use crate::compress::{CachedBody, MIN_COMPRESS_BYTES, SpliceGzip};
use crate::feed::Feeds;
use crate::store_host::StoreHost;
use crate::view_reply::EncodedView;
use aac_files::registry::{Owners, Role};
use aac_status::model_identity::{AliasTable, Model, normalize_model};
use aac_status::read_context::{Date, Presentation};
use aac_status::share::check::RunRow;
use aac_status::share::{NodeFs, Problem, ReadError, ShareFs, is_missing, showable, stat_key};
use aac_status::validate;
use aac_store::error::{Error as StoreError, Result as StoreResult};
use aac_store::scoreboard_inputs::{self, Input, Scratch, ScratchRead, ScratchWrite};
use aac_views::decline::Decline;
use aac_views::js_json::Writer;
use axum::body::Bytes;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value as Json, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A read within this long of the last view gets that view (the TS service's cache time).
const CACHE_MS: u64 = 60_000;
/// Filtered views kept at once.
const CACHE_ENTRIES: usize = 4;
/// Bytes one view-cache map keeps at once: the entry cap bounds the filter count, this bounds
/// the memory when the views themselves grow (a bigger run set writes a bigger body). The two
/// maps share each view's `Arc`, so the resident bytes are at most this cap, not twice it.
const CACHE_BYTES: usize = 16 << 20;
/// A pass every two minutes; again within a second while a backfill has more.
pub(crate) const PASS_MS: u64 = 120_000;
pub(crate) const MORE_MS: u64 = 1_000;
/// A full pass (every folder listed, whatever its mtime) at least this often.
const FULL_MS: u64 = 15 * 60_000;
/// Remembered safe paths kept for naming refused files: bounded, oldest out first.
const SAFE_PATHS_CAP: usize = 4_096;
const RUN_CAP: usize = 32 * 1024;
const THREAD_CAP: usize = 16 * 1024;
const CATALOG_CAP: usize = 256 * 1024;
/// Share-only reads use the TypeScript `RunsReader` caps (newest days kept).
const SHARE_WRITER_CAP: usize = 20_000;
const SHARE_RUN_CAP: usize = 50_000;
const SHARE_BYTE_CAP: u64 = 256 * 1024 * 1024;

/// The fixed reason for a file whose name looks like a credential (the store's words too).
const SECRET_NAME_REASON: &str = "refused: its file name looks like a credential";
const NAME_WITHHELD: &str = "(name withheld)";

/// A path's hash, as the store keys files and names refusals (`path_key` in runs.rs).
fn path_hash(path: &str) -> String {
    let digest = Sha256::digest(format!("aac-run-path-v1:{path}").as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn shown(path: &str) -> String {
    if aac_status::secret_policy::find_secret(path).is_none() {
        path.to_string()
    } else {
        NAME_WITHHELD.to_string()
    }
}

/// The catalog's content fingerprint without its scan stamp (a pass changes both
/// together; the stamp alone proves nothing about content).
fn catalog_fingerprint(catalog: &Json) -> String {
    let mut catalog = catalog.clone();
    if let Some(object) = catalog.as_object_mut() {
        object.remove("scannedAt");
    }
    sha256_text(&catalog.to_string())
}

/// The kept facts text plus the one date fact a new catalog scan stamp needs (its ISO
/// text and zone words), inserted into the `dates` object the completed text opens
/// with. `None` when the zone cannot write that instant (the caller recomputes).
fn patch_scanned_at_fact(facts_text: &str, scanned_ms: u64, feed: &Feed) -> Option<String> {
    let offsets = crate::zone_facts::server_zone_facts(&feed.time_zone, feed.now)?;
    let ms = i64::try_from(scanned_ms).ok()?;
    let (clock, day) = offsets.zone.words(ms)?;
    let iso = aac_num::ecma::to_iso_string(ms)?;
    let entry = format!(
        "{}:{{\"iso\":{},\"clock\":{},\"day\":{}}}",
        Json::String(scanned_ms.to_string()),
        Json::String(iso),
        Json::String(clock),
        Json::String(day)
    );
    let marker = "\"dates\":{";
    let at = facts_text.find(marker)? + marker.len();
    let mut patched = String::with_capacity(facts_text.len() + entry.len() + 1);
    patched.push_str(&facts_text[..at]);
    patched.push_str(&entry);
    if !facts_text[at..].starts_with('}') {
        patched.push(',');
    }
    patched.push_str(&facts_text[at..]);
    Some(patched)
}

fn sha256_text(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// One ingest pass's state (`PassState`).
#[derive(Clone, Default, Deserialize, Serialize)]
struct PassState {
    state: String,
    more: bool,
    generation: u64,
    catalog_hash: String,
    problems: Vec<Json>,
}

#[derive(Default)]
struct FullScan {
    at: u64,
    incarnation: u64,
}

/// One share-fallback (or test) run kept compactly when the store is unavailable.
#[derive(Clone, Deserialize, Serialize)]
struct ShareRunEntry {
    at: u64,
    file: String,
    first_seen_at: u64,
    sha256: String,
    doc_text: Box<str>,
    id: String,
    writer: String,
    source: Option<String>,
    task_type: Option<String>,
    has_review: bool,
    seq: u64,
    written_at: String,
    corrects: Option<String>,
    has_void: bool,
}

/// Why an on-demand run document load failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocLoadError {
    /// The store engine closed or was reopened under a new incarnation.
    StaleEngine,
    /// A payload block, slot, or document could not be loaded or parsed on the live engine.
    MissingDoc,
}

fn classify_doc_error(err: &str) -> DocLoadError {
    if err.starts_with("stale_engine:")
        || err.starts_with("closed:")
        || err.starts_with("service_down:")
    {
        DocLoadError::StaleEngine
    } else {
        DocLoadError::MissingDoc
    }
}

/// One run entry in `HeldRuns`: store-backed rows share the store's typed `Arc<RunFact>`
/// directly (bound to the `Engine` incarnation that produced them; full docs read on demand
/// from redb `RUN_PAYLOAD`). Share-only fallback rows retain compact UTF-8 text.
enum RunEntry {
    Store {
        store: Arc<StoreHost>,
        incarnation: u64,
        fact: Arc<aac_store::runs::RunFact>,
    },
    Share(Box<ShareRunEntry>),
}

impl std::fmt::Debug for RunEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunEntry")
            .field("id", &self.id())
            .field("file", &self.file())
            .field("at", &self.at())
            .finish_non_exhaustive()
    }
}

impl RunEntry {
    /// The entry for one projected share doc and its row facts.
    fn from_doc(at: u64, file: String, first_seen_at: u64, sha256: String, doc: &Json) -> Self {
        Self::Share(Box::new(ShareRunEntry {
            at,
            file,
            first_seen_at,
            sha256,
            doc_text: doc.to_string().into_boxed_str(),
            id: doc["id"].as_str().unwrap_or_default().to_string(),
            writer: doc["writer"].as_str().unwrap_or_default().to_string(),
            source: doc["source"].as_str().map(str::to_string),
            task_type: doc["task"]["type"].as_str().map(str::to_string),
            has_review: doc["review"].is_object(),
            seq: doc["seq"].as_u64().unwrap_or(0),
            written_at: doc["writtenAt"].as_str().unwrap_or_default().to_string(),
            corrects: doc["corrects"].as_str().map(str::to_string),
            has_void: doc["void"].is_object(),
        }))
    }

    /// Zero-copy reference to one typed `Arc<RunFact>` from the store's `ResolvedHistory`.
    fn from_store_fact(
        store: &Arc<StoreHost>,
        incarnation: u64,
        fact: &Arc<aac_store::runs::RunFact>,
    ) -> Self {
        Self::Store {
            store: Arc::clone(store),
            incarnation,
            fact: Arc::clone(fact),
        }
    }

    /// The entry for one runs-state row (`file`, `doc`, `firstSeenAt`, `sha256`).
    fn from_row(at: u64, row: &Json) -> Self {
        Self::from_doc(
            at,
            row["file"].as_str().unwrap_or_default().to_string(),
            row["firstSeenAt"].as_u64().unwrap_or(0),
            row["sha256"].as_str().unwrap_or_default().to_string(),
            &row["doc"],
        )
    }

    fn at(&self) -> u64 {
        match self {
            Self::Store { fact, .. } => fact.cursor.0,
            Self::Share(s) => s.at,
        }
    }

    fn file(&self) -> &str {
        match self {
            Self::Store { fact, .. } => &fact.file,
            Self::Share(s) => &s.file,
        }
    }

    fn first_seen_at(&self) -> u64 {
        match self {
            Self::Store { fact, .. } => fact.first_seen_at,
            Self::Share(s) => s.first_seen_at,
        }
    }

    fn sha256(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Store { fact, .. } => std::borrow::Cow::Owned(fact.sha256_hex()),
            Self::Share(s) => std::borrow::Cow::Borrowed(&s.sha256),
        }
    }

    fn id(&self) -> &str {
        match self {
            Self::Store { fact, .. } => &fact.id,
            Self::Share(s) => &s.id,
        }
    }

    fn writer(&self) -> &str {
        match self {
            Self::Store { fact, .. } => &fact.writer,
            Self::Share(s) => &s.writer,
        }
    }

    fn source(&self) -> Option<&str> {
        match self {
            Self::Store { fact, .. } => Some(fact.source_str()),
            Self::Share(s) => s.source.as_deref(),
        }
    }

    fn task_type(&self) -> Option<&str> {
        match self {
            Self::Store { fact, .. } => fact.task_type.as_deref(),
            Self::Share(s) => s.task_type.as_deref(),
        }
    }

    fn has_review(&self) -> bool {
        match self {
            Self::Store { fact, .. } => fact.has_review(),
            Self::Share(s) => s.has_review,
        }
    }

    fn seq(&self) -> u64 {
        match self {
            Self::Store { fact, .. } => fact.seq,
            Self::Share(s) => s.seq,
        }
    }

    fn written_at(&self) -> &str {
        match self {
            Self::Store { fact, .. } => fact.written_at(),
            Self::Share(s) => &s.written_at,
        }
    }

    fn corrects(&self) -> Option<&str> {
        match self {
            Self::Store { fact, .. } => fact.corrects(),
            Self::Share(s) => s.corrects.as_deref(),
        }
    }

    fn has_void(&self) -> bool {
        match self {
            Self::Store { fact, .. } => fact.has_void(),
            Self::Share(s) => s.has_void,
        }
    }

    fn store_fact(&self) -> Option<&Arc<aac_store::runs::RunFact>> {
        match self {
            Self::Store { fact, .. } => Some(fact),
            Self::Share(_) => None,
        }
    }

    /// The projected doc, parsed from share text or loaded on demand from redb `RUN_PAYLOAD`.
    /// Never substitutes `Json::Null` on closed/swapped engine or missing payload.
    fn try_doc(&self) -> Result<Json, DocLoadError> {
        match self {
            Self::Share(s) => {
                serde_json::from_str(&s.doc_text).map_err(|_| DocLoadError::MissingDoc)
            }
            Self::Store {
                store,
                incarnation,
                fact,
            } => store
                .load_run_doc_for(*incarnation, fact)
                .map_err(|e| classify_doc_error(&e)),
        }
    }

    /// This entry as the runs state carries it (`file`, `doc`, `firstSeenAt`, `sha256`).
    fn state_row_with_doc(&self, doc: Json) -> Json {
        json!({
            "file": self.file(),
            "doc": doc,
            "firstSeenAt": self.first_seen_at(),
            "sha256": self.sha256(),
        })
    }

    fn try_state_row(&self) -> Result<Json, DocLoadError> {
        Ok(self.state_row_with_doc(self.try_doc()?))
    }
}

/// Stream projected `run@1` documents one at a time in entry index order. Store entries from the
/// same `(store, incarnation)` share one MVCC read transaction and bounded 16-block cache, with at
/// most one parsed `Json` document live at a time. Never silently substitutes `Json::Null`.
fn for_each_entry_doc<F>(entries: &[&RunEntry], mut f: F) -> Result<(), DocLoadError>
where
    F: FnMut(usize, Json) -> Result<(), DocLoadError>,
{
    if entries.is_empty() {
        return Ok(());
    }
    if let Some(RunEntry::Store {
        store: first_store,
        incarnation: first_inc,
        ..
    }) = entries.first()
        && entries.iter().all(|e| {
            matches!(
                e,
                RunEntry::Store { store, incarnation, .. }
                    if Arc::ptr_eq(store, first_store) && *incarnation == *first_inc
            )
        })
    {
        let facts: Vec<&aac_store::runs::RunFact> = entries
            .iter()
            .filter_map(|e| e.store_fact().map(Arc::as_ref))
            .collect();
        let mut cb_err: Option<DocLoadError> = None;
        let res = first_store.for_each_run_doc_for(*first_inc, &facts, |index, doc| {
            if let Err(err) = f(index, doc) {
                cb_err = Some(err);
                return Err("callback_failed".to_string());
            }
            Ok(())
        });
        if let Some(err) = cb_err {
            return Err(err);
        }
        return res.map_err(|e| classify_doc_error(&e));
    }
    for (index, entry) in entries.iter().enumerate() {
        let doc = entry.try_doc()?;
        f(index, doc)?;
    }
    Ok(())
}

/// Load projected `run@1` documents for a slice of `RunEntry`s, failing explicitly if any entry's
/// engine closed/swapped or document is missing (never returning `Json::Null` placeholders).
fn load_entry_docs(entries: &[&RunEntry]) -> Result<Vec<Json>, DocLoadError> {
    let mut out = Vec::with_capacity(entries.len());
    for_each_entry_doc(entries, |_index, doc| {
        out.push(doc);
        Ok(())
    })?;
    Ok(out)
}

/// Per held snapshot and catalog: what the composer derives from every row before it
/// composes, made once instead of per request — compactly (a model patch and typed
/// facts per row, never a second parsed copy of every doc).
struct PreparedDocs {
    /// Each row's display model resolution (`normalize_model`): applying it to the raw
    /// doc gives the composer's doc. `None` keeps the doc as written (no model id).
    patches: Vec<Option<aac_status::model_identity::Resolved>>,
    /// Whether the row or its normalized doc holds an exact prototype name
    /// (`read_context::proto_named`): a filter that picks one declines.
    proto: Vec<bool>,
    /// What compose reads of each row (`read_scoreboard::row_facts`).
    facts: Vec<aac_status::read_scoreboard::RowFacts>,
    /// Each doc's position in the newest order, per facts generation id (None: not provable).
    order: Mutex<Option<PositionsByFacts>>,
}

type PositionsByFacts = (String, Option<Arc<Vec<usize>>>);

/// One row's composer doc: its raw doc with the model patch applied (the envelope
/// path's `effective` step; the doc's review already travels with the raw doc).
fn normalized_doc(raw: Json, patch: &Option<aac_status::model_identity::Resolved>) -> Json {
    let mut doc = raw;
    if let Some(patch) = patch {
        doc["model"]["id"] = json!(patch.id);
        doc["model"]["effort"] = json!(patch.effort);
        // The provider stays as the run wrote it: the resolved id folds a vendor into the id, but `acp` runs name
        // their surface there (`mistral-vibe`), and the row's words are read from that pair (`scoreboard-acp-word`).
        // The lookup has already read the written id, so this doc's id is the model word as written, resolved or not,
        // and the surface beside it must not qualify it a second time (`read_measures::model_id`).
        doc["model"]["normalized"] = json!(true);
        if patch.resolved {
            doc["model"]["resolved"] = json!(true);
        }
    }
    doc
}

impl PreparedDocs {
    /// The newest positions under this facts generation, made once per id using compact 2-field
    /// `(id, endedAt)` stubs (`newest_positions` reads only those two fields; store rows read zero
    /// payloads and share rows stream one doc at a time).
    fn positions(
        &self,
        rows: &[Arc<RunEntry>],
        facts_id: &str,
        facts: &std::sync::Arc<Presentation>,
    ) -> Result<Option<Arc<Vec<usize>>>, DocLoadError> {
        let mut held = self.order.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((id, positions)) = held.as_ref()
            && id == facts_id
        {
            return Ok(positions.clone());
        }
        let mut stubs: Vec<Json> = Vec::with_capacity(rows.len());
        for entry in rows {
            match entry.as_ref() {
                RunEntry::Store { fact, .. } => {
                    stubs.push(json!({
                        "id": &*fact.id,
                        "endedAt": &*fact.ended_at,
                    }));
                }
                RunEntry::Share(_) => {
                    let raw = entry.try_doc()?;
                    stubs.push(json!({
                        "id": raw["id"],
                        "endedAt": raw["endedAt"],
                    }));
                }
            }
        }
        let docs: Vec<&Json> = stubs.iter().collect();
        let positions =
            aac_status::read_scoreboard::newest_positions(&docs, facts.clone()).map(Arc::new);
        *held = Some((facts_id.to_string(), positions.clone()));
        Ok(positions)
    }
}

/// The store's own facts the runs state and the view carry, which change only when the runs
/// tables are written (`runsRecord`).
struct StoreFacts {
    refused: Vec<Json>,
    identity: Json,
    status_runs: Json,
}

/// What a share-only read reports instead of store history (`RunsReader.snapshot`).
#[derive(Deserialize, Serialize)]
struct ShareRead {
    state: String,
    scanned_at: Option<u64>,
    skipped: Json,
}

struct HeldRuns {
    key: (u64, String),
    /// The owner's snapshot sequence (`ScoreboardOwned::held_seq`) this snapshot was published
    /// under. Carried on the snapshot itself, so an answer composes and stamps over the one
    /// snapshot it actually holds instead of a sequence read after the fact.
    seq: u64,
    /// Each row compactly (see [`RunEntry`]), shared with the share scan cache.
    rows: Vec<Arc<RunEntry>>,
    problems: Vec<Json>,
    accepted: Option<Vec<Json>>,
    /// Each row's composer preparation over the catalog with this hash (made on first use).
    docs: Mutex<Option<(String, Arc<PreparedDocs>)>>,
    /// Present when this snapshot came from the share, not the store.
    share: Option<ShareRead>,
    /// The store snapshot these rows reference, when they came from it: held so its
    /// accepted receipts stay readable without a copy.
    store_history: Option<Arc<aac_store::runs::ResolvedHistory>>,
}

impl HeldRuns {
    #[cfg(test)]
    fn new(
        key: (u64, String),
        rows: Vec<(u64, Json)>,
        problems: Vec<Json>,
        accepted: Option<Vec<Json>>,
    ) -> Self {
        let rows = rows
            .into_iter()
            .map(|(at, row)| Arc::new(RunEntry::from_row(at, &row)))
            .collect();
        Self::from_entries(key, rows, problems, accepted)
    }

    fn from_entries(
        key: (u64, String),
        rows: Vec<Arc<RunEntry>>,
        problems: Vec<Json>,
        accepted: Option<Vec<Json>>,
    ) -> Self {
        Self {
            key,
            seq: 0,
            rows,
            problems,
            accepted,
            docs: Mutex::new(None),
            share: None,
            store_history: None,
        }
    }

    /// The sequence the owner published this snapshot under (see [`HeldRuns::seq`]).
    fn with_seq(mut self, seq: u64) -> Self {
        self.seq = seq;
        self
    }

    fn with_store_history(mut self, history: Arc<aac_store::runs::ResolvedHistory>) -> Self {
        self.store_history = Some(history);
        self
    }

    fn has_accepted_receipts(&self) -> bool {
        self.store_history.is_some() || self.accepted.is_some()
    }

    /// Accepted receipts as JSON (only materialized if legacy `state_rows(..., receipts=true)` asks).
    fn accepted_json(&self) -> Option<Vec<Json>> {
        if let Some(history) = &self.store_history {
            Some(
                history
                    .accepted_facts()
                    .iter()
                    .map(|r| {
                        json!({
                            "file": &*r.file,
                            "sha256": r.sha256_hex(),
                            "firstSeenAt": r.first_seen_at,
                            "doc": { "id": &*r.id, "seq": r.seq },
                        })
                    })
                    .collect(),
            )
        } else {
            self.accepted.clone()
        }
    }

    fn with_share(mut self, share: ShareRead) -> Self {
        self.share = Some(share);
        self
    }

    /// The rows `runsQuery` answers this query with, in its order (indices into `rows`).
    fn pick(&self, query: &Json) -> Vec<usize> {
        let from = query["fromMs"].as_u64();
        let to = query["toMs"].as_u64();
        let source = query["source"].as_str();
        let task_type = query["taskType"].as_str();
        let reviews_only = query["reviewsOnly"].as_bool() == Some(true);
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                from.is_none_or(|from| entry.at() >= from)
                    && to.is_none_or(|to| entry.at() <= to)
                    && source.is_none_or(|want| entry.source() == Some(want))
                    && task_type.is_none_or(|want| entry.task_type() == Some(want))
                    && (!reviews_only || entry.has_review())
            })
            .map(|(index, _)| index)
            .collect()
    }
}

/// The request's filters and clock, as the front door parsed and read them.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Feed {
    now: i64,
    /// The request's own clock words (its `now` date fact; the facts generation is shared).
    clock: String,
    day: String,
    time_zone: String,
    from: Option<String>,
    to: Option<String>,
    source: String,
    task_type: Option<String>,
    from_ms: Option<i64>,
    to_ms: Option<i64>,
    /// The snapshot the caller read, when it names one: a moved generation is `stale`.
    /// Unnamed (the front door today), the answer is for the snapshot held here, so the
    /// inputs body never has to cross to the caller just to name it.
    #[serde(default)]
    generation: Option<u64>,
    #[serde(default)]
    catalog_hash: Option<String>,
    /// The facts generation the caller pushed, when it pushed one.
    #[serde(default)]
    facts: Option<String>,
}

/// Removes its key from the composing set however the compose ends.
struct Composing<'a> {
    set: &'a Mutex<std::collections::HashSet<String>>,
    key: String,
}

impl Drop for Composing<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.key);
    }
}

/// How long a cold share caller waits for the detached scan before declining honestly.
const SHARE_COLD_WAIT_MS: u64 = 120_000;

/// Ends one detached share scan however it exits — success, failure, or unwind: an
/// uncompleted scan counts failed, the running flag clears first, and waiters are
/// notified last, so no cold caller can park on a scan that already ended.
struct ScanRunning<'a> {
    owner: &'a ScoreboardOwned,
    completed: bool,
}

impl Drop for ScanRunning<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.owner.share_scan_failed.store(true, Ordering::SeqCst);
        }
        self.owner.share_scan_running.store(false, Ordering::SeqCst);
        self.owner.share_scan_done.notify_waiters();
    }
}

enum CachedScoreboardBody {
    Splice(SpliceGzip),
    Whole(CachedBody),
}

impl CachedScoreboardBody {
    fn build(raw: Vec<u8>, etag: &str, age_value_offset: Option<usize>) -> (Self, Bytes) {
        if let Some(pos) = age_value_offset
            && raw.len() >= MIN_COMPRESS_BYTES
            && let Some(splice) = SpliceGzip::build(&raw, pos, pos + 1)
            && splice.stored_len() < raw.len()
        {
            return (Self::Splice(splice), Bytes::from(raw));
        }
        let (whole, raw_bytes) = CachedBody::from_raw_with_identity(raw, etag.to_owned());
        (Self::Whole(whole), raw_bytes)
    }

    fn stored_len(&self) -> usize {
        match self {
            Self::Splice(s) => s.stored_len(),
            Self::Whole(w) => w.stored_len(),
        }
    }

    fn raw_len_zero(&self) -> usize {
        match self {
            Self::Splice(s) => s.raw_len(1),
            Self::Whole(w) => w.raw_len(),
        }
    }

    fn raw_at_zero(&self) -> Option<Bytes> {
        match self {
            Self::Splice(s) => s.render_raw(b"0").ok(),
            Self::Whole(w) => w.serve(false).ok().map(|(b, _)| b),
        }
    }

    fn render_initial(&self, raw_bytes: Bytes, etag: String, accept_gzip: bool) -> EncodedView {
        if accept_gzip {
            match self {
                Self::Splice(splice) => {
                    let bytes = splice.render_gzip(b"0");
                    return EncodedView::Payload {
                        bytes,
                        raw_len: raw_bytes.len(),
                        gzip: true,
                        etag,
                    };
                }
                Self::Whole(whole) if whole.is_gzipped() => {
                    if let Ok((bytes, true)) = whole.serve(true) {
                        return EncodedView::Payload {
                            bytes,
                            raw_len: raw_bytes.len(),
                            gzip: true,
                            etag,
                        };
                    }
                }
                Self::Whole(_) => {}
            }
        }
        let raw_len = raw_bytes.len();
        EncodedView::Payload {
            bytes: raw_bytes,
            raw_len,
            gzip: false,
            etag,
        }
    }
}

struct CachedView {
    /// Eligible for immediate stale serving when starting an aggregate refresh.
    swr_safe: bool,
    at: u64,
    /// The snapshot generation these final bytes belong to.
    generation: u64,
    /// The held-snapshot sequence this view was composed from: a newer snapshot makes
    /// the view stale however young it is.
    seq: u64,
    /// Pre-compressed view bytes (with `"cacheAgeSeconds":0`), shared by `Arc` between
    /// `views` and `last_good` — ~250 KiB compressed instead of ~3 MiB raw or 25 MiB JSON trees.
    body: CachedScoreboardBody,
    /// Start byte offset of the `0` value in `"cacheAgeSeconds":0` (fast splice on fresh hits).
    age_value_offset: Option<usize>,
    etag: String,
}

impl CachedView {
    fn from_raw(
        at: u64,
        generation: u64,
        seq: u64,
        raw: Vec<u8>,
        age_value_offset: Option<usize>,
        etag: String,
    ) -> (Self, Bytes) {
        let (body, raw_bytes) = CachedScoreboardBody::build(raw, &etag, age_value_offset);
        (
            Self {
                swr_safe: true,
                at,
                generation,
                seq,
                body,
                age_value_offset,
                etag,
            },
            raw_bytes,
        )
    }

    fn stored_len(&self) -> usize {
        self.body.stored_len()
    }

    #[cfg(test)]
    fn from_uncompressed(
        at: u64,
        generation: u64,
        seq: u64,
        raw: Vec<u8>,
        age_value_offset: Option<usize>,
        etag: String,
    ) -> Self {
        Self {
            swr_safe: true,
            at,
            generation,
            seq,
            body: CachedScoreboardBody::Whole(CachedBody::from_uncompressed(raw, etag.clone())),
            age_value_offset,
            etag,
        }
    }
}

fn find_age_zero_offset(bytes: &[u8]) -> Option<usize> {
    const NEEDLE: &[u8] = b"\"cacheAgeSeconds\":0";
    if bytes.len() < NEEDLE.len() {
        return None;
    }
    // `cacheAgeSeconds` is written near the tail of the view; search from the end.
    for i in (0..=bytes.len() - NEEDLE.len()).rev() {
        if &bytes[i..i + NEEDLE.len()] == NEEDLE {
            let after = bytes.get(i + NEEDLE.len()).copied();
            if matches!(after, Some(b'}' | b',')) {
                return Some(i + NEEDLE.len() - 1);
            }
        }
    }
    None
}

/// A served view at `now`: short-circuits to `304 Not Modified` before splicing when `If-None-Match`
/// matches on a fresh hit, otherwise splices `cacheAgeSeconds` into pre-compressed gzip (zero
/// recompression of the static body) or raw bytes. Rare stale serves patch `refreshing`/`sources`.
fn render_cached_view(
    cached: &CachedView,
    now: u64,
    stale: bool,
    accept_gzip: bool,
    if_none_match: Option<&str>,
) -> EncodedView {
    if !stale && crate::compress::not_modified(if_none_match, &cached.etag) {
        return EncodedView::NotModified {
            etag: cached.etag.clone(),
        };
    }
    let age_seconds = now.saturating_sub(cached.at) as f64 / 1000.0;
    if !stale {
        match &cached.body {
            CachedScoreboardBody::Splice(splice) => {
                let age_bytes = aac_views::js_json::write(&json!(age_seconds));
                let raw_len = splice.raw_len(age_bytes.len());
                if accept_gzip {
                    let bytes = splice.render_gzip(&age_bytes);
                    return EncodedView::Payload {
                        bytes,
                        raw_len,
                        gzip: true,
                        etag: cached.etag.clone(),
                    };
                }
                if let Ok(bytes) = splice.render_raw(&age_bytes) {
                    return EncodedView::Payload {
                        bytes,
                        raw_len,
                        gzip: false,
                        etag: cached.etag.clone(),
                    };
                }
            }
            CachedScoreboardBody::Whole(whole) => {
                if let Some(pos) = cached.age_value_offset
                    && let Ok((raw, _)) = whole.serve(false)
                {
                    let age_bytes = aac_views::js_json::write(&json!(age_seconds));
                    let mut out = Vec::with_capacity(raw.len() + age_bytes.len());
                    out.extend_from_slice(&raw[..pos]);
                    out.extend_from_slice(&age_bytes);
                    out.extend_from_slice(&raw[pos + 1..]);
                    let raw_len = out.len();
                    if accept_gzip
                        && raw_len >= MIN_COMPRESS_BYTES
                        && let Some(gz) = crate::compress::gzip_compress(&out)
                        && gz.len() < raw_len
                    {
                        return EncodedView::Payload {
                            bytes: gz,
                            raw_len,
                            gzip: true,
                            etag: cached.etag.clone(),
                        };
                    }
                    return EncodedView::Payload {
                        bytes: Bytes::from(out),
                        raw_len,
                        gzip: false,
                        etag: cached.etag.clone(),
                    };
                }
            }
        }
    }
    let base = cached.body.raw_at_zero().unwrap_or_default();
    let mut view: Json = serde_json::from_slice(&base).unwrap_or(Json::Null);
    view["cacheAgeSeconds"] = json!(age_seconds);
    if stale {
        view["refreshing"] = json!(true);
        if let Some(sources) = view["sources"].as_array_mut() {
            for source in sources {
                // A null age (no scan yet) stays null: no fabricated age.
                if let Some(age) = source["ageSeconds"].as_f64() {
                    let aged = age + age_seconds;
                    source["ageSeconds"] = json!(aged);
                    let stale_after = source["staleAfterSeconds"].as_f64().unwrap_or(180.0);
                    if aged > stale_after && source["state"].as_str() == Some("ok") {
                        source["state"] = json!("stale");
                    }
                }
            }
        }
    }
    let mut writer = Writer::with_capacity(cached.body.raw_len_zero() + 256);
    writer.value(&view);
    let (bytes, identity_bytes) = writer.finish();
    let etag = if stale {
        let digest = Sha256::digest(&identity_bytes);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        format!("W/\"{hex}\"")
    } else {
        cached.etag.clone()
    };
    if crate::compress::not_modified(if_none_match, &etag) {
        return EncodedView::NotModified { etag };
    }
    let raw_len = bytes.len();
    if accept_gzip
        && raw_len >= MIN_COMPRESS_BYTES
        && let Some(gz) = crate::compress::gzip_compress(&bytes)
        && gz.len() < raw_len
    {
        return EncodedView::Payload {
            bytes: gz,
            raw_len,
            gzip: true,
            etag,
        };
    }
    EncodedView::Payload {
        bytes: Bytes::from(bytes),
        raw_len,
        gzip: false,
        etag,
    }
}

#[cfg(test)]
fn cached_bytes(cached: &CachedView, now: u64, stale: bool) -> (Vec<u8>, String) {
    match render_cached_view(cached, now, stale, false, None) {
        EncodedView::Payload { bytes, etag, .. } => (bytes.to_vec(), etag),
        EncodedView::NotModified { etag } => (Vec::new(), etag),
    }
}

/// Unique bytes held by both cache maps; an `Arc` present in each map counts once.
fn view_cache_bytes(
    views: &IndexMap<String, Arc<CachedView>>,
    good: &IndexMap<String, Arc<CachedView>>,
) -> usize {
    let sizes: HashMap<*const CachedView, usize> = views
        .values()
        .chain(good.values())
        .map(|view| (Arc::as_ptr(view), view.stored_len()))
        .collect();
    sizes.values().sum()
}

/// Trim both view-cache maps to their shared entry and byte bounds. The oldest go first;
/// the newest view always survives, even when it alone is over the byte cap.
fn trim_view_caches(
    views: &mut IndexMap<String, Arc<CachedView>>,
    good: &mut IndexMap<String, Arc<CachedView>>,
) {
    while views.len() > CACHE_ENTRIES {
        views.shift_remove_index(0);
    }
    while good.len() > CACHE_ENTRIES {
        good.shift_remove_index(0);
    }
    while view_cache_bytes(views, good) > CACHE_BYTES {
        if views.len() > 1 {
            views.shift_remove_index(0);
        } else if good.len() > 1 {
            good.shift_remove_index(0);
        } else {
            break;
        }
    }
}

impl ScoreboardOwned {
    /// Keep one composed view under its cache key and its filter's last-good key. A new
    /// generation drops both maps before insertion; the shared byte cap counts each `Arc` once.
    fn keep_view(&self, cache_key: String, filter_key: String, cached: Arc<CachedView>) {
        let mut views = self.views.lock().unwrap_or_else(|p| p.into_inner());
        let mut good = self.last_good.lock().unwrap_or_else(|p| p.into_inner());
        if views
            .values()
            .chain(good.values())
            .any(|view| view.generation != cached.generation)
        {
            views.clear();
            good.clear();
        }
        views.shift_remove(&cache_key);
        views.insert(cache_key, Arc::clone(&cached));
        good.shift_remove(&filter_key);
        good.insert(filter_key, cached);
        trim_view_caches(&mut views, &mut good);
    }
}

/// What one computed presentation was made over: the held snapshot (by sequence, rows and
/// its generation key), the catalog snapshot it saw (by content fingerprint and scan
/// stamp), the runs problems, the seed failures and one display zone. Any move recomputes —
/// except a catalog scan-stamp-only move, whose one new date fact is patched into the kept
/// facts text.
#[derive(Clone, PartialEq, Eq)]
struct FactsKey {
    held_seq: u64,
    rows: usize,
    generation: u64,
    catalog_hash: String,
    catalog_scanned_at: Option<u64>,
    catalog_fingerprint: String,
    runs_problems_hash: String,
    seed_hash: String,
    time_zone: String,
}

impl FactsKey {
    /// The newest-order memo's key: the facts generation without its catalog scan stamp. A
    /// 30 s catalog tick moves only the stamp and the one patched date fact, and the order
    /// ranks read neither, so the memo must survive the tick instead of reordering every row.
    fn order_id(&self) -> String {
        let short: String = self.catalog_hash.chars().take(12).collect();
        let probs: String = self.runs_problems_hash.chars().take(8).collect();
        let zone: String = sha256_text(&self.time_zone).chars().take(8).collect();
        format!(
            "{}:{}:{}:{}:{}",
            self.generation, self.held_seq, short, probs, zone
        )
    }

    /// Only the catalog scan stamp moved (the 30 s tick): the kept facts patch forward.
    fn same_but_scanned(&self, other: &FactsKey) -> bool {
        self.held_seq == other.held_seq
            && self.rows == other.rows
            && self.generation == other.generation
            && self.catalog_hash == other.catalog_hash
            && self.catalog_fingerprint == other.catalog_fingerprint
            && self.runs_problems_hash == other.runs_problems_hash
            && self.seed_hash == other.seed_hash
            && self.time_zone == other.time_zone
    }
}

/// One share run file's scan outcome, reused while its stat print (size, mtime, inode,
/// ctime) holds: the parsed row (with its first-seen stamp) or the refusal reason.
#[derive(Deserialize, Serialize)]
enum CachedOutcome {
    Row { row: Box<ShareRunEntry> },
    Problem { reason: String },
}

#[derive(Deserialize, Serialize)]
struct CachedRun {
    print: String,
    outcome: CachedOutcome,
}

/// The completed share scan's MVCC view. The cache keeps only a weak reference to
/// decoded rows: overlapping callers can share a decode, and the last caller frees it.
struct ShareSnapshot {
    key: (u64, String),
    seq: u64,
    disk: ScratchRead,
    decoded: Mutex<std::sync::Weak<HeldRuns>>,
}

impl ShareSnapshot {
    fn load(&self) -> StoreResult<Arc<HeldRuns>> {
        let mut decoded = self.decoded.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(held) = decoded.upgrade() {
            return Ok(held);
        }
        let mut rows = Vec::new();
        self.disk.for_each("snapshot/rows/", |bytes| {
            let row: ShareRunEntry = serde_json::from_slice(bytes)?;
            rows.push(Arc::new(RunEntry::Share(Box::new(row))));
            Ok(())
        })?;
        let mut problems = Vec::new();
        self.disk.for_each("snapshot/problems", |bytes| {
            problems = serde_json::from_slice(bytes)?;
            Ok(())
        })?;
        let mut read = None;
        self.disk.for_each("snapshot/read", |bytes| {
            read = Some(serde_json::from_slice(bytes)?);
            Ok(())
        })?;
        let read = read.ok_or_else(|| StoreError::new("corrupt", "missing share scan state"))?;
        let held = Arc::new(
            HeldRuns::from_entries(self.key.clone(), rows, problems, None)
                .with_share(read)
                .with_seq(self.seq),
        );
        *decoded = Arc::downgrade(&held);
        Ok(held)
    }
}

/// Stamp for the compatibility read. A weak pointer shares an in-flight decode
/// between overlapping readers without keeping any history resident.
struct StoreSnapshot {
    key: (u64, String),
    incarnation: u64,
    file_rev: u64,
    seq: u64,
    decoded: std::sync::Weak<HeldRuns>,
}

impl StoreSnapshot {
    fn matches(&self, key: &(u64, String), incarnation: u64, file_rev: u64) -> bool {
        self.incarnation == incarnation && self.file_rev == file_rev && self.key == *key
    }
}

fn open_scratch(dir: &Path) -> StoreResult<Scratch> {
    Scratch::open(tempfile::tempfile_in(dir)?)
}

/// The session's published row lives in the open Store or the scratch database.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InputLocation {
    Store(u64),
    Scratch,
}

#[derive(Clone)]
struct CatalogHead {
    location: InputLocation,
    fingerprint: String,
    scanned_at: Option<i64>,
}

#[derive(Clone)]
struct PassHead {
    location: InputLocation,
    generation: u64,
    catalog_hash: String,
    state: String,
    more: bool,
    problems_hash: String,
}

impl PassHead {
    fn new(location: InputLocation, pass: &PassState) -> Self {
        Self {
            location,
            generation: pass.generation,
            catalog_hash: pass.catalog_hash.clone(),
            state: pass.state.clone(),
            more: pass.more,
            problems_hash: sha256_text(&Json::Array(pass.problems.clone()).to_string()),
        }
    }
}

struct SeedHead {
    location: InputLocation,
    fingerprint: String,
}

pub(crate) struct ScoreboardOwned {
    root: PathBuf,
    scratch_dir: PathBuf,
    store: Option<Arc<StoreHost>>,
    feeds: Feeds,
    input_scope: [u8; 32],
    scratch: std::sync::OnceLock<Scratch>,
    catalog_scan: Mutex<()>,
    catalog: Mutex<Option<CatalogHead>>,
    pass: Mutex<Option<PassHead>>,
    last_full_scan: tokio::sync::Mutex<FullScan>,
    seed: Mutex<Option<SeedHead>>,
    store_snapshot: Mutex<Option<StoreSnapshot>>,
    store_snapshot_load: tokio::sync::Mutex<()>,
    #[cfg(test)]
    held_runs: Mutex<Option<Arc<HeldRuns>>>,
    /// The newest `(generation, file_rev)` whose readers-check rows were recorded.
    recorded: Arc<Mutex<(u64, u64)>>,
    /// Serializes async `record_check_store` tasks without consuming blocking threads or stalling
    /// HTTP request workers, and deduplicates identical `(generation, file_rev, problems_hash)` flushes.
    check_gate: Arc<tokio::sync::Semaphore>,
    recorded_store: Arc<Mutex<Option<(u64, u64, String)>>>,
    views: Mutex<IndexMap<String, Arc<CachedView>>>,
    /// The last good view per filter, across generations: served while its refresh runs.
    last_good: Mutex<IndexMap<String, Arc<CachedView>>>,
    /// The key of the base facts text in scratch. A quiet catalog tick patches its date
    /// in the response and leaves the base text in the database.
    computed_facts: Mutex<Option<FactsKey>>,
    /// One facts computation at a time (the computation itself runs on the blocking pool).
    facts_compute: tokio::sync::Mutex<()>,
    /// This owner itself, for the background view refresh (set once by `new`).
    me: std::sync::OnceLock<std::sync::Weak<Self>>,
    /// Bumped every time a new runs snapshot is held (the caches above key on it).
    held_seq: AtomicU64,
    /// A separate scratch Store keeps a share scan's SMB reads off the catalog/ingest writer.
    share_disk: std::sync::OnceLock<Arc<Scratch>>,
    share_snapshot: Mutex<Option<Arc<ShareSnapshot>>>,
    /// A share scan is running in its detached task: warm callers take the held snapshot.
    share_scan_running: AtomicBool,
    /// The last detached share scan failed (its blocking task died): cold callers decline.
    share_scan_failed: AtomicBool,
    /// Cold callers wait here for the detached scan to land its snapshot.
    share_scan_done: tokio::sync::Notify,
    /// The view-cache keys being composed now: one compose per key at a time.
    composing: Mutex<std::collections::HashSet<String>>,
    /// Set when the last completed snapshot was the share fallback, not a store page.
    share_fallback: AtomicBool,
    /// When the share snapshot in `held_runs` was taken (the 60 s reuse window).
    share_held_at: AtomicU64,
    /// The readers-check rows this owner shares with the Status owner (one file per writer).
    check: Arc<Mutex<CompactReadersCheckWriter>>,
    owners: Owners,
    flushing: Arc<AtomicBool>,
    /// Number of store-backed aggregate composes run by this owner (no timer recomputes).
    compose_count: AtomicU64,
    /// Test-only count of full Scoreboard encodes; warm hits must not advance it.
    #[cfg(test)]
    encode_count: AtomicU64,
    /// Test-only one-shot barrier paused right after admission and before `store.scoreboard_read`.
    #[cfg(test)]
    before_store_read: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
}

impl ScoreboardOwned {
    pub(crate) fn new(
        root: PathBuf,
        scratch_dir: PathBuf,
        store: Option<Arc<StoreHost>>,
        feeds: Feeds,
        check: Arc<Mutex<CompactReadersCheckWriter>>,
        owners: Owners,
        flushing: Arc<AtomicBool>,
    ) -> Arc<Self> {
        let owner = Arc::new(Self {
            input_scope: Sha256::digest(root.as_os_str().as_encoded_bytes()).into(),
            scratch: std::sync::OnceLock::new(),
            catalog_scan: Mutex::new(()),
            catalog: Mutex::new(None),
            root,
            scratch_dir,
            store,
            feeds,
            pass: Mutex::new(None),
            last_full_scan: tokio::sync::Mutex::new(FullScan::default()),
            seed: Mutex::new(None),
            store_snapshot: Mutex::new(None),
            store_snapshot_load: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            held_runs: Mutex::new(None),
            recorded: Arc::new(Mutex::new((0, 0))),
            check_gate: Arc::new(tokio::sync::Semaphore::new(1)),
            recorded_store: Arc::new(Mutex::new(None)),
            views: Mutex::new(IndexMap::new()),
            last_good: Mutex::new(IndexMap::new()),
            computed_facts: Mutex::new(None),
            facts_compute: tokio::sync::Mutex::new(()),
            me: std::sync::OnceLock::new(),
            held_seq: AtomicU64::new(0),
            share_disk: std::sync::OnceLock::new(),
            share_snapshot: Mutex::new(None),
            share_scan_running: AtomicBool::new(false),
            share_scan_failed: AtomicBool::new(false),
            share_scan_done: tokio::sync::Notify::new(),
            composing: Mutex::new(std::collections::HashSet::new()),
            share_fallback: AtomicBool::new(false),
            share_held_at: AtomicU64::new(0),
            check,
            owners,
            flushing,
            compose_count: AtomicU64::new(0),
            #[cfg(test)]
            encode_count: AtomicU64::new(0),
            #[cfg(test)]
            before_store_read: Mutex::new(None),
        });
        let _ = owner.me.set(Arc::downgrade(&owner));
        owner
    }

    fn scratch(&self) -> Option<&Scratch> {
        if let Some(scratch) = self.scratch.get() {
            return Some(scratch);
        }
        match open_scratch(&self.scratch_dir) {
            Ok(scratch) => Some(self.scratch.get_or_init(|| scratch)),
            Err(_) => {
                tracing::warn!(target: "aac_http", "Scoreboard scratch Store could not open");
                None
            }
        }
    }

    fn put_input(
        &self,
        input: Input,
        scratch_key: &str,
        value: &impl Serialize,
    ) -> Option<InputLocation> {
        let bytes = serde_json::to_vec(value).ok()?;
        if let Some(engine) = self
            .store
            .as_ref()
            .and_then(|host| host.scoreboard_engine())
            && scoreboard_inputs::put(&engine, &self.input_scope, input, &bytes).is_ok()
        {
            return Some(InputLocation::Store(engine.incarnation()));
        }
        self.scratch()?.put(scratch_key, &bytes).ok()?;
        Some(InputLocation::Scratch)
    }

    fn read_input<T: DeserializeOwned>(
        &self,
        location: InputLocation,
        input: Input,
        scratch_key: &str,
    ) -> Option<T> {
        let bytes = match location {
            InputLocation::Store(incarnation) => {
                let engine = self.store.as_ref()?.scoreboard_engine()?;
                if engine.incarnation() != incarnation {
                    return None;
                }
                scoreboard_inputs::get(&engine, &self.input_scope, input).ok()??
            }
            InputLocation::Scratch => self.scratch()?.get(scratch_key).ok()??,
        };
        serde_json::from_slice(&bytes).ok()
    }

    fn catalog_snapshot(&self) -> Json {
        let held = self.catalog.lock().unwrap_or_else(|p| p.into_inner());
        held.as_ref()
            .and_then(|head| self.read_input(head.location, Input::Catalog, "catalog"))
            .unwrap_or(Json::Null)
    }

    fn seed_failures(&self) -> Vec<Json> {
        let held = self.seed.lock().unwrap_or_else(|p| p.into_inner());
        held.as_ref()
            .and_then(|head| self.read_input(head.location, Input::Seed, "seed"))
            .or_else(|| self.read_input(InputLocation::Scratch, Input::Seed, "seed"))
            .unwrap_or_default()
    }

    fn promote_seed(&self) {
        let Some(engine) = self
            .store
            .as_ref()
            .and_then(|host| host.scoreboard_engine())
        else {
            return;
        };
        let mut seed = self.seed.lock().unwrap_or_else(|p| p.into_inner());
        let Some(head) = seed.as_mut() else {
            return;
        };
        let location = InputLocation::Store(engine.incarnation());
        if head.location != location
            && let Some(bytes) = self.scratch().and_then(|db| db.get("seed").ok().flatten())
            && scoreboard_inputs::put(&engine, &self.input_scope, Input::Seed, &bytes).is_ok()
        {
            head.location = location;
        }
    }

    pub(crate) async fn seed(self: &Arc<Self>) {
        let owner = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            use aac_status::share::seed::{embedded_seed, seed_catalog};
            let mut failures = Vec::new();
            seed_catalog(
                &owner.root,
                &|name| embedded_seed(name).map(<[u8]>::to_vec),
                &mut failures,
            );
            let failures: Vec<Json> = failures
                .into_iter()
                .map(|failure| json!({"file": failure.file, "code": failure.code}))
                .collect();
            let mut seed = owner.seed.lock().unwrap_or_else(|p| p.into_inner());
            *seed = owner
                .put_input(Input::Seed, "seed", &failures)
                .map(|location| SeedHead {
                    location,
                    fingerprint: sha256_text(&Json::Array(failures.clone()).to_string()),
                });
            // Seed runs once at boot. Keep its diagnostics available if the history
            // engine closes and the Scoreboard falls back to the share.
            if matches!(
                seed.as_ref().map(|head| head.location),
                Some(InputLocation::Store(_))
            ) && let (Some(scratch), Ok(bytes)) =
                (owner.scratch(), serde_json::to_vec(&failures))
            {
                let _ = scratch.put("seed", &bytes);
            }
        })
        .await;
    }

    /// The check file's runs rows (`ScoreboardService.recordCheck`): the accepted revisions
    /// this view read, and the named refusals. Fire and forget behind one in-flight guard,
    /// as the TS writer does; a hung share never stalls the answer.
    /// The answer's readers-check record, off the request path: the held receipts' rows and
    /// the runs state's problems, recorded on the blocking pool; a snapshot older than one
    /// already recorded is dropped, so the newest generation always wins.
    fn record_check_held(&self, held: &Arc<HeldRuns>, picked: &[usize], runs: &Json) {
        if self.owners.owner("readers-check") != Some(Role::RustService) {
            return;
        }
        let problems = check_problems(runs);
        // Without receipts the rows are the picked runs' (as `record_check` reads `runs`).
        let picked: Option<Vec<usize>> = (!held.has_accepted_receipts()).then(|| picked.to_vec());
        let held = Arc::clone(held);
        let check = Arc::clone(&self.check);
        let recorded = Arc::clone(&self.recorded);
        let owners = self.owners.clone();
        let flushing = Arc::clone(&self.flushing);
        tokio::task::spawn_blocking(move || {
            {
                let mut newest = recorded.lock().unwrap_or_else(|p| p.into_inner());
                if held.key.0 < newest.0 {
                    return;
                }
                if held.key.0 > newest.0 {
                    *newest = (held.key.0, 0);
                }
                let mut check = check.lock().unwrap_or_else(|p| p.into_inner());
                match &picked {
                    None => {
                        if let Some(history) = &held.store_history {
                            let iter = history.accepted_facts().iter().map(|r| CompactRunReceipt {
                                file: &r.file,
                                seq: r.seq,
                                sha256: CompactSha::from_hex_or_str(&r.sha256_hex()),
                                first_seen_at: r.first_seen_at,
                            });
                            check.record_run_receipts(iter, &problems);
                        } else {
                            let rows = check_rows(held.accepted.as_deref().unwrap_or(&[]));
                            check.record_runs(&rows, &problems);
                        }
                    }
                    Some(picked) => {
                        let iter = picked.iter().map(|&index| {
                            let entry = &held.rows[index];
                            CompactRunReceipt {
                                file: entry.file(),
                                seq: entry.seq(),
                                sha256: CompactSha::from_hex_or_str(&entry.sha256()),
                                first_seen_at: entry.first_seen_at(),
                            }
                        });
                        check.record_run_receipts(iter, &problems);
                    }
                }
            }
            if flushing.swap(true, Ordering::Relaxed) {
                return;
            }
            let mut check = check.lock().unwrap_or_else(|p| p.into_inner());
            check.flush(&owners, now_ms());
            flushing.store(false, Ordering::Relaxed);
        });
    }

    /// Record accepted run receipts and problems into the readers-check file from the store's
    /// current `RUN_FILE` + `RUN_SB_FACT` + `RUN_SB_CORRECTION_REFUSED` read (off the request
    /// path, zero `run_payload` reads, zero `ResolvedHistory`). Scheduled before view composition
    /// so declined views (e.g. exact prototype name) still publish accepted receipts.
    fn record_check_store(
        &self,
        store: Arc<StoreHost>,
        problems: Vec<Json>,
        generation: u64,
        file_rev: u64,
    ) {
        if self.owners.owner("readers-check") != Some(Role::RustService) {
            return;
        }
        let probs_hash = sha256_text(&Json::Array(problems.clone()).to_string());
        let check_probs: Vec<Problem> = problems
            .iter()
            .map(|problem| Problem {
                file: problem["file"].as_str().unwrap_or_default().to_string(),
                reason: problem["reason"].as_str().unwrap_or_default().to_string(),
                since: problem["since"].as_u64().unwrap_or(0),
            })
            .collect();
        let check = Arc::clone(&self.check);
        let recorded = Arc::clone(&self.recorded);
        let check_gate = Arc::clone(&self.check_gate);
        let recorded_store = Arc::clone(&self.recorded_store);
        let owners = self.owners.clone();
        let flushing = Arc::clone(&self.flushing);
        tokio::spawn(async move {
            let Ok(_permit) = check_gate.acquire().await else {
                return;
            };
            {
                let last = recorded_store.lock().unwrap_or_else(|p| p.into_inner());
                if let Some((last_gen, last_rev, last_hash)) = last.as_ref()
                    && ((generation, file_rev) < (*last_gen, *last_rev)
                        || ((generation, file_rev) == (*last_gen, *last_rev)
                            && *last_hash == probs_hash))
                {
                    return;
                }
            }
            let Ok((gen_read, file_rev_read, receipts)) = store.accepted_receipts().await else {
                return;
            };
            let _ = tokio::task::spawn_blocking(move || {
                {
                    let mut newest = recorded.lock().unwrap_or_else(|p| p.into_inner());
                    if (gen_read, file_rev_read) < *newest || (generation, file_rev) < *newest {
                        return;
                    }
                    // Advance watermark only to the coherent snapshot for which `check_probs` was
                    // built so a concurrent newer write is not suppressed by stale problems.
                    *newest = (generation, file_rev);
                    let mut check = check.lock().unwrap_or_else(|p| p.into_inner());
                    let iter = receipts.iter().map(|r| CompactRunReceipt {
                        file: &r.file,
                        seq: r.seq,
                        sha256: CompactSha::from_hex_or_str(&r.sha256),
                        first_seen_at: r.first_seen_at,
                    });
                    check.record_run_receipts(iter, &check_probs);
                }
                {
                    let mut last = recorded_store.lock().unwrap_or_else(|p| p.into_inner());
                    *last = Some((generation, file_rev, probs_hash));
                }
                if flushing.swap(true, Ordering::Relaxed) {
                    return;
                }
                let mut check = check.lock().unwrap_or_else(|p| p.into_inner());
                check.flush(&owners, now_ms());
                flushing.store(false, Ordering::Relaxed);
            })
            .await;
        });
    }

    /// Project the validated catalog to the Store. Scanner state is session-local
    /// so the first pass after startup always re-reads the share.
    pub(crate) fn catalog_pass(&self, now: u64) {
        let _scan = self.catalog_scan.lock().unwrap_or_else(|p| p.into_inner());
        self.promote_seed();
        let scratch = self.scratch();
        let mut reader = scratch
            .and_then(|db| db.get("catalog-scan").ok().flatten())
            .and_then(|bytes| CompactCatalogReader::restore(self.root.clone(), &bytes))
            .unwrap_or_else(|| CompactCatalogReader::new(self.root.clone()));
        let changed = reader.scan(&NodeFs, now);
        let mut location = self.catalog.lock().unwrap_or_else(|p| p.into_inner());
        let mut state = location
            .as_ref()
            .and_then(|head| self.read_input(head.location, Input::Catalog, "catalog"))
            .unwrap_or(Json::Null);
        let unhealthy = |state: &Json| {
            !state.is_null()
                && (state["state"].as_str() != Some("ok")
                    || !state["problems"].as_array().is_none_or(Vec::is_empty)
                    || !state["missingFiles"].as_array().is_none_or(Vec::is_empty))
        };
        let was_unhealthy = unhealthy(&state);
        if changed || state.is_null() {
            state = reader.snapshot_json();
        } else {
            state["scannedAt"] = reader.scanned_at().map(Json::from).unwrap_or(Json::Null);
        }
        let health_changed = changed && (was_unhealthy || unhealthy(&state));
        if let Some(published) = self.put_input(Input::Catalog, "catalog", &state) {
            let fingerprint = match location.as_ref() {
                Some(head) if !changed => head.fingerprint.clone(),
                _ => catalog_fingerprint(&state),
            };
            *location = Some(CatalogHead {
                location: published,
                fingerprint,
                scanned_at: state["scannedAt"].as_i64(),
            });
            if let (Some(db), Ok(bytes)) = (scratch, serde_json::to_vec(&reader)) {
                let _ = db.put("catalog-scan", &bytes);
            }
        }
        drop(location);
        if changed {
            self.views.lock().unwrap_or_else(|p| p.into_inner()).clear();
            if health_changed {
                self.last_good
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clear();
            }
        }
    }

    #[cfg(not(unix))]
    pub(crate) async fn prepare_local(self: &Arc<Self>) {
        let catalog = self.clone();
        let _ = tokio::task::spawn_blocking(move || catalog.catalog_pass(now_ms())).await;
        self.ingest_pass(false).await;
    }

    fn read_pass(&self, at: Option<&PassHead>) -> PassState {
        at.and_then(|head| self.read_input(head.location, Input::Ingest, "ingest"))
            .unwrap_or_default()
    }

    fn pass_state(&self) -> PassState {
        let at = self.pass.lock().unwrap_or_else(|p| p.into_inner());
        self.read_pass(at.as_ref())
    }

    #[cfg(test)]
    fn edit_pass(&self, edit: impl FnOnce(&mut PassState)) {
        let mut at = self.pass.lock().unwrap_or_else(|p| p.into_inner());
        let mut pass = self.read_pass(at.as_ref());
        edit(&mut pass);
        *at = self
            .put_input(Input::Ingest, "ingest", &pass)
            .map(|location| PassHead::new(location, &pass));
    }

    fn safe_paths(&self) -> SafePaths {
        self.scratch()
            .and_then(|db| db.get("path-labels").ok().flatten())
            .and_then(|bytes| serde_json::from_slice::<Vec<(String, String)>>(&bytes).ok())
            .map(|paths| paths.into_iter().collect())
            .unwrap_or_default()
    }

    pub(crate) fn generation(&self) -> (u64, String) {
        let head = self.pass.lock().unwrap_or_else(|p| p.into_inner());
        head.as_ref()
            .map(|head| (head.generation, head.catalog_hash.clone()))
            .unwrap_or_default()
    }

    /// One ingest pass (`RunsStore.pass`): the store scans the share, this side applies the
    /// one secret policy between scan and record exactly as the TypeScript shuttle does,
    /// and the store records what passes.
    pub(crate) async fn ingest_pass(&self, force_full: bool) {
        self.ingest_pass_at(force_full, now_ms()).await;
    }

    /// [`Self::ingest_pass`] at a stated clock (tests drive the age of a continuing problem).
    pub(crate) async fn ingest_pass_at(&self, force_full: bool, now: u64) {
        let Some(store) = &self.store else {
            return;
        };
        let mut last_full = self.last_full_scan.lock().await;
        let started_on = store.engine_incarnation();
        let full = force_full
            || last_full.at == 0
            || started_on.is_some_and(|inc| inc != last_full.incarnation)
            || now.saturating_sub(last_full.at) >= FULL_MS;
        let scan = match store
            .call(
                "runsScan".to_string(),
                json!({"root": self.root.to_string_lossy(), "full": full}).to_string(),
            )
            .await
        {
            Ok(text) => match serde_json::from_str::<Json>(&text) {
                Ok(scan) => scan,
                Err(_) => return,
            },
            Err(_) => return,
        };
        let mut safe_paths = self.safe_paths();
        let request = ingest_request(&scan, now, &mut safe_paths);
        let prev_file_rev = store.runs_file_rev();
        let record = store
            .call("runsRecord".to_string(), request.record.to_string())
            .await;
        let record: Json = match record {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(record) => record,
                Err(_) => return,
            },
            Err(_) => return,
        };
        if started_on.is_some() && started_on != store.engine_incarnation() {
            return;
        }
        let next_file_rev = store.runs_file_rev();
        let (problems, more) = (request.problems, request.more);
        let generation = record["generation"].as_u64().unwrap_or(0);
        let catalog_hash = record["catalogHash"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let new_state = scan["state"].as_str().unwrap_or("error").to_string();
        let file_rev_changed = next_file_rev != prev_file_rev;
        let refused_now = record["refused"].as_u64().unwrap_or(0) > 0;
        let (changed, health_changed) = {
            let mut at = self.pass.lock().unwrap_or_else(|p| p.into_inner());
            let pass = self.read_pass(at.as_ref());
            // A folder problem that continues keeps its first observed time; a successful
            // listing drops it, and a new problem starts at this pass (M3).
            let problems = merge_pass_problems(&pass.problems, problems);
            let health_changed = refused_now
                || (file_rev_changed && pass.generation == generation)
                || pass.state != new_state
                || pass.problems != problems;
            let changed = pass.generation != generation
                || pass.catalog_hash != catalog_hash
                || file_rev_changed
                || pass.state != new_state
                || pass.more != more
                || pass.problems != problems;
            let pass = PassState {
                state: new_state,
                more,
                generation,
                catalog_hash: catalog_hash.clone(),
                problems,
            };
            if let (Some(db), Ok(labels)) = (
                self.scratch(),
                serde_json::to_vec(&safe_paths.iter().collect::<Vec<_>>()),
            ) {
                let _ = db.put("path-labels", &labels);
            }
            if let Some(location) = self.put_input(Input::Ingest, "ingest", &pass) {
                *at = Some(PassHead::new(location, &pass));
                if full && pass.state == "ok" {
                    *last_full = FullScan {
                        at: now,
                        incarnation: store.engine_incarnation().unwrap_or(0),
                    };
                }
            } else {
                return;
            }
            (changed, health_changed)
        };
        if changed {
            self.views.lock().unwrap_or_else(|p| p.into_inner()).clear();
            if health_changed {
                self.last_good
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clear();
            }
            self.feeds.publish_event(json!({
                "event": "scoreboard-changed",
                "generation": generation,
                "catalogHash": catalog_hash,
            }));
        }
    }

    /// One snapshot per read (`RunsStore.read`): every page names its generation and catalog
    /// hash; a commit between pages restarts the read, bounded; past the budget, the last
    /// complete read for this filter with a disclosed moving store, or an explicit failure.
    ///
    /// `clock` stamps the read (`at`, the runs state's `scannedAt`). On the answer path it is
    /// the request's clock: TS reads the store inside the request, at the instant its view
    /// builder formats, and the forwarded presentation facts hold exactly that instant; a
    /// service-clock stamp a few ms later has no date fact and the compose declines.
    /// Scan the catalog when this owner has none yet, so a store-off answer is not `stale`.
    fn ensure_catalog(&self, now: u64) {
        let current = self
            .store
            .as_ref()
            .and_then(|host| host.engine_incarnation());
        let wanted = current.map_or(InputLocation::Scratch, InputLocation::Store);
        let published = self
            .catalog
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|head| head.location);
        if published != Some(wanted) {
            self.catalog_pass(now);
        }
    }

    fn evict_held_if(&self, stale: &Arc<HeldRuns>) {
        let mut head = self
            .store_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if head
            .as_ref()
            .is_some_and(|head| head.decoded.ptr_eq(&Arc::downgrade(stale)))
        {
            *head = None;
        }
    }

    /// Read a compatibility snapshot. The aggregate answer path never calls this.
    async fn held(&self, clock: Option<u64>) -> Result<Arc<HeldRuns>, Decline> {
        let now = clock.unwrap_or_else(now_ms);
        self.ensure_catalog(now);
        let key = self.generation();
        #[cfg(test)]
        {
            let injected = self.held_runs.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(held) = injected.as_ref().filter(|held| held.key == key) {
                return Ok(Arc::clone(held));
            }
        }

        if let Some(store) = &self.store {
            let _load = self.store_snapshot_load.lock().await;
            if let Some(held) = self.load_store_snapshot(store, &key).await {
                return Ok(held);
            }
        }
        if let Some(snapshot) = self.current_share()
            && snapshot.key == key
            && now.saturating_sub(self.share_held_at.load(Ordering::SeqCst)) < CACHE_MS
        {
            return self.load_share(snapshot).await;
        }
        self.share_held(clock).await
    }

    async fn load_store_snapshot(
        &self,
        store: &Arc<StoreHost>,
        key: &(u64, String),
    ) -> Option<Arc<HeldRuns>> {
        let incarnation = store.engine_incarnation()?;
        let file_rev = store.runs_file_rev()?;
        let prior = {
            let head = self
                .store_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(head) = head
                .as_ref()
                .filter(|head| head.matches(key, incarnation, file_rev))
            {
                if let Some(held) = head.decoded.upgrade() {
                    return Some(held);
                }
                Some(head.seq)
            } else {
                None
            }
        };
        let (read_incarnation, snapshot) = store.runs_history().await.ok()?;
        // File-derived order preserves tie breaks across the two composers.
        let mut rows: Vec<Arc<RunEntry>> = snapshot
            .facts()
            .iter()
            .map(|fact| Arc::new(RunEntry::from_store_fact(store, read_incarnation, fact)))
            .collect();
        rows.sort_by(|a, b| a.at().cmp(&b.at()).then_with(|| a.id().cmp(b.id())));
        let catalog = snapshot
            .catalog_hash()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| key.1.clone());
        let read_key = (snapshot.generation(), catalog);
        let current = read_incarnation == incarnation
            && read_key == *key
            && store.engine_incarnation() == Some(incarnation)
            && store.runs_file_rev() == Some(file_rev);
        let seq = prior
            .filter(|_| current)
            .unwrap_or_else(|| self.held_seq.fetch_add(1, Ordering::SeqCst) + 1);
        let held = Arc::new(
            HeldRuns::from_entries(read_key.clone(), rows, snapshot.problems().to_vec(), None)
                .with_store_history(snapshot)
                .with_seq(seq),
        );
        if current {
            *self
                .store_snapshot
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Some(StoreSnapshot {
                key: read_key,
                incarnation,
                file_rev,
                seq,
                decoded: Arc::downgrade(&held),
            });
        }
        self.share_fallback.store(false, Ordering::SeqCst);
        Some(held)
    }

    /// Bounded, validated share runs when history is off or the store will not answer.
    /// The scan runs in one detached task (singleflight, cancellation-safe: dropping this
    /// caller — a route budget timeout — neither stops it nor loses its cache), and it
    /// rereads only the files whose stat print changed (see [`CachedRun`]). A warm caller
    /// takes the held snapshot while the scan refreshes it; a cold caller waits for the
    /// one scan to land, bounded: a failed scan declines at once, a scan that never lands
    /// declines `deadline` at the bound instead of wedging the caller forever.
    fn current_share(&self) -> Option<Arc<ShareSnapshot>> {
        self.share_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    async fn load_share(&self, snapshot: Arc<ShareSnapshot>) -> Result<Arc<HeldRuns>, Decline> {
        let held = tokio::task::spawn_blocking(move || snapshot.load())
            .await
            .map_err(|_| Decline::Internal)?
            .map_err(|_| Decline::Internal)?;
        self.share_fallback.store(true, Ordering::SeqCst);
        Ok(held)
    }

    async fn share_held(&self, clock: Option<u64>) -> Result<Arc<HeldRuns>, Decline> {
        let now = clock.unwrap_or_else(now_ms);
        self.ensure_catalog(now);
        self.kick_share_scan(now);
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_millis(SHARE_COLD_WAIT_MS);
        loop {
            let notified = self.share_scan_done.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(snapshot) = self.current_share() {
                return self.load_share(snapshot).await;
            }
            if !self.share_scan_running.load(Ordering::SeqCst) {
                if self.share_scan_failed.load(Ordering::SeqCst) {
                    return Err(Decline::Internal);
                }
                self.kick_share_scan(now);
                continue;
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero()
                || tokio::time::timeout(remaining, notified.as_mut())
                    .await
                    .is_err()
            {
                if let Some(snapshot) = self.current_share() {
                    return self.load_share(snapshot).await;
                }
                eprintln!(
                    "aac-http: scoreboard share scan did not land within {SHARE_COLD_WAIT_MS} ms"
                );
                return Err(Decline::Deadline);
            }
        }
    }

    /// Wait until no share scan is running (bounded like a cold caller). Used by a
    /// background refresh so it composes over the rescanned snapshot, not the old one.
    async fn wait_share_scan_done(&self) {
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_millis(SHARE_COLD_WAIT_MS);
        loop {
            let notified = self.share_scan_done.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.share_scan_running.load(Ordering::SeqCst) {
                return;
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero()
                || tokio::time::timeout(remaining, notified.as_mut())
                    .await
                    .is_err()
            {
                return;
            }
        }
    }

    /// Start the detached share scan if none is running. The running flag, the failure
    /// flag and the wake-up all live in that task's `ScanRunning` guard, so no caller's
    /// drop can clear the flag early, skip the wake-up, or lose the cache.
    fn kick_share_scan(&self, now: u64) {
        if self.share_scan_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(owner) = self.me.get().and_then(std::sync::Weak::upgrade) else {
            self.share_scan_failed.store(true, Ordering::SeqCst);
            self.share_scan_running.store(false, Ordering::SeqCst);
            self.share_scan_done.notify_waiters();
            return;
        };
        tokio::spawn(async move {
            let mut running = ScanRunning {
                owner: &owner,
                completed: false,
            };
            running.completed = owner.run_share_scan(now).await;
        });
    }

    fn share_database(&self) -> StoreResult<Arc<Scratch>> {
        if let Some(disk) = self.share_disk.get() {
            return Ok(Arc::clone(disk));
        }
        let disk = Arc::new(open_scratch(&self.scratch_dir)?);
        Ok(Arc::clone(self.share_disk.get_or_init(|| disk)))
    }

    /// Publish the per-file outcomes and new snapshot in one commit. A cancelled
    /// request leaves this detached scan running, and a failed write preserves the
    /// last completed snapshot.
    async fn run_share_scan(&self, now: u64) -> bool {
        let root = self.root.clone();
        let Ok(disk) = self.share_database() else {
            return false;
        };
        let scanned = tokio::task::spawn_blocking(move || -> StoreResult<_> {
            disk.rewrite(|write| {
                let scan = scan_share_runs_cached(&root, now, write)?;
                write.retain(|key| !key.starts_with("snapshot/"))?;
                for (index, entry) in scan.rows.iter().enumerate() {
                    let RunEntry::Share(row) = entry.as_ref() else {
                        return Err(StoreError::new("internal", "non-share row in share scan"));
                    };
                    let bytes = serde_json::to_vec(row)?;
                    write.put(&format!("snapshot/rows/{index:08}"), &bytes)?;
                }
                write.put("snapshot/problems", &serde_json::to_vec(&scan.problems)?)?;
                write.put("snapshot/read", &serde_json::to_vec(&scan.read)?)
            })?;
            disk.snapshot()
        })
        .await;
        let Ok(Ok(disk)) = scanned else {
            eprintln!("aac-http: scoreboard share scan task failed");
            return false;
        };
        let snapshot = ShareSnapshot {
            key: self.generation(),
            seq: self.held_seq.fetch_add(1, Ordering::SeqCst) + 1,
            disk,
            decoded: Mutex::new(std::sync::Weak::new()),
        };
        *self
            .share_snapshot
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(snapshot));
        self.share_fallback.store(true, Ordering::SeqCst);
        self.share_scan_failed.store(false, Ordering::SeqCst);
        self.share_held_at.store(now, Ordering::SeqCst);
        true
    }

    /// The runs state (`RunsStore.state`) of the held snapshot's `picked` rows: the receipts,
    /// the problems (refused files, the pass's, the snapshot's) and the rows, at `clock`.
    #[cfg(test)]
    async fn state_of(
        &self,
        held: &HeldRuns,
        picked: &[usize],
        clock: u64,
    ) -> Result<Json, Decline> {
        self.state_with(held, picked, clock, true).await
    }

    /// Read the legacy input routes' metadata from the Store when a caller asks.
    async fn store_facts(&self) -> StoreFacts {
        let call = |method: &'static str| async move {
            self.store
                .as_ref()?
                .call(method.to_string(), "{}".to_string())
                .await
                .ok()
                .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        };
        let refused = call("runsRefused")
            .await
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        let identity = call("runsIdentity").await.unwrap_or(Json::Null);
        let status_runs = call("runsStatus")
            .await
            .map(|status| status["runs"].clone())
            .unwrap_or(Json::Null);
        StoreFacts {
            refused,
            identity,
            status_runs,
        }
    }

    /// [`Self::state_of`]; without `receipts` the state leaves out `accepted` (the composer
    /// never reads it; the readers-check rows take the held receipts directly).
    #[cfg(test)]
    async fn state_with(
        &self,
        held: &HeldRuns,
        picked: &[usize],
        clock: u64,
        receipts: bool,
    ) -> Result<Json, Decline> {
        self.state_rows(held, picked, clock, receipts, true).await
    }

    /// [`Self::state_with`]; without `rows` the state's `runs` is empty (the composer takes the
    /// held rows by reference).
    async fn state_rows(
        &self,
        held: &HeldRuns,
        picked: &[usize],
        clock: u64,
        receipts: bool,
        rows: bool,
    ) -> Result<Json, Decline> {
        self.state_rows_checked(held, picked, clock, receipts, rows)
            .await
            .map_err(|_| Decline::Stale)
    }

    async fn state_rows_checked(
        &self,
        held: &HeldRuns,
        picked: &[usize],
        clock: u64,
        receipts: bool,
        rows: bool,
    ) -> Result<Json, DocLoadError> {
        let store_facts = self.store_facts().await;
        let refused = &store_facts.refused;
        let (pass, safe_paths) = {
            let at = self.pass.lock().unwrap_or_else(|p| p.into_inner());
            (self.read_pass(at.as_ref()), self.safe_paths())
        };
        // After a restart the scan's path map starts empty, but a refused file that shares its
        // path with a retained run is still that run's file: the refusal names it again so the
        // row's warning matches. Other refused paths stay withheld (M2).
        let mut retained_paths: HashMap<String, &str> = HashMap::new();
        for row in &held.rows {
            let file = row.file();
            retained_paths.insert(path_hash(file), file);
        }
        let mut problems: Vec<Json> = if held.share.is_some() {
            Vec::new()
        } else {
            refused
                .iter()
                .map(|row| {
                    let hash = row["pathHash"].as_str().unwrap_or_default();
                    let file = safe_paths
                        .get(hash)
                        .map(String::as_str)
                        .or_else(|| retained_paths.get(hash).copied())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            format!("refused/{NAME_WITHHELD} {}", &hash[..hash.len().min(12)])
                        });
                    json!({
                        "file": file,
                        "reason": row["reason"].as_str().unwrap_or("refused"),
                        "since": row["atMs"],
                    })
                })
                .collect()
        };
        if held.share.is_none() {
            problems.extend(pass.problems.iter().cloned());
        }
        problems.extend(held.problems.iter().cloned());
        let mut writers = std::collections::HashSet::new();
        for &index in picked {
            writers.insert(held.rows[index].writer());
        }
        let runs: Vec<Json> = if rows {
            let entries: Vec<&RunEntry> = picked
                .iter()
                .map(|&index| held.rows[index].as_ref())
                .collect();
            let mut out = Vec::with_capacity(entries.len());
            for_each_entry_doc(&entries, |pos, doc| {
                out.push(entries[pos].state_row_with_doc(doc));
                Ok(())
            })?;
            out
        } else {
            Vec::new()
        };
        // Built by moving the rows in (`json!` would serialize, a deep copy of every row).
        let writers = writers.len();
        let state = if let Some(share) = &held.share {
            share.state.as_str()
        } else if self.store.is_none() {
            "disabled"
        } else if pass.state.is_empty() {
            "ok"
        } else {
            pass.state.as_str()
        };
        let scanned_at = if let Some(share) = &held.share {
            share.scanned_at
        } else {
            self.store.as_ref().map(|_| clock)
        };
        let skipped = held
            .share
            .as_ref()
            .map(|share| share.skipped.clone())
            .unwrap_or_else(|| json!({"runFiles": 0, "writerFolders": 0}));
        let mut out = Map::new();
        out.insert("correctionsResolved".to_string(), Json::Bool(true));
        out.insert(
            "accepted".to_string(),
            if receipts {
                held.accepted_json().map(Json::Array).unwrap_or(Json::Null)
            } else {
                Json::Null
            },
        );
        out.insert("state".to_string(), json!(state));
        out.insert("scannedAt".to_string(), json!(scanned_at));
        out.insert("runs".to_string(), Json::Array(runs));
        out.insert("writers".to_string(), json!(writers));
        out.insert("skipped".to_string(), skipped);
        out.insert("problems".to_string(), Json::Array(problems));
        Ok(Json::Object(out))
    }

    /// The held snapshot's per-row preparation over this catalog, made once per catalog
    /// hash: each row's model patch, prototype flag and composer facts. Docs are streamed
    /// one at a time and dropped immediately (peak 1 live parsed doc); any load error fails
    /// explicitly without caching corrupt results.
    fn held_docs(
        &self,
        held: &HeldRuns,
        catalog: &Json,
        catalog_hash: &str,
    ) -> Result<Arc<PreparedDocs>, DocLoadError> {
        let mut docs = held.docs.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((hash, made)) = docs.as_ref()
            && hash == catalog_hash
        {
            return Ok(made.clone());
        }
        let models: Vec<Model<'_>> = catalog["models"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| Model {
                        model: row["model"].as_str().unwrap_or_default(),
                        efforts: &[],
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The catalog's efforts live in each model row; collect them per model for the lookup.
        let efforts: Vec<Vec<String>> = catalog["models"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        row["efforts"]
                            .as_array()
                            .map(|efforts| {
                                efforts
                                    .iter()
                                    .filter_map(Json::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let models: Vec<Model<'_>> = models
            .iter()
            .zip(&efforts)
            .map(|(model, efforts)| Model {
                model: model.model,
                efforts,
            })
            .collect();
        let empty_aliases = Map::new();
        let aliases = catalog["aliases"].as_object().unwrap_or(&empty_aliases);
        let empty_suffixes: Vec<String> = Vec::new();
        let suffixes: Vec<String> = catalog["effortSuffixes"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(Json::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let suffixes = if suffixes.is_empty() {
            &empty_suffixes
        } else {
            &suffixes
        };
        let table = AliasTable {
            aliases,
            effort_suffixes: suffixes,
        };
        let mut patches = Vec::with_capacity(held.rows.len());
        let mut proto = Vec::with_capacity(held.rows.len());
        let mut facts = Vec::with_capacity(held.rows.len());
        let entry_refs: Vec<&RunEntry> = held.rows.iter().map(Arc::as_ref).collect();
        for_each_entry_doc(&entry_refs, |index, raw| {
            #[cfg(test)]
            let _live_guard = HeldDocLiveGuard::enter();
            let entry = &held.rows[index];
            let id = raw["model"]["id"].as_str().unwrap_or_default();
            let patch = if id.is_empty() {
                None
            } else {
                Some(normalize_model(
                    id,
                    raw["model"]["effort"].as_str(),
                    &models,
                    Some(&table),
                ))
            };
            let normalized = normalized_doc(raw.clone(), &patch);
            let state = entry.state_row_with_doc(raw);
            proto.push(
                aac_status::read_context::proto_named(&state)
                    || aac_status::read_context::proto_named(&normalized),
            );
            facts.push(aac_status::read_scoreboard::row_facts(&state, &normalized));
            patches.push(patch);
            Ok(())
        })?;
        let made = Arc::new(PreparedDocs {
            patches,
            proto,
            facts,
            order: Mutex::new(None),
        });
        *docs = Some((catalog_hash.to_string(), made.clone()));
        Ok(made)
    }

    fn computed_presentation(&self, key: &FactsKey, feed: &Feed) -> Option<Arc<Presentation>> {
        let head = self
            .computed_facts
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let base = head.as_ref()?;
        if !key.same_but_scanned(base) {
            return None;
        }
        let bytes = self.scratch()?.get("facts-base").ok()??;
        let presentation = if key.catalog_scanned_at == base.catalog_scanned_at {
            serde_json::from_slice(&bytes).ok()?
        } else {
            let text = std::str::from_utf8(&bytes).ok()?;
            let patched = patch_scanned_at_fact(text, key.catalog_scanned_at?, feed)?;
            serde_json::from_str(&patched).ok()?
        };
        Some(Arc::new(presentation))
    }

    /// The presentation for one answer, and the newest-order memo's key: a generation the
    /// caller pushed into the feed wins; otherwise use the facts computed here
    /// over the held snapshot and this answer's one catalog snapshot — the same values the
    /// front door computed over `inputs`, without shipping the whole run set to it and back,
    /// and without the feed body's transport cap. Computed once per [`FactsKey`], singleflight,
    /// on the blocking pool; a catalog scan-stamp-only move patches the one new date fact into
    /// the stored base text instead of recomputing. The base text stays associated with
    /// its own snapshot key and only the current compose holds a parsed presentation.
    async fn presentation(
        &self,
        feed: &Feed,
        held: &Arc<HeldRuns>,
        catalog: &Json,
        runs: &Json,
    ) -> Result<(Arc<Presentation>, String), Decline> {
        if let Some(id) = &feed.facts {
            match self.feeds.scoreboard_facts(id) {
                Ok(bytes) => {
                    let presentation =
                        serde_json::from_slice(&bytes).map_err(|_| Decline::Shape)?;
                    return Ok((Arc::new(presentation), id.clone()));
                }
                Err(Decline::Stale) => {}
                Err(reason) => return Err(reason),
            }
        }
        let seed_failures = self.seed_failures();
        let key = FactsKey {
            held_seq: held.seq,
            rows: held.rows.len(),
            generation: held.key.0,
            catalog_hash: held.key.1.clone(),
            catalog_scanned_at: catalog["scannedAt"].as_u64(),
            catalog_fingerprint: catalog_fingerprint(catalog),
            runs_problems_hash: sha256_text(&runs["problems"].to_string()),
            seed_hash: sha256_text(&json!(seed_failures).to_string()),
            time_zone: feed.time_zone.clone(),
        };
        if let Some(presentation) = self.computed_presentation(&key, feed) {
            return Ok((presentation, key.order_id()));
        }
        let prepared = self
            .held_docs(held, catalog, &held.key.1)
            .map_err(|_| Decline::Stale)?;
        let share_only = held.share.is_some();
        let identity = if share_only {
            Json::Null
        } else {
            self.store_facts().await.identity.clone()
        };
        let task_types: Vec<Json> = catalog["taskTypes"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| json!({"id": row["id"], "label": row["label"]}))
                    .collect()
            })
            .unwrap_or_default();
        // The front door's facts input, leaf for leaf: its skeleton (with `root` empty, as
        // it sent), the catalog, the runs state and every doc (raw, with the normalized
        // model words, synthesized row keys and normalized unknown outcomes named alongside).
        let skeleton = json!({
            "now": feed.now,
            "timeZone": feed.time_zone,
            "root": "",
            "joinReviews": [],
            "seedFailures": seed_failures,
            "finish": {
                "filters": {
                    "from": Json::Null,
                    "to": Json::Null,
                    "source": "all",
                    "taskType": Json::Null,
                    "available": !share_only,
                    "taskTypes": task_types,
                },
                "identity": identity,
                "history": {
                    "store": if share_only { "off" } else { "on" },
                    "runs": Json::Null,
                    "importing": false,
                },
            },
        });
        let _compute = self.facts_compute.lock().await;
        if let Some(presentation) = self.computed_presentation(&key, feed) {
            return Ok((presentation, key.order_id()));
        }
        let patch_words: Vec<Json> = prepared
            .patches
            .iter()
            .filter_map(|patch| patch.as_ref())
            .flat_map(|patch| {
                [Some(patch.id.clone()), patch.effort.clone()]
                    .into_iter()
                    .flatten()
                    .map(Json::String)
            })
            .collect();
        let patch_words = Json::Array(patch_words);
        let time_zone = feed.time_zone.clone();
        let feed_now = feed.now;
        let catalog_owned = catalog.clone();
        let runs_owned = runs.clone();
        let rows = held.rows.clone();
        let prepared_owned = Arc::clone(&prepared);

        let (facts_text, presentation) =
            tokio::task::spawn_blocking(move || -> Result<(String, Presentation), Decline> {
                let offsets = crate::zone_facts::server_zone_facts(&time_zone, feed_now)
                    .ok_or(Decline::Shape)?;
                // Collect full facts only from the small metadata objects (`skeleton`, `catalog`,
                // `runs`, `patch_words`), and extract ONLY the compared words + parsed timestamps
                // from each run row (skipping prose, evidence, notes, sha256, and `accepted`).
                let mut acc = aac_status::produce::facts::Acc::default();
                let mut words: indexmap::IndexSet<String> = indexmap::IndexSet::new();
                for value in [&skeleton, &catalog_owned, &runs_owned, &patch_words] {
                    acc.read(value, true);
                    words.extend(aac_status::produce::facts::words_of(value));
                }
                let mut extra_epochs: Map<String, Json> = Map::new();
                let mut add_epoch = |text: &str| {
                    if aac_num::ecma::iso_prefixed(text)
                        && !extra_epochs.contains_key(text)
                        && let Some(ms) = aac_num::ecma::parse_instant(text)
                    {
                        extra_epochs.insert(text.to_owned(), Json::from(ms));
                    }
                };
                for (index, entry) in rows.iter().enumerate() {
                    if !entry.id().is_empty() {
                        words.insert(entry.id().to_owned());
                    }
                    if let Some(tt) = entry.task_type() {
                        words.insert(tt.to_owned());
                    }
                    if !entry.written_at().is_empty() {
                        add_epoch(entry.written_at());
                    }
                    let patch = prepared_owned.patches.get(index).and_then(Option::as_ref);
                    if let Some(fact) = entry.store_fact() {
                        if !fact.ended_at.is_empty() {
                            add_epoch(&fact.ended_at);
                        }
                        if let Some(bench) = fact.benchmark()
                            && !bench.is_empty()
                        {
                            words.insert(bench.to_owned());
                        }
                        let shown_model = fact.model_id.as_deref().or(fact.model_raw.as_deref());
                        if let Some(raw_model) = shown_model
                            && !raw_model.is_empty()
                        {
                            words.insert(raw_model.to_owned());
                        }
                        let model_id = patch
                            .map(|p| p.id.as_str())
                            .filter(|s| !s.is_empty())
                            .or(shown_model)
                            .unwrap_or("");
                        if !model_id.is_empty() {
                            let harness = fact.harness.as_deref().unwrap_or("");
                            let effort = patch
                                .and_then(|p| p.effort.as_deref())
                                .or(fact.effort.as_deref())
                                .unwrap_or("");
                            let (proc_id, proc_ver) = fact
                                .process()
                                .map(|(id, ver)| (id, ver.unwrap_or("")))
                                .unwrap_or(("", ""));
                            // The row's key is the grouping rule's (`read_scoreboard::row_key`), which is what the
                            // composer compares; the surface's words are the row's label, never part of its key.
                            words.insert(aac_status::read_scoreboard::row_key(
                                model_id, harness, effort, None,
                            ));
                            words.insert(aac_status::read_scoreboard::row_key(
                                model_id,
                                harness,
                                effort,
                                Some((proc_id, proc_ver)),
                            ));
                        }
                        if aac_store::scoreboard_agg::outcome_code(&fact.outcome) == 0 {
                            let norm = fact
                                .outcome
                                .split(aac_status::read_context::js_whitespace)
                                .filter(|part| !part.is_empty())
                                .collect::<Vec<_>>()
                                .join(" ")
                                .to_lowercase();
                            words.insert(norm);
                        }
                    } else {
                        let doc = entry.try_doc().map_err(|_| Decline::Stale)?;
                        if let Some(ended) = doc["endedAt"].as_str() {
                            add_epoch(ended);
                        }
                        if let Some(bench) = doc["benchmark"].as_str()
                            && !bench.is_empty()
                        {
                            words.insert(bench.to_owned());
                        }
                        if let Some(raw_model) = doc["model"]["id"].as_str()
                            && !raw_model.is_empty()
                        {
                            words.insert(raw_model.to_owned());
                        }
                        let model_id = patch
                            .map(|p| p.id.as_str())
                            .filter(|s| !s.is_empty())
                            .or_else(|| doc["model"]["id"].as_str())
                            .unwrap_or("");
                        if !model_id.is_empty() {
                            let harness = doc["model"]["harness"].as_str().unwrap_or("");
                            let effort = patch
                                .and_then(|p| p.effort.as_deref())
                                .or_else(|| doc["model"]["effort"].as_str())
                                .unwrap_or("");
                            let proc_id = doc["process"]["id"].as_str().unwrap_or("");
                            let proc_ver = doc["process"]["version"].as_str().unwrap_or("");
                            // The same grouping rule as the share reader's rows (`read_scoreboard::row_key`), so the
                            // rank of a key the composer compares is always present.
                            words.insert(aac_status::read_scoreboard::row_key(
                                model_id, harness, effort, None,
                            ));
                            words.insert(aac_status::read_scoreboard::row_key(
                                model_id,
                                harness,
                                effort,
                                Some((proc_id, proc_ver)),
                            ));
                        }
                        if aac_status::read_measures::outcome(&doc) == 0 {
                            words.insert(normalized_unknown_outcome(&doc));
                        }
                    }
                }
                // Dates and epochs only: the order below ranks the compared words, so the
                // accumulator's own ranking would sort a subset and be thrown away.
                let (base_dates, base_epochs) =
                    aac_status::produce::facts::Facts::dates_epochs(&acc, Some(&offsets.zone));
                let mut dates = Map::with_capacity(base_dates.len());
                for (ms, date) in &base_dates {
                    dates.insert(
                        ms.to_string(),
                        json!({"iso": date.iso, "clock": date.clock, "day": date.day}),
                    );
                }
                let mut epochs = Map::with_capacity(base_epochs.len() + extra_epochs.len());
                for (k, ms) in base_epochs {
                    epochs.insert(k, Json::from(ms));
                }
                for (k, v) in extra_epochs {
                    epochs.entry(k).or_insert(v);
                }
                let order = crate::status_collate::rank_words(words.iter());
                let mut facts_obj = Map::with_capacity(3);
                facts_obj.insert("dates".to_string(), Json::Object(dates));
                facts_obj.insert("epochs".to_string(), Json::Object(epochs));
                facts_obj.insert("order".to_string(), Json::Object(order));
                let facts_text =
                    serde_json::to_string(&Json::Object(facts_obj)).map_err(|_| Decline::Shape)?;
                let presentation: Presentation =
                    serde_json::from_str(&facts_text).map_err(|_| Decline::Shape)?;
                Ok((facts_text, presentation))
            })
            .await
            .map_err(|_| Decline::Internal)??;
        let presentation = Arc::new(presentation);
        let order = key.order_id();
        eprintln!(
            "aac-http: scoreboard facts computed in service ({} bytes)",
            facts_text.len()
        );
        let mut head = self
            .computed_facts
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(scratch) = self.scratch()
            && scratch.put("facts-base", facts_text.as_bytes()).is_ok()
        {
            *head = Some(key);
        }
        Ok((presentation, order))
    }

    /// Refresh one stale view behind the answer that served it. The composing slot is taken
    /// here, so a second spawn while the refresh runs does nothing (singleflight), and a
    /// request that finds the slot taken serves the last good view instead.
    fn spawn_refresh(&self, feed_text: &str, cache_key: &str) {
        let Some(owner) = self.me.get().and_then(std::sync::Weak::upgrade) else {
            return;
        };
        if !self
            .composing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(cache_key.to_string())
        {
            return;
        }
        let feed_text = feed_text.to_string();
        let cache_key = cache_key.to_string();
        tokio::spawn(async move {
            // The slot taken above is released however the refresh ends — including the
            // early returns (a fresh view, a moved generation) that never reach the
            // refresh's own guard.
            let _slot = Composing {
                set: &owner.composing,
                key: cache_key,
            };
            if let Err(reason) = owner.answer_inner(&feed_text, true, false, None).await {
                eprintln!(
                    "aac-http: scoreboard refresh declined ({})",
                    reason.as_str()
                );
            }
        });
    }

    /// The owned answer with pre-compressed gzip and `304 Not Modified` short-circuiting.
    pub(crate) async fn answer_encoded(
        &self,
        feed: &str,
        accept_gzip: bool,
        if_none_match: Option<&str>,
    ) -> Result<EncodedView, Decline> {
        self.answer_inner(feed, false, accept_gzip, if_none_match)
            .await
    }

    /// The owned answer: the final bytes and ETag, or a named decline.
    #[cfg(test)]
    pub(crate) async fn answer(&self, feed: &str) -> Result<(Vec<u8>, String), Decline> {
        match self.answer_encoded(feed, false, None).await? {
            EncodedView::Payload { bytes, etag, .. } => Ok((bytes.to_vec(), etag)),
            EncodedView::NotModified { .. } => Err(Decline::Internal),
        }
    }

    /// Composer parity checks explicitly wait for fresh data instead of exercising SWR.
    #[cfg(test)]
    async fn answer_fresh(&self, feed: &str) -> Result<(Vec<u8>, String), Decline> {
        match self.answer_inner(feed, true, false, None).await? {
            EncodedView::Payload { bytes, etag, .. } => Ok((bytes.to_vec(), etag)),
            EncodedView::NotModified { .. } => Err(Decline::Internal),
        }
    }

    /// [`Self::answer_encoded`]; a refresh composes instead of serving the stale view it replaces.
    async fn answer_inner(
        &self,
        feed_text: &str,
        refresh: bool,
        accept_gzip: bool,
        if_none_match: Option<&str>,
    ) -> Result<EncodedView, Decline> {
        let feed: Feed = crate::json_object::from_slice_with_optional(
            feed_text.as_bytes(),
            &[
                "now", "clock", "day", "timeZone", "from", "to", "source", "taskType", "fromMs",
                "toMs",
            ],
            &["generation", "catalogHash", "facts"],
        )
        .map_err(|_| Decline::Shape)?;
        // An explicit null snapshot name is a shape error, not "unnamed" (serde's
        // Option cannot tell the two apart; the feed is small, so read it again).
        let explicit_null = serde_json::from_slice::<Json>(feed_text.as_bytes())
            .map(|raw| {
                raw.get("generation") == Some(&Json::Null)
                    || raw.get("catalogHash") == Some(&Json::Null)
            })
            .unwrap_or(false);
        if explicit_null {
            return Err(Decline::Shape);
        }
        let (generation, catalog_hash) = self.generation();
        // A feed that names a snapshot must name this one; an unnamed feed takes it.
        if feed.generation.is_some_and(|named| named != generation)
            || feed
                .catalog_hash
                .as_deref()
                .is_some_and(|named| named != catalog_hash)
        {
            return Err(Decline::Stale);
        }
        let mut query = Map::new();
        if let Some(from_ms) = feed.from_ms {
            query.insert("fromMs".to_string(), json!(from_ms));
        }
        if let Some(to_ms) = feed.to_ms {
            query.insert("toMs".to_string(), json!(to_ms));
        }
        if feed.source == "real" {
            query.insert("source".to_string(), json!("observed"));
        } else if feed.source == "benchmark" {
            query.insert("source".to_string(), json!("benchmark"));
        }
        if let Some(task_type) = &feed.task_type {
            query.insert("taskType".to_string(), json!(task_type));
        }
        let query = Json::Object(query);
        let now = feed.now.max(0) as u64;
        // Store-backed aggregate fast path: compose from pre-aggregated `run_sb_*` tables +
        // bounded recent windows, recomposing ONLY when run generation, catalog content/health,
        // pass problems, or filter changes (no 60 s timer recompute on unchanged data).
        if feed.facts.is_none()
            && let Some(store) = &self.store
            && let (Some(store_incarnation), Some(store_file_rev)) =
                (store.engine_incarnation(), store.runs_file_rev())
            && let Some(result) = self
                .answer_store_aggregate(
                    store,
                    store_incarnation,
                    store_file_rev,
                    &feed,
                    feed_text,
                    generation,
                    &catalog_hash,
                    now,
                    refresh,
                    accept_gzip,
                    if_none_match,
                )
                .await
        {
            return result;
        }
        let now_date =
            Date::of_now(feed.now, feed.clock.clone(), feed.day.clone()).ok_or(Decline::Shape)?;
        if !refresh
            && self
                .store
                .as_ref()
                .and_then(|store| store.engine_incarnation())
                .is_none()
            && let Some(snapshot) = self.current_share()
        {
            self.ensure_catalog(now);
            if snapshot.key.0 != generation
                || snapshot.key.1 != catalog_hash
                || now.saturating_sub(self.share_held_at.load(Ordering::SeqCst)) >= CACHE_MS
            {
                self.kick_share_scan(now);
            }
            let cache_key = format!("share:{generation}:{catalog_hash}:{}", feed.time_zone);
            let hit = self
                .views
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&cache_key)
                .cloned();
            if let Some(hit) = hit {
                let stale = hit.seq != snapshot.seq || now.saturating_sub(hit.at) >= CACHE_MS;
                if stale {
                    self.spawn_refresh(feed_text, &cache_key);
                }
                return Ok(render_cached_view(
                    &hit,
                    now,
                    stale,
                    accept_gzip,
                    if_none_match,
                ));
            }
        }
        // The held snapshot answers every filter: the store is read once per generation,
        // and a share snapshot refreshes behind the held one. The cache keys and the facts
        // are derived from the snapshot actually held and this answer's one catalog
        // snapshot, in this zone — never from a pre-read hint. Share-only snapshots
        // ignore history filters (they are advertised unavailable).
        let mut held = self.held(Some(now)).await?;
        if refresh && held.share.is_some() && self.share_scan_running.load(Ordering::SeqCst) {
            // Compose over the snapshot the in-flight rescan lands, not the old one.
            self.wait_share_scan_done().await;
            held = self.held(Some(now)).await?;
        }
        // The sequence of the snapshot this answer is composed from, not a later read: a
        // rescan that lands after `held` returned must not stamp this view with its sequence.
        let seq = held.seq;
        let catalog = self.catalog_snapshot();
        if catalog.is_null() {
            return Err(Decline::Stale);
        }
        let share_only = held.share.is_some();
        let cache_key = if share_only {
            format!("share:{generation}:{catalog_hash}:{}", feed.time_zone)
        } else {
            json!([
                feed.from,
                feed.to,
                feed.source,
                feed.task_type,
                generation,
                catalog_hash,
                feed.time_zone
            ])
            .to_string()
        };
        // The filter alone, without the generation: its last good view (see `last_good`).
        let filter_key = if share_only {
            format!("share:{}", feed.time_zone)
        } else {
            json!([
                feed.from,
                feed.to,
                feed.source,
                feed.task_type,
                feed.time_zone
            ])
            .to_string()
        };
        // The 60 s view cache: a hit fills only cacheAgeSeconds, as the TS service does. A
        // stale hit answers at once (marked stale and refreshing) and refreshes behind
        // it; a refresh itself composes.
        let hit = {
            let views = self.views.lock().unwrap_or_else(|p| p.into_inner());
            views.get(&cache_key).cloned()
        };
        if let Some(hit) = hit {
            // Fresh only on the snapshot it was composed from: a landed rescan makes
            // even a young view stale (served marked, refreshed behind).
            if hit.seq == seq && now.saturating_sub(hit.at) < CACHE_MS {
                return Ok(render_cached_view(
                    &hit,
                    now,
                    false,
                    accept_gzip,
                    if_none_match,
                ));
            }
            if !refresh {
                self.spawn_refresh(feed_text, &cache_key);
                return Ok(render_cached_view(
                    &hit,
                    now,
                    true,
                    accept_gzip,
                    if_none_match,
                ));
            }
        }
        // One compose per view-cache key. A request that finds its key being composed (its
        // first request outlived the budget and still runs) serves the last good view for
        // its filter while that compose finishes; only a filter with no good view is `busy`.
        // A spawned refresh finds its slot taken by `spawn_refresh`, whose guard owns the
        // release (no second guard here: two removals could free a newer compose's slot);
        // a direct refresh takes and owns the slot itself.
        let _composing: Option<Composing<'_>> = {
            let mut composing = self.composing.lock().unwrap_or_else(|p| p.into_inner());
            let owned = if composing.contains(&cache_key) && refresh {
                false
            } else if !composing.insert(cache_key.clone()) {
                drop(composing);
                let hit = {
                    let views = self.views.lock().unwrap_or_else(|p| p.into_inner());
                    views.get(&cache_key).cloned()
                }
                .or_else(|| {
                    let good = self.last_good.lock().unwrap_or_else(|p| p.into_inner());
                    good.get(&filter_key).cloned()
                });
                if let Some(hit) = hit {
                    return Ok(render_cached_view(
                        &hit,
                        now,
                        true,
                        accept_gzip,
                        if_none_match,
                    ));
                }
                return Err(Decline::Busy);
            } else {
                true
            };
            if owned {
                Some(Composing {
                    set: &self.composing,
                    key: cache_key.clone(),
                })
            } else {
                None
            }
        };
        let picked = if share_only {
            (0..held.rows.len()).collect::<Vec<_>>()
        } else {
            held.pick(&query)
        };
        let filtered = !share_only
            && (feed.from.is_some()
                || feed.to.is_some()
                || feed.source != "all"
                || feed.task_type.is_some());
        let runs = self.state_rows(&held, &picked, now, false, false).await?;
        // The facts generation the request names, pushed by its caller, or the facts
        // computed over this snapshot and runs state when none was pushed. The request's
        // own `now` comes from its header words.
        let (presentation, order_key) = self.presentation(&feed, &held, &catalog, &runs).await?;
        self.record_check_held(&held, &picked, &runs);
        let map_doc_err = |err: DocLoadError| {
            if err == DocLoadError::StaleEngine {
                self.evict_held_if(&held);
            }
            Decline::Stale
        };
        let prepared = self
            .held_docs(&held, &catalog, &catalog_hash)
            .map_err(map_doc_err)?;
        if picked.iter().any(|&index| prepared.proto[index]) {
            return Err(Decline::Unsupported);
        }
        // Reviews outside the filter still join its rows; their validated files come along so the
        // composer can disclose a review source this pass could not read (2026-11-23 A).
        let (join_reviews, join_review_files) = if filtered {
            let picked_ids: std::collections::HashSet<&str> =
                picked.iter().map(|&index| held.rows[index].id()).collect();
            let mut reviews_query = Map::new();
            if let Some(from_ms) = feed.from_ms {
                reviews_query.insert("fromMs".to_string(), json!(from_ms));
            }
            reviews_query.insert("reviewsOnly".to_string(), json!(true));
            let mut candidate_indices = Vec::new();
            for index in held.pick(&Json::Object(reviews_query)) {
                let entry = &held.rows[index];
                if picked_ids.contains(entry.id()) {
                    continue;
                }
                // Store rows check `review.of` directly from `RunFact` without touching redb.
                if let Some(fact) = entry.store_fact()
                    && !fact
                        .review()
                        .is_some_and(|rev| picked_ids.contains(rev.of.as_ref()))
                {
                    continue;
                }
                candidate_indices.push(index);
            }
            let cand_refs: Vec<&RunEntry> = candidate_indices
                .iter()
                .map(|&idx| held.rows[idx].as_ref())
                .collect();
            let cand_docs = load_entry_docs(&cand_refs).map_err(map_doc_err)?;
            let mut joined = Vec::new();
            let mut joined_files = Vec::new();
            for (index, raw) in candidate_indices.into_iter().zip(cand_docs) {
                if raw["review"]["of"]
                    .as_str()
                    .is_some_and(|target| picked_ids.contains(target))
                {
                    if prepared.proto[index] {
                        return Err(Decline::Unsupported);
                    }
                    joined.push(join_review_doc(&raw));
                    joined_files.push(json!(held.rows[index].file()));
                }
            }
            (joined, joined_files)
        } else {
            (Vec::new(), Vec::new())
        };
        let picked_refs: Vec<&RunEntry> = picked
            .iter()
            .map(|&index| held.rows[index].as_ref())
            .collect();
        let picked_docs = load_entry_docs(&picked_refs).map_err(map_doc_err)?;
        let mut rows_owned: Vec<Json> = Vec::with_capacity(picked.len());
        let mut docs_owned: Vec<Json> = Vec::with_capacity(picked.len());
        for (&index, raw) in picked.iter().zip(picked_docs) {
            // `compose_core` reads only `id`, `model.id`, `task.type`, and `endedAt` from `rows[i]["doc"]`
            // (for unscored examples); avoid cloning the entire raw run document.
            rows_owned.push(json!({
                "doc": {
                    "id": raw["id"],
                    "model": { "id": raw["model"]["id"] },
                    "task": { "type": raw["task"]["type"] },
                    "endedAt": raw["endedAt"],
                },
            }));
            docs_owned.push(normalized_doc(raw, &prepared.patches[index]));
        }
        let rows: Vec<&Json> = rows_owned.iter().collect();
        let docs: Vec<&Json> = docs_owned.iter().collect();
        let row_facts: Vec<&aac_status::read_scoreboard::RowFacts> =
            picked.iter().map(|&index| &prepared.facts[index]).collect();
        let positions = prepared
            .positions(&held.rows, &order_key, &presentation)
            .map_err(map_doc_err)?;
        let order: Option<Vec<usize>> =
            positions.map(|positions| picked.iter().map(|&index| positions[index]).collect());
        let store_facts = self.store_facts().await;
        let identity = if share_only {
            Json::Null
        } else {
            store_facts.identity.clone()
        };
        let status_runs = if share_only {
            Json::Null
        } else {
            store_facts.status_runs.clone()
        };
        let task_types: Vec<Json> = catalog["taskTypes"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| json!({"id": row["id"], "label": row["label"]}))
                    .collect()
            })
            .unwrap_or_default();
        let importing = self.pass_state().more;
        let seed_failures = self.seed_failures();
        // Moved in, not `json!`-serialized (a deep copy of every row and doc).
        let mut data = Map::new();
        data.insert("now".to_string(), json!(feed.now));
        data.insert("timeZone".to_string(), json!(feed.time_zone));
        data.insert("root".to_string(), json!(self.root.to_string_lossy()));
        data.insert("catalog".to_string(), catalog);
        data.insert("runs".to_string(), runs);
        data.insert("joinReviews".to_string(), Json::Array(join_reviews));
        data.insert(
            "joinReviewFiles".to_string(),
            Json::Array(join_review_files),
        );
        data.insert("seedFailures".to_string(), json!(seed_failures));
        data.insert(
            "finish".to_string(),
            json!({
                "filters": {
                    "from": if share_only { Json::Null } else { json!(feed.from) },
                    "to": if share_only { Json::Null } else { json!(feed.to) },
                    "source": if share_only { Json::from("all") } else { json!(feed.source) },
                    "taskType": if share_only { Json::Null } else { json!(feed.task_type) },
                    "available": !share_only,
                    "taskTypes": task_types,
                },
                "identity": identity,
                "history": {
                    "store": if share_only || self.store.is_none() { "off" } else { "on" },
                    "runs": status_runs,
                    "importing": !share_only && importing,
                },
                "native": true,
            }),
        );
        let data = Json::Object(data);
        // A miss is a facts generation older than the data (the catalog's 30 s scan moves its
        // `scannedAt` without a new generation): `stale`, so the front door pushes fresh facts
        // and today's handler answers this one request.
        let view = match aac_status::read_scoreboard::compose_fed_parts(
            &data,
            &rows,
            &docs,
            &row_facts,
            order.as_deref(),
            presentation.clone(),
            (feed.now, now_date),
        ) {
            Some(view) => view,
            None => {
                let reason = Date::of_now(feed.now, feed.clock.clone(), feed.day.clone())
                    .map(|date| {
                        compose_decline_reason(
                            &data,
                            &rows,
                            &docs,
                            &row_facts,
                            order.as_deref(),
                            presentation,
                            (feed.now, date),
                        )
                    })
                    .unwrap_or("compose-returned-none");
                eprintln!("aac-http: scoreboard compose declined ({reason})");
                return Err(Decline::Stale);
            }
        };
        drop(rows);
        drop(docs);
        drop(rows_owned);
        drop(docs_owned);
        drop(data);
        let mut writer = Writer::with_capacity(64 * 1024);
        writer.value(&view);
        drop(view);
        let (bytes, identity_bytes) = writer.finish();
        #[cfg(test)]
        self.encode_count.fetch_add(1, Ordering::Relaxed);
        let digest = Sha256::digest(&identity_bytes);
        drop(identity_bytes);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let etag = format!("W/\"{hex}\"");
        let age_value_offset = find_age_zero_offset(&bytes);
        let (cached_view, raw_bytes) =
            CachedView::from_raw(now, generation, seq, bytes, age_value_offset, etag.clone());
        let cached = Arc::new(cached_view);
        self.keep_view(cache_key, filter_key, Arc::clone(&cached));
        if crate::compress::not_modified(if_none_match, &etag) {
            return Ok(EncodedView::NotModified { etag });
        }
        Ok(cached.body.render_initial(raw_bytes, etag, accept_gzip))
    }

    /// Store-backed aggregate answer path. Returns `None` when the store is unavailable
    /// (falling back to the bounded share scan), or `Some(Result)` once handled.
    #[allow(clippy::too_many_arguments)]
    async fn answer_store_aggregate(
        &self,
        store: &Arc<StoreHost>,
        store_incarnation: u64,
        store_file_rev: u64,
        feed: &Feed,
        feed_text: &str,
        generation: u64,
        catalog_hash: &str,
        now: u64,
        refresh: bool,
        accept_gzip: bool,
        if_none_match: Option<&str>,
    ) -> Option<Result<EncodedView, Decline>> {
        self.ensure_catalog(now);
        let catalog_head = self
            .catalog
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()?;
        let pass_head = self.pass.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let (state, more, problems_hash) = pass_head.as_ref().map_or_else(
            || (String::new(), false, sha256_text("[]")),
            |head| (head.state.clone(), head.more, head.problems_hash.clone()),
        );
        let seed_hash = self
            .seed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map_or_else(|| sha256_text("[]"), |head| head.fingerprint.clone());
        let is_catalog_stale = |scanned_at: Option<i64>| {
            scanned_at.is_some_and(|at| {
                aac_num::ecma::math_round((feed.now - at) as f64 / 1000.0) > 180.0
            })
        };
        let build_cache_key = |generation_id: u64,
                               cat_hash: &str,
                               file_rev: u64,
                               incarnation: u64,
                               cat_fp: &str,
                               cat_stale: bool,
                               p_state: &str,
                               p_more: bool,
                               p_prob_hash: &str,
                               s_hash: &str|
         -> String {
            json!([
                "agg",
                feed.from,
                feed.to,
                feed.source,
                feed.task_type,
                feed.time_zone,
                generation_id,
                cat_hash,
                file_rev,
                cat_fp,
                cat_stale,
                p_state,
                p_more,
                p_prob_hash,
                s_hash,
                incarnation,
            ])
            .to_string()
        };
        let admitted_cache_key = build_cache_key(
            generation,
            catalog_hash,
            store_file_rev,
            store_incarnation,
            &catalog_head.fingerprint,
            is_catalog_stale(catalog_head.scanned_at),
            &state,
            more,
            &problems_hash,
            &seed_hash,
        );
        let filter_key = json!([
            feed.from,
            feed.to,
            feed.source,
            feed.task_type,
            feed.time_zone,
        ])
        .to_string();

        // Warm hit: no 60 s timer expiry on unchanged store generation / catalog / problems.
        if !refresh {
            let hit = {
                let views = self.views.lock().unwrap_or_else(|p| p.into_inner());
                views.get(&admitted_cache_key).cloned()
            };
            if let Some(hit) = hit {
                return Some(Ok(render_cached_view(
                    &hit,
                    now,
                    false,
                    accept_gzip,
                    if_none_match,
                )));
            }
        }

        // The first caller after an input change also gets stale data immediately, while
        // the same singleflight owner refreshes the aggregate behind that response.
        if !refresh {
            let hit = self
                .last_good
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&filter_key)
                .cloned();
            if let Some(hit) = hit
                && hit.swr_safe
                // A repair can change file state without changing effective run generation.
                && (hit.generation != generation || hit.seq == store_file_rev)
            {
                self.spawn_refresh(feed_text, &admitted_cache_key);
                return Some(Ok(render_cached_view(
                    &hit,
                    now,
                    true,
                    accept_gzip,
                    if_none_match,
                )));
            }
        }

        // Singleflight compose per cache key; concurrent callers receive the last good view.
        let _composing: Option<Composing<'_>> = {
            let mut composing = self.composing.lock().unwrap_or_else(|p| p.into_inner());
            let owned = if composing.contains(&admitted_cache_key) && refresh {
                false
            } else if !composing.insert(admitted_cache_key.clone()) {
                drop(composing);
                let hit = {
                    let views = self.views.lock().unwrap_or_else(|p| p.into_inner());
                    views.get(&admitted_cache_key).cloned()
                }
                .or_else(|| {
                    let good = self.last_good.lock().unwrap_or_else(|p| p.into_inner());
                    good.get(&filter_key).cloned()
                });
                if let Some(hit) = hit {
                    return Some(Ok(render_cached_view(
                        &hit,
                        now,
                        true,
                        accept_gzip,
                        if_none_match,
                    )));
                }
                return Some(Err(Decline::Busy));
            } else {
                true
            };
            if owned {
                Some(Composing {
                    set: &self.composing,
                    key: admitted_cache_key.clone(),
                })
            } else {
                None
            }
        };

        let mut catalog = self.catalog_snapshot();
        if catalog.is_null() {
            return None;
        }
        let (pass, mut safe_paths_map) = {
            let at = self.pass.lock().unwrap_or_else(|p| p.into_inner());
            (
                self.read_pass(at.as_ref()),
                self.safe_paths().into_iter().collect::<HashMap<_, _>>(),
            )
        };
        let (mut pass_state, mut pass_more, mut pass_problems) =
            (pass.state, pass.more, pass.problems);
        let mut seed_failures = self.seed_failures();
        let mut catalog_fp = catalog_fingerprint(&catalog);
        let mut catalog_stale = is_catalog_stale(catalog["scannedAt"].as_i64());
        let mut pass_problems_hash = sha256_text(&Json::Array(pass_problems.clone()).to_string());
        let mut seed_hash = sha256_text(&Json::Array(seed_failures.clone()).to_string());

        let (from_ms, to_ms) = if feed.to_ms.is_some_and(|t| t < 0) {
            // Empty range when `toMs < 0` (all stored cursors are non-negative `u64`).
            (Some(1u64), Some(0u64))
        } else {
            (
                feed.from_ms.and_then(|v| u64::try_from(v).ok()),
                feed.to_ms.and_then(|v| u64::try_from(v).ok()),
            )
        };
        let filter = aac_store::scoreboard_agg::ScoreboardFilter {
            from_ms,
            to_ms,
            source_benchmark: match feed.source.as_str() {
                "real" => Some(false),
                "benchmark" => Some(true),
                _ => None,
            },
            task_type: feed.task_type.clone(),
        };
        let to_extra_problems = |probs: &[Json]| -> Vec<(String, Option<i64>)> {
            probs
                .iter()
                .filter_map(|p| {
                    let file = p["file"].as_str()?.to_string();
                    let since = p["since"]
                        .as_i64()
                        .or_else(|| p["since"].as_str().and_then(aac_num::ecma::parse_instant));
                    Some((file, since))
                })
                .collect()
        };
        let mut extra_problems = to_extra_problems(&pass_problems);

        #[cfg(test)]
        {
            let hook = self
                .before_store_read
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            if let Some((entered, release)) = hook {
                let _ = entered.send(());
                let _ = release.await;
            }
        }

        let named_request = feed.generation.is_some() || feed.catalog_hash.is_some();
        let mut read_opt = None;
        for attempt in 0..3 {
            let read = match store
                .scoreboard_read(
                    filter.clone(),
                    extra_problems.clone(),
                    safe_paths_map.clone(),
                )
                .await
            {
                Ok(read) => read,
                // Store unavailable (closed / lock_held): fall through to share-only fallback.
                Err(_) => return None,
            };
            let read_cat = read.catalog_hash.as_deref().unwrap_or("");
            if named_request {
                if feed
                    .generation
                    .is_some_and(|named| named != read.generation)
                    || feed
                        .catalog_hash
                        .as_deref()
                        .is_some_and(|named| named != read_cat)
                {
                    return Some(Err(Decline::Stale));
                }
                read_opt = Some(read);
                break;
            }
            let moved = read.generation != generation
                || read_cat != catalog_hash
                || read.write_seq != store_file_rev;
            if !moved {
                read_opt = Some(read);
                break;
            }
            // Snapshot moved between admission and store read: re-snapshot coherent inputs and
            // retry if pass problems / safe paths or the store moved again.
            let fresh_catalog = self.catalog_snapshot();
            if !fresh_catalog.is_null() {
                catalog = fresh_catalog;
                catalog_fp = catalog_fingerprint(&catalog);
                catalog_stale = catalog["scannedAt"].as_i64().is_some_and(|at| {
                    aac_num::ecma::math_round((feed.now - at) as f64 / 1000.0) > 180.0
                });
            }
            let (pass, new_safe_paths) = {
                let at = self.pass.lock().unwrap_or_else(|p| p.into_inner());
                (
                    self.read_pass(at.as_ref()),
                    self.safe_paths().into_iter().collect::<HashMap<_, _>>(),
                )
            };
            let (new_pass_state, new_pass_more, new_pass_problems) =
                (pass.state, pass.more, pass.problems);
            let new_pass_problems_hash =
                sha256_text(&Json::Array(new_pass_problems.clone()).to_string());
            let new_seed_failures = self.seed_failures();
            let new_seed_hash = sha256_text(&Json::Array(new_seed_failures.clone()).to_string());
            let inputs_shifted =
                new_pass_problems_hash != pass_problems_hash || new_safe_paths != safe_paths_map;
            pass_state = new_pass_state;
            pass_more = new_pass_more;
            pass_problems = new_pass_problems;
            pass_problems_hash = new_pass_problems_hash;
            seed_failures = new_seed_failures;
            seed_hash = new_seed_hash;
            safe_paths_map = new_safe_paths;
            extra_problems = to_extra_problems(&pass_problems);
            let store_moved_again = store
                .runs_file_rev()
                .is_some_and(|rev| rev != read.write_seq)
                || store
                    .engine_incarnation()
                    .is_some_and(|inc| inc != store_incarnation);
            if attempt < 2 && (inputs_shifted || store_moved_again) {
                continue;
            }
            read_opt = Some(read);
            break;
        }
        let read = read_opt?;
        let read_gen = read.generation;
        let read_cat = read.catalog_hash.as_deref().unwrap_or("");
        let read_file_rev = read.write_seq;
        let read_incarnation = store.engine_incarnation().unwrap_or(store_incarnation);
        // Cache under the exact MVCC snapshot `(gen, cat, file_rev, incarnation)` that `read`
        // returned (where `file_rev` was read inside the same `ReadTransaction` as `RUN_FILE`).
        let final_cache_key = build_cache_key(
            read_gen,
            read_cat,
            read_file_rev,
            read_incarnation,
            &catalog_fp,
            catalog_stale,
            &pass_state,
            pass_more,
            &pass_problems_hash,
            &seed_hash,
        );
        if final_cache_key != admitted_cache_key && !refresh {
            let hit = {
                let views = self.views.lock().unwrap_or_else(|p| p.into_inner());
                views.get(&final_cache_key).cloned()
            };
            if let Some(hit) = hit {
                return Some(Ok(render_cached_view(
                    &hit,
                    now,
                    false,
                    accept_gzip,
                    if_none_match,
                )));
            }
        }

        // Schedule readers-check publication BEFORE view composition so declined views (such as
        // an exact prototype name in a run title) still publish accepted receipts (Sol #4).
        let check_problems =
            crate::scoreboard_compose::build_problems(&read, &pass_problems, &safe_paths_map);
        self.record_check_store(Arc::clone(store), check_problems, read_gen, read_file_rev);

        self.share_fallback.store(false, Ordering::SeqCst);
        self.compose_count.fetch_add(1, Ordering::Relaxed);

        let feed_now = feed.now;
        let feed_clock = feed.clock.clone();
        let feed_tz = feed.time_zone.clone();
        let feed_from = feed.from.clone();
        let feed_to = feed.to.clone();
        let feed_source = feed.source.clone();
        let feed_task_type = feed.task_type.clone();
        let root_str = self.root.to_string_lossy().into_owned();

        struct ComposedBytes {
            cached: CachedView,
            raw_bytes: Bytes,
        }
        let gen_for_cache = read_gen;

        let composed = tokio::task::spawn_blocking(move || -> Result<ComposedBytes, Decline> {
            let input = crate::scoreboard_compose::ComposeInput {
                now: feed_now,
                now_clock: &feed_clock,
                time_zone: &feed_tz,
                root: &root_str,
                catalog: &catalog,
                read: &read,
                filter: &filter,
                filter_from: feed_from.as_deref(),
                filter_to: feed_to.as_deref(),
                filter_source: &feed_source,
                filter_task_type: feed_task_type.as_deref(),
                pass_state: &pass_state,
                pass_problems: &pass_problems,
                safe_paths: &safe_paths_map,
                seed_failures: &seed_failures,
                importing: pass_more,
            };
            let composed = crate::scoreboard_compose::compose(&input)?;
            let swr_safe = composed.view["unscored"]["unreadable"]
                .as_u64()
                .unwrap_or(0)
                == 0
                && composed.view["sources"]
                    .as_array()
                    .is_some_and(|sources| sources.iter().all(|s| s["state"] != "unreadable"));
            let mut writer = Writer::with_capacity(64 * 1024);
            writer.value(&composed.view);
            drop(composed.view);
            let (bytes, identity_bytes) = writer.finish();
            let digest = Sha256::digest(&identity_bytes);
            drop(identity_bytes);
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            let etag = format!("W/\"{hex}\"");
            let age_value_offset = find_age_zero_offset(&bytes);
            let (mut cached, raw_bytes) = CachedView::from_raw(
                now,
                gen_for_cache,
                read_file_rev,
                bytes,
                age_value_offset,
                etag,
            );
            cached.swr_safe = swr_safe;
            Ok(ComposedBytes { cached, raw_bytes })
        })
        .await;

        let ComposedBytes { cached, raw_bytes } = match composed {
            Ok(Ok(out)) => out,
            Ok(Err(decline)) => return Some(Err(decline)),
            Err(_) => return Some(Err(Decline::Internal)),
        };

        #[cfg(test)]
        self.encode_count.fetch_add(1, Ordering::Relaxed);
        let etag = cached.etag.clone();
        let cached = Arc::new(cached);
        self.keep_view(final_cache_key, filter_key, Arc::clone(&cached));
        if crate::compress::not_modified(if_none_match, &etag) {
            return Some(Ok(EncodedView::NotModified { etag }));
        }
        Some(Ok(cached.body.render_initial(raw_bytes, etag, accept_gzip)))
    }

    /// The service's unfiltered input (a superset of every filter's rows), the catalog,
    /// the normalized docs and the finish parts, at the current generation: what the
    /// facts are computed over here, kept for the readers that still ask. Built per call
    /// and dropped with it — the front door no longer reads it, and holding a built copy
    /// pinned a full run set in memory for good.
    pub(crate) async fn inputs(&self) -> Result<Json, Decline> {
        for attempt in 0..2 {
            let (generation, catalog_hash) = self.generation();
            let held = self.held(None).await?;
            let catalog = self.catalog_snapshot();
            if catalog.is_null() {
                return Err(Decline::Stale);
            }
            let picked: Vec<usize> = (0..held.rows.len()).collect();
            let runs = match self
                .state_rows_checked(&held, &picked, now_ms(), true, true)
                .await
            {
                Ok(runs) => runs,
                Err(DocLoadError::StaleEngine) if attempt == 0 => {
                    self.evict_held_if(&held);
                    continue;
                }
                Err(_) => return Err(Decline::Stale),
            };
            let prepared = match self.held_docs(&held, &catalog, &catalog_hash) {
                Ok(prepared) => prepared,
                Err(DocLoadError::StaleEngine) if attempt == 0 => {
                    self.evict_held_if(&held);
                    continue;
                }
                Err(_) => return Err(Decline::Stale),
            };
            let entry_refs: Vec<&RunEntry> = held.rows.iter().map(Arc::as_ref).collect();
            let mut docs: Vec<Json> = Vec::with_capacity(entry_refs.len());
            match for_each_entry_doc(&entry_refs, |index, raw| {
                docs.push(normalized_doc(raw, &prepared.patches[index]));
                Ok(())
            }) {
                Ok(()) => {}
                Err(DocLoadError::StaleEngine) if attempt == 0 => {
                    self.evict_held_if(&held);
                    continue;
                }
                Err(_) => return Err(Decline::Stale),
            }
            let identity = if held.share.is_some() {
                Json::Null
            } else {
                self.store_facts().await.identity.clone()
            };
            let seed_failures = self.seed_failures();
            return Ok(json!({
                "generation": generation,
                "catalogHash": catalog_hash,
                "catalog": catalog,
                "runs": runs,
                "docs": docs,
                "identity": identity,
                "seedFailures": seed_failures,
                "shareOnly": held.share.is_some(),
            }));
        }
        Err(Decline::Stale)
    }
}

struct ShareScan {
    rows: Vec<Arc<RunEntry>>,
    problems: Vec<Json>,
    read: ShareRead,
}

fn date_folder(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
}

fn newest_date(dates: &[String]) -> String {
    dates.iter().max().cloned().unwrap_or_default()
}

fn share_problem(file: impl Into<String>, reason: impl Into<String>, since: u64) -> Json {
    json!({ "file": shown(&file.into()), "reason": reason.into(), "since": since })
}

fn ended_at_ms(value: &Json) -> u64 {
    u64::try_from(
        value
            .as_str()
            .and_then(aac_store::run_schema::iso_ms)
            .unwrap_or(0)
            .max(0),
    )
    .unwrap_or_default()
}

fn list_or_problem(
    fs: &NodeFs,
    dir: &Path,
    rel: &str,
    problems: &mut Vec<Json>,
    now: u64,
) -> Option<Vec<aac_status::share::Dirent>> {
    match fs.list(dir) {
        Ok(entries) => Some(entries),
        Err(_) => {
            problems.push(share_problem(rel, "folder could not be listed", now));
            None
        }
    }
}

/// One run file's read at `now`: its row, or its refusal reason; each says whether it may
/// be cached under the file's pre-read stat print. Only the size-cap refusal (a fact of
/// the print's own size) and a row whose file still stats identically after the read
/// qualify: a half-written file's UTF-8/JSON/schema refusal is a fact of the moment, and
/// rechecking the handful of bad files on a rescan is cheap.
enum ShareFile {
    Row(Arc<RunEntry>, bool),
    Problem(String, bool),
}

fn read_share_run(
    fs: &NodeFs,
    abs: &Path,
    rel: &str,
    now: u64,
    print: &str,
    size: u64,
) -> ShareFile {
    let bytes = match fs.read(abs, RUN_CAP) {
        Ok(bytes) => bytes,
        Err(ReadError::OverCap) => {
            return ShareFile::Problem(format!("larger than the {} KB cap", RUN_CAP / 1024), true);
        }
        Err(_) => return ShareFile::Problem("could not be read".to_string(), false),
    };
    let Some(writer) = rel.split('/').nth(1) else {
        return ShareFile::Problem("could not be read".to_string(), false);
    };
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(_) => return ShareFile::Problem("not UTF-8 text".to_string(), false),
    };
    if let Err(reason) = validate::share_json_from_bytes(text.as_bytes(), RUN_CAP) {
        return ShareFile::Problem(reason, false);
    }
    match aac_store::run_schema::parse_run_text(text, writer) {
        Err(invalid) => ShareFile::Problem(invalid.0, false),
        Ok(doc) => {
            // The bytes just read are the row either way; they are only cached when the
            // file still is what the pre-read stat saw (same length, same print).
            let cacheable = bytes.len() as u64 == size
                && fs
                    .stat(abs)
                    .map(|stat| stat_key(&stat) == print)
                    .unwrap_or(false);
            ShareFile::Row(
                Arc::new(RunEntry::from_doc(
                    ended_at_ms(&doc["endedAt"]),
                    rel.to_string(),
                    now,
                    sha256_text(text),
                    &doc,
                )),
                cacheable,
            )
        }
    }
}

/// Bounded, validated share run reads (`RunsReader`): writer/run/byte caps, the run@1
/// projection, the secret filter, and the newest copy of each run id.
#[cfg(test)]
fn scan_share_runs(root: &Path, now: u64) -> ShareScan {
    open_scratch(root)
        .expect("scan cache")
        .rewrite(|cache| scan_share_runs_cached(root, now, cache))
        .expect("scan")
}

/// [`scan_share_runs`], reusing `cache`: a file whose stat print (size, mtime, inode,
/// ctime) still holds contributes its last outcome without a read, so a rescan of a large
/// share stats files instead of rereading them. Files no longer listed leave the cache.
#[allow(clippy::too_many_lines)]
fn scan_share_runs_cached(
    root: &Path,
    now: u64,
    cache: &mut ScratchWrite<'_>,
) -> StoreResult<ShareScan> {
    let fs = NodeFs;
    let writers_dir = root.join("v1").join("writers");
    let listed = match fs.list(&writers_dir) {
        Ok(entries) => entries,
        Err(error) => {
            let state = if is_missing(&error) {
                // The writers folder itself is gone: its cached outcomes go with it.
                cache.retain(|key| !key.starts_with("files/"))?;
                "missing"
            } else {
                "error"
            };
            return Ok(ShareScan {
                rows: Vec::new(),
                problems: Vec::new(),
                read: ShareRead {
                    state: state.to_string(),
                    scanned_at: Some(now),
                    skipped: json!({ "runFiles": 0, "writerFolders": 0 }),
                },
            });
        }
    };
    let mut problems = Vec::new();
    let mut names: Vec<String> = listed
        .into_iter()
        .filter(|entry| {
            !entry.name.starts_with('.') && entry.is_dir && validate::is_writer_name(&entry.name)
        })
        .map(|entry| entry.name)
        .collect();
    names.sort();
    let mut ranked: Vec<(String, Vec<String>)> = Vec::new();
    for name in &names {
        let writer_rel = format!("writers/{name}");
        let Some(in_writer) = list_or_problem(
            &fs,
            &writers_dir.join(name),
            &writer_rel,
            &mut problems,
            now,
        ) else {
            ranked.push((name.clone(), Vec::new()));
            continue;
        };
        if !in_writer
            .iter()
            .any(|entry| entry.name == "runs" && entry.is_dir)
        {
            ranked.push((name.clone(), Vec::new()));
            continue;
        }
        let runs_rel = format!("{writer_rel}/runs");
        let Some(entries) = list_or_problem(
            &fs,
            &writers_dir.join(name).join("runs"),
            &runs_rel,
            &mut problems,
            now,
        ) else {
            ranked.push((name.clone(), Vec::new()));
            continue;
        };
        let mut dates = Vec::new();
        for entry in entries {
            if entry.name.starts_with('.') {
                continue;
            }
            if !entry.is_dir {
                if showable(&entry.name) {
                    problems.push(share_problem(
                        format!("{runs_rel}/{}", entry.name),
                        "is not a folder",
                        now,
                    ));
                }
                continue;
            }
            if !date_folder(&entry.name) {
                if showable(&entry.name) {
                    problems.push(share_problem(
                        format!("{runs_rel}/{}", entry.name),
                        "folder name is not a date",
                        now,
                    ));
                }
                continue;
            }
            dates.push(entry.name);
        }
        ranked.push((name.clone(), dates));
    }
    ranked.sort_by(|left, right| {
        newest_date(&right.1)
            .cmp(&newest_date(&left.1))
            .then(left.0.cmp(&right.0))
    });
    let writer_skipped = ranked.len().saturating_sub(SHARE_WRITER_CAP);
    if writer_skipped > 0 {
        problems.push(share_problem(
            "limits/run-writers",
            format!(
                "{writer_skipped} writer folders past the limit of {SHARE_WRITER_CAP} were not listed (writers rank by their newest run-date folder, which may be empty, so a newer empty date folder can outrank a writer with newer runs), so their run files are not read and not counted: the not-read run file count is a lower bound"
            ),
            now,
        ));
    }
    let mut candidates: Vec<(String, String, PathBuf)> = Vec::new();
    for (name, dates) in ranked.into_iter().take(SHARE_WRITER_CAP) {
        for date in dates {
            let date_rel = format!("writers/{name}/runs/{date}");
            let date_dir = writers_dir.join(&name).join("runs").join(&date);
            let Some(entries) = list_or_problem(&fs, &date_dir, &date_rel, &mut problems, now)
            else {
                continue;
            };
            for file in entries {
                if file.name.starts_with('.') || !file.name.ends_with(".json") {
                    continue;
                }
                if !aac_store::run_schema::run_file_name_readable(&file.name) {
                    continue;
                }
                if !file.is_file {
                    problems.push(share_problem(
                        format!("{date_rel}/{}", file.name),
                        "is not a regular file",
                        now,
                    ));
                    continue;
                }
                candidates.push((
                    date.clone(),
                    format!("{date_rel}/{}", file.name),
                    date_dir.join(&file.name),
                ));
            }
        }
    }
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    let mut visited = 0usize;
    let mut bytes = 0u64;
    let mut files = Vec::new();
    for (_date, rel, abs) in &candidates {
        if visited >= SHARE_RUN_CAP || bytes >= SHARE_BYTE_CAP {
            break;
        }
        let stat = fs.stat(abs).ok();
        let size = stat.as_ref().map(|stat| stat.size).unwrap_or(0);
        let print = stat.as_ref().map(stat_key).unwrap_or_default();
        bytes = bytes.saturating_add(size);
        visited += 1;
        files.push((rel.clone(), abs.clone(), print, size));
    }
    let skipped_runs = candidates.len().saturating_sub(visited);
    if skipped_runs > 0 {
        problems.push(share_problem(
            "limits/runs",
            format!(
                "{skipped_runs} run files past the limit of {SHARE_RUN_CAP} run files or {} MB were not read (the newest days are kept)",
                SHARE_BYTE_CAP / (1024 * 1024)
            ),
            now,
        ));
    }
    let visited_files: std::collections::HashSet<String> =
        files.iter().map(|(rel, _, _, _)| rel.clone()).collect();
    let mut parsed: Vec<Arc<RunEntry>> = Vec::new();
    for (rel, abs, print, size) in files {
        if aac_status::secret_policy::find_secret(&rel).is_some() {
            problems.push(share_problem(rel, SECRET_NAME_REASON, now));
            continue;
        }
        // Unchanged since its last read: the held outcome stands (its row keeps the
        // first-seen stamp of that read).
        let key = format!("files/{rel}");
        if !print.is_empty()
            && let Some(bytes) = cache.get(&key)?
            && let Ok(hit) = serde_json::from_slice::<CachedRun>(&bytes)
            && hit.print == print
        {
            match hit.outcome {
                CachedOutcome::Row { row } => parsed.push(Arc::new(RunEntry::Share(row))),
                CachedOutcome::Problem { reason } => {
                    problems.push(share_problem(rel, reason, now));
                }
            }
            continue;
        }
        match read_share_run(&fs, &abs, &rel, now, &print, size) {
            ShareFile::Row(row, cacheable) => {
                if cacheable
                    && !print.is_empty()
                    && let RunEntry::Share(share) = row.as_ref()
                {
                    let value = CachedRun {
                        print,
                        outcome: CachedOutcome::Row { row: share.clone() },
                    };
                    cache.put(&key, &serde_json::to_vec(&value)?)?;
                }
                parsed.push(row);
            }
            ShareFile::Problem(reason, cacheable) => {
                if cacheable && !print.is_empty() {
                    let value = CachedRun {
                        print,
                        outcome: CachedOutcome::Problem {
                            reason: reason.clone(),
                        },
                    };
                    cache.put(&key, &serde_json::to_vec(&value)?)?;
                } else {
                    cache.remove(&key)?;
                }
                problems.push(share_problem(rel, reason, now));
            }
        }
    }
    // Only what this scan visited stays cached (files past the caps leave with it).
    cache.retain(|key| {
        key.strip_prefix("files/")
            .is_none_or(|rel| visited_files.contains(rel))
    })?;
    // The newest copy of each run id (seq, then writtenAt, then file), as before.
    let mut best: HashMap<String, Arc<RunEntry>> = HashMap::new();
    for entry in parsed {
        let newer = match best.get(entry.id()) {
            None => true,
            Some(held) => {
                entry.seq() > held.seq()
                    || (entry.seq() == held.seq() && entry.written_at() > held.written_at())
                    || (entry.seq() == held.seq()
                        && entry.written_at() == held.written_at()
                        && entry.file() > held.file())
            }
        };
        if newer {
            best.insert(entry.id().to_string(), entry);
        }
    }
    let mut records: Vec<Arc<RunEntry>> = best.into_values().collect();
    records.sort_by(|left, right| left.id().cmp(right.id()));
    // Correction chains are rare: with no `corrects` and no `void` anywhere, resolution
    // is the identity (verified against `resolve`), so the entries pass through shared
    // instead of being cloned through JSON. Otherwise the legacy path runs unchanged.
    let plain = records
        .iter()
        .all(|entry| entry.corrects().is_none() && !entry.has_void());
    let rows: Vec<Arc<RunEntry>> = if plain {
        records
    } else {
        let docs: Vec<Json> = records
            .iter()
            .filter_map(|entry| entry.try_state_row().ok())
            .collect();
        let resolved = aac_store::run_corrections::resolve(&docs, |value| {
            value.as_str().and_then(aac_store::run_schema::iso_ms)
        });
        for row in &docs {
            if let Some(id) = row["doc"]["id"].as_str()
                && let Some(reason) = resolved.refused.get(id)
            {
                problems.push(share_problem(
                    row["file"].as_str().unwrap_or_default(),
                    reason.clone(),
                    row["firstSeenAt"].as_u64().unwrap_or(now),
                ));
            }
        }
        resolved
            .rows
            .iter()
            .map(|row| Arc::new(RunEntry::from_row(ended_at_ms(&row["doc"]["endedAt"]), row)))
            .collect()
    };
    Ok(ShareScan {
        rows,
        problems,
        read: ShareRead {
            state: "ok".to_string(),
            scanned_at: Some(now),
            skipped: json!({
                "runFiles": skipped_runs,
                "writerFolders": writer_skipped,
            }),
        },
    })
}

/// Remembered non-secret paths by hash, for naming a refused file: a bounded FIFO
/// (a path seen again is refreshed to newest; the oldest leaves past the cap).
pub(crate) type SafePaths = IndexMap<String, String>;

fn remember_safe_path(safe_paths: &mut SafePaths, path: &str) {
    let hash = path_hash(path);
    safe_paths.shift_remove(&hash);
    safe_paths.insert(hash, path.to_string());
    while safe_paths.len() > SAFE_PATHS_CAP {
        safe_paths.shift_remove_index(0);
    }
}

/// G16b: the ingest's decision step between `runsScan` and `runsRecord` (`RunsStore.runPass`):
/// every path and writer folder through the secret filter, every text through
/// `share_json_from_bytes`, the refusals with their fixed reasons, and the pass problems. A pure
/// function of the scan and the clock, so the runs-ingest gate replays the TS ingest on it.
pub(crate) struct IngestRequest {
    /// The `runsRecord` arguments.
    pub(crate) record: Json,
    /// The pass's problems.
    pub(crate) problems: Vec<Json>,
    /// Whether the backfill has more to read.
    pub(crate) more: bool,
}

pub(crate) fn ingest_request(scan: &Json, now: u64, safe_paths: &mut SafePaths) -> IngestRequest {
    let (files, refused, threads, read_count) = {
        let mut remember = |path: &str| {
            if aac_status::secret_policy::find_secret(path).is_none() {
                remember_safe_path(safe_paths, path);
            }
        };
        let mut files: Vec<Json> = Vec::new();
        let mut refused: Vec<Json> = scan["refused"].as_array().cloned().unwrap_or_default();
        for row in scan["refused"].as_array().cloned().unwrap_or_default() {
            if let Some(path) = row["path"].as_str() {
                remember(path);
            }
        }
        for file in scan["files"].as_array().cloned().unwrap_or_default() {
            let path = file["path"].as_str().unwrap_or_default();
            let text = file["text"].as_str().unwrap_or_default();
            remember(path);
            // A file's name can hold a credential too: refused, its name kept nowhere.
            if aac_status::secret_policy::find_secret(path).is_some() {
                refused.push(json!({
                    "path": path,
                    "size": file["size"],
                    "mtimeMs": file["mtimeMs"],
                    "reason": SECRET_NAME_REASON,
                    "sha256": sha256_text(text),
                }));
                continue;
            }
            match validate::share_json_from_bytes(text.as_bytes(), RUN_CAP) {
                Ok(_) => files.push(file),
                Err(reason) => refused.push(json!({
                    "path": path,
                    "size": file["size"],
                    "mtimeMs": file["mtimeMs"],
                    "reason": reason,
                    "sha256": sha256_text(text),
                })),
            }
        }
        let mut threads = Map::new();
        if let Some(map) = scan["threads"].as_object() {
            for (writer, text) in map {
                let text = text.as_str().unwrap_or_default();
                if aac_status::secret_policy::find_secret(writer).is_none()
                    && validate::share_json_from_bytes(text.as_bytes(), THREAD_CAP).is_ok()
                {
                    threads.insert(writer.clone(), json!(text));
                }
            }
        }
        let read_count = files.len();
        (files, refused, threads, read_count)
    };
    let catalog_text = |value: &Json| -> Json {
        match value.as_str() {
            Some(text) if validate::share_json_from_bytes(text.as_bytes(), CATALOG_CAP).is_ok() => {
                json!(text)
            }
            _ => Json::Null,
        }
    };
    let record = json!({
        "files": files,
        "refused": refused,
        "threads": Json::Object(threads),
        "catalog": {
            "models": catalog_text(&scan["catalog"]["models"]),
            "aliases": catalog_text(&scan["catalog"]["aliases"]),
        },
        "nowMs": now,
    });
    let mut problems: Vec<Json> = scan["problems"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|problem| {
            json!({
                "file": shown(problem["file"].as_str().unwrap_or_default()),
                "reason": problem["reason"],
                "since": now,
            })
        })
        .collect();
    let more = scan["more"].as_bool().unwrap_or(false);
    if more {
        problems.push(json!({
            "file": "limits/import",
            "reason": format!(
                "Importing run history: {} files read this pass; the rest follow in the next passes.",
                read_count + refused.len()
            ),
            "since": now,
        }));
    }
    IngestRequest {
        record,
        problems,
        more,
    }
}

/// The ingest loop: a pass now, again within a second while a backfill has more, then every
/// two minutes; single-flight (the loop awaits each pass), until the service ends.
pub(crate) async fn ingest_jobs(
    owner: Arc<ScoreboardOwned>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    initial_pass: bool,
) {
    if initial_pass {
        owner.ingest_pass(false).await;
    }
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let more = owner.pass_state().more;
        tokio::time::sleep(std::time::Duration::from_millis(if more {
            MORE_MS
        } else {
            PASS_MS
        }))
        .await;
        if stop.load(Ordering::Acquire) {
            return;
        }
        owner.ingest_pass(false).await;
    }
}

/// The catalog loop: a scan now and every 30 s, until the service ends.
pub(crate) async fn catalog_jobs(
    owner: Arc<ScoreboardOwned>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    initial_pass: bool,
) {
    if initial_pass {
        owner.catalog_pass(now_ms());
    }
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(30_000)).await;
        if stop.load(Ordering::Acquire) {
            return;
        }
        owner.catalog_pass(now_ms());
    }
}

/// The readers-check rows of runs-state rows (`file`, `doc.seq`, `sha256`, `firstSeenAt`).
fn check_rows(rows: &[Json]) -> Vec<RunRow> {
    check_rows_of(&rows.iter().collect::<Vec<_>>())
}

fn check_rows_of(rows: &[&Json]) -> Vec<RunRow> {
    rows.iter()
        .map(|row| RunRow {
            file: row["file"].as_str().unwrap_or_default().to_string(),
            seq: row["doc"]["seq"].as_u64().unwrap_or(0),
            sha256: row["sha256"].as_str().unwrap_or_default().to_string(),
            first_seen_at: row["firstSeenAt"].as_u64().unwrap_or(0),
        })
        .collect()
}

/// This pass's problems, with a continuing problem keeping the time it was first observed: the
/// scanner names the failing folder every pass and the owner stamps it, so the age must come from
/// the first pass that saw it. A problem that stopped is dropped with the pass that no longer
/// reports it (M3).
fn merge_pass_problems(previous: &[Json], fresh: Vec<Json>) -> Vec<Json> {
    if previous.is_empty() {
        return fresh;
    }
    let first: HashMap<&str, u64> = previous
        .iter()
        .filter_map(|problem| Some((problem["file"].as_str()?, problem["since"].as_u64()?)))
        .collect();
    fresh
        .into_iter()
        .map(|mut problem| {
            let since = problem["file"]
                .as_str()
                .and_then(|file| first.get(file).copied());
            if let (Some(since), Some(obj)) = (since, problem.as_object_mut()) {
                obj.insert("since".to_string(), json!(since));
            }
            problem
        })
        .collect()
}

/// The readers-check problems of a runs state.
fn check_problems(runs: &Json) -> Vec<Problem> {
    runs["problems"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|problem| Problem {
                    file: problem["file"].as_str().unwrap_or_default().to_string(),
                    reason: problem["reason"].as_str().unwrap_or_default().to_string(),
                    since: problem["since"].as_u64().unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The few fields `read_measures::Index`, `quality`, and `overclaim` read from a joined review
/// run outside the filtered row set. Unused prose (`task.title`, `outcome`, `flags`) stays out of
/// `data["joinReviews"]`, so prose never grows the input the composer gates with
/// `proto_named(data)` (an exact prototype name as a whole prose field would still decline).
fn join_review_doc(raw: &Json) -> Json {
    let evidence = raw["evidence"]
        .as_array()
        .and_then(|items| items.first())
        .map(|first| json!([{"path": first["path"]}]))
        .unwrap_or(Json::Null);
    json!({
        "id": raw["id"],
        "endedAt": raw["endedAt"],
        "task": {"type": raw["task"]["type"]},
        "model": {
            "id": raw["model"]["id"],
            "provider": raw["model"]["provider"],
            "effort": raw["model"]["effort"],
        },
        "review": {
            "of": raw["review"]["of"],
            "verdict": raw["review"]["verdict"],
            "overturned": raw["review"]["overturned"],
            "disputed": raw["review"]["disputed"],
            "by": raw["review"]["by"],
        },
        "evidence": evidence,
    })
}

/// Normalized unknown-outcome label matching `read_scoreboard::runs_source_of`.
fn normalized_unknown_outcome(doc: &Json) -> String {
    doc["outcome"]
        .as_str()
        .unwrap_or("")
        .split(aac_status::read_context::js_whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Name why `compose_fed_parts` declined (`None`), for one journal line. Called only on the
/// decline path so the happy path pays nothing; returns only a fixed reason tag, never run text.
#[allow(clippy::too_many_arguments)]
fn compose_decline_reason(
    data: &Json,
    rows: &[&Json],
    docs: &[&Json],
    row_facts: &[&aac_status::read_scoreboard::RowFacts],
    order: Option<&[usize]>,
    facts: Arc<Presentation>,
    now: (i64, Date),
) -> &'static str {
    if data["runs"]["correctionsResolved"] != true {
        return "corrections-unresolved";
    }
    if aac_status::read_context::proto_named(data) {
        return "proto-named";
    }
    if rows.len() != docs.len()
        || row_facts.len() != rows.len()
        || order.is_some_and(|o| o.len() != rows.len())
    {
        return "length-mismatch";
    }
    let ctx = aac_status::read_context::Context::shared(facts.clone(), Some(now)).with_iso_any();
    let missing_clock = |value: &Json| -> bool {
        if value.is_null() {
            return false;
        }
        let Some(ms) = ctx.epoch(value) else {
            return true;
        };
        let _ = ctx.clock(ms);
        !ctx.valid()
    };
    if missing_clock(&data["runs"]["scannedAt"]) || missing_clock(&data["catalog"]["scannedAt"]) {
        return "missing-date-fact";
    }
    if let Some(problems) = data["runs"]["problems"].as_array()
        && problems
            .iter()
            .filter(|p| !p["file"].as_str().unwrap_or("").starts_with("limits/"))
            .any(|p| missing_clock(&p["since"]))
    {
        return "missing-runs-problem-date";
    }
    if let Some(problems) = data["catalog"]["problems"].as_array()
        && problems.iter().any(|p| missing_clock(&p["since"]))
    {
        return "missing-catalog-problem-date";
    }
    for doc in docs {
        if !doc["endedAt"].is_null() {
            let _ = ctx.epoch(&doc["endedAt"]);
            if !ctx.valid() {
                return "missing-epoch-fact";
            }
        }
        let id = doc["id"].as_str().unwrap_or("");
        if !id.is_empty() && ctx.rank(id).is_none() {
            return "missing-id-rank";
        }
        if let Some(bench) = doc["benchmark"].as_str()
            && !bench.is_empty()
            && ctx.rank(bench).is_none()
        {
            return "missing-benchmark-rank";
        }
        if let Some(model) = doc["model"]["id"].as_str()
            && !model.is_empty()
        {
            let harness = doc["model"]["harness"].as_str().unwrap_or("");
            let effort = doc["model"]["effort"].as_str().unwrap_or("");
            let proc_id = doc["process"]["id"].as_str().unwrap_or("");
            let proc_ver = doc["process"]["version"].as_str().unwrap_or("");
            // The composer compares these keys, so the ranking above must hold exactly them (`read_scoreboard::row_key`).
            let base_key = aac_status::read_scoreboard::row_key(model, harness, effort, None);
            let proc_key = aac_status::read_scoreboard::row_key(
                model,
                harness,
                effort,
                Some((proc_id, proc_ver)),
            );
            if ctx.rank(&base_key).is_none() || ctx.rank(&proc_key).is_none() {
                return "missing-row-key-rank";
            }
        }
        if aac_status::read_measures::outcome(doc) == 0
            && ctx.rank(&normalized_unknown_outcome(doc)).is_none()
        {
            return "missing-outcome-rank";
        }
    }
    if data["finish"]["native"] == true {
        let mut no_native = data.clone();
        no_native["finish"]["native"] = json!(false);
        if let Some(now_ms) = data["now"].as_i64()
            && let Some(date) = Date::of_now(now_ms, String::new(), String::new())
            && aac_status::read_scoreboard::compose_fed_parts(
                &no_native,
                rows,
                docs,
                row_facts,
                order,
                facts,
                (now_ms, date),
            )
            .is_some()
        {
            return "native-by-model-shape";
        }
    }
    "compose-returned-none"
}

#[cfg(test)]
thread_local! {
    static HELD_DOC_LIVE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static HELD_DOC_PEAK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
struct HeldDocLiveGuard;

#[cfg(test)]
impl HeldDocLiveGuard {
    fn enter() -> Self {
        HELD_DOC_LIVE.with(|live| {
            let cur = live.get() + 1;
            live.set(cur);
            HELD_DOC_PEAK.with(|peak| {
                if cur > peak.get() {
                    peak.set(cur);
                }
            });
        });
        Self
    }
}

#[cfg(test)]
impl Drop for HeldDocLiveGuard {
    fn drop(&mut self) {
        HELD_DOC_LIVE.with(|live| live.set(live.get().saturating_sub(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CACHE_BYTES, CACHE_ENTRIES, CachedView, Feed, HeldRuns, ScoreboardOwned, scan_share_runs,
        scan_share_runs_cached,
    };
    use crate::compact_share::check::CompactReadersCheckWriter;
    use crate::store_host::{StoreBoot, StoreHost};
    use aac_files::registry::Owners;
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const BENCH: &str = r#"{"schema":"agent-reports/run@1","id":"vm.lead--bench","writer":"vm.lead","seq":1,"writtenAt":"2026-11-04T16:30:00Z","source":"benchmark","project":"proj","stream":null,"task":{"id":"bench","type":"build","title":"Task bench","size":{"tasks":1}},"model":{"provider":"anthropic","id":"claude-opus-5-5","harness":"claude-code","effort":"high"},"startedAt":null,"endedAt":"2026-11-04T16:30:00Z","wallSeconds":100,"outcome":"done","benchmark":"pilot"}"#;

    fn write_bench(root: &Path) {
        let dir = root.join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::write(dir.join("vm.lead--bench.json"), BENCH).expect("run file");
    }

    const REVIEW: &str = r#"{"schema":"agent-reports/run@1","id":"mac.reviews--R1","writer":"mac.reviews","seq":1,"writtenAt":"2026-11-04T16:45:00Z","source":"observed","project":"proj","stream":null,"task":{"id":"review-bench","type":"review","title":"Review bench","size":{"tasks":1}},"model":{"provider":"anthropic","id":"claude-opus-5-5","harness":"claude-code","effort":"high"},"startedAt":null,"endedAt":"2026-11-04T16:45:00Z","wallSeconds":60,"outcome":"done","benchmark":null,"review":{"of":"vm.lead--bench","verdict":"pass","findings":{"high":0,"medium":0,"low":0},"overturned":false,"disputed":false,"by":null}}"#;

    /// The bench run's blind review by `mac.reviews`, which the WorkNode build filter joins from
    /// outside it.
    fn write_review(root: &Path) {
        let dir = root.join("v1/writers/mac.reviews/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("review folder");
        std::fs::write(dir.join("mac.reviews--R1.json"), REVIEW).expect("review file");
    }

    fn boot(dir: PathBuf) -> StoreBoot {
        StoreBoot {
            binding_identity: aac_store::build_identity(),
            dir,
            retention_days: 0,
            cache_bytes: None,
            activity_retention_days: None,
            snapshot_directory: None,
            share_backup_dir: None,
            share_backup_off: true,
        }
    }

    fn owner(root: PathBuf, store: Option<Arc<StoreHost>>) -> Arc<ScoreboardOwned> {
        let rows = aac_files::registry::rows().expect("registry");
        ScoreboardOwned::new(
            root.clone(),
            root.clone(),
            store,
            crate::feed::Feeds::new(),
            Arc::new(Mutex::new(CompactReadersCheckWriter::new(root))),
            Owners::defaults(rows),
            Arc::new(AtomicBool::new(false)),
        )
    }

    fn has_bench(held: &HeldRuns) -> bool {
        held.rows.iter().any(|entry| entry.id() == "vm.lead--bench")
    }

    /// Restores a folder or file's permissions when the test ends, so a failed assertion cannot
    /// leave an unreadable path behind in `TMPDIR`.
    #[cfg(unix)]
    struct RestoreOnDrop {
        path: PathBuf,
        permissions: std::fs::Permissions,
    }

    #[cfg(unix)]
    impl RestoreOnDrop {
        fn new(path: impl Into<PathBuf>, permissions: std::fs::Permissions) -> Self {
            Self {
                path: path.into(),
                permissions,
            }
        }
    }

    #[cfg(unix)]
    impl Drop for RestoreOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.path, self.permissions.clone());
        }
    }

    /// A failing assertion between the `chmod 0o000` and the restore must not leave an unreadable
    /// folder in `TMPDIR`: the guard restores it on the panic path.
    #[cfg(unix)]
    #[test]
    fn the_permission_guard_restores_a_folder_after_a_failed_assertion() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("reports");
        let day = root.path().join("2026-11-04");
        std::fs::create_dir_all(&day).expect("day");
        let original = std::fs::metadata(&day).expect("folder").permissions();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _restored = RestoreOnDrop::new(&day, original.clone());
            std::fs::set_permissions(&day, std::fs::Permissions::from_mode(0o000))
                .expect("folder made unreadable");
            assert_eq!(
                std::fs::metadata(&day)
                    .expect("folder")
                    .permissions()
                    .mode()
                    & 0o777,
                0o000
            );
            panic!("the assertion after the chmod fails");
        }));
        assert!(failed.is_err(), "the fixture panics after the chmod");
        assert!(
            std::fs::read_dir(&day).is_ok(),
            "the guard restores the folder after a failed assertion"
        );
    }

    #[test]
    fn the_share_scan_reads_the_reviewers_valid_run() {
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let scan = scan_share_runs(root.path(), 1_790_000_000_000);
        assert_eq!(scan.read.state, "ok");
        assert_eq!(scan.read.scanned_at, Some(1_790_000_000_000));
        assert!(
            scan.rows.iter().any(|entry| entry.id() == "vm.lead--bench"),
            "{} rows",
            scan.rows.len()
        );
    }

    #[tokio::test]
    async fn owner_inputs_are_projected_into_the_open_store() {
        use aac_store::scoreboard_inputs::{self, Input};
        use sha2::{Digest, Sha256};

        let now = large_now();
        let root = tempfile::tempdir().expect("share");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        write_bench(root.path());
        let ccs = tempfile::tempdir().expect("store root");
        let store = StoreHost::new(boot(ccs.path().join("store")));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass_at(false, now).await;

        let engine = store.engine_for_test().expect("store open");
        let scope = Sha256::digest(root.path().as_os_str().as_encoded_bytes()).into();
        let catalog = |scope, input| {
            let bytes = scoreboard_inputs::get(&engine, scope, input)
                .expect("input readable")
                .expect("input written");
            serde_json::from_slice::<serde_json::Value>(&bytes).expect("JSON input")
        };
        assert_eq!(catalog(&scope, Input::Seed), json!([]));
        let ingest = catalog(&scope, Input::Ingest);
        assert_eq!(ingest["state"], json!("ok"));
        assert_eq!(ingest["generation"], json!(owner.generation().0));
        assert!(ingest["generation"].as_u64().is_some_and(|value| value > 0));
        assert_eq!(catalog(&scope, Input::Catalog)["scannedAt"], json!(now));
        assert!(
            scoreboard_inputs::get(&engine, &[0; 32], Input::Catalog)
                .expect("scope check")
                .is_none()
        );

        owner.catalog_pass(now + 30_000);
        assert_eq!(
            catalog(&scope, Input::Catalog)["scannedAt"],
            json!(now + 30_000)
        );
    }

    #[tokio::test]
    async fn store_off_still_returns_the_share_run() {
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(1_790_000_000_000);
        let held = owner.held(Some(1_790_000_000_000)).await.expect("held");
        assert!(held.share.is_some(), "share fallback");
        assert!(
            has_bench(&held),
            "missing vm.lead--bench ({} rows)",
            held.rows.len()
        );
        let picked: Vec<usize> = (0..held.rows.len()).collect();
        let state = owner
            .state_of(&held, &picked, 1_790_000_000_000)
            .await
            .expect("state");
        assert_eq!(state["state"], "ok");
        assert_eq!(state["scannedAt"], json!(1_790_000_000_000u64));
        assert_eq!(state["skipped"]["runFiles"], json!(0));
        assert!(owner.share_fallback.load(Ordering::SeqCst));
        let inputs = owner.inputs().await.expect("inputs");
        assert_eq!(inputs["shareOnly"], json!(true));
        assert!(
            inputs["runs"]["runs"]
                .as_array()
                .expect("runs")
                .iter()
                .any(|row| row["doc"]["id"].as_str() == Some("vm.lead--bench")),
            "{}",
            inputs["runs"]
        );
    }

    /// Live Nov 23: run notes such as "C8-B1 constructor, cuts" made every Scoreboard filter
    /// that picked the run decline. Prose answers; an exact prototype name still declines.
    #[tokio::test]
    async fn a_run_whose_prose_holds_a_prototype_word_is_answered() {
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        let prose = BENCH.replace("\"Task bench\"", "\"FIX8: C8-B1 constructor, cuts\"");
        let exact = BENCH
            .replace("vm.lead--bench", "vm.lead--exact")
            .replace("\"Task bench\"", "\"constructor\"");
        std::fs::write(dir.join("vm.lead--bench.json"), prose).expect("run file");
        std::fs::write(dir.join("vm.lead--exact.json"), exact).expect("run file");
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(1_790_000_000_000);
        let held = owner.held(Some(1_790_000_000_000)).await.expect("held");
        let catalog = owner.catalog_snapshot();
        assert!(!catalog.is_null(), "catalog");
        let prepared = owner
            .held_docs(&held, &catalog, "test-catalog")
            .expect("held_docs");
        let mut seen = 0;
        for (index, entry) in held.rows.iter().enumerate() {
            let row = entry.try_state_row().expect("state_row");
            match entry.id() {
                "vm.lead--bench" => {
                    seen += 1;
                    assert!(
                        !aac_status::read_context::proto_named(&row),
                        "the exact-name rule does not see prose"
                    );
                    assert!(!prepared.proto[index], "prose run must be answered");
                }
                "vm.lead--exact" => {
                    seen += 1;
                    assert!(prepared.proto[index], "an exact name still declines");
                }
                _ => {}
            }
        }
        assert_eq!(seen, 2, "{} rows", held.rows.len());
    }

    #[tokio::test]
    async fn a_held_store_lock_still_returns_the_share_run() {
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let holder = StoreHost::new(boot(store_dir.clone()));
        holder.open_at_boot();
        let locked = StoreHost::new(boot(store_dir));
        locked.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(locked));
        owner.catalog_pass(1_790_000_000_000);
        let held = owner.held(Some(1_790_000_000_000)).await.expect("held");
        assert!(held.share.is_some(), "share fallback after lock_held");
        assert!(
            has_bench(&held),
            "missing vm.lead--bench ({} rows)",
            held.rows.len()
        );
        let picked: Vec<usize> = (0..held.rows.len()).collect();
        let state = owner
            .state_of(&held, &picked, 1_790_000_000_000)
            .await
            .expect("state");
        assert_eq!(state["state"], "ok");
        assert!(state["scannedAt"].as_u64().is_some());
        assert!(owner.share_fallback.load(Ordering::SeqCst));
    }

    const LARGE_NOW: &str = "2026-11-05T12:00:00Z";

    fn large_now() -> u64 {
        u64::try_from(aac_store::run_schema::iso_ms(LARGE_NOW).expect("now")).expect("now ms")
    }

    /// `count` held rows with per-run unique words and instants (the live set is 8,915 run
    /// files): enough distinct strings and dates that the presentation facts pass 4 MiB.
    fn large_rows(count: usize, now: u64) -> Vec<(u64, serde_json::Value)> {
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        (0..count)
            .map(|i| {
                let mut doc = base.clone();
                let ended = format!(
                    "2026-11-04T{:02}:{:02}:{:02}Z",
                    (i / 3600) % 24,
                    (i / 60) % 60,
                    i % 60
                );
                doc["id"] = json!(format!("vm.lead--bench{i}"));
                doc["task"]["id"] = json!(format!("bench{i}"));
                doc["task"]["title"] = json!(format!("Run {i} {}", "x".repeat(120)));
                doc["project"] = json!(format!("project-{i}-{}", "p".repeat(60)));
                doc["writtenAt"] = json!(ended);
                doc["endedAt"] = json!(ended);
                let at = super::ended_at_ms(&doc["endedAt"]);
                (
                    at,
                    json!({
                        "file": format!("writers/vm.lead/runs/2026-11-04/vm.lead--bench{i}.json"),
                        "doc": doc,
                        "firstSeenAt": now,
                        "sha256": "ab".repeat(32),
                    }),
                )
            })
            .collect()
    }

    async fn large_owner(count: usize, now: u64) -> Arc<ScoreboardOwned> {
        let root = tempfile::tempdir().expect("reports");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let held = Arc::new(HeldRuns::new(
            (0, String::new()),
            large_rows(count, now),
            Vec::new(),
            None,
        ));
        *owner.held_runs.lock().unwrap_or_else(|p| p.into_inner()) = Some(held);
        // The tempdir must outlive the owner (its catalog reads the root): leak it into the
        // test process, as the other owner tests keep theirs alive in scope.
        std::mem::forget(root);
        owner
    }

    /// The front door's facts body over the owner's inputs, byte for byte as
    /// `native_group::scoreboard_facts` builds it.
    async fn front_door_facts(owner: &ScoreboardOwned, now: u64, facts_id: &str) -> String {
        let input = owner.inputs().await.expect("inputs");
        let catalog = input["catalog"].clone();
        let task_types: Vec<serde_json::Value> = catalog["taskTypes"]
            .as_array()
            .map(|types| {
                types
                    .iter()
                    .map(|kind| json!({"id": kind["id"], "label": kind["label"]}))
                    .collect()
            })
            .unwrap_or_default();
        let share_only = input["shareOnly"].as_bool() == Some(true);
        let data = json!({
            "now": now,
            "timeZone": "UTC",
            "root": "",
            "catalog": catalog,
            "runs": input["runs"],
            "joinReviews": [],
            "seedFailures": input["seedFailures"],
            "docs": input["docs"],
            "finish": {
                "filters": {
                    "from": serde_json::Value::Null,
                    "to": serde_json::Value::Null,
                    "source": "all",
                    "taskType": serde_json::Value::Null,
                    "available": !share_only,
                    "taskTypes": task_types,
                },
                "identity": if share_only {
                    serde_json::Value::Null
                } else {
                    input["identity"].clone()
                },
                "history": {
                    "store": if share_only { "off" } else { "on" },
                    "runs": serde_json::Value::Null,
                    "importing": false
                },
            },
        });
        let offsets = crate::zone_facts::server_zone_facts("UTC", i64::try_from(now).expect("now"))
            .expect("zone");
        let facts = aac_status::produce::facts::Facts::of(&[&data], Some(&offsets.zone));
        let facts_text = facts.to_text();
        format!(
            "{{\"generation\":{},\"data\":{},\"facts\":{}}}",
            serde_json::Value::String(facts_id.to_string()),
            json!({"timeZone": "UTC"}),
            facts_text
        )
    }

    /// A feed in one zone naming generation 0 and (optionally) a facts generation.
    fn feed_text_zone(now: u64, facts_id: Option<&str>, zone: &str) -> String {
        let offsets = crate::zone_facts::server_zone_facts(zone, i64::try_from(now).expect("now"))
            .expect("zone");
        let (clock, day) = offsets
            .zone
            .words(i64::try_from(now).expect("now"))
            .expect("words");
        let mut feed = json!({
            "now": now,
            "clock": clock,
            "day": day,
            "timeZone": zone,
            "from": serde_json::Value::Null,
            "to": serde_json::Value::Null,
            "source": "all",
            "taskType": serde_json::Value::Null,
            "fromMs": serde_json::Value::Null,
            "toMs": serde_json::Value::Null,
            "generation": 0,
            "catalogHash": "",
        });
        if let Some(facts_id) = facts_id {
            feed["facts"] = json!(facts_id);
        }
        feed.to_string()
    }

    /// A feed naming no snapshot at all: the service answers for the snapshot it holds.
    fn feed_text_bare(now: u64, zone: &str) -> String {
        let offsets = crate::zone_facts::server_zone_facts(zone, i64::try_from(now).expect("now"))
            .expect("zone");
        let (clock, day) = offsets
            .zone
            .words(i64::try_from(now).expect("now"))
            .expect("words");
        json!({
            "now": now,
            "clock": clock,
            "day": day,
            "timeZone": zone,
            "from": serde_json::Value::Null,
            "to": serde_json::Value::Null,
            "source": "all",
            "taskType": serde_json::Value::Null,
            "fromMs": serde_json::Value::Null,
            "toMs": serde_json::Value::Null,
        })
        .to_string()
    }

    /// The held snapshot once the share scan kicked at `at` has landed.
    async fn held_after_scan(owner: &ScoreboardOwned, at: u64) -> Arc<HeldRuns> {
        for _ in 0..1_000 {
            let held = owner.held(Some(at)).await.expect("held");
            if owner.share_held_at.load(Ordering::SeqCst) >= at
                && !owner.share_scan_running.load(Ordering::SeqCst)
            {
                return held;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("share scan at {at} did not land");
    }

    async fn wait_composing_empty(owner: &ScoreboardOwned) {
        // A debug compose over thousands of runs takes tens of seconds; a leaked slot
        // never empties at all, so the budget only has to outlast a real compose.
        for _ in 0..12_000 {
            if owner
                .composing
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty()
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!(
            "compose slot leaked: {:?}",
            owner.composing.lock().unwrap_or_else(|p| p.into_inner())
        );
    }

    fn catalog_detail(bytes: &[u8]) -> String {
        let view: serde_json::Value = serde_json::from_slice(bytes).expect("view");
        view["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["id"].as_str() == Some("scoreboard-catalog"))
            .and_then(|source| source["detail"].as_str())
            .expect("catalog detail")
            .to_string()
    }

    fn feed_text(now: u64, facts_id: &str) -> String {
        let offsets = crate::zone_facts::server_zone_facts("UTC", i64::try_from(now).expect("now"))
            .expect("zone");
        let (clock, day) = offsets
            .zone
            .words(i64::try_from(now).expect("now"))
            .expect("words");
        json!({
            "now": now,
            "clock": clock,
            "day": day,
            "timeZone": "UTC",
            "from": serde_json::Value::Null,
            "to": serde_json::Value::Null,
            "source": "all",
            "taskType": serde_json::Value::Null,
            "fromMs": serde_json::Value::Null,
            "toMs": serde_json::Value::Null,
            "generation": 0,
            "catalogHash": "",
            "facts": facts_id,
        })
        .to_string()
    }

    /// Live Nov 23: the facts over a real-size run set pass the 4 MiB publish cap, so every
    /// Scoreboard request declined. The owner must take the facts its own inputs produce.
    #[tokio::test]
    async fn facts_over_a_large_run_set_are_published_and_answered() {
        let now = large_now();
        let owner = large_owner(9_000, now).await;
        let body = front_door_facts(&owner, now, "0::large").await;
        assert!(
            body.len() > 4 * 1024 * 1024,
            "the fixture must pass the old cap ({} bytes)",
            body.len()
        );
        let published = owner.feeds.put("scoreboard-facts", body.as_bytes());
        assert!(published.is_ok(), "feeds.put: {published:?}");
        let started = std::time::Instant::now();
        let (bytes, _) = owner
            .answer(&feed_text(now, "0::large"))
            .await
            .expect("first answer");
        let first = started.elapsed();
        assert!(!bytes.is_empty());
        let started = std::time::Instant::now();
        let (again, _) = owner
            .answer(&feed_text(now + 5_000, "0::large"))
            .await
            .expect("second answer");
        let second = started.elapsed();
        let view: serde_json::Value = serde_json::from_slice(&again).expect("view");
        assert_eq!(view["cacheAgeSeconds"].as_f64(), Some(5.0));
        assert!(
            second < std::time::Duration::from_millis(2_000) && second < first,
            "second request must be the fast cache hit (first {first:?}, second {second:?})"
        );
    }

    /// The service keeps the facts itself: an answer whose facts generation was never pushed
    /// is composed from facts the owner computes over its held snapshot, not declined.
    #[tokio::test]
    async fn an_answer_without_pushed_facts_is_composed_in_the_service() {
        let now = large_now();
        let owner = large_owner(9_000, now).await;
        let started = std::time::Instant::now();
        let answer = owner.answer(&feed_text(now, "0::owner-computed")).await;
        let first = started.elapsed();
        let (bytes, _) = answer.expect("owner-computed facts answer");
        assert!(!bytes.is_empty());
        let started = std::time::Instant::now();
        owner
            .answer(&feed_text(now + 5_000, "0::owner-computed"))
            .await
            .expect("second answer");
        let second = started.elapsed();
        assert!(
            second < std::time::Duration::from_millis(2_000) && second < first,
            "second request must be fast (first {first:?}, second {second:?})"
        );
    }

    /// A share rescan rereads only what changed: an unchanged file keeps its first-seen
    /// stamp (its parsed row is reused), a rewritten file is read again.
    #[tokio::test]
    async fn a_share_rescan_rereads_only_changed_files() {
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        for (name, title) in [("a", "Task a"), ("b", "Task b"), ("c", "Task c")] {
            let text = BENCH
                .replace("vm.lead--bench", &format!("vm.lead--{name}"))
                .replace("\"Task bench\"", &format!("\"{title}\""));
            std::fs::write(dir.join(format!("vm.lead--{name}.json")), text).expect("run file");
        }
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(1_790_000_000_000);
        let t1 = 1_790_000_000_000u64;
        let first_seen = |held: &HeldRuns, id: &str| {
            held.rows
                .iter()
                .find(|entry| entry.id() == id)
                .map(|entry| entry.first_seen_at())
        };
        let held = owner.held(Some(t1)).await.expect("first scan");
        assert_eq!(first_seen(&held, "vm.lead--a"), Some(t1));
        assert_eq!(first_seen(&held, "vm.lead--b"), Some(t1));
        // Past the 60 s share reuse window the owner rescans: unchanged files keep t1.
        let t2 = t1 + 61_000;
        let held = held_after_scan(&owner, t2).await;
        assert_eq!(
            first_seen(&held, "vm.lead--a"),
            Some(t1),
            "an unchanged file is not reread"
        );
        assert_eq!(first_seen(&held, "vm.lead--b"), Some(t1));
        // Rewriting one file (a longer title changes its print) rereads only that file.
        let changed = BENCH
            .replace("vm.lead--bench", "vm.lead--b")
            .replace("\"Task bench\"", "\"Task b, rewritten longer\"");
        std::fs::write(dir.join("vm.lead--b.json"), changed).expect("rewrite");
        let t3 = t2 + 61_000;
        let held = held_after_scan(&owner, t3).await;
        assert_eq!(first_seen(&held, "vm.lead--a"), Some(t1));
        assert_eq!(
            first_seen(&held, "vm.lead--b"),
            Some(t3),
            "the changed file is reread"
        );
        let title = held
            .rows
            .iter()
            .find(|entry| entry.id() == "vm.lead--b")
            .map(|entry| {
                entry.try_doc().expect("doc")["task"]["title"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            });
        assert_eq!(title.as_deref(), Some("Task b, rewritten longer"));
    }

    #[tokio::test]
    async fn aggregate_first_changed_read_serves_stale_without_waiting() {
        let now = large_now();
        let root = tempfile::tempdir().expect("fixture");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("fixture");
        let ccs = tempfile::tempdir().expect("fixture");
        let store = StoreHost::new(boot(ccs.path().join("store")));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(store));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;
        own.answer(&feed_text_bare(now, "UTC"))
            .await
            .expect("fixture");
        own.edit_pass(|pass| pass.problems.push(json!({"file":"fixture", "since":now})));
        let (entered, mut entered_rx) = tokio::sync::oneshot::channel();
        let (release, release_rx) = tokio::sync::oneshot::channel();
        *own.before_store_read.lock().expect("fixture") = Some((entered, release_rx));
        let (raw, _) = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            own.answer(&feed_text_bare(now + 1_000, "UTC")),
        )
        .await
        .expect("first changed read must serve stale immediately")
        .expect("fixture");
        let value: serde_json::Value = serde_json::from_slice(&raw).expect("fixture");
        assert_eq!(value["refreshing"], true);
        let _ = (&mut entered_rx).await;
        let _ = release.send(());
    }

    /// While a compose runs, the last good view answers instead of a `busy` decline.
    #[tokio::test]
    async fn a_stale_view_answers_while_its_refresh_runs() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let body = front_door_facts(&owner, now, "0::swr").await;
        owner
            .feeds
            .put("scoreboard-facts", body.as_bytes())
            .expect("publish");
        owner
            .answer(&feed_text(now, "0::swr"))
            .await
            .expect("first answer");
        // A refresh for this view is in flight (the composing set holds its key).
        let key = owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .next()
            .expect("view key")
            .clone();
        owner
            .composing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key);
        let later = now + 120_000;
        let body = front_door_facts(&owner, later, "0::swr2").await;
        owner
            .feeds
            .put("scoreboard-facts", body.as_bytes())
            .expect("publish again");
        let answer = owner.answer(&feed_text(later, "0::swr2")).await;
        let (bytes, _) = answer.expect("stale view while the refresh runs");
        let view: serde_json::Value = serde_json::from_slice(&bytes).expect("view");
        assert_eq!(view["cacheAgeSeconds"].as_f64(), Some(120.0));
    }

    /// H2: the 30 s catalog pass advances the catalog's scan stamp; the next compose must
    /// recompute facts over that catalog (not serve the old scan's presentation into a
    /// `Stale`), and a pushed facts generation wins over anything computed here.
    #[tokio::test]
    async fn a_catalog_rescan_recomputes_facts_and_pushed_generations_win() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        owner
            .answer(&feed_text(now, "0::t0"))
            .await
            .expect("first answer");
        owner.catalog_pass(now + 30_000);
        owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        owner
            .answer(&feed_text(now + 35_000, "0::t1"))
            .await
            .expect("answer after the catalog rescan");
        // A pushed generation for the current snapshot is honored, not shadowed.
        front_door_facts(&owner, now + 35_000, "0::warm").await;
        for _ in 0..300 {
            if !owner.share_scan_running.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let body = front_door_facts(&owner, now + 35_000, "0::pushed-t1").await;
        owner
            .feeds
            .put("scoreboard-facts", body.as_bytes())
            .expect("publish pushed");
        owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        owner
            .answer(&feed_text(now + 35_000, "0::pushed-t1"))
            .await
            .expect("pushed generation answer");
    }

    /// H3: after the 60 s share rescan picks up a new run, the background refresh
    /// recomputes facts for the new snapshot instead of reusing the boot snapshot's
    /// presentation under the old facts id (which declined `Stale` forever).
    #[tokio::test]
    async fn a_share_refresh_after_rescan_recomputes_facts() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        owner
            .answer(&feed_text(now, "0::t0"))
            .await
            .expect("first answer");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        let new_run = BENCH
            .replace("vm.lead--bench", "vm.lead--new-tie")
            .replace("\"Task bench\"", "\"Task newtie quixotic\"");
        std::fs::write(dir.join("vm.lead--new-tie.json"), new_run).expect("new run");
        owner
            .answer_inner(&feed_text(now + 65_000, "0::t0"), true, false, None)
            .await
            .expect("refresh after the rescan window");
        let held = held_after_scan(&owner, now + 65_000).await;
        assert!(
            held.rows
                .iter()
                .any(|entry| entry.id() == "vm.lead--new-tie"),
            "the new run landed ({} rows)",
            held.rows.len()
        );
        owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        let (bytes, _) = owner
            .answer(&feed_text(now + 66_000, "0::t0"))
            .await
            .expect("answer over the rescanned snapshot");
        assert!(
            String::from_utf8_lossy(&bytes).contains("quixotic"),
            "the new run is in the view"
        );
    }

    /// H4: a refresh that returns before composing (a fresh view, a moved generation)
    /// still releases the compose slot `spawn_refresh` took for it.
    #[tokio::test]
    async fn a_refresh_early_return_releases_its_compose_slot() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        owner
            .answer(&feed_text(now, "0::slot"))
            .await
            .expect("first answer");
        let key = owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .next()
            .expect("view key")
            .clone();
        // Fresh-view early return (1 s later, inside the 60 s cache).
        owner.spawn_refresh(&feed_text(now + 1_000, "0::slot"), &key);
        wait_composing_empty(&owner).await;
        // Generation-mismatch early return.
        let stale_feed =
            feed_text(now + 120_000, "0::slot").replace("\"generation\":0", "\"generation\":999");
        owner.spawn_refresh(&stale_feed, &key);
        wait_composing_empty(&owner).await;
    }

    /// M1: a view served stale says so: refreshing, advanced source ages, stale state.
    #[tokio::test]
    async fn a_stale_view_says_it_is_stale_and_refreshing() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        owner
            .answer(&feed_text(now, "0::stale-view"))
            .await
            .expect("first answer");
        let (bytes, _) = owner
            .answer(&feed_text(now + 300_000, "0::stale-view"))
            .await
            .expect("stale answer");
        let view: serde_json::Value = serde_json::from_slice(&bytes).expect("view");
        assert_eq!(view["cacheAgeSeconds"].as_f64(), Some(300.0));
        assert_eq!(view["refreshing"], json!(true), "view: {view}");
        let runs = view["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["id"].as_str() == Some("scoreboard-runs"))
            .expect("runs source")
            .clone();
        assert!(
            runs["ageSeconds"].as_f64().unwrap_or(0.0) >= 299.0,
            "runs source age: {runs}"
        );
        assert_eq!(runs["state"], json!("stale"), "runs source: {runs}");
    }

    /// M2: after a zone change, the same facts id must not serve the old zone's words.
    #[tokio::test]
    async fn a_zone_change_formats_in_the_new_zone() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let (bytes, _) = owner
            .answer(&feed_text_zone(
                now + 5_000,
                Some("0::same"),
                "America/New_York",
            ))
            .await
            .expect("New York answer");
        assert!(
            catalog_detail(&bytes).contains("7:00 AM"),
            "NY detail: {}",
            catalog_detail(&bytes)
        );
        owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        let (bytes, _) = owner
            .answer(&feed_text_zone(
                now + 5_000,
                Some("0::same"),
                "America/Los_Angeles",
            ))
            .await
            .expect("Los Angeles answer");
        assert!(
            catalog_detail(&bytes).contains("4:00 AM"),
            "LA detail: {}",
            catalog_detail(&bytes)
        );
    }

    /// H5: dropping a `share_held` call mid-scan (the route's budget timeout) must not
    /// wipe the per-file cache: the scan runs detached and still lands its snapshot.
    #[tokio::test]
    async fn dropping_a_share_held_call_keeps_the_cache_and_scan() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(now);
        let disk = owner.share_database().expect("share cache");
        let key = "files/writers/vm.lead/runs/2026-11-04/vm.lead--bench.json";
        let earlier = serde_json::to_vec(&super::CachedRun {
            print: "stale-print".to_string(),
            outcome: super::CachedOutcome::Problem {
                reason: "earlier".to_string(),
            },
        })
        .expect("cached row");
        disk.put(key, &earlier).expect("cache row");
        let mut fut = Box::pin(owner.share_held(Some(now)));
        let waker = futures_util::task::noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        let _ = std::future::Future::poll(fut.as_mut(), &mut cx);
        drop(fut);
        assert!(
            disk.get(key).expect("cache read").is_some(),
            "timeout wiped the cache"
        );
        let held = held_after_scan(&owner, now).await;
        assert!(has_bench(&held), "the detached scan landed");
    }

    /// H5: two cold-boot share reads at once share one scan and one snapshot.
    #[tokio::test]
    async fn concurrent_cold_share_reads_share_one_scan() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        for i in 0..24 {
            let text = BENCH.replace("vm.lead--bench", &format!("vm.lead--bench{i}"));
            std::fs::write(dir.join(format!("vm.lead--bench{i}.json")), text).expect("run file");
        }
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(now);
        let (first, second) =
            tokio::join!(owner.share_held(Some(now)), owner.share_held(Some(now)));
        let first = first.expect("first cold read");
        let second = second.expect("second cold read");
        assert!(
            Arc::ptr_eq(&first, &second),
            "cold callers must land on one snapshot"
        );
        assert_eq!(first.rows.len(), 24);
    }

    #[tokio::test]
    async fn share_scan_reloads_rows_after_the_last_reader_drops_them() {
        let now = large_now();
        let root = tempfile::tempdir().expect("share");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(now);

        let first = owner.held(Some(now)).await.expect("first share read");
        let seq = first.seq;
        let before = first.rows[0].try_state_row().expect("projected run");
        let weak = Arc::downgrade(&first);
        drop(first);
        assert!(
            weak.upgrade().is_none(),
            "idle Scoreboard retains the run inputs"
        );

        let again = owner.held(Some(now)).await.expect("reload the same scan");
        assert_eq!(again.seq, seq);
        assert_eq!(
            again.rows[0].try_state_row().expect("projected run"),
            before
        );
    }

    /// M3: a half-written run file is refused for this scan but not cached as refused,
    /// and removing `v1/writers` empties the per-file cache with it.
    #[test]
    fn half_written_runs_are_not_cached_and_removed_writers_leave_the_cache() {
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::write(
            dir.join("vm.lead--half.json"),
            "{\"schema\":\"agent-reports/run@1\",",
        )
        .expect("half file");
        let cache = super::open_scratch(root.path()).expect("cache");
        let scan = |now| {
            cache
                .rewrite(|write| scan_share_runs_cached(root.path(), now, write))
                .expect("scan")
        };
        let first = scan(1_790_000_000_000);
        assert!(
            first.problems.iter().any(|problem| problem["file"]
                .as_str()
                .unwrap_or_default()
                .contains("half")),
            "the half file is refused: {:?}",
            first.problems
        );
        let good = "files/writers/vm.lead/runs/2026-11-04/vm.lead--bench.json";
        let half = "files/writers/vm.lead/runs/2026-11-04/vm.lead--half.json";
        assert!(
            cache.get(half).expect("cache").is_none(),
            "half-written file cached"
        );
        assert!(
            cache.get(good).expect("cache").is_some(),
            "the good file is cached"
        );
        std::fs::remove_dir_all(root.path().join("v1/writers")).expect("remove writers");
        assert_eq!(scan(1_790_000_060_000).read.state, "missing");
        assert!(
            cache.get(good).expect("cache").is_none(),
            "removed writers leave the cache"
        );
    }

    /// H1 at real size: 9,000 run files whose inputs body passes the front door's 16 MiB
    /// reply cap. The answer names no snapshot (the service resolves its own), so the
    /// page answers without the inputs body ever crossing to the front door.
    /// One real-size run file's text (the size and memory fixtures share it).
    fn real_size_run(base: &serde_json::Value, i: usize) -> String {
        let mut doc = base.clone();
        let ended = format!(
            "2026-11-04T{:02}:{:02}:{:02}Z",
            (i / 3600) % 24,
            (i / 60) % 60,
            i % 60
        );
        doc["id"] = json!(format!("vm.lead--bench{i}"));
        doc["task"]["id"] = json!(format!("bench{i}-{}", "t".repeat(140)));
        doc["task"]["title"] = json!(format!("Run {i} {}", "x".repeat(280)));
        doc["benchmark"] = json!(format!("pilot-{}", "b".repeat(104)));
        doc["writtenAt"] = json!(ended);
        doc["endedAt"] = json!(ended);
        doc.to_string()
    }

    /// 9,000 real run files (inputs past the 16 MiB reply cap); returns their folder.
    fn write_real_size_share(root: &Path) -> PathBuf {
        let dir = root.join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        for i in 0..9_000 {
            std::fs::write(
                dir.join(format!("vm.lead--bench{i}.json")),
                real_size_run(&base, i),
            )
            .expect("run file");
        }
        dir
    }

    #[tokio::test]
    async fn a_real_size_share_answers_without_the_inputs_body() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_real_size_share(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let inputs = owner.inputs().await.expect("inputs");
        let inputs_len = serde_json::to_vec(&inputs).expect("inputs bytes").len();
        assert!(
            inputs_len > 16 * 1024 * 1024,
            "the fixture's inputs must pass the 16 MiB reply cap ({inputs_len} bytes)"
        );
        let started = std::time::Instant::now();
        let (bytes, _) = owner
            .answer(&feed_text_bare(now, "UTC"))
            .await
            .expect("the page answers at real size");
        let first = started.elapsed();
        assert!(!bytes.is_empty());
        let started = std::time::Instant::now();
        owner
            .answer(&feed_text_bare(now + 5_000, "UTC"))
            .await
            .expect("second answer");
        let second = started.elapsed();
        assert!(
            second < std::time::Duration::from_millis(2_000) && second < first,
            "second request must be fast (first {first:?}, second {second:?})"
        );
    }

    /// One compatibility request shares the Store projection's typed facts by `Arc`.
    /// A new request can resolve the same rows without leaving a resident Store copy.
    #[tokio::test]
    async fn a_store_snapshot_is_shared_not_reparsed() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass(false).await;
        let held = owner.held(Some(now)).await.expect("store held");
        assert!(
            held.share.is_none(),
            "store snapshot, not the share fallback"
        );
        assert!(has_bench(&held), "the ingested run is held");
        let history = held
            .store_history
            .as_ref()
            .expect("held from the store snapshot");
        let (_, again) = store.runs_history().await.expect("snapshot again");
        assert!(
            !Arc::ptr_eq(history, &again),
            "the store must release idle Scoreboard history"
        );
        assert_eq!(history.generation(), again.generation());
        let engine = store.engine_for_test().expect("engine");
        assert_eq!(aac_store::runs::correction_resolution_count(&engine), 0);
        owner
            .answer(&feed_text_bare(now, "UTC"))
            .await
            .expect("answer over the store snapshot");
        // Verify RunEntry::Store shares the exact Arc<RunFact> pointer (no string/doc copies)
        // and loads full documents on demand from redb.
        let bench_entry = held
            .rows
            .iter()
            .find(|e| e.id() == "vm.lead--bench")
            .expect("bench entry");
        let bench_fact = bench_entry.store_fact().expect("store-backed RunFact");
        let hist_fact = history
            .facts()
            .iter()
            .find(|f| &*f.id == "vm.lead--bench")
            .expect("history fact");
        assert!(
            Arc::ptr_eq(bench_fact, hist_fact),
            "RunEntry must share the store snapshot Arc<RunFact> directly"
        );
        let loaded = bench_entry.try_doc().expect("loaded doc");
        assert_eq!(loaded["id"], json!("vm.lead--bench"));
        assert_eq!(loaded["task"]["title"], json!("Task bench"));
    }

    #[tokio::test]
    async fn store_history_is_released_after_the_last_scoreboard_reader_drops_it() {
        let now = large_now();
        let root = tempfile::tempdir().expect("share");
        write_bench(root.path());
        let ccs = tempfile::tempdir().expect("store");
        let store = StoreHost::new(boot(ccs.path().join("store")));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(store));
        owner.catalog_pass(now);
        owner.ingest_pass_at(true, now).await;

        let first = owner.held(Some(now)).await.expect("first read");
        let seq = first.seq;
        let weak = Arc::downgrade(&first);
        drop(first);
        assert!(
            weak.upgrade().is_none(),
            "idle store snapshot retains decoded inputs"
        );

        let again = owner.held(Some(now)).await.expect("read same generation");
        assert_eq!(again.seq, seq);
        assert!(has_bench(&again));
    }

    /// M1 (round 3): a cold share waiter whose scan never lands (failed or panicked
    /// detached task) ends in an honest decline inside the bound instead of waiting
    /// forever. The paused clock makes the bound fire without real waiting.
    #[tokio::test(start_paused = true)]
    async fn a_cold_share_wait_ends_instead_of_wedging() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(now);
        // A scan that claims to be running but will never finish or notify.
        owner.share_scan_running.store(true, Ordering::SeqCst);
        let waited = tokio::time::timeout(
            std::time::Duration::from_secs(600),
            owner.share_held(Some(now)),
        )
        .await;
        match waited {
            Ok(Err(reason)) => {
                assert_eq!(reason, aac_views::decline::Decline::Deadline);
            }
            Ok(Ok(_)) => panic!("a cold waiter with no scan must not answer"),
            Err(_) => panic!("a cold waiter wedged past every bound"),
        }
    }

    /// M2 (round 3): after the 60 s rescan lands a new run, the next request (no manual
    /// view clearing) serves the new snapshot's view — never the pre-rescan view as fresh.
    #[tokio::test]
    async fn a_rescan_landing_replaces_the_view_without_a_clear() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        owner
            .answer(&feed_text(now, "0::m2"))
            .await
            .expect("first answer");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        let new_run = BENCH
            .replace("vm.lead--bench", "vm.lead--new-tie")
            .replace("\"Task bench\"", "\"Task newtie quixotic\"");
        std::fs::write(dir.join("vm.lead--new-tie.json"), new_run).expect("new run");
        // Hold the rescan "in flight" by hand so the refresh provably starts before it
        // lands, without needing thousands of files to slow the real scan down. The
        // finisher performs the actual scan after a delay, then ends it the way the
        // detached task does (snapshot held, flag cleared, waiters woken).
        owner.share_scan_running.store(true, Ordering::SeqCst);
        let finisher = Arc::clone(&owner);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            finisher.run_share_scan(now + 65_000).await;
            finisher.share_scan_running.store(false, Ordering::SeqCst);
            finisher.share_scan_done.notify_waiters();
        });
        // The stale-while-revalidate request: old view now, refresh behind it.
        owner
            .answer(&feed_text(now + 65_000, "0::m2"))
            .await
            .expect("stale answer");
        held_after_scan(&owner, now + 65_000).await;
        wait_composing_empty(&owner).await;
        let (bytes, _) = owner
            .answer(&feed_text(now + 70_000, "0::m2"))
            .await
            .expect("answer after the rescan landed");
        assert!(
            String::from_utf8_lossy(&bytes).contains("quixotic"),
            "the rescanned run must be in the served view"
        );
    }

    /// L2 (round 3): a source whose age is null (no scan yet) keeps its null when a
    /// stale serve advances source ages — no fabricated age.
    #[test]
    fn a_stale_serve_keeps_a_null_source_age_null() {
        let view = json!({
            "cacheAgeSeconds": 0,
            "refreshing": false,
            "sources": [
                {"id": "scoreboard-runs", "ageSeconds": serde_json::Value::Null, "staleAfterSeconds": 180, "state": "missing"},
                {"id": "scoreboard-catalog", "ageSeconds": 10, "staleAfterSeconds": 180, "state": "ok"}
            ]
        });
        let bytes = serde_json::to_vec(&view).expect("view bytes");
        let age_offset = super::find_age_zero_offset(&bytes);
        let (cached, _) =
            super::CachedView::from_raw(1_000_000, 1, 1, bytes, age_offset, "W/\"x\"".to_string());
        let (bytes, _) = super::cached_bytes(&cached, 1_300_000, true);
        let served: serde_json::Value = serde_json::from_slice(&bytes).expect("view");
        assert!(
            served["sources"][0]["ageSeconds"].is_null(),
            "served: {served}"
        );
        assert_eq!(served["sources"][0]["state"], json!("missing"));
        assert_eq!(served["sources"][1]["ageSeconds"].as_f64(), Some(310.0));
        assert_eq!(served["sources"][1]["state"], json!("stale"));
    }

    /// L4 (round 3): an explicit null snapshot name is a shape error, not "unnamed".
    #[tokio::test]
    async fn an_explicit_null_generation_is_a_shape_decline() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let owner = owner(root.path().to_path_buf(), None);
        owner.catalog_pass(now);
        let feed = feed_text(now, "0::null").replace("\"generation\":0", "\"generation\":null");
        let answer = owner.answer(&feed).await;
        assert_eq!(
            answer.err(),
            Some(aac_views::decline::Decline::Shape),
            "explicit null generation must decline Shape"
        );
    }

    /// Memory-plan item 5: remembered safe paths are a bounded FIFO, not a map that
    /// grows with every distinct path ever ingested.
    #[test]
    fn safe_paths_are_capped_fifo() {
        let files: Vec<serde_json::Value> = (0..5_000)
            .map(|i| {
                json!({
                    "path": format!("writers/w/runs/2026-11-04/run{i}.json"),
                    "text": "{}",
                    "size": 2,
                    "mtimeMs": 1,
                })
            })
            .collect();
        let scan = json!({
            "files": files,
            "refused": [],
            "threads": {},
            "catalog": {"models": serde_json::Value::Null, "aliases": serde_json::Value::Null},
            "problems": [],
            "more": false,
        });
        let mut safe_paths = super::SafePaths::new();
        let _ = super::ingest_request(&scan, 1, &mut safe_paths);
        assert!(
            safe_paths.len() <= 4_096,
            "safe_paths must be capped, got {}",
            safe_paths.len()
        );
        assert!(
            safe_paths.values().any(|p| p.ends_with("/run4999.json")),
            "the newest path is kept"
        );
        assert!(
            !safe_paths.values().any(|p| p.ends_with("/run0.json")),
            "the oldest path is evicted"
        );
    }

    /// VmRSS/VmHWM in MiB from /proc/self/status (0 off Linux).
    fn rss_mib() -> (f64, f64) {
        let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |name: &str| {
            text.lines()
                .find(|line| line.starts_with(name))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|kib| kib.parse::<f64>().ok())
                .map(|kib| kib / 1024.0)
                .unwrap_or(0.0)
        };
        (field("VmRSS:"), field("VmHWM:"))
    }

    /// Twenty warm answers over the 9,000-file fixture may not grow RSS beyond this (measured: 0.4
    /// MiB in a debug run).
    const WARM_GROWTH_CEILING_MIB: f64 = 16.0;
    /// The fixture's steady state, cold answer and warm hits included (measured: 445.6 MiB in a debug
    /// run, less in release). A doubled steady state trips this.
    const STEADY_RSS_CEILING_MIB: f64 = 768.0;

    /// M3 measurement with one regression gate: RSS over cold answer, 20 warm hits, 5 rescans and
    /// one inputs() call on the 9,000-file fixture. Run in release, one test:
    /// `cargo test --release -p aac-http --lib memory_over_time -- --ignored --nocapture`.
    ///
    /// The readings used to reach `eprintln!` only, so a warmer pass that kept every answer, or a
    /// steady state twice its size, printed a bigger number and passed. The two ceilings below are
    /// taken from what the test already measures: a debug run reads about 445 MiB after the cold
    /// answer, 0.4 MiB more after twenty warm hits, and 454 MiB after the five rescans.
    #[tokio::test]
    #[ignore = "memory measurement: run explicitly in release"]
    async fn memory_over_time_9000_files() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let (rss, hwm) = rss_mib();
        eprintln!("rss start {rss:.1} MiB (hwm {hwm:.1})");
        let dir = write_real_size_share(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let (rss, hwm) = rss_mib();
        eprintln!("rss files-written {rss:.1} MiB (hwm {hwm:.1})");
        let started = std::time::Instant::now();
        owner
            .answer(&feed_text_bare(now, "UTC"))
            .await
            .expect("cold answer");
        let (rss, hwm) = rss_mib();
        let cold = rss;
        eprintln!(
            "rss cold {:?} {rss:.1} MiB (hwm {hwm:.1})",
            started.elapsed()
        );
        let started = std::time::Instant::now();
        for step in 1..=20u64 {
            owner
                .answer(&feed_text_bare(now + step * 1_000, "UTC"))
                .await
                .expect("warm answer");
        }
        let (rss, hwm) = rss_mib();
        let warm = rss;
        eprintln!(
            "rss warm-20 {:?} {rss:.1} MiB (hwm {hwm:.1})",
            started.elapsed()
        );
        // Twenty warm answers are cache reads: they must not accumulate. A doubling of the steady
        // state itself does not show up as growth (it is already in `cold`), so the absolute ceiling
        // is the other half of the same regression.
        assert!(
            warm - cold < WARM_GROWTH_CEILING_MIB,
            "twenty warm answers grew RSS by {:.1} MiB ({cold:.1} -> {warm:.1}), ceiling \
             {WARM_GROWTH_CEILING_MIB} MiB",
            warm - cold
        );
        assert!(
            warm < STEADY_RSS_CEILING_MIB,
            "steady RSS {warm:.1} MiB over the 9,000-file fixture, ceiling \
             {STEADY_RSS_CEILING_MIB} MiB"
        );
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        let mut clock = now;
        for round in 1..=5usize {
            for k in 0..50usize {
                let i = (round * 100 + k) % 9_000;
                let mut text = real_size_run(&base, i);
                text.push(' ');
                std::fs::write(dir.join(format!("vm.lead--bench{i}.json")), text).expect("modify");
            }
            for k in 0..10usize {
                let i = 9_000 + round * 10 + k;
                std::fs::write(
                    dir.join(format!("vm.lead--bench{i}.json")),
                    real_size_run(&base, i),
                )
                .expect("add");
            }
            for k in 0..10usize {
                let i = round * 10 + k;
                let _ = std::fs::remove_file(dir.join(format!("vm.lead--bench{i}.json")));
            }
            clock += 65_000;
            owner.catalog_pass(clock);
            owner
                .answer(&feed_text_bare(clock, "UTC"))
                .await
                .expect("rescan answer");
            held_after_scan(&owner, clock).await;
            wait_composing_empty(&owner).await;
            owner
                .answer(&feed_text_bare(clock + 5_000, "UTC"))
                .await
                .expect("post-rescan answer");
            wait_composing_empty(&owner).await;
            let (rss, hwm) = rss_mib();
            eprintln!("rss rescan-{round} {rss:.1} MiB (hwm {hwm:.1})");
        }
        let inputs = owner.inputs().await.expect("inputs");
        let inputs_len = serde_json::to_vec(&inputs).expect("inputs bytes").len();
        drop(inputs);
        let (rss, hwm) = rss_mib();
        eprintln!("rss after-inputs ({inputs_len} bytes, dropped) {rss:.1} MiB (hwm {hwm:.1})");
        let held = owner.held(Some(clock)).await.expect("held");
        assert_eq!(held.rows.len(), 9_000);
    }

    /// Live Nov 24: `judged_rows` breaks ties on `(basis, rank, n)` by comparing synthesized
    /// row keys (`model|harness|effort`, and `...|process.id|process.version` when `byProcess`
    /// is true). Those keys must be ranked in the owner-computed presentation facts, or every
    /// real multi-model read declines `stale`.
    #[tokio::test]
    async fn tied_multi_model_and_by_process_rows_answer_without_stale_decline() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        let runs = [
            (
                "build-a",
                "build",
                "anthropic",
                "claude-opus-5-5",
                "high",
                None,
            ),
            (
                "build-b",
                "build",
                "anthropic",
                "claude-sonnet-5-5",
                "high",
                None,
            ),
            (
                "scout-a",
                "scout",
                "anthropic",
                "claude-opus-5-5",
                "high",
                Some(("proc-a", "1.0")),
            ),
            (
                "scout-b",
                "scout",
                "anthropic",
                "claude-opus-5-5",
                "high",
                Some(("proc-b", "2.0")),
            ),
        ];
        for (suffix, task_type, provider, model, effort, process) in runs {
            let mut doc = base.clone();
            doc["id"] = json!(format!("vm.lead--{suffix}"));
            doc["task"]["id"] = json!(suffix);
            doc["task"]["type"] = json!(task_type);
            doc["model"]["provider"] = json!(provider);
            doc["model"]["id"] = json!(model);
            doc["model"]["effort"] = json!(effort);
            if let Some((pid, pver)) = process {
                doc["process"] = json!({"id": pid, "version": pver});
            }
            std::fs::write(dir.join(format!("vm.lead--{suffix}.json")), doc.to_string())
                .expect("run file");
        }
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let (bytes, _) = owner
            .answer(&feed_text_bare(now, "America/New_York"))
            .await
            .expect("multi-model and byProcess ties must answer 200");
        let view: serde_json::Value = serde_json::from_slice(&bytes).expect("view json");
        assert_eq!(view["version"], json!(1));
        let rows_count: usize = view["uses"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|u| u["taskTypes"].as_array().into_iter().flatten())
            .filter_map(|t| t["rows"].as_array().map(Vec::len))
            .sum();
        assert!(
            rows_count >= 4,
            "expected scored rows across build and scout, got {rows_count}"
        );
    }

    /// Live Nov 24: `runs_source_of` counts runs whose outcome is neither done nor a known
    /// failure word after collapsing whitespace and lowercasing, then sorts those words via
    /// `ctx.compare`. Owner-computed facts must rank the normalized unknown-outcome strings.
    #[tokio::test]
    async fn capitalized_unknown_outcomes_answer_without_stale_decline() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        for (suffix, outcome) in [
            ("unk-a", "Status routes in Rust, 30/30 both"),
            ("unk-b", "Analytics  in\tRust, 15/15 both"),
        ] {
            let mut doc = base.clone();
            doc["id"] = json!(format!("vm.lead--{suffix}"));
            doc["task"]["id"] = json!(suffix);
            doc["outcome"] = json!(outcome);
            std::fs::write(dir.join(format!("vm.lead--{suffix}.json")), doc.to_string())
                .expect("run file");
        }
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let (bytes, _) = owner
            .answer(&feed_text_bare(now, "America/New_York"))
            .await
            .expect("capitalized unknown outcomes must answer 200");
        let view: serde_json::Value = serde_json::from_slice(&bytes).expect("view json");
        let detail = view["sources"]
            .as_array()
            .and_then(|sources| {
                sources
                    .iter()
                    .find(|s| s["id"].as_str() == Some("scoreboard-runs"))
            })
            .and_then(|s| s["detail"].as_str())
            .unwrap_or("");
        assert!(
            detail.contains("analytics in rust, 15/15 both")
                && detail.contains("status routes in rust, 30/30 both"),
            "detail: {detail}"
        );
    }

    /// Sol review, Medium 1: a run's surface is not part of its model id. Two uncatalogued models —
    /// one written `mistral/fixture-a` by a `mistral-vibe` ACP surface — must still compose a view,
    /// and the catalog's missing-model warning must name both ids as the runs wrote them. The
    /// provider used to qualify an unresolved id (`mistral-vibe/mistral/fixture-a`), a word the
    /// owner never ranks, so the warning's sort marked a fact missing and the share answer declined.
    #[tokio::test]
    async fn two_uncatalogued_models_compose_and_read_their_own_ids() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        for (suffix, provider, id, harness, ended) in [
            (
                "unc-a",
                "mistral-vibe",
                "mistral/fixture-a",
                "acp",
                "16:30:00",
            ),
            ("unc-b", "acme", "acme/fixture-b", "codex", "16:31:00"),
        ] {
            let mut doc = base.clone();
            doc["id"] = json!(format!("vm.lead--{suffix}"));
            doc["task"]["id"] = json!(suffix);
            doc["source"] = json!("observed");
            doc["benchmark"] = serde_json::Value::Null;
            doc["model"] =
                json!({"provider": provider, "id": id, "harness": harness, "effort": "high"});
            doc["endedAt"] = json!(format!("2026-11-04T{ended}Z"));
            doc["writtenAt"] = doc["endedAt"].clone();
            std::fs::write(dir.join(format!("vm.lead--{suffix}.json")), doc.to_string())
                .expect("run file");
        }
        // No store: the share fallback answers, so the owner's own facts meet the reader.
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let (bytes, _) = owner
            .answer(&feed_text_bare(now, "America/New_York"))
            .await
            .expect("two uncatalogued models must not decline the share answer");
        let view: serde_json::Value = serde_json::from_slice(&bytes).expect("view json");
        let detail = view["sources"]
            .as_array()
            .and_then(|sources| {
                sources
                    .iter()
                    .find(|s| s["id"].as_str() == Some("scoreboard-catalog"))
            })
            .and_then(|s| s["detail"].as_str())
            .unwrap_or("");
        assert!(
            detail.contains("not in the catalog")
                && detail.contains("mistral/fixture-a")
                && detail.contains("acme/fixture-b"),
            "both uncatalogued ids read as the runs wrote them: {detail}"
        );
        assert!(
            !detail.contains("mistral-vibe/mistral/fixture-a"),
            "the surface never enters a model id: {detail}"
        );
    }

    /// A new runs-state problem arriving without a generation change introduces a new `since`
    /// timestamp that `runs_source_of` formats with `ctx.clock`; `FactsKey` must invalidate so
    /// cached facts do not miss that timestamp and decline `stale`.
    #[tokio::test]
    async fn new_runs_problem_since_invalidates_cached_facts() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass(false).await;
        owner
            .answer(&feed_text_bare(now, "America/New_York"))
            .await
            .expect("first answer");
        // An ingest pass problem appears with a new `since` timestamp without changing generation.
        owner.edit_pass(|pass| {
            pass.problems.push(json!({
                "file": "writers/vm.lead/runs/2026-11-04/broken.json",
                "reason": "invalid json",
                "since": now + 15_000,
            }));
        });
        owner
            .views
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        owner
            .answer(&feed_text_bare(now + 20_000, "America/New_York"))
            .await
            .expect("answer after new runs problem must recompute facts and succeed");
    }

    /// The newest-order memo's key for the facts an answer composes with (the second value
    /// [`ScoreboardOwned::presentation`] hands the compose; it opens with the generation and
    /// the held snapshot's own sequence).
    async fn facts_for(
        owner: &ScoreboardOwned,
        held: &Arc<HeldRuns>,
        now: u64,
        zone: &str,
    ) -> String {
        let offsets = crate::zone_facts::server_zone_facts(zone, i64::try_from(now).expect("now"))
            .expect("zone");
        let (clock, day) = offsets
            .zone
            .words(i64::try_from(now).expect("now"))
            .expect("words");
        let feed = Feed {
            now: i64::try_from(now).expect("now"),
            clock,
            day,
            time_zone: zone.to_string(),
            from: None,
            to: None,
            source: "all".to_string(),
            task_type: None,
            from_ms: None,
            to_ms: None,
            generation: None,
            catalog_hash: None,
            facts: None,
        };
        let catalog = owner.catalog_snapshot();
        let picked: Vec<usize> = (0..held.rows.len()).collect();
        let runs = owner
            .state_rows(held, &picked, now, false, false)
            .await
            .expect("runs state");
        let (_presentation, order) = owner
            .presentation(&feed, held, &catalog, &runs)
            .await
            .expect("presentation");
        order
    }

    /// r3 L1: the facts an answer composes are keyed by the sequence of the snapshot it
    /// actually holds. A rescan that lands after `held` returned must not stamp those facts
    /// with the newer snapshot's sequence (which loses the cache entry and mixes two
    /// snapshots' stamps on one answer).
    #[tokio::test]
    async fn facts_are_keyed_by_the_sequence_of_the_snapshot_they_compose() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let held = held_after_scan(&owner, now).await;
        let before = facts_for(&owner, &held, now, "UTC").await;
        // A later share scan lands a newer snapshot while this caller still holds the old one.
        let _newer = held_after_scan(&owner, now + 65_000).await;
        let after = facts_for(&owner, &held, now + 65_000, "UTC").await;
        assert_eq!(
            before, after,
            "facts for a held snapshot must not move when a newer snapshot lands"
        );
    }

    /// r3 L2: a store-held snapshot carries the store's own catalog hash, not the hash the
    /// owner's last pass named. A catalog-only store transition moves that hash without
    /// moving the generation, and the facts and view caches key on it.
    #[tokio::test]
    async fn a_store_snapshot_is_held_under_its_own_catalog_hash() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass(false).await;
        let store_hash = store
            .runs_history()
            .await
            .expect("history")
            .1
            .catalog_hash()
            .expect("the store names its catalog");
        // A catalog-only transition the owner's pass has not caught up with yet.
        owner.edit_pass(|pass| pass.catalog_hash = "00ff".repeat(8));
        let held = owner.held(Some(now)).await.expect("held");
        assert_eq!(
            held.key.1, store_hash,
            "the held snapshot must carry the store's catalog hash"
        );
    }

    /// r3 L3a: a 30 s catalog tick patches its one date fact into the base facts text. Each
    /// tick must patch from the text as computed, never from the previous tick's patched copy
    /// (which piles a superseded stamp into the kept text on every tick), so the kept text
    /// stays the computed one and holds no tick's stamp.
    #[tokio::test]
    async fn a_catalog_tick_patches_the_scan_stamp_from_the_base_facts_text() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let held = held_after_scan(&owner, now).await;
        facts_for(&owner, &held, now, "UTC").await;
        for tick in 1..=2u64 {
            owner.catalog_pass(now + tick * 30_000);
            facts_for(&owner, &held, now + tick * 30_000, "UTC").await;
        }
        let text = String::from_utf8(
            owner
                .scratch()
                .expect("scratch")
                .get("facts-base")
                .expect("read")
                .expect("computed facts"),
        )
        .expect("facts text");
        assert!(
            text.contains(&format!("\"{now}\":")),
            "the kept text is the one the facts were computed from"
        );
        assert!(
            !text.contains(&format!("\"{}\":", now + 30_000))
                && !text.contains(&format!("\"{}\":", now + 60_000)),
            "a tick's stamp must be patched into the kept base, never into a kept copy: {text}"
        );
    }

    /// r3 L3b: the newest-order memo keys on the facts generation without its catalog scan
    /// stamp, which the ranks read nowhere. A scan-stamp-only tick must not re-derive the
    /// order over every row.
    #[tokio::test]
    async fn a_catalog_tick_keeps_the_newest_order_memo() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let owner = owner(root.path().to_path_buf(), None);
        owner.seed().await;
        owner.catalog_pass(now);
        let held = held_after_scan(&owner, now).await;
        let before = facts_for(&owner, &held, now, "UTC").await;
        owner.catalog_pass(now + 30_000);
        let after = facts_for(&owner, &held, now + 30_000, "UTC").await;
        assert_eq!(
            before, after,
            "a scan-stamp-only tick must keep the newest-order memo"
        );
    }

    /// Live Nov 24: filtered reads carry `joinReviews` inside `data`, which `compose_fed_parts`
    /// checks with `proto_named`. A review run whose unused prose (`task.title`) contains a
    /// prototype word (such as `"constructor"`) must not cause filtered reads to decline `stale`.
    #[tokio::test]
    async fn filtered_read_with_review_prose_prototype_word_answers() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog folder");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let base: serde_json::Value = serde_json::from_str(BENCH).expect("bench doc");
        // One observed build run and one review run targeting it whose prose title holds
        // "constructor" (as in live ea-rev-toolbatch1-solhigh.json).
        let mut target = base.clone();
        target["id"] = json!("vm.lead--build-1");
        target["source"] = json!("observed");
        target["benchmark"] = serde_json::Value::Null;
        target["task"]["id"] = json!("build-1");
        target["task"]["type"] = json!("build");
        target["endedAt"] = json!("2026-11-04T16:30:00Z");
        std::fs::write(dir.join("vm.lead--build-1.json"), target.to_string()).expect("target");
        let mut review = base;
        review["id"] = json!("vm.lead--rev-1");
        review["source"] = json!("observed");
        review["benchmark"] = serde_json::Value::Null;
        review["task"]["id"] = json!("rev-1");
        review["task"]["type"] = json!("review");
        review["task"]["title"] = json!("C4-B1 Invariant constructor check");
        review["endedAt"] = json!("2026-11-04T16:35:00Z");
        review["review"] = json!({
            "of": "vm.lead--build-1",
            "verdict": "pass",
            "findings": {"high": 0, "medium": 0, "low": 0},
            "overturned": false,
            "disputed": false,
        });
        std::fs::write(dir.join("vm.lead--rev-1.json"), review.to_string()).expect("review");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass(false).await;
        let now_i64 = i64::try_from(now).expect("now");
        let offsets =
            crate::zone_facts::server_zone_facts("America/New_York", now_i64).expect("zone");
        let (clock, day) = offsets.zone.words(now_i64).expect("words");
        let feed = json!({
            "now": now,
            "clock": clock,
            "day": day,
            "timeZone": "America/New_York",
            "from": serde_json::Value::Null,
            "to": serde_json::Value::Null,
            "source": "real",
            "taskType": "build",
            "fromMs": serde_json::Value::Null,
            "toMs": serde_json::Value::Null,
        })
        .to_string();
        let (bytes, _) = owner
            .answer(&feed)
            .await
            .expect("filtered read with review prose proto word must answer 200");
        let view: serde_json::Value = serde_json::from_slice(&bytes).expect("view");
        assert_eq!(view["version"], json!(1));
        // Confirm the review actually joined onto the filtered build row.
        let build_reviews = view["uses"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|u| u["taskTypes"].as_array().into_iter().flatten())
            .filter(|t| t["id"].as_str() == Some("build"))
            .flat_map(|t| t["rows"].as_array().into_iter().flatten())
            .find_map(|r| r["observed"]["reviews"].as_u64());
        assert_eq!(build_reviews, Some(1), "review must join onto build row");
    }

    #[test]
    fn compose_decline_reason_names_each_failure_class() {
        let now = i64::try_from(large_now()).expect("now");
        let date = || {
            aac_status::read_context::Date::of_now(now, "12:00 PM".into(), "Nov 5".into())
                .expect("date")
        };
        let empty = Arc::new(aac_status::read_context::Presentation::empty());
        let base_data = json!({
            "now": now,
            "runs": {"correctionsResolved": true, "scannedAt": now, "problems": []},
            "catalog": {"scannedAt": now, "problems": []},
            "finish": {"native": false},
        });
        let mut unresolved = base_data.clone();
        unresolved["runs"]["correctionsResolved"] = json!(false);
        assert_eq!(
            super::compose_decline_reason(
                &unresolved,
                &[],
                &[],
                &[],
                None,
                empty.clone(),
                (now, date())
            ),
            "corrections-unresolved"
        );
        let mut proto = base_data.clone();
        proto["root"] = json!("constructor");
        assert_eq!(
            super::compose_decline_reason(
                &proto,
                &[],
                &[],
                &[],
                None,
                empty.clone(),
                (now, date())
            ),
            "proto-named"
        );
        let mut missing_prob_date = base_data.clone();
        missing_prob_date["runs"]["problems"] = json!([{"file": "writers/a/runs/2026-11-04/x.json", "reason": "bad", "since": now - 10_000}]);
        assert_eq!(
            super::compose_decline_reason(
                &missing_prob_date,
                &[],
                &[],
                &[],
                None,
                empty.clone(),
                (now, date())
            ),
            "missing-runs-problem-date"
        );
        let doc: serde_json::Value = serde_json::from_str(BENCH).expect("bench");
        let row =
            json!({"file": "writers/vm.lead/runs/2026-11-04/vm.lead--bench.json", "doc": doc});
        let fact = aac_status::read_scoreboard::row_facts(&row, &doc);
        let pres_with_id: aac_status::read_context::Presentation = serde_json::from_value(json!({
            "dates": {},
            "epochs": {"2026-11-04T16:30:00Z": 1793809800000_i64},
            "order": {"vm.lead--bench": 0, "pilot": 1}
        }))
        .expect("pres");
        assert_eq!(
            super::compose_decline_reason(
                &base_data,
                &[&row],
                &[&doc],
                &[&fact],
                None,
                Arc::new(pres_with_id),
                (now, date())
            ),
            "missing-row-key-rank"
        );
        let mut unk_doc = doc.clone();
        unk_doc["outcome"] = json!("Custom Upper");
        let unk_row =
            json!({"file": "writers/vm.lead/runs/2026-11-04/vm.lead--bench.json", "doc": unk_doc});
        let unk_fact = aac_status::read_scoreboard::row_facts(&unk_row, &unk_doc);
        let pres_with_keys: aac_status::read_context::Presentation =
            serde_json::from_value(json!({
                "dates": {},
                "epochs": {"2026-11-04T16:30:00Z": 1793809800000_i64},
                "order": {
                    "vm.lead--bench": 0,
                    "pilot": 1,
                    "claude-opus-5-5|claude-code|high": 2,
                    "claude-opus-5-5|claude-code|high||": 3
                }
            }))
            .expect("pres");
        assert_eq!(
            super::compose_decline_reason(
                &base_data,
                &[&unk_row],
                &[&unk_doc],
                &[&unk_fact],
                None,
                Arc::new(pres_with_keys),
                (now, date())
            ),
            "missing-outcome-rank"
        );
    }

    /// The runs state of the owner's held snapshot at `clock`, as the page reads it.
    async fn held_state(owner: &ScoreboardOwned, clock: u64) -> (serde_json::Value, bool) {
        let held = owner.held(Some(clock)).await.expect("held runs");
        let picked: Vec<usize> = (0..held.rows.len()).collect();
        let state = owner
            .state_of(&held, &picked, clock)
            .await
            .expect("runs state");
        let run_kept = has_bench(&held);
        (state, run_kept)
    }

    /// M2 (2026-11-22): a refusal names the retained run's path again when the owner restarts
    /// (its in-memory path map starts empty while the store's refusal persists), and an
    /// exact-byte repair ends the refusal instead of leaving Cached on a healthy file.
    #[tokio::test]
    async fn a_refused_run_is_named_after_an_owner_restart_and_cleared_by_an_exact_repair() {
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let path = root
            .path()
            .join("v1/writers/vm.lead/runs/2026-11-04/vm.lead--bench.json");
        let label = "writers/vm.lead/runs/2026-11-04/vm.lead--bench.json";
        let good = std::fs::read(&path).expect("the good run's bytes");
        let at = 1_790_000_000_000u64;
        let host = StoreHost::new(boot(store_dir));
        host.open_at_boot();
        {
            let owner = owner(root.path().to_path_buf(), Some(host.clone()));
            owner.catalog_pass(at);
            owner.ingest_pass_at(true, at).await;
            let (state, kept) = held_state(&owner, at).await;
            assert!(kept, "the good run is accepted: {state}");
            assert!(
                state["problems"]
                    .as_array()
                    .expect("problems")
                    .iter()
                    .all(|p| p["file"] != json!(label)),
                "a good run is not refused: {state}"
            );
            // An invalid replacement of the same file is refused, and the refusal names it.
            std::fs::write(&path, [0xff_u8, 0xfe, 0x00]).expect("invalid replacement");
            owner.ingest_pass_at(true, at + 60_000).await;
            let (state, kept) = held_state(&owner, at + 60_000).await;
            assert!(kept, "the recorded run stays: {state}");
            assert!(
                state["problems"]
                    .as_array()
                    .expect("problems")
                    .iter()
                    .any(|p| p["file"] == json!(label)),
                "the refusal names the file this pass: {state}"
            );
        }
        // The owner restarts over the store: its in-memory path map is empty, the refusal is
        // still on record, and the scan skips the unchanged refused file.
        let at = at + 120_000;
        let owner = owner(root.path().to_path_buf(), Some(host));
        owner.catalog_pass(at);
        owner.ingest_pass_at(true, at).await;
        let (state, kept) = held_state(&owner, at).await;
        assert!(kept, "the recorded run stays after the restart: {state}");
        let refused: Vec<&serde_json::Value> = state["problems"]
            .as_array()
            .expect("problems")
            .iter()
            .filter(|p| p["file"] == json!(label))
            .collect();
        assert_eq!(
            refused.len(),
            1,
            "the persisted refusal names the retained run's path after a restart: {state}"
        );
        // The exact original bytes return: the refusal ends with them.
        std::fs::write(&path, &good).expect("exact-byte repair");
        owner.ingest_pass_at(true, at + 60_000).await;
        let (state, kept) = held_state(&owner, at + 60_000).await;
        assert!(kept, "the repaired run stays: {state}");
        assert!(
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .all(|p| p["file"] != json!(label)),
            "a repaired file is no longer refused: {state}"
        );
    }

    /// M3 (2026-11-22): a folder problem that continues keeps the time it was first observed;
    /// a successful listing clears it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_continuing_folder_problem_keeps_its_first_time_across_ingest_passes() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        let day = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        let folder = "writers/vm.lead/runs/2026-11-04";
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let host = StoreHost::new(boot(store_dir));
        host.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(host));
        let t0 = 1_790_000_000_000u64;
        owner.catalog_pass(t0);
        owner.ingest_pass_at(true, t0).await;
        let (state, _) = held_state(&owner, t0).await;
        assert!(
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .all(|p| p["file"] != json!(folder)),
            "a listed folder has no problem: {state}"
        );
        let original = std::fs::metadata(&day).expect("folder").permissions();
        let _restored = RestoreOnDrop::new(&day, original.clone());
        std::fs::set_permissions(&day, std::fs::Permissions::from_mode(0o000))
            .expect("folder made unreadable");
        let first = t0 + 3_600_000;
        owner.ingest_pass_at(true, first).await;
        let (state, kept) = held_state(&owner, first).await;
        assert!(kept, "the run is served from history: {state}");
        let since = |state: &serde_json::Value| {
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .find(|p| p["file"] == json!(folder))
                .map(|p| p["since"].as_u64().expect("since"))
                .expect("the unreadable folder is a problem")
        };
        assert_eq!(since(&state), first);
        let second = first + 3_600_000;
        owner.ingest_pass_at(true, second).await;
        let (state, _) = held_state(&owner, second).await;
        assert_eq!(
            since(&state),
            first,
            "the continuing folder problem keeps the time it was first observed"
        );
        std::fs::set_permissions(&day, original).expect("folder restored");
        let third = second + 3_600_000;
        owner.ingest_pass_at(true, third).await;
        let (state, _) = held_state(&owner, third).await;
        assert!(
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .all(|p| p["file"] != json!(folder)),
            "a successful listing clears the folder problem: {state}"
        );
    }

    /// The view cache drops older generations and bounds the unique bytes shared by `views`
    /// and `last_good`; the newest oversized view still survives.
    #[test]
    fn the_view_cache_drops_old_generations_and_bounds_unique_bytes() {
        let root = tempfile::tempdir().expect("reports");
        let owner = owner(root.path().to_path_buf(), None);
        let big = 5 * 1024 * 1024;
        for i in 0..4u64 {
            let cached = Arc::new(CachedView::from_uncompressed(
                1_790_000_000_000 + i * 1_000,
                1,
                1,
                vec![b'x'; big],
                None,
                format!("W/\"{i}\""),
            ));
            owner.keep_view(format!("cache-{i}"), format!("filter-{i}"), cached);
        }
        {
            let views = owner.views.lock().unwrap_or_else(|p| p.into_inner());
            let good = owner.last_good.lock().unwrap_or_else(|p| p.into_inner());
            assert!(
                super::view_cache_bytes(&views, &good) <= CACHE_BYTES,
                "shared cache exceeded its byte cap"
            );
            assert!(views.contains_key("cache-3"), "the newest view survives");
            assert!(
                views.len() < CACHE_ENTRIES,
                "bytes evict before the entry cap"
            );
        }
        owner.keep_view(
            "cache-4".into(),
            "filter-4".into(),
            Arc::new(CachedView::from_uncompressed(
                1_790_000_100_000,
                2,
                2,
                vec![b'n'; 1024],
                None,
                "W/\"new-generation\"".into(),
            )),
        );
        {
            let views = owner.views.lock().unwrap_or_else(|p| p.into_inner());
            let good = owner.last_good.lock().unwrap_or_else(|p| p.into_inner());
            assert_eq!(views.len(), 1, "a generation change drops older keys");
            assert_eq!(
                good.len(),
                1,
                "a generation change drops older last-good views"
            );
            assert!(views.contains_key("cache-4"));
            assert!(good.contains_key("filter-4"));
        }
        owner.keep_view(
            "solo".into(),
            "solo-filter".into(),
            Arc::new(CachedView::from_uncompressed(
                1_790_000_100_000,
                2,
                2,
                vec![b'y'; CACHE_BYTES + 1],
                None,
                "W/\"solo\"".into(),
            )),
        );
        let views = owner.views.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(views.len(), 1, "one oversized view keeps only itself");
        assert!(views.contains_key("solo"));
    }

    /// SB3 (2026-11-23 A): a writer's `runs` folder that cannot be listed is named in the runs
    /// state, its retained review stays, and a continuing failure keeps its first time. The
    /// composer matches the ancestor path, so the verdict that used the review says so.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_unreadable_writer_runs_folder_is_named_with_its_first_time_and_clears_on_a_good_listing()
     {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        write_review(root.path());
        let folder = "writers/mac.reviews/runs";
        let runs = root.path().join("v1").join(folder);
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let host = StoreHost::new(boot(store_dir));
        host.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(host));
        let t0 = 1_790_000_000_000u64;
        owner.catalog_pass(t0);
        owner.ingest_pass_at(true, t0).await;
        let (state, _) = held_state(&owner, t0).await;
        assert!(
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .all(|p| p["file"] != json!(folder)),
            "a listed folder has no problem: {state}"
        );
        let original = std::fs::metadata(&runs).expect("folder").permissions();
        let _restored = RestoreOnDrop::new(&runs, original.clone());
        std::fs::set_permissions(&runs, std::fs::Permissions::from_mode(0o000))
            .expect("folder made unreadable");
        let first = t0 + 3_600_000;
        owner.ingest_pass_at(true, first).await;
        let (state, kept) = held_state(&owner, first).await;
        assert!(kept, "the bench run is served from history: {state}");
        let review = owner
            .held(Some(first))
            .await
            .expect("held")
            .rows
            .iter()
            .any(|row| row.id() == "mac.reviews--R1");
        assert!(review, "the review under the unlistable folder is retained");
        let since = |state: &serde_json::Value| {
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .find(|p| p["file"] == json!(folder))
                .map(|p| p["since"].as_u64().expect("since"))
                .expect("the unlistable writer folder is a problem")
        };
        assert_eq!(since(&state), first);
        let second = first + 3_600_000;
        owner.ingest_pass_at(true, second).await;
        let (state, _) = held_state(&owner, second).await;
        assert_eq!(
            since(&state),
            first,
            "the continuing writer folder problem keeps the time it was first observed"
        );
        std::fs::set_permissions(&runs, original).expect("folder restored");
        let third = second + 3_600_000;
        owner.ingest_pass_at(true, third).await;
        let (state, _) = held_state(&owner, third).await;
        assert!(
            state["problems"]
                .as_array()
                .expect("problems")
                .iter()
                .all(|p| p["file"] != json!(folder)),
            "a successful listing clears the writer folder problem: {state}"
        );
    }

    /// Helper: run the exact legacy `compose_fed_parts` pipeline on a store-backed owner for
    /// byte-for-byte parity comparison against the new aggregate-backed path.
    async fn answer_legacy_for_parity(
        owner: &ScoreboardOwned,
        feed_text: &str,
    ) -> (Vec<u8>, String) {
        use super::{
            Date, Digest, Feed, Json, Map, Sha256, Writer, join_review_doc, normalized_doc,
        };
        let feed: Feed = serde_json::from_str(feed_text).expect("feed");
        let now = feed.now.max(0) as u64;
        let now_date =
            Date::of_now(feed.now, feed.clock.clone(), feed.day.clone()).expect("now_date");
        let held = owner.held(Some(now)).await.expect("held");
        let catalog = owner.catalog_snapshot();
        let (_, catalog_hash) = owner.generation();
        let mut query = Map::new();
        if let Some(from_ms) = feed.from_ms {
            query.insert("fromMs".to_string(), json!(from_ms));
        }
        if let Some(to_ms) = feed.to_ms {
            query.insert("toMs".to_string(), json!(to_ms));
        }
        if feed.source == "real" {
            query.insert("source".to_string(), json!("observed"));
        } else if feed.source == "benchmark" {
            query.insert("source".to_string(), json!("benchmark"));
        }
        if let Some(task_type) = &feed.task_type {
            query.insert("taskType".to_string(), json!(task_type));
        }
        let query = Json::Object(query);
        let picked = held.pick(&query);
        let filtered = feed.from.is_some()
            || feed.to.is_some()
            || feed.source != "all"
            || feed.task_type.is_some();
        let runs = owner
            .state_rows(&held, &picked, now, false, false)
            .await
            .expect("state_rows");
        let (presentation, order_key) = owner
            .presentation(&feed, &held, &catalog, &runs)
            .await
            .expect("presentation");
        let prepared = owner
            .held_docs(&held, &catalog, &catalog_hash)
            .expect("held_docs");
        let (join_reviews, join_review_files) = if filtered {
            let picked_ids: std::collections::HashSet<&str> =
                picked.iter().map(|&index| held.rows[index].id()).collect();
            let mut reviews_query = Map::new();
            if let Some(from_ms) = feed.from_ms {
                reviews_query.insert("fromMs".to_string(), json!(from_ms));
            }
            reviews_query.insert("reviewsOnly".to_string(), json!(true));
            let mut joined = Vec::new();
            let mut joined_files = Vec::new();
            for index in held.pick(&Json::Object(reviews_query)) {
                if picked_ids.contains(held.rows[index].id()) {
                    continue;
                }
                let raw = held.rows[index].try_doc().expect("join doc");
                if raw["review"]["of"]
                    .as_str()
                    .is_some_and(|target| picked_ids.contains(target))
                {
                    joined.push(join_review_doc(&raw));
                    joined_files.push(json!(held.rows[index].file()));
                }
            }
            (joined, joined_files)
        } else {
            (Vec::new(), Vec::new())
        };
        let mut rows_owned = Vec::with_capacity(picked.len());
        let mut docs_owned = Vec::with_capacity(picked.len());
        for &index in &picked {
            let raw = held.rows[index].try_doc().expect("picked doc");
            rows_owned.push(json!({
                "doc": {
                    "id": raw["id"],
                    "model": { "id": raw["model"]["id"] },
                    "task": { "type": raw["task"]["type"] },
                    "endedAt": raw["endedAt"],
                },
            }));
            docs_owned.push(normalized_doc(raw, &prepared.patches[index]));
        }
        let rows: Vec<&Json> = rows_owned.iter().collect();
        let docs: Vec<&Json> = docs_owned.iter().collect();
        let row_facts: Vec<&aac_status::read_scoreboard::RowFacts> =
            picked.iter().map(|&index| &prepared.facts[index]).collect();
        let positions = prepared
            .positions(&held.rows, &order_key, &presentation)
            .expect("positions");
        let order: Option<Vec<usize>> =
            positions.map(|positions| picked.iter().map(|&index| positions[index]).collect());
        let store_facts = owner.store_facts().await;
        let task_types: Vec<Json> = catalog["taskTypes"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|row| json!({"id": row["id"], "label": row["label"]}))
                    .collect()
            })
            .unwrap_or_default();
        let importing = owner.pass_state().more;
        let seed_failures = owner.seed_failures();
        let data = json!({
            "now": feed.now,
            "timeZone": feed.time_zone,
            "root": owner.root.to_string_lossy(),
            "catalog": catalog,
            "runs": runs,
            "joinReviews": join_reviews,
            "joinReviewFiles": join_review_files,
            "seedFailures": seed_failures,
            "finish": {
                "filters": {
                    "from": feed.from,
                    "to": feed.to,
                    "source": feed.source,
                    "taskType": feed.task_type,
                    "available": true,
                    "taskTypes": task_types,
                },
                "identity": store_facts.identity,
                "history": {
                    "store": "on",
                    "runs": store_facts.status_runs,
                    "importing": importing,
                },
                "native": true,
            },
        });
        let view = aac_status::read_scoreboard::compose_fed_parts(
            &data,
            &rows,
            &docs,
            &row_facts,
            order.as_deref(),
            presentation,
            (feed.now, now_date),
        )
        .expect("legacy compose");
        let mut writer = Writer::with_capacity(64 * 1024);
        writer.value(&view);
        let (bytes, identity_bytes) = writer.finish();
        let digest = Sha256::digest(&identity_bytes);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        (bytes, format!("W/\"{hex}\""))
    }

    /// Phase 4 Step 2: the store-backed aggregate composer must emit the exact same bytes and
    /// ETag as the legacy `compose_fed_parts` composer across every filter the page uses.
    #[tokio::test]
    async fn store_aggregate_composer_matches_legacy_composer_byte_for_byte_across_filters() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d1 = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        let d2 = root.path().join("v1/writers/vm.lead/runs/2026-11-05");
        let drev = root.path().join("v1/writers/mac.reviews/runs/2026-11-05");
        std::fs::create_dir_all(&d1).expect("d1");
        std::fs::create_dir_all(&d2).expect("d2");
        std::fs::create_dir_all(&drev).expect("drev");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");

        // Build runs covering done, failed, unknown outcome, cost (credits/usd/quota/negative quota/estimate),
        // scope, flags, custom metrics, benchmark, unscored (no-model, no-type, unknown-model, unknown-type),
        // reviews (pass, fail, cannot-verify, overturned, disputed), and corrections (valid, void, refused).
        let base: Json = serde_json::from_str(BENCH).expect("base");
        let write_doc = |dir: &Path, id: &str, doc: &Json| {
            std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).expect("write doc");
        };

        for i in 0..6u64 {
            let mut r = base.clone();
            let id = format!("vm.lead--b-{i}");
            r["id"] = json!(id);
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["project"] = json!("aac");
            r["task"] = json!({"id": format!("t-{i}"), "type": "build", "title": format!("Build {i}"), "size": {"tasks": 1, "files": 4}});
            r["model"] = json!({
                "id": if i % 2 == 0 { "openai/gpt-6.1-sol" } else { "anthropic/claude-opus-5-5" },
                "provider": if i % 2 == 0 { "openai" } else { "anthropic" },
                "harness": if i % 2 == 0 { "codex" } else { "claude-code" },
                "effort": "high"
            });
            r["endedAt"] = json!(format!(
                "2026-11-0{}T12:0{i}:00Z",
                if i < 3 { 4 } else { 5 }
            ));
            r["writtenAt"] = r["endedAt"].clone();
            r["wallSeconds"] = json!(100 + i * 15);
            r["outcome"] = json!(if i == 5 { "failed" } else { "done" });
            r["scope"] = json!({"filesAssigned": 4, "filesRead": if i == 1 { 2 } else { 4 }});
            r["cost"] = json!({
                "credits": 1.5 + (i as f64) * 0.25,
                "usd": 0.2 + (i as f64) * 0.05,
                "quota": { "account": "acct-1", "window": "five_hour", "deltaPct": if i == 2 { -1.5 } else { 2.0 } },
                "estimate": {
                    "source": "model-meter",
                    "method": "tokens-v1",
                    "credits": 1.2,
                    "quota": { "account": "acct-1", "window": "weekly", "deltaPct": 0.5 }
                }
            });
            if i == 1 {
                r["flags"] = json!([{
                    "kind": "incomplete-read",
                    "detail": "Skipped two files",
                    "evidence": "diff.txt",
                    "reportedBy": "mac.reviews"
                }]);
            }
            if i == 3 {
                r["flags"] = json!([{
                    "kind": "shortcut",
                    "detail": "Weakened check",
                    "evidence": "check.txt",
                    "reportedBy": "mac.reviews"
                }]);
            }
            write_doc(if i < 3 { &d1 } else { &d2 }, &id, &r);
        }

        // Reviews (pass, overturned, disputed, cannot-verify, and one targeting unknown run -> ignored).
        for (idx, (target, verdict, overturned, disputed)) in [
            ("vm.lead--b-0", "pass", false, false),
            ("vm.lead--b-1", "fail", true, false),
            ("vm.lead--b-2", "pass", true, true),
            ("vm.lead--b-3", "cannot-verify", false, false),
            ("vm.lead--b-4", "pass", false, false),
            ("vm.lead--does-not-exist", "pass", false, false),
        ]
        .into_iter()
        .enumerate()
        {
            let mut rev = base.clone();
            let id = format!("mac.reviews--rev-{idx}");
            rev["id"] = json!(id);
            rev["writer"] = json!("mac.reviews");
            rev["source"] = json!("observed");
            rev["benchmark"] = Json::Null;
            rev["task"] = json!({"id": format!("rev-{idx}"), "type": "review", "title": format!("Rev {idx}")});
            rev["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "max"});
            rev["endedAt"] = json!(format!("2026-11-05T15:0{idx}:00Z"));
            rev["writtenAt"] = rev["endedAt"].clone();
            rev["outcome"] = json!("done");
            rev["evidence"] = json!([{"label": "review", "path": format!("rev-{idx}.md")}]);
            rev["review"] = json!({
                "of": target,
                "verdict": verdict,
                "findings": {"high": 0, "medium": 0, "low": 0},
                "overturned": overturned,
                "disputed": disputed,
            });
            write_doc(&drev, &id, &rev);
        }

        // Benchmark run, unknown-outcome run, unscored runs, correction + void + refused correction, invalid file.
        write_bench(root.path());
        let mut unk_out = base.clone();
        unk_out["id"] = json!("vm.lead--unk-out");
        unk_out["source"] = json!("observed");
        unk_out["benchmark"] = Json::Null;
        unk_out["task"] = json!({"id": "t-unk", "type": "build", "title": "Unknown outcome"});
        unk_out["outcome"] = json!("In   Progress");
        write_doc(&d2, "vm.lead--unk-out", &unk_out);

        for (id, model_id, task_type) in [
            ("vm.lead--u-nomodel", Json::Null, json!("build")),
            ("vm.lead--u-notype", json!("openai/gpt-6.1-sol"), Json::Null),
            (
                "vm.lead--u-unkmodel",
                json!("mystery/model-9"),
                json!("build"),
            ),
            (
                "vm.lead--u-unktype",
                json!("openai/gpt-6.1-sol"),
                json!("mystery-task"),
            ),
        ] {
            let mut u = base.clone();
            u["id"] = json!(id);
            u["source"] = json!("observed");
            u["benchmark"] = Json::Null;
            u["model"]["id"] = model_id;
            u["task"]["type"] = task_type;
            write_doc(&d2, id, &u);
        }

        // Valid correction replacing b-4, plus refused correction naming missing target, plus invalid JSON file.
        let mut corr = base.clone();
        corr["id"] = json!("vm.lead--b-4-corr");
        corr["source"] = json!("observed");
        corr["benchmark"] = Json::Null;
        corr["corrects"] = json!("vm.lead--b-4");
        corr["task"] = json!({"id": "t-4", "type": "build", "title": "Build 4 corrected"});
        corr["endedAt"] = json!("2026-11-05T12:04:30Z");
        corr["writtenAt"] = json!("2026-11-05T12:04:30Z");
        write_doc(&d2, "vm.lead--b-4-corr", &corr);

        let mut bad_corr = base.clone();
        bad_corr["id"] = json!("vm.lead--corr-missing");
        bad_corr["source"] = json!("observed");
        bad_corr["benchmark"] = Json::Null;
        bad_corr["corrects"] = json!("vm.lead--never-existed");
        bad_corr["task"] = json!({"id": "t-bad", "type": "build", "title": "Bad corr"});
        write_doc(&d2, "vm.lead--corr-missing", &bad_corr);
        std::fs::write(d2.join("vm.lead--corrupt.json"), "{not-json").expect("bad file");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass_at(true, now).await;

        let make_feed = |zone: &str,
                         from: Option<&str>,
                         to: Option<&str>,
                         from_ms: Option<i64>,
                         to_ms: Option<i64>,
                         source: &str,
                         task_type: Option<&str>|
         -> String {
            let now_i64 = i64::try_from(now).expect("now");
            let offsets = crate::zone_facts::server_zone_facts(zone, now_i64).expect("zone");
            let (clock, day) = offsets.zone.words(now_i64).expect("words");
            json!({
                "now": now,
                "clock": clock,
                "day": day,
                "timeZone": zone,
                "from": from,
                "to": to,
                "source": source,
                "taskType": task_type,
                "fromMs": from_ms,
                "toMs": to_ms,
            })
            .to_string()
        };

        let nov5_start = crate::zone_facts::local_midnight("2026-11-05", "UTC").expect("nov5");
        let nov5_end = crate::zone_facts::local_midnight("2026-11-06", "UTC").expect("nov6") - 1000;
        let cases = vec![
            (
                "unfiltered-utc",
                make_feed("UTC", None, None, None, None, "all", None),
            ),
            (
                "unfiltered-ny",
                make_feed("America/New_York", None, None, None, None, "all", None),
            ),
            (
                "source-real",
                make_feed("UTC", None, None, None, None, "real", None),
            ),
            (
                "source-benchmark",
                make_feed("UTC", None, None, None, None, "benchmark", None),
            ),
            (
                "task-build",
                make_feed("UTC", None, None, None, None, "all", Some("build")),
            ),
            (
                "task-review",
                make_feed("UTC", None, None, None, None, "all", Some("review")),
            ),
            (
                "date-nov5",
                make_feed(
                    "UTC",
                    Some("2026-11-05"),
                    Some("2026-11-05"),
                    Some(nov5_start),
                    Some(nov5_end),
                    "all",
                    None,
                ),
            ),
            (
                "date-nov5-real-build",
                make_feed(
                    "UTC",
                    Some("2026-11-05"),
                    Some("2026-11-05"),
                    Some(nov5_start),
                    Some(nov5_end),
                    "real",
                    Some("build"),
                ),
            ),
        ];

        for (label, feed_text) in cases {
            let (agg_bytes, agg_etag) = owner
                .answer(&feed_text)
                .await
                .unwrap_or_else(|e| panic!("aggregate answer failed for {label}: {e:?}"));
            let encodes_before = owner.encode_count.load(Ordering::Relaxed);
            let (warm_bytes, warm_etag) = owner
                .answer(&feed_text)
                .await
                .unwrap_or_else(|e| panic!("warm aggregate answer failed for {label}: {e:?}"));
            assert_eq!(warm_bytes, agg_bytes, "warm bytes changed for case {label}");
            assert_eq!(warm_etag, agg_etag, "warm ETag changed for case {label}");
            assert_eq!(
                owner.encode_count.load(Ordering::Relaxed),
                encodes_before,
                "warm answer re-encoded case {label}"
            );
            let (legacy_bytes, legacy_etag) = answer_legacy_for_parity(&owner, &feed_text).await;
            assert_eq!(
                String::from_utf8_lossy(&agg_bytes),
                String::from_utf8_lossy(&legacy_bytes),
                "byte mismatch for case {label}"
            );
            assert_eq!(agg_etag, legacy_etag, "etag mismatch for case {label}");
        }
    }

    /// A share catalog with the surfaces a parity test names: `models` as `(id, label)` and `aliases` as
    /// `(written id, catalog id)`. Both answers read this one folder, so both resolve the runs the same way.
    fn write_surface_catalog(root: &Path, models: &[(&str, &str)], aliases: &[(&str, &str)]) {
        let dir = root.join("v1/catalog");
        std::fs::create_dir_all(&dir).expect("catalog folder");
        let models: Vec<serde_json::Value> = models
            .iter()
            .map(|(model, label)| {
                json!({
                    "model": model,
                    "label": label,
                    "family": "Mistral",
                    "runtimes": ["acp"],
                    "efforts": ["high"],
                    "prices": serde_json::Value::Null,
                    "notes": ""
                })
            })
            .collect();
        std::fs::write(
            dir.join("models.json"),
            json!({ "schema": "catalog-models@1", "models": models }).to_string(),
        )
        .expect("models");
        let aliases: serde_json::Map<String, serde_json::Value> = aliases
            .iter()
            .map(|(from, to)| ((*from).to_string(), json!(to)))
            .collect();
        std::fs::write(
            dir.join("model-aliases.json"),
            json!({
                "schema": "agent-reports/model-aliases@1",
                "aliases": aliases,
                "effortSuffixes": ["-high"]
            })
            .to_string(),
        )
        .expect("aliases");
    }

    /// One observed ACP run, written as the surface `provider` records it.
    fn write_surface_run(root: &Path, id: &str, model: &str, provider: &str, ended: &str) {
        write_surface_run_on(root, id, model, provider, "acp", "high", ended);
    }

    /// One observed run on the harness and effort the surface records (Devin writes its own id as harness).
    fn write_surface_run_on(
        root: &Path,
        id: &str,
        model: &str,
        provider: &str,
        harness: &str,
        effort: &str,
        ended: &str,
    ) {
        let dir = root.join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("run folder");
        let doc = json!({
            "schema": "agent-reports/run@1",
            "id": id,
            "writer": "vm.lead",
            "seq": 1,
            "writtenAt": ended,
            "source": "observed",
            "project": "proj",
            "stream": serde_json::Value::Null,
            "task": {"id": id, "type": "build", "title": "Surface row", "size": {"tasks": 1}},
            "model": {"provider": provider, "id": model, "harness": harness, "effort": effort},
            "startedAt": serde_json::Value::Null,
            "endedAt": ended,
            "wallSeconds": 100,
            "outcome": "done",
            "benchmark": serde_json::Value::Null,
        });
        std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).expect("run file");
    }

    /// Six observed runs of one surface, enough for its job to clear the catalog's five-run bar and reach the
    /// by-model view.
    fn write_surface_runs(
        root: &Path,
        id_base: &str,
        model: &str,
        provider: &str,
        harness: &str,
        effort: &str,
    ) {
        for n in 1..=6 {
            write_surface_run_on(
                root,
                &format!("{id_base}-{n}"),
                model,
                provider,
                harness,
                effort,
                &format!("2026-11-04T12:{n:02}:00Z"),
            );
        }
    }

    /// Both answers to one unfiltered feed over the same share: the Store aggregate composer's view (an owner with a
    /// store), and the share fallback's (an owner with none, which reads the run files themselves).
    async fn both_answers(root: &Path, now: u64) -> (serde_json::Value, serde_json::Value) {
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let stored = owner(root.to_path_buf(), Some(Arc::clone(&store)));
        stored.seed().await;
        stored.catalog_pass(now);
        stored.ingest_pass_at(true, now).await;
        let shared = owner(root.to_path_buf(), None);
        shared.catalog_pass(now);
        let feed = feed_text_bare(now, "UTC");
        let (store_bytes, _) = stored.answer_fresh(&feed).await.expect("the Store answer");
        let (share_bytes, _) = shared.answer_fresh(&feed).await.expect("the share answer");
        (
            serde_json::from_slice(&store_bytes).expect("Store view"),
            serde_json::from_slice(&share_bytes).expect("share view"),
        )
    }

    /// One view's `build` rows under the `building` use as `(key, model, runtime, runtimeLabel, rank)`, in the
    /// board's own order.
    fn build_rows(
        view: &serde_json::Value,
    ) -> Vec<(String, String, String, String, serde_json::Value)> {
        let text = |value: &serde_json::Value| value.as_str().unwrap_or("").to_string();
        let building = view["uses"]
            .as_array()
            .expect("uses")
            .iter()
            .find(|used| used["id"] == json!("building"))
            .expect("the building use");
        let task = building["taskTypes"]
            .as_array()
            .expect("task types")
            .iter()
            .find(|task| task["id"] == json!("build"))
            .expect("the build task type");
        task["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| {
                (
                    text(&row["key"]),
                    text(&row["model"]),
                    text(&row["runtime"]),
                    text(&row["runtimeLabel"]),
                    row["rank"].clone(),
                )
            })
            .collect()
    }

    /// r3 REVIEW row 9 (a): one collation rule. The share owner's ranked words must be the grouping rule's keys, so
    /// the Store answer and the share fallback answer the same Vibe rows, and a row tie — which compares two rows by
    /// those keys with the presented collation — never marks the composition invalid.
    #[tokio::test]
    async fn a_vibe_row_tie_answers_the_same_rows_from_the_store_and_the_share_fallback() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_surface_catalog(
            root.path(),
            &[
                ("mistral-vibe/mistral-medium-3", "Mistral Medium 3"),
                ("mistral-vibe/mistral-small-1", "Mistral Small 1"),
            ],
            &[],
        );
        // Six runs each: the job must clear the catalog's five-run bar for its rows to reach the by-model view.
        write_surface_runs(
            root.path(),
            "vm.lead--medium",
            "mistral-vibe/mistral-medium-3",
            "mistral-vibe",
            "acp",
            "high",
        );
        write_surface_runs(
            root.path(),
            "vm.lead--small",
            "mistral-vibe/mistral-small-1",
            "mistral-vibe",
            "acp",
            "high",
        );
        let (store_view, share_view) = both_answers(root.path(), now).await;
        let store_rows = build_rows(&store_view);
        let share_rows = build_rows(&share_view);
        assert_eq!(
            store_rows.len(),
            2,
            "the Store answers both Vibe rows: {store_view}"
        );
        assert_eq!(
            share_rows, store_rows,
            "the share fallback answers other rows"
        );
        // Each key is the grouping rule's (model, harness, effort) and the row's words travel beside it.
        let mut keys: Vec<&str> = share_rows.iter().map(|(key, ..)| key.as_str()).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "mistral-vibe/mistral-medium-3|acp|high",
                "mistral-vibe/mistral-small-1|acp|high"
            ],
            "a key that is not the grouping rule's cannot be ranked"
        );
        assert!(
            share_rows
                .iter()
                .all(|(_, _, runtime, label, _)| { runtime == "acp" && label == "Mistral Vibe" }),
            "the ACP rows keep the harness id and the surface's words: {share_rows:#?}"
        );
        // The by-model label these rows feed is pinned in `crates/aac-status/tests/scoreboard.rs`; this
        // fixture never clears the review bar, so its by-model view has no rows to assert here.
    }

    /// The owner's label rule (card TL-AR196-BOTHNAMES) through both answers: a Devin run (provider and harness
    /// `devin`, as agent-report 1.9.6 writes it) reads "Devin, SWE-2.1 Max, max" on the row, and the by-model row
    /// carries that same one string.
    #[tokio::test]
    async fn a_devin_run_reads_provider_then_model_then_effort_from_both_answers() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_surface_catalog(root.path(), &[("devin/swe-2-1-max", "SWE-2.1 Max")], &[]);
        write_surface_runs(
            root.path(),
            "vm.lead--devin",
            "devin/swe-2-1-max",
            "devin",
            "devin",
            "max",
        );
        let (store_view, share_view) = both_answers(root.path(), now).await;
        for (name, view) in [("store", &store_view), ("share", &share_view)] {
            let rows = build_rows(view);
            assert_eq!(rows.len(), 1, "the {name} answer reads one row: {view}");
            assert_eq!(
                rows[0].2, "devin",
                "the runtime stays the harness id: {rows:#?}"
            );
            assert_eq!(
                rows[0].3, "Devin",
                "the row's surface words ({name}): {rows:#?}"
            );
        }
    }

    /// r3 REVIEW row 9 (b): a resolved catalog id is canonical. The recorded surface stays on the doc for the row's
    /// words, but the share fallback never prefixes it onto the resolved id a second time, so a vendor-differing alias
    /// reads the alias's own model row — the same one the Store answer reads.
    #[tokio::test]
    async fn a_resolved_alias_keeps_its_catalog_id_on_the_share_fallback() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_surface_catalog(
            root.path(),
            &[("mistral/mistral-medium-3", "Mistral Medium 3 (API)")],
            &[("vibe-medium-3", "mistral/mistral-medium-3")],
        );
        write_surface_run(
            root.path(),
            "vm.lead--alias",
            "vibe-medium-3",
            "mistral-vibe",
            "2026-11-04T12:00:00Z",
        );
        let (store_view, share_view) = both_answers(root.path(), now).await;
        let store_rows = build_rows(&store_view);
        let share_rows = build_rows(&share_view);
        assert_eq!(
            store_rows.len(),
            1,
            "the Store reads the alias: {store_view}"
        );
        assert_eq!(
            share_rows, store_rows,
            "the share fallback reads another row"
        );
        assert_eq!(
            share_rows[0].1, "mistral/mistral-medium-3",
            "the alias's catalog id, never the surface on top of it: {share_rows:#?}"
        );
        assert_eq!(
            share_rows[0].3, "Mistral Vibe",
            "the recorded surface still names the row: {share_rows:#?}"
        );
    }

    /// Phase 4 Step 2: store-backed Scoreboard does not recompose on a 60 s timer when the
    /// store generation, catalog content/health, and pass problems have not changed; a new run
    /// landing bumps generation and triggers exactly one recompose.
    #[tokio::test]
    async fn store_backed_scoreboard_does_not_recompose_after_60s_when_unchanged() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let owner = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        owner.seed().await;
        owner.catalog_pass(now);
        owner.ingest_pass_at(true, now).await;

        let (_, etag0) = owner
            .answer(&feed_text_bare(now, "UTC"))
            .await
            .expect("first answer");
        assert_eq!(owner.compose_count.load(Ordering::Relaxed), 1);
        let encodes_before = owner.encode_count.load(Ordering::Relaxed);

        // Catalog ticks every 30 s with unchanged content, and polls arrive well past 60 s.
        owner.catalog_pass(now + 30_000);
        let (bytes1, etag1) = owner
            .answer(&feed_text_bare(now + 65_000, "UTC"))
            .await
            .expect("65s answer");
        assert_eq!(
            owner.compose_count.load(Ordering::Relaxed),
            1,
            "65s poll on unchanged data must NOT recompose"
        );
        assert_eq!(
            owner.encode_count.load(Ordering::Relaxed),
            encodes_before,
            "65s warm poll must not encode the view again"
        );
        assert_eq!(etag1, etag0);
        let view1: Json = serde_json::from_slice(&bytes1).expect("view1");
        assert_eq!(view1["cacheAgeSeconds"].as_f64(), Some(65.0));
        assert_eq!(view1["refreshing"], json!(false));

        owner.catalog_pass(now + 180_000);
        let (bytes2, etag2) = owner
            .answer(&feed_text_bare(now + 200_000, "UTC"))
            .await
            .expect("200s answer");
        assert_eq!(
            owner.compose_count.load(Ordering::Relaxed),
            1,
            "200s poll on unchanged data must NOT recompose"
        );
        assert_eq!(
            owner.encode_count.load(Ordering::Relaxed),
            encodes_before,
            "200s warm poll must not encode the view again"
        );
        assert_eq!(etag2, etag0);
        let view2: Json = serde_json::from_slice(&bytes2).expect("view2");
        assert_eq!(view2["cacheAgeSeconds"].as_f64(), Some(200.0));

        // Now ingest 1 new run: generation advances and triggers exactly one new compose.
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        let added = BENCH
            .replace("vm.lead--bench", "vm.lead--after-200s")
            .replace("\"Task bench\"", "\"Task after200s\"");
        std::fs::write(dir.join("vm.lead--after-200s.json"), added).expect("write new run");
        owner.ingest_pass_at(true, now + 205_000).await;

        let feed = feed_text_bare(now + 210_000, "UTC");
        let (stale, _) = owner.answer(&feed).await.expect("stale after new run");
        let stale: Json = serde_json::from_slice(&stale).expect("stale JSON");
        assert_eq!(stale["refreshing"], true);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !owner.composing.lock().expect("composing").is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("background refresh completes");
        let (bytes3, etag3) = owner
            .answer(&feed)
            .await
            .expect("fresh after background refresh");
        assert_eq!(
            owner.compose_count.load(Ordering::Relaxed),
            2,
            "a new run must trigger exactly one recompose"
        );
        assert_eq!(
            owner.encode_count.load(Ordering::Relaxed),
            encodes_before + 1,
            "a new generation encodes exactly one fresh view"
        );
        assert_ne!(etag3, etag0);
        assert!(
            String::from_utf8_lossy(&bytes3).contains("after200s"),
            "new run must appear in recomposed view"
        );
    }

    /// Regression for H3: out-of-order ingestion (A, C, B) and cross-bucket column merges must
    /// sum cost rates in exact end-time order so rounding boundaries match the legacy composer.
    #[tokio::test]
    async fn h3_out_of_order_and_cross_bucket_cost_rate_matches_legacy_at_rounding_boundary() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d = root.path().join("v1/writers/vm.h3/runs/2026-11-05");
        std::fs::create_dir_all(&d).expect("d");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir.clone()));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        let make_cost_run = |id: &str,
                             model: &str,
                             ended: &str,
                             credits: f64,
                             proc_id: Option<&str>|
         -> Json {
            let provider = model.split('/').next().unwrap_or("anthropic");
            let harness = if provider == "openai" {
                "codex"
            } else {
                "claude-code"
            };
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!("vm.h3");
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["task"] = json!({"id": id, "type": "build", "title": id, "size": {"tasks": 1}});
            r["model"] =
                json!({"id": model, "provider": provider, "harness": harness, "effort": "high"});
            if let Some(pid) = proc_id {
                r["process"] = json!({"id": pid, "version": "1"});
            } else {
                r["process"] = Json::Null;
            }
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r["cost"] = json!({"credits": credits});
            r
        };

        let find_cost_value = |view: &Json, model: &str| -> f64 {
            for u in view["uses"].as_array().expect("uses") {
                for tt in u["taskTypes"].as_array().expect("taskTypes") {
                    if tt["id"].as_str() == Some("build") {
                        for row in tt["rows"].as_array().expect("rows") {
                            if row["model"].as_str() == Some(model) {
                                return row["observed"]["measures"]["cost"]["value"]
                                    .as_f64()
                                    .expect("cost value");
                            }
                        }
                    }
                }
            }
            panic!("model {model} build cost not found");
        };

        // Exact witness from review finding H3: end-time order A (0.0001), B (0.0002), C (0.29985),
        // ingested out of order: A, then C, then B.
        // Same-bucket test on `openai/gpt-6.1-sol`:
        std::fs::write(
            d.join("a.json"),
            make_cost_run(
                "vm.h3--a",
                "openai/gpt-6.1-sol",
                "2026-11-05T10:00:00Z",
                0.0001,
                None,
            )
            .to_string(),
        )
        .expect("write a");
        own.ingest_pass_at(true, now + 1000).await;
        std::fs::write(
            d.join("c.json"),
            make_cost_run(
                "vm.h3--c",
                "openai/gpt-6.1-sol",
                "2026-11-05T12:00:00Z",
                0.29985,
                None,
            )
            .to_string(),
        )
        .expect("write c");
        own.ingest_pass_at(true, now + 2000).await;
        std::fs::write(
            d.join("b.json"),
            make_cost_run(
                "vm.h3--b",
                "openai/gpt-6.1-sol",
                "2026-11-05T11:00:00Z",
                0.0002,
                None,
            )
            .to_string(),
        )
        .expect("write b");
        own.ingest_pass_at(true, now + 3000).await;

        // Cross-bucket test on `anthropic/claude-opus-5-5` (distinct `process.id` buckets merged
        // into one displayed `build` column):
        std::fs::write(
            d.join("xa.json"),
            make_cost_run(
                "vm.h3--xa",
                "anthropic/claude-opus-5-5",
                "2026-11-05T10:00:00Z",
                0.0001,
                Some("proc-a"),
            )
            .to_string(),
        )
        .expect("write xa");
        own.ingest_pass_at(true, now + 4000).await;
        std::fs::write(
            d.join("xc.json"),
            make_cost_run(
                "vm.h3--xc",
                "anthropic/claude-opus-5-5",
                "2026-11-05T12:00:00Z",
                0.29985,
                Some("proc-b"),
            )
            .to_string(),
        )
        .expect("write xc");
        own.ingest_pass_at(true, now + 5000).await;
        std::fs::write(
            d.join("xb.json"),
            make_cost_run(
                "vm.h3--xb",
                "anthropic/claude-opus-5-5",
                "2026-11-05T11:00:00Z",
                0.0002,
                Some("proc-a"),
            )
            .to_string(),
        )
        .expect("write xb");
        own.ingest_pass_at(true, now + 6000).await;

        let feed = feed_text_bare(now + 10_000, "UTC");
        let (agg_bytes, agg_etag) = own.answer(&feed).await.expect("agg answer");
        let (legacy_bytes, legacy_etag) = answer_legacy_for_parity(&own, &feed).await;
        assert_eq!(
            String::from_utf8_lossy(&agg_bytes),
            String::from_utf8_lossy(&legacy_bytes),
            "out-of-order and cross-bucket cost rates must be byte-identical to legacy"
        );
        assert_eq!(agg_etag, legacy_etag);
        let view: Json = serde_json::from_slice(&agg_bytes).expect("view json");
        assert_eq!(
            find_cost_value(&view, "openai/gpt-6.1-sol"),
            0.1001,
            "same-bucket out-of-order sum must report 0.1001, not 0.1"
        );
        assert_eq!(
            find_cost_value(&view, "anthropic/claude-opus-5-5"),
            0.1001,
            "cross-bucket merged sum must report 0.1001, not 0.1"
        );

        // Trigger a full aggregate rebuild via a seq=2 revision of `vm.h3--b` with the same cost
        // and confirm both models STILL report 0.1001 and match legacy byte-for-byte after rebuild.
        let mut rev_b = make_cost_run(
            "vm.h3--b",
            "openai/gpt-6.1-sol",
            "2026-11-05T11:00:00Z",
            0.0002,
            None,
        );
        rev_b["seq"] = json!(2);
        std::fs::write(d.join("b.json"), rev_b.to_string()).expect("write b rev 2");
        own.ingest_pass_at(true, now + 11_000).await;
        let feed_after = feed_text_bare(now + 12_000, "UTC");
        let (rebuilt_bytes, rebuilt_etag) =
            own.answer_fresh(&feed_after).await.expect("rebuilt answer");
        let (rebuilt_legacy, rebuilt_legacy_etag) =
            answer_legacy_for_parity(&own, &feed_after).await;
        assert_eq!(
            String::from_utf8_lossy(&rebuilt_bytes),
            String::from_utf8_lossy(&rebuilt_legacy),
            "post-rebuild cost rates must be byte-identical to legacy"
        );
        assert_eq!(rebuilt_etag, rebuilt_legacy_etag);
        let rebuilt_view: Json = serde_json::from_slice(&rebuilt_bytes).expect("rebuilt view json");
        assert_eq!(find_cost_value(&rebuilt_view, "openai/gpt-6.1-sol"), 0.1001);
        assert_eq!(
            find_cost_value(&rebuilt_view, "anthropic/claude-opus-5-5"),
            0.1001
        );
    }

    /// Regression for H4: a refused file that previously held two retained effective runs with
    /// different IDs (e.g. a build run A and a test run B) must trace BOTH runs so filtering to
    /// `taskType=build` warns on A and keeps `unscored.unreadable == 0` (warm and after restart).
    #[tokio::test]
    async fn h4_refused_file_with_two_retained_runs_traces_filtered_view_without_false_unscored() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d = root.path().join("v1/writers/vm.agg/runs/2026-11-05");
        std::fs::create_dir_all(&d).expect("d");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let shared_file = d.join("run.json");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir.clone()));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);

        let make_run = |id: &str, task_type: &str, ended: &str| -> Json {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!("vm.agg");
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["task"] = json!({"id": id, "type": task_type, "title": id, "size": {"tasks": 1}});
            r["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high"});
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r
        };

        // 1. Ingest scored build A at shared path.
        std::fs::write(
            &shared_file,
            make_run("vm.agg--build-a", "build", "2026-11-05T10:00:00Z").to_string(),
        )
        .expect("write build a");
        own.ingest_pass_at(true, now + 1000).await;

        // 2. Overwrite same path with valid test run B (different ID) and ingest.
        std::fs::write(
            &shared_file,
            make_run("vm.agg--test-b", "test", "2026-11-05T11:00:00Z").to_string(),
        )
        .expect("write test b");
        own.ingest_pass_at(true, now + 2000).await;

        // 3. Overwrite same path with malformed JSON and ingest refusal.
        std::fs::write(&shared_file, "{corrupt-json").expect("write corrupt");
        own.ingest_pass_at(true, now + 3000).await;

        let now_i64 = i64::try_from(now + 10_000).expect("now i64");
        let offsets = crate::zone_facts::server_zone_facts("UTC", now_i64).expect("zone facts");
        let (clock, day) = offsets.zone.words(now_i64).expect("zone words");
        let build_feed = json!({
            "now": now + 10_000,
            "clock": clock,
            "day": day,
            "timeZone": "UTC",
            "from": null,
            "to": null,
            "source": "all",
            "taskType": "build",
            "fromMs": null,
            "toMs": null,
        })
        .to_string();

        // Warm check (with `safe_paths` populated).
        let (agg_bytes, agg_etag) = own.answer(&build_feed).await.expect("warm build answer");
        let (legacy_bytes, legacy_etag) = answer_legacy_for_parity(&own, &build_feed).await;
        assert_eq!(
            String::from_utf8_lossy(&agg_bytes),
            String::from_utf8_lossy(&legacy_bytes),
            "warm filtered view must match legacy byte-for-byte"
        );
        assert_eq!(agg_etag, legacy_etag);
        let view: Json = serde_json::from_slice(&agg_bytes).expect("warm view json");
        assert_eq!(
            view["unscored"]["unreadable"],
            json!(0),
            "refused path with retained build A must NOT count as unscored.unreadable"
        );

        // Simulated restart check (fresh `ScoreboardOwned` with empty `safe_paths` map).
        let restarted = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        restarted.catalog_pass(now + 10_000);
        // Set generation to match store without re-populating `safe_paths`.
        {
            let cur = own.generation();
            restarted.edit_pass(|pass| {
                pass.state = "ok".to_string();
                pass.generation = cur.0;
                pass.catalog_hash = cur.1;
            });
        }
        let (restart_bytes, restart_etag) = restarted
            .answer(&build_feed)
            .await
            .expect("restart build answer");
        let (restart_legacy, restart_legacy_etag) =
            answer_legacy_for_parity(&restarted, &build_feed).await;
        assert_eq!(
            String::from_utf8_lossy(&restart_bytes),
            String::from_utf8_lossy(&restart_legacy),
            "post-restart filtered view must match legacy byte-for-byte"
        );
        assert_eq!(restart_etag, restart_legacy_etag);
        let rview: Json = serde_json::from_slice(&restart_bytes).expect("restart view json");
        assert_eq!(rview["unscored"]["unreadable"], json!(0));
    }

    /// Regression for M5: when a write commits after feed admission and before `store.scoreboard_read`
    /// runs, a named request must decline `Stale` (caching nothing under G), while an unnamed request
    /// must serve the moved snapshot and cache it under the returned generation G+1 (never under G).
    #[tokio::test]
    async fn m5_moved_snapshot_before_store_read_declines_named_and_caches_unnamed_under_returned_gen()
     {
        use super::{Decline, Json, SafePaths, ingest_request};
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        let (gen_g, cat_g) = own.generation();
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");

        // Helper to commit a brand-new run directly to the store (advancing store generation
        // without advancing `own.pass` yet, simulating the exact admission -> read race).
        let commit_direct = |store: &Arc<StoreHost>, name: &str, id: &str| {
            let store = Arc::clone(store);
            let dir = dir.clone();
            let root_path = root.path().to_path_buf();
            let id = id.to_string();
            let name = name.to_string();
            async move {
                let doc = BENCH
                    .replace("vm.lead--bench", &id)
                    .replace("\"Task bench\"", &format!("\"Task {id}\""));
                std::fs::write(dir.join(&name), &doc).expect("write direct run");
                let scan: Json = serde_json::from_str(
                    &store
                        .call(
                            "runsScan".to_string(),
                            json!({"root": root_path.to_string_lossy(), "full": true}).to_string(),
                        )
                        .await
                        .expect("runsScan"),
                )
                .expect("scan json");
                let mut sp = SafePaths::new();
                let req = ingest_request(&scan, now + 5000, &mut sp);
                let rec: Json = serde_json::from_str(
                    &store
                        .call("runsRecord".to_string(), req.record.to_string())
                        .await
                        .expect("runsRecord"),
                )
                .expect("record json");
                rec["generation"].as_u64().expect("generation u64")
            }
        };

        // 1. Named request (naming generation G): store moves to G+1 during barrier -> must decline Stale
        // and leave the view cache empty.
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        *own.before_store_read.lock().expect("barrier lock") = Some((entered_tx, release_rx));
        let now_i64 = i64::try_from(now + 1000).expect("now i64");
        let offsets = crate::zone_facts::server_zone_facts("UTC", now_i64).expect("zone facts");
        let (clock, day) = offsets.zone.words(now_i64).expect("zone words");
        let named_feed = json!({
            "now": now + 1000,
            "clock": clock,
            "day": day,
            "timeZone": "UTC",
            "from": null,
            "to": null,
            "source": "all",
            "taskType": null,
            "fromMs": null,
            "toMs": null,
            "generation": gen_g,
            "catalogHash": cat_g,
        })
        .to_string();
        let own_task = Arc::clone(&own);
        let handle = tokio::spawn(async move { own_task.answer(&named_feed).await });
        entered_rx
            .await
            .expect("named request reached pre-read barrier");
        let gen_g1 = commit_direct(&store, "vm.lead--m5-1.json", "vm.lead--m5-1").await;
        assert!(gen_g1 > gen_g, "store generation must advance");
        release_tx.send(()).expect("release named barrier");
        let named_res = handle.await.expect("named join");
        assert_eq!(
            named_res,
            Err(Decline::Stale),
            "named request whose store moved before read must decline Stale"
        );
        assert!(
            own.views.lock().expect("views lock").is_empty(),
            "declined named request must not cache anything under G"
        );

        // 2. Unnamed request admitted at G while store moves to G+2: must succeed with G+2 runs
        // AND cache under G+2 (NOT under G), so once `ingest_pass` publishes G+2 the next unnamed
        // request is a warm cache hit with zero extra compose!
        let (entered_tx2, entered_rx2) = tokio::sync::oneshot::channel();
        let (release_tx2, release_rx2) = tokio::sync::oneshot::channel();
        *own.before_store_read.lock().expect("barrier lock 2") = Some((entered_tx2, release_rx2));
        let unnamed_feed = feed_text_bare(now + 2000, "UTC");
        let own_task2 = Arc::clone(&own);
        let unnamed_clone = unnamed_feed.clone();
        let handle2 = tokio::spawn(async move { own_task2.answer(&unnamed_clone).await });
        entered_rx2
            .await
            .expect("unnamed request reached pre-read barrier");
        let gen_g2 = commit_direct(&store, "vm.lead--m5-2.json", "vm.lead--m5-2").await;
        assert!(gen_g2 > gen_g1);
        release_tx2.send(()).expect("release unnamed barrier");
        let (bytes_g2, _) = handle2
            .await
            .expect("unnamed join")
            .expect("unnamed request must succeed with moved snapshot");
        let view_g2: Json = serde_json::from_slice(&bytes_g2).expect("view g2 json");
        assert_eq!(view_g2["history"]["runs"], json!(3));

        // Verify the cached key carries `gen_g2`, NOT `gen_g`.
        let keys: Vec<String> = own
            .views
            .lock()
            .expect("views lock 2")
            .keys()
            .cloned()
            .collect();
        assert_eq!(keys.len(), 1);
        let parsed_key: Json = serde_json::from_str(&keys[0]).expect("parsed key json");
        assert_eq!(
            parsed_key[6].as_u64(),
            Some(gen_g2),
            "cache key must record returned generation {gen_g2}, not admitted {gen_g}"
        );
        let composes_before = own.compose_count.load(Ordering::Relaxed);
        // Once `ingest_pass` catches `own.pass` up to `gen_g2`, a subsequent unnamed request hits
        // the exact cached entry with zero second compose!
        own.ingest_pass_at(true, now + 3000).await;
        assert_eq!(own.generation().0, gen_g2);
        let (bytes_warm, _) = own
            .answer(&feed_text_bare(now + 4000, "UTC"))
            .await
            .expect("warm hit at G+2");
        let view_warm: Json = serde_json::from_slice(&bytes_warm).expect("view warm json");
        assert_eq!(view_warm["history"]["runs"], json!(3));
        assert_eq!(
            own.compose_count.load(Ordering::Relaxed),
            composes_before,
            "warm request after pass catches up to G+2 must hit the entry cached under G+2"
        );
    }
    fn owner_with_readers_check(
        root: PathBuf,
        store: Option<Arc<StoreHost>>,
    ) -> Arc<ScoreboardOwned> {
        let rows = aac_files::registry::rows().expect("registry");
        let files = rows
            .iter()
            .map(|row| {
                let role = if row.id == "readers-check" {
                    aac_files::registry::Role::RustService
                } else {
                    row.owner
                };
                (row.id.clone(), role.word().to_owned())
            })
            .collect();
        let owners = Owners::from_boot(rows, &files).expect("owners with readers-check");
        ScoreboardOwned::new(
            root.clone(),
            root.clone(),
            store,
            crate::feed::Feeds::new(),
            Arc::new(Mutex::new(CompactReadersCheckWriter::new(root))),
            owners,
            Arc::new(AtomicBool::new(false)),
        )
    }

    /// Deep review Priority 1 (Sol #6 / Astra H5): closing the store engine after warming
    /// `/internal/scoreboard/inputs` (or losing a payload block while the engine is open) must
    /// NEVER answer 200 with `doc: null` or `shareOnly: false` for a closed store.
    #[tokio::test]
    async fn deep_h1_closed_engine_never_answers_200_with_null_run_docs() {
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        // Warm `/internal/scoreboard/inputs` so HeldRuns is cached from the store.
        let warm = own.inputs().await.expect("warm inputs");
        assert_eq!(warm["shareOnly"], json!(false));
        assert_eq!(warm["runs"]["runs"].as_array().expect("runs").len(), 1);
        assert_eq!(
            warm["runs"]["runs"][0]["doc"]["id"],
            json!("vm.lead--bench")
        );
        assert_eq!(warm["docs"][0]["id"], json!("vm.lead--bench"));

        // Close the engine through the supported store dispatch before any new pass.
        store
            .call("close".to_string(), "{}".to_string())
            .await
            .expect("close engine");

        // Second inputs() must NEVER return Ok with null documents or shareOnly=false.
        match own.inputs().await {
            Ok(after) => {
                assert_eq!(
                    after["shareOnly"],
                    json!(true),
                    "closed store must not claim shareOnly=false: {after}"
                );
                let rows = after["runs"]["runs"].as_array().expect("runs array");
                assert_eq!(
                    rows.len(),
                    1,
                    "share fallback must recover the run: {after}"
                );
                assert_eq!(
                    rows[0]["doc"]["id"],
                    json!("vm.lead--bench"),
                    "run row doc must never be null: {after}"
                );
                assert_eq!(
                    after["docs"][0]["id"],
                    json!("vm.lead--bench"),
                    "docs[0] must never be null: {after}"
                );
            }
            Err(_) => {
                // An explicit retryable decline is also honest (never 200 with null docs).
            }
        }
    }

    /// Deep review Priority 2 (Sol #2 / Astra H1): ledger-only restore and different ingest orders
    /// of identical run files must produce identical build quality and cursors (closes 0/1 vs 1/1).
    #[tokio::test]
    async fn deep_h2_ledger_only_replay_preserves_cursors_and_tied_review_quality() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d_lead = root.path().join("v1/writers/vm.lead/runs/2026-11-05");
        let d_rev = root.path().join("v1/writers/mac.reviews/runs/2026-11-05");
        std::fs::create_dir_all(&d_lead).expect("d_lead");
        std::fs::create_dir_all(&d_rev).expect("d_rev");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");

        let make_run = |id: &str,
                        writer: &str,
                        task_type: &str,
                        ended: &str,
                        review: Json|
         -> Json {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!(writer);
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["project"] = json!("aac");
            r["task"] =
                json!({"id": "task-tie", "type": task_type, "title": id, "size": {"tasks": 1}});
            r["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high"});
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r["review"] = review;
            r
        };

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir.clone()));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);

        // Commit 1: build B.
        std::fs::write(
            d_lead.join("vm.lead--b.json"),
            make_run(
                "vm.lead--b",
                "vm.lead",
                "build",
                "2026-11-05T10:00:00Z",
                Json::Null,
            )
            .to_string(),
        )
        .expect("b");
        own.ingest_pass_at(true, now + 1_000).await;

        // Commit 2: review R0 targeting future run R2 (previously reserved R2's numeric RUN_ID).
        std::fs::write(
            d_rev.join("mac.reviews--r0.json"),
            make_run(
                "mac.reviews--r0",
                "mac.reviews",
                "review",
                "2026-11-05T10:30:00Z",
                json!({
                    "of": "mac.reviews--r2",
                    "verdict": "pass",
                    "findings": {"high": 0, "medium": 0, "low": 0},
                    "overturned": false,
                    "disputed": false
                }),
            )
            .to_string(),
        )
        .expect("r0");
        own.ingest_pass_at(true, now + 2_000).await;

        // Commit 3: passing review R1 of B at 11:00:00Z.
        std::fs::write(
            d_rev.join("mac.reviews--r1.json"),
            make_run(
                "mac.reviews--r1",
                "mac.reviews",
                "review",
                "2026-11-05T11:00:00Z",
                json!({
                    "of": "vm.lead--b",
                    "verdict": "pass",
                    "findings": {"high": 0, "medium": 0, "low": 0},
                    "overturned": false,
                    "disputed": false
                }),
            )
            .to_string(),
        )
        .expect("r1");
        own.ingest_pass_at(true, now + 3_000).await;

        // Commit 4: failing review R2 of B at the EXACT SAME endedAt (11:00:00Z).
        std::fs::write(
            d_rev.join("mac.reviews--r2.json"),
            make_run(
                "mac.reviews--r2",
                "mac.reviews",
                "review",
                "2026-11-05T11:00:00Z",
                json!({
                    "of": "vm.lead--b",
                    "verdict": "fail",
                    "findings": {"high": 1, "medium": 0, "low": 0},
                    "overturned": false,
                    "disputed": false
                }),
            )
            .to_string(),
        )
        .expect("r2");
        own.ingest_pass_at(true, now + 4_000).await;

        let build_quality = |view: &Json| -> Json {
            for u in view["uses"].as_array().expect("uses") {
                for tt in u["taskTypes"].as_array().expect("taskTypes") {
                    if tt["id"].as_str() == Some("build") {
                        return tt["rows"][0]["observed"]["measures"]["quality"].clone();
                    }
                }
            }
            panic!("build quality not found");
        };

        let feed = feed_text_bare(now + 10_000, "UTC");
        let (live_bytes, _) = own.answer(&feed).await.expect("live answer");
        let live_view: Json = serde_json::from_slice(&live_bytes).expect("live view");
        let live_q = build_quality(&live_view);
        let live_query: Json = serde_json::from_str(
            &store
                .call(
                    "runsQuery".to_string(),
                    json!({"includeCursors": true}).to_string(),
                )
                .await
                .expect("live runsQuery"),
        )
        .expect("live query json");
        let live_cursors: Vec<(String, Json)> = live_query["runs"]
            .as_array()
            .expect("runs")
            .iter()
            .map(|r| {
                (
                    r["doc"]["id"].as_str().expect("run id").to_string(),
                    r["_cursor"].clone(),
                )
            })
            .collect();

        // Close store, delete aac.redb (ledger-only restore), and reopen.
        store
            .call("close".to_string(), "{}".to_string())
            .await
            .expect("close");
        drop(own);
        drop(store);
        std::fs::remove_file(store_dir.join("aac.redb"))
            .expect("remove redb for ledger-only replay");

        let restored_store = StoreHost::new(boot(store_dir));
        restored_store.open_at_boot();
        let restored_own = owner(root.path().to_path_buf(), Some(Arc::clone(&restored_store)));
        restored_own.catalog_pass(now + 10_000);
        restored_own.ingest_pass_at(true, now + 10_000).await;

        let (restored_bytes, _) = restored_own.answer(&feed).await.expect("restored answer");
        let restored_view: Json = serde_json::from_slice(&restored_bytes).expect("restored view");
        let restored_q = build_quality(&restored_view);
        let restored_query: Json = serde_json::from_str(
            &restored_store
                .call(
                    "runsQuery".to_string(),
                    json!({"includeCursors": true}).to_string(),
                )
                .await
                .expect("restored runsQuery"),
        )
        .expect("restored query json");
        let restored_cursors: Vec<(String, Json)> = restored_query["runs"]
            .as_array()
            .expect("runs")
            .iter()
            .map(|r| {
                (
                    r["doc"]["id"].as_str().expect("run id").to_string(),
                    r["_cursor"].clone(),
                )
            })
            .collect();

        assert_eq!(
            live_cursors, restored_cursors,
            "ledger-only replay must preserve run cursors and order"
        );
        assert_eq!(
            live_q["value"], restored_q["value"],
            "ledger-only replay must not flip build quality ({live_q} vs {restored_q})"
        );
        assert_eq!(
            live_q["value"],
            json!(0),
            "file-derived (endedAt, run id) tie-break puts mac.reviews--r2 (fail) after r1 (pass)"
        );
    }

    /// Deep review Priority 3a (Sol #3 / Astra H2): reusing a path (A1 -> B1 -> A2) must publish
    /// the current accepted file's receipt (A2, seq=2, sha=A2) — not B1 — both warm and after reopen,
    /// and a refused overwrite at that path must publish refused (then accepted again after repair).
    #[tokio::test]
    async fn deep_h3_reused_path_publishes_current_accepted_receipt_and_refusal_rule() {
        use super::{Digest, Json, Sha256};
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.receipts/runs/2026-11-25");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let shared = dir.join("run.json");
        let check_file = root.path().join("v1/readers/aac/vm.receipts.json");

        let make_run = |id: &str, seq: u64, ended: &str| -> String {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!("vm.receipts");
            r["seq"] = json!(seq);
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["task"] = json!({"id": id, "type": "build", "title": id, "size": {"tasks": 1}});
            r["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high"});
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r.to_string()
        };
        let sha_hex = |text: &str| -> String {
            Sha256::digest(text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let wait_check_row = |path: &Path,
                              want_result: &str,
                              want_seq: Option<u64>,
                              want_sha: Option<&str>| {
            let path = path.to_path_buf();
            let want_result = want_result.to_string();
            let want_sha = want_sha.map(str::to_string);
            async move {
                for _ in 0..200 {
                    if let Ok(text) = std::fs::read_to_string(&path)
                        && let Ok(doc) = serde_json::from_str::<Json>(&text)
                        && let Some(row) = doc["files"].as_array().and_then(|files| {
                            files
                                .iter()
                                .find(|f| f["file"].as_str() == Some("runs/2026-11-25/run.json"))
                        })
                        && row["result"].as_str() == Some(want_result.as_str())
                        && row["seq"].as_u64() == want_seq
                        && row["sha256"].as_str() == want_sha.as_deref()
                    {
                        return row.clone();
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                }
                let actual = std::fs::read_to_string(&path).unwrap_or_else(|_| "<missing>".into());
                panic!(
                    "timed out waiting for readers-check row (result={want_result}, seq={want_seq:?}, sha={want_sha:?}); actual:\n{actual}"
                );
            }
        };

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir.clone()));
        store.open_at_boot();
        let own = owner_with_readers_check(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);

        let a1 = make_run("vm.receipts--a", 1, "2026-11-25T10:00:00Z");
        let b1 = make_run("vm.receipts--b", 1, "2026-11-25T11:00:00Z");
        let a2 = make_run("vm.receipts--a", 2, "2026-11-25T12:00:00Z");
        let sha_a2 = sha_hex(&a2);

        std::fs::write(&shared, &a1).expect("a1");
        own.ingest_pass_at(true, now + 1_000).await;
        std::fs::write(&shared, &b1).expect("b1");
        own.ingest_pass_at(true, now + 2_000).await;
        std::fs::write(&shared, &a2).expect("a2");
        own.ingest_pass_at(true, now + 3_000).await;

        own.answer(&feed_text_bare(now + 4_000, "UTC"))
            .await
            .expect("answer after A2");
        let row = wait_check_row(&check_file, "accepted", Some(2), Some(&sha_a2)).await;
        assert_eq!(row["seq"], json!(2));
        assert_eq!(row["sha256"], json!(sha_a2));

        // Overwrite with malformed JSON -> refused receipt.
        std::fs::write(&shared, "{broken").expect("broken");
        own.ingest_pass_at(true, now + 5_000).await;
        own.answer(&feed_text_bare(now + 6_000, "UTC"))
            .await
            .expect("answer after corrupt");
        let refused_row = wait_check_row(&check_file, "refused", None, None).await;
        assert!(refused_row["reason"].as_str().is_some());

        // Exact-byte repair back to A2 -> accepted receipt with seq=2, sha=A2 again.
        std::fs::write(&shared, &a2).expect("repair a2");
        own.ingest_pass_at(true, now + 7_000).await;
        own.answer(&feed_text_bare(now + 8_000, "UTC"))
            .await
            .expect("answer after exact repair");
        let repaired_row = wait_check_row(&check_file, "accepted", Some(2), Some(&sha_a2)).await;
        assert_eq!(repaired_row["seq"], json!(2));
    }

    /// Deep review Priority 3b (Sol #4): a declined Scoreboard view (exact prototype name
    /// `constructor` in `task.title`) must STILL publish readers-check receipts for accepted runs.
    #[tokio::test]
    async fn deep_h4_declined_exact_proto_view_still_publishes_accepted_receipts() {
        use super::{Decline, Digest, Json, Sha256};
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let exact = BENCH
            .replace("vm.lead--bench", "vm.lead--exact")
            .replace("\"Task bench\"", "\"constructor\"");
        let exact_sha: String = Sha256::digest(exact.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        std::fs::write(dir.join("vm.lead--exact.json"), &exact).expect("write exact");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner_with_readers_check(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        let res = own.answer(&feed_text_bare(now + 1_000, "UTC")).await;
        assert_eq!(
            res,
            Err(Decline::Unsupported),
            "exact prototype name must still decline the unfiltered Scoreboard view"
        );

        let check_file = root.path().join("v1/readers/aac/vm.lead.json");
        let mut found = None;
        for _ in 0..200 {
            if let Ok(text) = std::fs::read_to_string(&check_file)
                && let Ok(doc) = serde_json::from_str::<Json>(&text)
                && let Some(row) = doc["files"].as_array().and_then(|files| {
                    files
                        .iter()
                        .find(|f| f["file"].as_str() == Some("runs/2026-11-04/vm.lead--exact.json"))
                })
            {
                found = Some(row.clone());
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        let row = found.expect("declined view must still publish accepted readers-check receipt");
        assert_eq!(row["result"], json!("accepted"));
        assert_eq!(row["seq"], json!(1));
        assert_eq!(row["sha256"], json!(exact_sha));
    }

    /// Deep review Priority 4 (Sol #5 / Astra H4): catalog-defined summed measures (`facts-kept`)
    /// must sum in `(endedMs, run id)` order across out-of-order ingest, bucket merges, and rebuilds.
    #[tokio::test]
    async fn deep_h5_custom_metric_facts_kept_is_order_independent_and_matches_legacy() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d = root.path().join("v1/writers/vm.metric/runs/2026-11-05");
        std::fs::create_dir_all(&d).expect("d");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        let make_scout = |id: &str, ended: &str, facts_kept: f64| -> Json {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!("vm.metric");
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["task"] = json!({"id": id, "type": "scout", "title": id, "size": {"tasks": 1}});
            r["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high"});
            r["process"] = json!({"id": "scout-proc", "version": "1"});
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r["metrics"] = json!({"factsKept": facts_kept, "factsTotal": 10_000_000_000u64});
            r
        };

        // Ingest out of order: A (10:00, 0.0000001), C (12:00, 3001499999.9999995), B (11:00, 0.0000002).
        // Both addition orders produce integral precision(of, 10) = 3001500000 (admitted by ViewIn::MeasureIn),
        // while (A+B)+C / 3e10 = 0.10005 -> 0.1001 and (A+C)+B / 3e10 = 0.10004999999999999 -> 0.1.
        std::fs::write(
            d.join("a.json"),
            make_scout("vm.metric--a", "2026-11-05T10:00:00Z", 0.0000001).to_string(),
        )
        .expect("a");
        own.ingest_pass_at(true, now + 1_000).await;
        std::fs::write(
            d.join("c.json"),
            make_scout(
                "vm.metric--c",
                "2026-11-05T12:00:00Z",
                3_001_499_999.9999995,
            )
            .to_string(),
        )
        .expect("c");
        own.ingest_pass_at(true, now + 2_000).await;
        std::fs::write(
            d.join("b.json"),
            make_scout("vm.metric--b", "2026-11-05T11:00:00Z", 0.0000002).to_string(),
        )
        .expect("b");
        own.ingest_pass_at(true, now + 3_000).await;

        let find_facts_kept = |view: &Json| -> f64 {
            for u in view["uses"].as_array().expect("uses") {
                for tt in u["taskTypes"].as_array().expect("taskTypes") {
                    if tt["id"].as_str() == Some("scout") {
                        return tt["rows"][0]["observed"]["measures"]["facts-kept"]["value"]
                            .as_f64()
                            .expect("facts-kept value");
                    }
                }
            }
            panic!("facts-kept not found");
        };

        let feed = feed_text_bare(now + 10_000, "UTC");
        let (agg_bytes, agg_etag) = own.answer(&feed).await.expect("agg answer");
        let (legacy_bytes, legacy_etag) = answer_legacy_for_parity(&own, &feed).await;
        let view: Json = serde_json::from_slice(&agg_bytes).expect("view");
        assert_eq!(
            find_facts_kept(&view),
            0.1001,
            "out-of-order facts-kept must fold in end-time order (0.1001, not 0.1)"
        );
        assert_eq!(
            String::from_utf8_lossy(&agg_bytes),
            String::from_utf8_lossy(&legacy_bytes),
            "facts-kept view must match legacy byte-for-byte"
        );
        assert_eq!(agg_etag, legacy_etag);

        // Trigger a full rebuild via seq=2 revision of B and confirm value stays 0.1001.
        let mut rev_b = make_scout("vm.metric--b", "2026-11-05T11:00:00Z", 0.0000002);
        rev_b["seq"] = json!(2);
        std::fs::write(d.join("b.json"), rev_b.to_string()).expect("b rev2");
        own.ingest_pass_at(true, now + 11_000).await;
        let (rebuilt_bytes, _) = own
            .answer(&feed_text_bare(now + 12_000, "UTC"))
            .await
            .expect("rebuilt answer");
        let rebuilt_view: Json = serde_json::from_slice(&rebuilt_bytes).expect("rebuilt view");
        assert_eq!(find_facts_kept(&rebuilt_view), 0.1001);
    }

    /// Deep review Priority 5 (Sol #1 / Astra H6): an exact-byte repair completing while a cold
    /// Scoreboard read is paused immediately after `db.begin_read()` must NEVER leave the old
    /// refusal cached under the repaired store's key.
    #[tokio::test]
    async fn deep_h7_concurrent_exact_byte_repair_never_caches_unreadable_view() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let path_p = dir.join("vm.lead--bench.json");
        let path_q = dir.join("vm.lead--bench-v2.json");

        // Record seq=1 at P and seq=2 at Q (or just seq=1 at P) so P is already in safe_paths.
        let good_p = BENCH.to_string();
        let good_q = BENCH.replace("\"seq\":1", "\"seq\":2");
        std::fs::write(&path_p, &good_p).expect("write p");
        std::fs::write(&path_q, &good_q).expect("write q");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        // Corrupt P and ingest refusal.
        std::fs::write(&path_p, "{corrupt-json").expect("corrupt p");
        own.ingest_pass_at(true, now + 1_000).await;

        // Install a barrier right after `db.begin_read()` in `read_for_scoreboard`.
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        store
            .engine_for_test()
            .expect("open engine")
            .set_after_sb_begin_read_hook(Box::new(move || {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
            }));

        // Start a cold Scoreboard request while P is refused; it pauses after `begin_read()`.
        let feed = feed_text_bare(now + 2_000, "UTC");
        let own_bg = Arc::clone(&own);
        let feed_bg = feed.clone();
        let paused_req = tokio::spawn(async move { own_bg.answer(&feed_bg).await });

        tokio::task::spawn_blocking(move || entered_rx.recv().expect("reached begin_read barrier"))
            .await
            .expect("join entered");

        // Restore P's exact seq-1 bytes and finish the exact-byte repair while request 1 is paused.
        std::fs::write(&path_p, &good_p).expect("exact-byte repair p");
        own.ingest_pass_at(true, now + 3_000).await;

        // Release request 1 and let it finish.
        release_tx.send(()).expect("release barrier");
        let _ = paused_req
            .await
            .expect("paused join")
            .expect("paused request answer");

        // The VERY FIRST request started after the repair must return a clean view (unreadable == 0).
        let (clean_bytes, _) = own
            .answer(&feed_text_bare(now + 4_000, "UTC"))
            .await
            .expect("post-repair answer");
        let clean_view: Json = serde_json::from_slice(&clean_bytes).expect("clean view");
        assert_eq!(
            clean_view["unscored"]["unreadable"],
            json!(0),
            "post-repair request must not hit a stale unreadable cache entry: {}",
            clean_view["sources"]
        );
        let runs_src = clean_view["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|s| s["id"].as_str() == Some("scoreboard-runs"))
            .expect("runs source");
        assert_eq!(
            runs_src["state"],
            json!("ok"),
            "post-repair scoreboard-runs must be ok, not unreadable: {runs_src}"
        );
    }
    /// Deep review Priority 1b (Sol #6 / Astra H5): when a live store loses a `RUN_PAYLOAD` block,
    /// `inputs()` must decline with `Decline::Stale` (which `unix::decline` maps to HTTP 503 +
    /// `Retry-After: 1`) instead of returning HTTP 200 with `doc: null`.
    #[tokio::test]
    async fn deep_h1b_missing_payload_block_declines_instead_of_null_docs() {
        use super::Decline;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        // Warm `HeldRuns` from the open store.
        let warm = own.inputs().await.expect("warm inputs");
        assert_eq!(
            warm["runs"]["runs"][0]["doc"]["id"],
            json!("vm.lead--bench")
        );

        // Delete the `RUN_PAYLOAD` block directly while the engine stays open.
        let engine = store.engine_for_test().expect("open engine");
        aac_store::runs::wipe_payload_blocks_for_test(&engine).expect("wipe payload block");

        let res = own.inputs().await;
        assert_eq!(
            res,
            Err(Decline::Stale),
            "missing RUN_PAYLOAD block must decline retryably, never answer 200 with null docs"
        );
    }

    /// Deep review Astra M2: `held_docs` must stream documents one at a time (peak 1 live parsed
    /// doc, never N) and `PreparedDocs::positions` must succeed from compact `(id, endedAt)` stubs.
    #[tokio::test]
    async fn deep_m2_held_docs_streams_with_bounded_peak_one_live_doc() {
        use super::{HELD_DOC_LIVE, HELD_DOC_PEAK, Json};
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let dir = root.path().join("v1/writers/vm.stream/runs/2026-11-05");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        for i in 0..80u32 {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            let id = format!("vm.stream--r-{i:03}");
            r["id"] = json!(id);
            r["writer"] = json!("vm.stream");
            r["task"]["title"] = json!(format!("Stream run {i}"));
            std::fs::write(dir.join(format!("r-{i:03}.json")), r.to_string()).expect("write run");
        }
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now).await;

        let held = own.held(Some(now)).await.expect("held");
        assert_eq!(held.rows.len(), 80);
        let catalog = own.catalog_snapshot();
        let (_, cat_hash) = own.generation();

        HELD_DOC_LIVE.with(|c| c.set(0));
        HELD_DOC_PEAK.with(|c| c.set(0));
        let prepared = own
            .held_docs(&held, &catalog, &cat_hash)
            .expect("streamed held_docs");
        assert_eq!(prepared.facts.len(), 80);
        assert_eq!(
            HELD_DOC_PEAK.with(|c| c.get()),
            1,
            "held_docs must hold at most 1 parsed document live at a time (M2)"
        );
        assert_eq!(HELD_DOC_LIVE.with(|c| c.get()), 0);
    }

    /// Deep review Astra M3: colliding `|`-joined process keys (`("alpha|beta", "gamma")` earlier
    /// and `("alpha", "beta|gamma")` later) must pick display metadata from the earliest run by
    /// `(endedAt, run id)` and match the legacy composer byte-for-byte.
    #[tokio::test]
    async fn deep_m3_colliding_pipe_process_keys_pick_earliest_run_metadata() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d = root.path().join("v1/writers/vm.pipe/runs/2026-11-05");
        std::fs::create_dir_all(&d).expect("d");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");

        let make_scout = |id: &str, ended: &str, proc_id: &str, proc_ver: &str| -> Json {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!("vm.pipe");
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["task"] = json!({"id": id, "type": "scout", "title": id, "size": {"tasks": 1}});
            r["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high"});
            r["process"] = json!({"id": proc_id, "version": proc_ver});
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r
        };

        // Note: `"alpha" < "alpha|beta"` lexicographically in `BucketKey` B-tree order, even though
        // `("alpha|beta", "gamma")` ended EARLIER (10:00Z vs 11:00Z). Ingest later run first too.
        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);

        std::fs::write(
            d.join("later.json"),
            make_scout(
                "vm.pipe--later",
                "2026-11-05T11:00:00Z",
                "alpha",
                "beta|gamma",
            )
            .to_string(),
        )
        .expect("later");
        own.ingest_pass_at(true, now + 1_000).await;
        std::fs::write(
            d.join("earlier.json"),
            make_scout(
                "vm.pipe--earlier",
                "2026-11-05T10:00:00Z",
                "alpha|beta",
                "gamma",
            )
            .to_string(),
        )
        .expect("earlier");
        own.ingest_pass_at(true, now + 2_000).await;

        let feed = feed_text_bare(now + 5_000, "UTC");
        let (agg_bytes, agg_etag) = own.answer(&feed).await.expect("agg answer");
        let (legacy_bytes, legacy_etag) = answer_legacy_for_parity(&own, &feed).await;
        assert_eq!(
            String::from_utf8_lossy(&agg_bytes),
            String::from_utf8_lossy(&legacy_bytes),
            "colliding pipe process keys must match legacy byte-for-byte"
        );
        assert_eq!(agg_etag, legacy_etag);
        let view: Json = serde_json::from_slice(&agg_bytes).expect("view json");
        let mut found_proc = None;
        for u in view["uses"].as_array().expect("uses") {
            for tt in u["taskTypes"].as_array().expect("taskTypes") {
                if tt["id"].as_str() == Some("scout") {
                    found_proc = Some(tt["rows"][0]["process"].clone());
                }
            }
        }
        assert_eq!(
            found_proc,
            Some(json!({"id": "alpha|beta", "version": "gamma"})),
            "earliest contributing run must supply colliding group's display process"
        );
    }

    /// Deep review Priority 4b (Sol #5 / Astra H4): merging two distinct `RUN_SB_BUCKET`s into
    /// one displayed column (even when ingested in chronological order) must still sum custom
    /// metrics in `(endedMs, run id)` order across the merged buckets.
    #[tokio::test]
    async fn deep_h5b_custom_metric_bucket_merge_is_order_independent() {
        use super::Json;
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        let d = root.path().join("v1/writers/vm.merge/runs/2026-11-05");
        std::fs::create_dir_all(&d).expect("d");
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");

        let make_scout = |id: &str,
                          ended: &str,
                          proc_id: &str,
                          proc_ver: &str,
                          kept: f64|
         -> Json {
            let mut r: Json = serde_json::from_str(BENCH).expect("base");
            r["id"] = json!(id);
            r["writer"] = json!("vm.merge");
            r["source"] = json!("observed");
            r["benchmark"] = Json::Null;
            r["task"] = json!({"id": id, "type": "scout", "title": id, "size": {"tasks": 1}});
            r["model"] = json!({"id": "openai/gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": "high"});
            r["process"] = json!({"id": proc_id, "version": proc_ver});
            r["endedAt"] = json!(ended);
            r["writtenAt"] = json!(ended);
            r["outcome"] = json!("done");
            r["metrics"] = json!({"factsKept": kept, "factsTotal": 10_000_000_000u64});
            r
        };

        // Put A (10:00) and C (12:00) in bucket ("alpha", "beta|gamma") (sorts FIRST in BTreeMap)
        // and B (11:00) in bucket ("alpha|beta", "gamma") (sorts SECOND). Without cross-bucket
        // sorting, bucket order sums (A+C)+B -> 0.1 instead of (A+B)+C -> 0.1001.
        std::fs::write(
            d.join("a.json"),
            make_scout(
                "vm.merge--a",
                "2026-11-05T10:00:00Z",
                "alpha",
                "beta|gamma",
                0.0000001,
            )
            .to_string(),
        )
        .expect("a");
        std::fs::write(
            d.join("b.json"),
            make_scout(
                "vm.merge--b",
                "2026-11-05T11:00:00Z",
                "alpha|beta",
                "gamma",
                0.0000002,
            )
            .to_string(),
        )
        .expect("b");
        std::fs::write(
            d.join("c.json"),
            make_scout(
                "vm.merge--c",
                "2026-11-05T12:00:00Z",
                "alpha",
                "beta|gamma",
                3_001_499_999.9999995,
            )
            .to_string(),
        )
        .expect("c");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(true, now + 1_000).await;

        let feed = feed_text_bare(now + 5_000, "UTC");
        let (agg_bytes, agg_etag) = own.answer(&feed).await.expect("agg answer");
        let (legacy_bytes, legacy_etag) = answer_legacy_for_parity(&own, &feed).await;
        let view: Json = serde_json::from_slice(&agg_bytes).expect("view json");
        let mut val = None;
        for u in view["uses"].as_array().expect("uses") {
            for tt in u["taskTypes"].as_array().expect("taskTypes") {
                if tt["id"].as_str() == Some("scout") {
                    val = tt["rows"][0]["observed"]["measures"]["facts-kept"]["value"].as_f64();
                }
            }
        }
        assert_eq!(
            val,
            Some(0.1001),
            "merged buckets must fold facts-kept in (endedMs, id) order"
        );
        assert_eq!(
            String::from_utf8_lossy(&agg_bytes),
            String::from_utf8_lossy(&legacy_bytes)
        );
        assert_eq!(agg_etag, legacy_etag);
    }

    /// Regression (scoreboard-stale): overwriting an already-ingested run file in place leaves
    /// its parent date folder's mtime unchanged on POSIX. A regular 2-minute ingest pass
    /// (`force_full = false`) must still re-check file health, record the refusal, invalidate
    /// the cached view, and trace `sourceState: "unreadable"` to the affected row; repairing
    /// the exact bytes must clear it on the next regular pass.
    #[tokio::test]
    async fn in_place_unreadable_run_invalidates_cached_view_on_regular_ingest_pass() {
        use super::{Json, PASS_MS};
        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let run_path = root
            .path()
            .join("v1/writers/vm.lead/runs/2026-11-04/vm.lead--bench.json");
        let original = std::fs::read(&run_path).expect("original run");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        // Initial production-like pass (`force_full = false`).
        own.ingest_pass_at(false, now).await;

        let (raw0, etag0) = own
            .answer(&feed_text_bare(now + 1_000, "UTC"))
            .await
            .expect("initial answer");
        let view0: Json = serde_json::from_slice(&raw0).expect("view0");
        assert_eq!(own.compose_count.load(Ordering::Relaxed), 1);
        assert_eq!(view0["sources"][0]["state"], json!("ok"));
        let bench_row = |view: &Json| -> Json {
            view["uses"]
                .as_array()
                .expect("uses")
                .iter()
                .flat_map(|u| u["taskTypes"].as_array().into_iter().flatten())
                .filter(|tt| tt["id"] == json!("build"))
                .flat_map(|tt| tt["rows"].as_array().into_iter().flatten())
                .next()
                .cloned()
                .expect("build row")
        };
        assert!(
            bench_row(&view0).get("sourceState").is_none(),
            "healthy row has no sourceState"
        );

        // Damage the file in place (NUL bytes, parent directory mtime unchanged).
        std::fs::write(&run_path, b"{\"schema\":\0\0\0").expect("damage run file");
        let t_fail = now + PASS_MS;
        own.catalog_pass(t_fail);
        own.ingest_pass_at(false, t_fail).await;

        let (raw1, etag1) = own
            .answer(&feed_text_bare(t_fail + 1_000, "UTC"))
            .await
            .expect("post-damage answer");
        let view1: Json = serde_json::from_slice(&raw1).expect("view1");
        assert_eq!(
            view1["refreshing"],
            json!(false),
            "source failure must invalidate cached view instead of serving stale ok"
        );
        assert_ne!(
            etag1, etag0,
            "etag must change when source turns unreadable"
        );
        assert_eq!(
            view1["sources"][0]["state"],
            json!("unreadable"),
            "runs source must report unreadable: {}",
            view1["sources"][0]
        );
        assert_eq!(
            view1["unscored"]["unreadable"],
            json!(0),
            "retained run file refusal is traced to its row, not counted unscored"
        );
        let row1 = bench_row(&view1);
        assert_eq!(
            row1["sourceState"],
            json!("unreadable"),
            "affected row must carry sourceState=unreadable: {row1}"
        );
        assert_eq!(row1["ageSeconds"], json!(1));
        assert_eq!(
            row1["asOf"].as_str(),
            aac_num::ecma::to_iso_string(t_fail as i64).as_deref()
        );

        // Exact-byte repair clears the refusal on the next regular ingest pass.
        std::fs::write(&run_path, &original).expect("repair run file");
        let t_fix = now + 2 * PASS_MS;
        own.catalog_pass(t_fix);
        own.ingest_pass_at(false, t_fix).await;

        let (raw2, _) = own
            .answer(&feed_text_bare(t_fix + 1_000, "UTC"))
            .await
            .expect("post-repair answer");
        let view2: Json = serde_json::from_slice(&raw2).expect("view2");
        assert_eq!(view2["refreshing"], json!(false));
        assert_eq!(
            view2["sources"][0]["state"],
            json!("ok"),
            "repaired file must restore runs source to ok: {}",
            view2["sources"][0]
        );
        assert!(
            bench_row(&view2).get("sourceState").is_none(),
            "repaired row must clear sourceState: {}",
            bench_row(&view2)
        );
    }

    /// Regression (scoreboard-stale): permission-only unreadability (`chmod 0o000`) on an
    /// already-ingested run file or its date folder leaves mtime/size unchanged; a regular
    /// ingest pass (`force_full = false`) must still mark and clear source health honestly.
    #[cfg(unix)]
    #[tokio::test]
    async fn chmod_unreadable_run_and_folder_detected_on_regular_ingest_pass() {
        use super::{Json, PASS_MS};
        use std::os::unix::fs::PermissionsExt;

        let now = large_now();
        let root = tempfile::tempdir().expect("reports");
        write_bench(root.path());
        std::fs::create_dir_all(root.path().join("v1/catalog")).expect("catalog");
        let day_dir = root.path().join("v1/writers/vm.lead/runs/2026-11-04");
        let run_path = day_dir.join("vm.lead--bench.json");

        let ccs = tempfile::tempdir().expect("ccs");
        let store_dir = ccs.path().join("store");
        std::fs::create_dir_all(&store_dir).expect("store dir");
        let store = StoreHost::new(boot(store_dir));
        store.open_at_boot();
        let own = owner(root.path().to_path_buf(), Some(Arc::clone(&store)));
        own.seed().await;
        own.catalog_pass(now);
        own.ingest_pass_at(false, now).await;

        let bench_row = |view: &Json| -> Json {
            view["uses"]
                .as_array()
                .expect("uses")
                .iter()
                .flat_map(|u| u["taskTypes"].as_array().into_iter().flatten())
                .filter(|tt| tt["id"] == json!("build"))
                .flat_map(|tt| tt["rows"].as_array().into_iter().flatten())
                .next()
                .cloned()
                .expect("build row")
        };

        let (raw0, _) = own
            .answer(&feed_text_bare(now + 1_000, "UTC"))
            .await
            .expect("initial");
        let view0: Json = serde_json::from_slice(&raw0).expect("view0");
        assert_eq!(view0["sources"][0]["state"], json!("ok"));

        // 1. File becomes chmod 0o000 (size and mtime unchanged).
        let orig_file_perm = std::fs::metadata(&run_path)
            .expect("file meta")
            .permissions();
        let _restored = RestoreOnDrop::new(&run_path, orig_file_perm.clone());
        std::fs::set_permissions(&run_path, std::fs::Permissions::from_mode(0o000))
            .expect("chmod file 000");
        let t1 = now + PASS_MS;
        own.catalog_pass(t1);
        own.ingest_pass_at(false, t1).await;
        let (raw1, _) = own
            .answer(&feed_text_bare(t1 + 1_000, "UTC"))
            .await
            .expect("after file chmod 000");
        let view1: Json = serde_json::from_slice(&raw1).expect("view1");
        let unreadable_enforced = std::fs::read(&run_path).is_err();
        std::fs::set_permissions(&run_path, orig_file_perm).expect("restore file perm");
        // Skip assertion only when running as root (UID 0 can still read mode 000 files).
        if unreadable_enforced {
            let t2 = now + 2 * PASS_MS;
            own.catalog_pass(t2);
            own.ingest_pass_at(false, t2).await;
            let (raw2, _) = own
                .answer(&feed_text_bare(t2 + 1_000, "UTC"))
                .await
                .expect("after file perm restore");
            let view2: Json = serde_json::from_slice(&raw2).expect("view2");
            assert_eq!(view1["sources"][0]["state"], json!("unreadable"));
            assert_eq!(bench_row(&view1)["sourceState"], json!("unreadable"));
            assert_eq!(view2["sources"][0]["state"], json!("ok"));
            assert!(bench_row(&view2).get("sourceState").is_none());
        }

        // 2. Date folder becomes chmod 0o000 (folder mtime unchanged).
        let orig_dir_perm = std::fs::metadata(&day_dir).expect("dir meta").permissions();
        let _restored = RestoreOnDrop::new(&day_dir, orig_dir_perm.clone());
        std::fs::set_permissions(&day_dir, std::fs::Permissions::from_mode(0o000))
            .expect("chmod dir 000");
        let dir_unreadable_enforced = std::fs::read_dir(&day_dir).is_err();
        let t3 = now + 3 * PASS_MS;
        own.catalog_pass(t3);
        own.ingest_pass_at(false, t3).await;
        let (raw3, _) = own
            .answer(&feed_text_bare(t3 + 1_000, "UTC"))
            .await
            .expect("after dir chmod 000");
        let view3: Json = serde_json::from_slice(&raw3).expect("view3");
        std::fs::set_permissions(&day_dir, orig_dir_perm).expect("restore dir perm");
        if dir_unreadable_enforced {
            assert_eq!(view3["sources"][0]["state"], json!("unreadable"));
            assert_eq!(bench_row(&view3)["sourceState"], json!("unreadable"));

            let t4 = now + 4 * PASS_MS;
            own.catalog_pass(t4);
            own.ingest_pass_at(false, t4).await;
            let (raw4, _) = own
                .answer(&feed_text_bare(t4 + 1_000, "UTC"))
                .await
                .expect("after dir perm restore");
            let view4: Json = serde_json::from_slice(&raw4).expect("view4");
            assert_eq!(view4["sources"][0]["state"], json!("ok"));
            assert!(bench_row(&view4).get("sourceState").is_none());
        }
    }
}
