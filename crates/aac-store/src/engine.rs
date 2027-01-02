use crate::db::{self, Checkpoint};
use crate::error::{Error, Result};
use crate::event::Event;
use crate::fail;
use crate::fsx;
use crate::gate::{Ask, Gate, begin_alone};
use crate::log::{
    Accepted, BufferedEvent, Content, EncodedEvent, Finding, Log, SEGMENT_DEGRADED, SEGMENT_MISSING, SEGMENT_NOT_READ,
    SEGMENT_UNREADABLE, SegmentEntry, UNREADABLE,
};
use redb::{Database, ReadableDatabase, ReadableTable, WriteTransaction};
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

pub use crate::gate::{Db, begin};

pub const PROJECTOR_BATCH: usize = 4096;
static NEXT_INCARNATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub const DAY_MS: u64 = 86_400_000;
const REDB_FILE: &str = "aac.redb";
const RELEASE_FILE: &str = "release";
pub const STORE_RELEASE: u32 = 1;
const UNRELEASED: &str =
    "This store was written by an unreleased test build; move it aside and AAC will start a new one.";
const RESTORE_INTENT: &str = "restore.intent.json";
const RESTORE_STAGING_PREFIX: &str = "restore-";
pub const STATS_META: &str = "redb_stats_v1";
pub const STATS_REFRESH_MS: u64 = 6 * 60 * 60 * 1000;
pub const VERIFIED_GENERATION_META: &str = "verified_generation_v1";
pub(crate) const FILLED_WITHOUT_META: &str = "filled_without_v1";
const VERIFIED_RULE: u32 = 2;

fn checkpoint_digest<T: ReadableTable<&'static str, &'static [u8]>>(table: &T) -> Result<String> {
    let mut bytes = Vec::new();
    for row in table.iter()? {
        let (key, value) = row?;
        for part in [key.value().as_bytes(), value.value()] {
            bytes.extend_from_slice(&(part.len() as u64).to_le_bytes());
            bytes.extend_from_slice(part);
        }
    }
    Ok(fsx::sha256_hex(&bytes))
}

fn path_present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn has_staged_restore(dir: &Path) -> Result<bool> {
    let tmp = dir.join("tmp");
    match fs::symlink_metadata(&tmp) {
        Ok(meta) if meta.file_type().is_dir() => {}
        Ok(_) => fail!("unsafe_path", "{} is not a private folder", tmp.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    }
    let entries = match fs::read_dir(&tmp) {
        Ok(entries) => entries,
        Err(e) => fail!(
            "unsafe_path",
            "the store's staging folder {} cannot be read: {e}",
            tmp.display()
        ),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => fail!(
                "unsafe_path",
                "the store's staging folder {} cannot be listed: {e}",
                tmp.display()
            ),
        };
        if entry.file_name().to_string_lossy().starts_with(RESTORE_STAGING_PREFIX) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn admit_release(dir: &Path, create: bool) -> Result<()> {
    let marker = dir.join(RELEASE_FILE);
    match fs::read_to_string(&marker) {
        Ok(text) => {
            let written = text.trim();
            match written.parse::<u64>() {
                Ok(n) if n == u64::from(STORE_RELEASE) => Ok(()),
                Ok(n) if n > u64::from(STORE_RELEASE) => fail!(
                    "newer_store",
                    "store release {n} is newer than this build ({STORE_RELEASE})"
                ),
                Err(_) if !written.is_empty() && written.bytes().all(|b| b.is_ascii_digit()) => {
                    let shown: String = written.chars().take(20).collect();
                    fail!(
                        "newer_store",
                        "store release {shown} is newer than this build ({STORE_RELEASE})"
                    )
                }
                _ => fail!("unreleased_store", "{UNRELEASED}"),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let has_data = path_present(&dir.join("log"))?
                || path_present(&dir.join(REDB_FILE))?
                || path_present(&dir.join(RESTORE_INTENT))?
                || has_staged_restore(dir)?;
            if has_data {
                fail!("unreleased_store", "{UNRELEASED}");
            }
            if create {
                fsx::write_atomic(&marker, STORE_RELEASE.to_string().as_bytes())?;
            }
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogId {
    Readings,
    Ledger,
}

impl LogId {
    pub fn name(self) -> &'static str {
        match self {
            LogId::Readings => "readings",
            LogId::Ledger => "ledger",
        }
    }
    pub const ALL: [LogId; 2] = [LogId::Readings, LogId::Ledger];
}

#[derive(Clone, Debug)]
pub struct Config {
    pub cache_bytes: usize,
    pub integrity_max_bytes: u64,
    pub retention_days: u64,
    pub activity_retention_days: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            cache_bytes: 2 << 20,
            integrity_max_bytes: 512 << 20,
            retention_days: 0,
            activity_retention_days: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReplayReadings {
    Complete,
    RetiredPrefix,
    Missing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refill {
    No,
    NewVersion,
    Lost,
}

pub trait Projector: Send + Sync {
    fn name(&self) -> &'static str;
    fn version(&self) -> u32;
    fn reads(&self, log: LogId) -> bool;
    fn apply(&self, txn: &WriteTransaction, log: LogId, event: &Event) -> Result<Vec<Finding>>;
    fn apply_replay(
        &self,
        txn: &WriteTransaction,
        log: LogId,
        event: &Event,
        _readings: ReplayReadings,
    ) -> Result<Vec<Finding>> {
        self.apply(txn, log, event)
    }
    fn before_replay(
        &self,
        _db: &Db<'_>,
        _log: LogId,
        _event: &Event,
        _flush: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        Ok(())
    }

    fn finish_replay(&self, _db: &Db<'_>) -> Result<()> {
        Ok(())
    }
    fn reset(&self, txn: &WriteTransaction) -> Result<()>;
    fn reset_for_version_change(&self, txn: &WriteTransaction) -> Result<()> {
        self.reset(txn)
    }
}

pub struct Logs {
    pub readings: Log,
    pub ledger: Log,
}

impl Logs {
    pub fn get(&mut self, id: LogId) -> &mut Log {
        match id {
            LogId::Readings => &mut self.readings,
            LogId::Ledger => &mut self.ledger,
        }
    }
    pub fn peek(&self, id: LogId) -> &Log {
        match id {
            LogId::Readings => &self.readings,
            LogId::Ledger => &self.ledger,
        }
    }
}

pub struct Engine {
    pub dir: PathBuf,
    pub config: Config,
    pub(crate) gate: Gate,
    pub projectors: Vec<Box<dyn Projector>>,
    pub findings: Mutex<Vec<Finding>>,
    pub instance_id: String,
    pub opened_ms: u64,
    pub integrity: Mutex<Json>,
    files_not_there: Mutex<Vec<Finding>>,
    incarnation: u64,
    pub(crate) runs_history: Mutex<crate::runs::HistoryCache>,
    pub(crate) write_seq: std::sync::atomic::AtomicU64,
    pub(crate) runs_file_rev: std::sync::atomic::AtomicU64,
    measured_stats: Mutex<Option<Json>>,
    stats_refreshing: std::sync::atomic::AtomicBool,
    has_test_hooks: std::sync::atomic::AtomicBool,
    after_sb_begin_read_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    before_query_meta_read_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    _lock: fsx::StoreLock,
}

impl Engine {
    pub fn write_seq(&self) -> u64 {
        self.write_seq.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn incarnation(&self) -> u64 {
        self.incarnation
    }

    pub fn runs_file_rev(&self) -> u64 {
        self.runs_file_rev.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn note_runs_file_rev(&self, rev: u64) {
        self.runs_file_rev.fetch_max(rev, std::sync::atomic::Ordering::AcqRel);
    }

    #[doc(hidden)]
    pub fn set_after_sb_begin_read_hook(&self, hook: Box<dyn FnOnce() + Send>) {
        *self.after_sb_begin_read_hook.lock().unwrap_or_else(|p| p.into_inner()) = Some(hook);
        self.has_test_hooks.store(true, std::sync::atomic::Ordering::Release);
    }

    #[doc(hidden)]
    pub fn set_before_query_meta_read_hook(&self, hook: Box<dyn FnOnce() + Send>) {
        *self
            .before_query_meta_read_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(hook);
        self.has_test_hooks.store(true, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn fire_after_sb_begin_read_hook(&self) {
        if !self.has_test_hooks.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let hook = self
            .after_sb_begin_read_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(f) = hook {
            f();
        }
    }

    pub(crate) fn fire_before_query_meta_read_hook(&self) {
        if !self.has_test_hooks.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let hook = self
            .before_query_meta_read_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(f) = hook {
            f();
        }
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn open_database(path: &Path, config: &Config) -> std::result::Result<Database, redb::DatabaseError> {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut builder = Database::builder();
    builder.set_cache_size(config.cache_bytes);
    builder.set_check_integrity_on_open(size < config.integrity_max_bytes);
    builder.set_concurrency_mode(redb::ConcurrencyMode::SingleWriter);
    builder.open(path)
}

pub(crate) fn open_read_only(dir: &Path) -> Result<Option<redb::ReadOnlyDatabase>> {
    admit_release(dir, false)?;
    let path = dir.join(REDB_FILE);
    if path_present(&dir.join(RESTORE_INTENT))? {
        fail!(
            "restore_pending",
            "finish restoring the store before re-importing hours"
        );
    }
    if !path_present(&path)? && !path_present(&dir.join("log"))? && !has_staged_restore(dir)? {
        return Ok(None);
    }
    let mut builder = Database::builder();
    builder.set_cache_size(Config::default().cache_bytes);
    builder.set_concurrency_mode(redb::ConcurrencyMode::SingleWriter);
    let db = builder.open_read_only(path)?;
    {
        let read = db.begin_read()?;
        let meta = read.open_table(db::META)?;
        let version = meta
            .get("store_schema_version")?
            .and_then(|v| std::str::from_utf8(v.value()).ok()?.parse::<u64>().ok());
        if version != Some(db::STORE_SCHEMA_VERSION) {
            fail!("unsupported", "cannot preview re-import with this store schema");
        }
        let checkpoints = read.open_table(db::CHECKPOINT)?;
        for log_id in LogId::ALL {
            let name = format!("activity/{}", log_id.name());
            if let Some(cp) = db::read_checkpoint(&checkpoints, &name)?
                && cp.projector_schema_version != crate::activity::ACTIVITY_PROJECTOR_VERSION
            {
                fail!(
                    "unsupported",
                    "activity projection version {} does not match this build ({}); open the store once before previewing re-import",
                    cp.projector_schema_version,
                    crate::activity::ACTIVITY_PROJECTOR_VERSION,
                );
            }
        }
    }
    Ok(Some(db))
}

const REDB_MAKING: &str = "aac.redb.";

fn create_database(dir: &Path, config: &Config) -> Result<()> {
    let making = dir.join("tmp").join(format!("{REDB_MAKING}{}", fsx::random_hex(8)));
    {
        let mut builder = Database::builder();
        builder.set_cache_size(config.cache_bytes);
        let database = builder
            .create(&making)
            .map_err(|e| Error::new("db_unavailable", e.to_string()))?;
        let txn = begin_alone(&database)?;
        db::create_tables(&txn)?;
        txn.commit()?;
    }
    fs::rename(&making, dir.join(REDB_FILE))?;
    fsx::sync_dir(dir)
}

fn remove_unfinished_redb(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir.join("tmp"))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(REDB_MAKING) && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

impl Engine {
    pub fn open(dir: &Path, config: Config, projectors: Vec<Box<dyn Projector>>) -> Result<Engine> {
        fsx::private_dir(dir)?;
        let lock = fsx::lock_store(dir)?;
        admit_release(dir, true)?;
        finish_restore(dir)?;
        for sub in ["log", "quarantine", "tmp"] {
            fsx::private_dir(&dir.join(sub))?;
        }
        fsx::remove_temporaries(dir)?;
        let mut findings: Vec<Finding> = Vec::new();
        let db_path = dir.join(REDB_FILE);

        if db_path.exists() {
            let probe = std::panic::catch_unwind(|| -> u64 {
                let Ok(read_only) = redb::Builder::new().open_read_only(&db_path) else {
                    return 0;
                };
                read_only
                    .begin_read()
                    .ok()
                    .and_then(|txn| {
                        txn.open_table(db::META).ok().and_then(|t| {
                            t.get("store_schema_version")
                                .ok()
                                .flatten()
                                .map(|v| String::from_utf8_lossy(v.value()).into_owned())
                        })
                    })
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0)
            });
            let version = probe.unwrap_or(0);
            if version > db::STORE_SCHEMA_VERSION {
                fail!(
                    "newer_store",
                    "store schema {version} is newer than this build ({})",
                    db::STORE_SCHEMA_VERSION
                );
            }
        }
        remove_unfinished_redb(dir)?;
        if !db_path.exists() {
            create_database(dir, &config)?;
        }
        let database = match open_database(&db_path, &config) {
            Ok(db) => db,
            Err(redb::DatabaseError::DatabaseAlreadyOpen) => fail!("lock_held", "the database is open elsewhere"),
            Err(redb::DatabaseError::Storage(redb::StorageError::Io(e))) if fsx::refused_by_system(&e) => {
                fail!(UNREADABLE, "{REDB_FILE} cannot be read now: {e}")
            }
            Err(e) => {
                let reason = match e {
                    redb::DatabaseError::Storage(redb::StorageError::Corrupted(_)) => "redb_corrupt",
                    _ => "redb_unreadable",
                };
                quarantine(dir, &db_path, reason)?;
                findings.push(finding("", "redb_quarantined", &e.to_string()));
                create_database(dir, &config)?;
                open_database(&db_path, &config).map_err(|e| Error::new("db_unavailable", e.to_string()))?
            }
        };
        let size = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        let checked = size < config.integrity_max_bytes;
        let integrity = json!({ "checkedAt": if checked { Some(now_ms()) } else { None }, "ok": if checked { Some(true) } else { None }, "bytes": size });
        let instance_id;
        let verified: Option<Json>;
        {
            let txn = begin_alone(&database)?;
            db::create_tables(&txn)?;
            let version: u64 = db::get_meta(&txn, "store_schema_version")?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if version > db::STORE_SCHEMA_VERSION {
                drop(txn);
                fail!(
                    "newer_store",
                    "store schema {version} is newer than this build ({})",
                    db::STORE_SCHEMA_VERSION
                );
            }
            if version < db::STORE_SCHEMA_VERSION {
                db::set_meta(&txn, "store_schema_version", &db::STORE_SCHEMA_VERSION.to_string())?;
            }
            if version == 0 {
                db::set_meta(&txn, "created_ms", &now_ms().to_string())?;
            }
            instance_id = match db::get_meta(&txn, "instance_id")? {
                Some(id) => id,
                None => {
                    let id = read_instance_file(dir)?.unwrap_or_else(|| fsx::random_hex(16));
                    db::set_meta(&txn, "instance_id", &id)?;
                    id
                }
            };
            let clean = db::get_meta(&txn, "clean_shutdown")?;
            verified = db::get_meta(&txn, VERIFIED_GENERATION_META)?
                .filter(|_| clean.as_deref() == Some("true"))
                .and_then(|record| serde_json::from_str::<Json>(&record).ok())
                .filter(|record| record["rule"] == VERIFIED_RULE);
            if clean.as_deref() == Some("false") {
                findings.push(finding(
                    "",
                    "unclean_shutdown",
                    "the previous run did not close the store",
                ));
            }
            txn.commit()?;
        }
        write_instance_file(dir, &instance_id)?;

        let (readings, mut found) = Log::open(&dir.join("log").join("readings"), "readings", "r")?;
        findings.append(&mut found);
        let (ledger, mut found) = Log::open(&dir.join("log").join("ledger"), "ledger", "l")?;
        findings.append(&mut found);

        let engine = Engine {
            dir: dir.to_path_buf(),
            config,
            gate: Gate::new(Logs { readings, ledger }, database),
            projectors,
            findings: Mutex::new(Vec::new()),
            instance_id,
            opened_ms: now_ms(),
            integrity: Mutex::new(integrity),
            files_not_there: Mutex::new(Vec::new()),
            incarnation: NEXT_INCARNATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            runs_history: Mutex::new(crate::runs::HistoryCache::default()),
            write_seq: std::sync::atomic::AtomicU64::new(1),
            runs_file_rev: std::sync::atomic::AtomicU64::new(0),
            measured_stats: Mutex::new(None),
            stats_refreshing: std::sync::atomic::AtomicBool::new(false),
            has_test_hooks: std::sync::atomic::AtomicBool::new(false),
            after_sb_begin_read_hook: Mutex::new(None),
            before_query_meta_read_hook: Mutex::new(None),
            _lock: lock,
        };
        if let Some(text) = engine.get_meta(STATS_META)?
            && let Ok(record @ Json::Object(_)) = serde_json::from_str::<Json>(&text)
        {
            *engine.measured_stats.lock().unwrap_or_else(|p| p.into_inner()) = Some(record);
        }
        let (replay_findings, read) = engine.replay(&findings, verified.as_ref())?;
        let initial_file_rev = crate::runs::read_file_rev(&engine)?;
        engine.note_runs_file_rev(initial_file_rev);
        merge_findings(&mut findings, replay_findings);
        let kept: Vec<Finding> = engine.with_db(kept_findings)?.into_iter().map(|(f, _)| f).collect();
        let ended: Vec<Finding> = {
            let logs = engine.lock_logs()?;
            let ended_in = |id: &LogId| ended_losses(logs.peek(*id), &findings, &kept);
            read.iter().flat_map(ended_in).collect()
        };
        merge_findings(&mut findings, kept.into_iter().filter(|f| !ended.contains(f)));
        let losses: Vec<Finding> = findings.iter().filter(|f| is_loss(&f.kind)).cloned().collect();
        let (not_there, findings): (Vec<Finding>, Vec<Finding>) =
            findings.into_iter().partition(|f| f.kind == SEGMENT_NOT_READ);
        *engine.files_not_there.lock().unwrap() = not_there;
        *engine.findings.lock().unwrap() = findings;
        let mut opened = Event::new(
            "store.opened",
            now_ms(),
            crate::msgpack::from_json(&json!({
                "build": env!("CARGO_PKG_VERSION"),
                "store_schema_version": db::STORE_SCHEMA_VERSION,
            }))?,
        );
        opened.idempotency_key = None;
        engine.commit(LogId::Ledger, |batch| batch.push(opened).map(|_| ()))?;
        engine.disclose(losses)?;
        if !ended.is_empty() {
            let payload = crate::msgpack::from_json(&json!({ "findings": serde_json::to_value(&ended)? }))?;
            let cleared = Event::new("store.integrity_cleared", now_ms(), payload);
            engine.commit(LogId::Ledger, |batch| batch.push(cleared))?;
        }
        Ok(engine)
    }

    pub(crate) fn disclose(&self, losses: Vec<Finding>) -> Result<()> {
        let in_ledger: Vec<String> = self
            .with_db(kept_findings)?
            .into_iter()
            .filter(|(_, ledgered)| *ledgered)
            .map(|(f, _)| finding_key(&f))
            .collect();
        let fresh: Vec<&Finding> = losses.iter().filter(|f| !in_ledger.contains(&finding_key(f))).collect();
        for group in fresh.chunks(PROJECTOR_BATCH - 1) {
            self.commit(LogId::Ledger, |batch| {
                for f in group {
                    let payload = crate::msgpack::from_json(&serde_json::to_value(f)?)?;
                    batch.push(Event::new("store.integrity_detected", now_ms(), payload))?;
                }
                Ok(())
            })?;
        }
        merge_findings(&mut self.findings.lock().unwrap(), losses);
        Ok(())
    }

    pub fn lock_logs(&self) -> Result<MutexGuard<'_, Logs>> {
        self.gate.logs()
    }

    pub fn with_db<T>(&self, f: impl FnOnce(&Db<'_>) -> Result<T>) -> Result<T> {
        self.gate.with_db(f)
    }

    fn checkpoint_name(projector: &dyn Projector, log: LogId) -> String {
        format!("{}/{}", projector.name(), log.name())
    }

    fn fresh_checkpoint(projector: &dyn Projector, log_id: LogId, log: &Log) -> Checkpoint {
        Checkpoint {
            log: log_id.name().into(),
            segment_generation: crate::log::GENERATION,
            projector_schema_version: projector.version(),
            survivor_prefix_sha256: log.base_digest().unwrap_or_default(),
            ..Default::default()
        }
    }

    fn check_checkpoints(
        &self,
        logs: &Logs,
        db: &Db<'_>,
        open_findings: &[Finding],
        verified: Option<&Json>,
    ) -> Result<Checked> {
        let mut checked = Checked::default();
        let saved: Vec<Finding> = kept_findings(db)?.into_iter().map(|(f, _)| f).collect();
        let checkpoints_now = match verified {
            Some(_) => {
                let read = db.begin_read()?;
                Some(checkpoint_digest(&read.open_table(db::CHECKPOINT)?)?)
            }
            None => None,
        };
        for log_id in LogId::ALL {
            let trusted = verified.is_some_and(|v| {
                let log = logs.peek(log_id);
                checkpoints_now
                    .as_deref()
                    .is_some_and(|now| v["checkpoints"].as_str() == Some(now))
                    && log
                        .verified_fingerprint()
                        .is_some_and(|fp| v["logs"][log_id.name()].as_str() == Some(fp.as_str()))
                    && !open_findings.iter().any(|f| f.log == log_id.name())
            });
            self.integrity.lock().unwrap_or_else(|p| p.into_inner())["openCheck"][log_id.name()] =
                json!(if trusted { "clean_close" } else { "full" });
            if trusted {
                continue;
            }
            let mut checkpoints: Vec<(usize, Checkpoint)> = Vec::new();
            {
                let read = db.begin_read()?;
                let table = read.open_table(db::CHECKPOINT)?;
                for (i, projector) in self.projectors.iter().enumerate() {
                    if projector.reads(log_id)
                        && let Some(cp) =
                            db::read_checkpoint(&table, &Self::checkpoint_name(projector.as_ref(), log_id))?
                    {
                        checkpoints.push((i, cp));
                    }
                }
            }
            let log = logs.peek(log_id);
            let base = log.base_digest();
            let mut chain = base.clone();
            let mut reached: Vec<Option<(u64, Option<String>)>> = vec![None; checkpoints.len()];
            let log_findings = log.read_ids(|sequence, event_id| {
                chain = chain.as_deref().map(|c| db::chain_digest(c, sequence, event_id));
                for (k, (_, cp)) in checkpoints.iter().enumerate() {
                    if sequence <= cp.last_sequence_id {
                        reached[k] = Some((sequence, chain.clone()));
                    }
                }
            })?;
            checked.findings.extend(log_findings.iter().cloned());
            if log_findings.iter().any(|f| f.kind == SEGMENT_NOT_READ) {
                self.integrity.lock().unwrap_or_else(|p| p.into_inner())["openCheck"][log_id.name()] =
                    json!("undecided");
                continue;
            }
            checked.read.push(log_id);
            let returned = base.is_some() && !ended_losses(log, &log_findings, &saved).is_empty();
            let retired_below = log.manifest().retired_below;
            for (k, (i, cp)) in checkpoints.iter().enumerate() {
                if cp.last_sequence_id == 0 {
                    continue;
                }
                let matches = match &reached[k] {
                    Some((seq, Some(digest))) => *seq == cp.last_sequence_id && *digest == cp.survivor_prefix_sha256,
                    Some((_, None)) => false,
                    None => {
                        base.as_deref() == Some(cp.survivor_prefix_sha256.as_str())
                            && retired_below == cp.last_sequence_id + 1
                    }
                };
                if matches {
                    continue;
                }
                if !checked.lost.contains(i) {
                    checked.lost.push(*i);
                }
                if returned && matches!(&reached[k], Some((seq, _)) if *seq == cp.last_sequence_id) {
                    continue;
                }
                let projector = self.projectors[*i].name();
                let (kind, detail) = if base.is_none() {
                    if !checked.unanchored.contains(&log_id) {
                        checked.unanchored.push(log_id);
                    }
                    (
                        "projection_unverifiable_missing",
                        format!(
                            "the {} log's retired events are not recorded, so the {projector} tables could not be checked against it; they were rebuilt from the surviving events",
                            log_id.name()
                        ),
                    )
                } else {
                    (
                        PROJECTION_MISSING,
                        format!(
                            "the {} log no longer holds every event the {projector} tables were built from; they were rebuilt from the surviving events",
                            log_id.name()
                        ),
                    )
                };
                let end = cp.last_sequence_id;
                let lower = retired_below.max(1).min(end);
                let mut start = match &reached[k] {
                    Some((seq, _)) if *seq < end => seq + 1,
                    _ => lower,
                };
                if let Some(damaged) = log_findings
                    .iter()
                    .filter_map(|f| f.start_seq)
                    .filter(|s| *s <= end)
                    .min()
                {
                    start = start.min(damaged.max(lower));
                }
                checked.findings.push(Finding {
                    log: log_id.name().into(),
                    kind: kind.into(),
                    detail,
                    start_seq: Some(start.clamp(lower, end)),
                    end_seq: Some(end),
                });
            }
        }
        Ok(checked)
    }

    fn refills(&self, logs: &Logs, db: &Db<'_>, lost: &[usize], read: &[LogId]) -> Result<Vec<Refill>> {
        let txn = db.begin_read()?;
        let table = txn.open_table(db::CHECKPOINT)?;
        let mut refills = Vec::new();
        let mut filled_to = LogId::ALL.map(|_| u64::MAX);
        for (index, projector) in self.projectors.iter().enumerate() {
            let mut applied = LogId::ALL.map(|_| None);
            let mut new_version = false;
            for (applied, log) in applied.iter_mut().zip(LogId::ALL) {
                if projector.reads(log) {
                    let cp = db::read_checkpoint(&table, &Self::checkpoint_name(projector.as_ref(), log))?;
                    new_version |= cp
                        .as_ref()
                        .is_some_and(|cp| cp.projector_schema_version != projector.version());
                    *applied = Some(cp.map_or(0, |cp| cp.last_sequence_id));
                }
            }
            let refill = match (lost.contains(&index), new_version) {
                (true, _) => Refill::Lost,
                (false, true) => Refill::NewVersion,
                (false, false) => Refill::No,
            };
            for (filled_to, applied) in filled_to.iter_mut().zip(applied) {
                if let Some(applied) = applied {
                    *filled_to = (*filled_to).min(if refill == Refill::No { applied } else { 0 });
                }
            }
            refills.push(refill);
        }
        for (log, filled_to) in LogId::ALL.into_iter().zip(filled_to) {
            if !read.contains(&log) {
                logs.peek(log).ensure_readable(filled_to)?;
            }
        }
        Ok(refills)
    }

    fn replay(&self, open_findings: &[Finding], verified: Option<&Json>) -> Result<(Vec<Finding>, Vec<LogId>)> {
        let mut logs = self.lock_logs()?;
        self.with_db(|db| {
            let Checked {
                lost,
                mut findings,
                mut read,
                unanchored,
            } = self.check_checkpoints(&logs, db, open_findings, verified)?;
            let readings = if findings
                .iter()
                .chain(open_findings)
                .any(|f| f.log == LogId::Readings.name() && is_loss(&f.kind))
                || logs.readings.manifest().segments.iter().any(|s| s.state != "sealed")
            {
                ReplayReadings::Missing
            } else if logs.readings.manifest().retired_below > 0 {
                ReplayReadings::RetiredPrefix
            } else {
                ReplayReadings::Complete
            };
            let refills = self.refills(&logs, db, &lost, &read)?;
            for log_id in LogId::ALL {
                logs.get(log_id).note_files(&findings)?;
            }
            for log_id in unanchored {
                logs.get(log_id).set_base_digest("")?;
            }
            let txn = begin(db)?;
            db::set_meta(&txn, "clean_shutdown", "false")?;
            txn.open_table(db::META)?.remove(VERIFIED_GENERATION_META)?;
            for f in findings.iter().filter(|f| is_loss(&f.kind)) {
                keep_finding(&txn, f, false)?;
            }
            let mut filled_without = if read.contains(&LogId::Readings) {
                BTreeSet::new()
            } else {
                readings_filled_without(&txn.open_table(db::META)?)?
            };
            filled_without.extend(readings_that_may_return(&findings));
            write_filled_without(&txn, &filled_without)?;
            for (projector, refill) in self.projectors.iter().zip(refills) {
                match refill {
                    Refill::Lost => projector.reset(&txn)?,
                    Refill::NewVersion => projector.reset_for_version_change(&txn)?,
                    Refill::No => continue,
                }
                let mut table = txn.open_table(db::CHECKPOINT)?;
                for log in LogId::ALL {
                    table.remove(Self::checkpoint_name(projector.as_ref(), log).as_str())?;
                }
                findings.push(finding("", "projector_rebuilt", projector.name()));
            }
            db::create_tables(&txn)?;
            txn.commit()?;

            let mut met_while_filling = Vec::new();
            for log_id in LogId::ALL {
                let log = logs.peek(log_id);
                let mut checkpoints: Vec<(usize, Checkpoint)> = Vec::new();
                {
                    let read = db.begin_read()?;
                    let table = read.open_table(db::CHECKPOINT)?;
                    for (i, projector) in self.projectors.iter().enumerate() {
                        if projector.reads(log_id) {
                            let cp = db::read_checkpoint(&table, &Self::checkpoint_name(projector.as_ref(), log_id))?
                                .unwrap_or_else(|| Self::fresh_checkpoint(projector.as_ref(), log_id, log));
                            checkpoints.push((i, cp));
                        }
                    }
                }
                if checkpoints.is_empty() {
                    continue;
                }
                let floor = checkpoints.iter().map(|(_, cp)| cp.last_sequence_id).min().unwrap_or(0);
                let mut pending: Vec<Event> = Vec::new();
                let flush = |pending: &mut Vec<Event>, checkpoints: &mut Vec<(usize, Checkpoint)>| -> Result<()> {
                    if pending.is_empty() {
                        return Ok(());
                    }
                    let txn = begin(db)?;
                    for event in pending.iter() {
                        for (i, cp) in checkpoints.iter_mut() {
                            if event.sequence_id > cp.last_sequence_id {
                                let ledgered = event.event_type == "store.integrity_detected";
                                for f in self.projectors[*i].apply_replay(&txn, log_id, event, readings)? {
                                    keep_finding(&txn, &f, ledgered)?;
                                }
                                cp.advance(event.sequence_id, &event.event_id);
                            }
                        }
                    }
                    for (i, cp) in checkpoints.iter() {
                        db::write_checkpoint(&txn, &Self::checkpoint_name(self.projectors[*i].as_ref(), log_id), cp)?;
                    }
                    txn.commit()?;
                    pending.clear();
                    Ok(())
                };
                let met = log.read_after(if floor == 0 { None } else { Some(floor) }, |event| {
                    for index in 0..checkpoints.len() {
                        let (projector, checkpoint) = &checkpoints[index];
                        if event.sequence_id > checkpoint.last_sequence_id {
                            self.projectors[*projector]
                                .before_replay(db, log_id, &event, &mut || flush(&mut pending, &mut checkpoints))?;
                        }
                    }
                    pending.push(event);
                    if pending.len() >= PROJECTOR_BATCH {
                        flush(&mut pending, &mut checkpoints)?;
                    }
                    Ok(())
                })?;
                flush(&mut pending, &mut checkpoints)?;
                met_while_filling.extend(met);
                if floor == 0 && !read.contains(&log_id) {
                    read.push(log_id);
                }
            }
            if !met_while_filling.is_empty() {
                for log_id in LogId::ALL {
                    logs.get(log_id).note_files(&met_while_filling)?;
                }
                filled_without.extend(readings_that_may_return(&met_while_filling));
                let txn = begin(db)?;
                write_filled_without(&txn, &filled_without)?;
                txn.commit()?;
                findings.append(&mut met_while_filling);
            }
            for projector in &self.projectors {
                projector.finish_replay(db)?;
            }
            Ok((findings, read))
        })
    }

    pub fn commit<T>(&self, log_id: LogId, build: impl FnOnce(&mut Batch<'_>) -> Result<T>) -> Result<T> {
        let mut logs = self.lock_logs()?;
        self.commit_locked(&mut logs, log_id, build)
    }

    pub(crate) fn commit_locked<T>(
        &self,
        logs: &mut MutexGuard<'_, Logs>,
        log_id: LogId,
        build: impl FnOnce(&mut Batch<'_>) -> Result<T>,
    ) -> Result<T> {
        self.with_db(|db| {
            let txn = begin(db)?;
            let mut checkpoints = Vec::new();
            {
                let table = txn.open_table(db::CHECKPOINT)?;
                let log = logs.peek(log_id);
                for (i, projector) in self.projectors.iter().enumerate() {
                    if projector.reads(log_id) {
                        let cp = db::read_checkpoint(&table, &Self::checkpoint_name(projector.as_ref(), log_id))?
                            .unwrap_or_else(|| Self::fresh_checkpoint(projector.as_ref(), log_id, log));
                        checkpoints.push((i, cp));
                    }
                }
            }
            let prev_runs_seq = checkpoints
                .iter()
                .find(|(i, _)| self.projectors[*i].name() == "runs")
                .map(|(_, cp)| cp.last_sequence_id);
            let log = logs.get(log_id);
            let mut batch = Batch {
                txn: &txn,
                log,
                log_id,
                engine: self,
                checkpoints,
                events: Vec::new(),
            };
            let _dirty_batch = crate::scoreboard_agg::DirtyBatchGuard::enter(&txn, prev_runs_seq)?;
            let result = build(&mut batch)?;
            let Batch {
                events,
                checkpoints,
                log,
                ..
            } = batch;
            if events.is_empty() {
                drop(txn);
                return Ok(result);
            }
            let new_runs_seq = checkpoints
                .iter()
                .find(|(i, _)| self.projectors[*i].name() == "runs")
                .map(|(_, cp)| cp.last_sequence_id);
            crate::scoreboard_agg::finish_commit(&txn, new_runs_seq)?;
            let touches_runs = log_id == LogId::Ledger && events.iter().any(BufferedEvent::touches_runs);
            let next_file_rev = if touches_runs {
                Some(crate::runs::bump_file_rev_tx(&txn)?)
            } else {
                None
            };
            log.write_buffered(&events)?;
            #[cfg(feature = "parity-fixtures")]
            self.drill_checkpoint("append-synced");
            merge_findings(&mut self.findings.lock().unwrap(), log.proven_losses());
            for (i, cp) in &checkpoints {
                db::write_checkpoint(&txn, &Self::checkpoint_name(self.projectors[*i].as_ref(), log_id), cp)?;
            }
            txn.commit()?;
            self.write_seq.fetch_add(1, std::sync::atomic::Ordering::Release);
            if let Some(rev) = next_file_rev {
                self.note_runs_file_rev(rev);
            }
            Ok(result)
        })
    }

    pub fn status(&self) -> Result<Json> {
        let logs = self.lock_logs()?;
        let log_info = json!({ "readings": logs.readings.info(), "ledger": logs.ledger.info() });
        let persisted_loss = [&logs.readings, &logs.ledger].iter().any(|log| {
            log.manifest()
                .segments
                .iter()
                .any(|s| s.state != "sealed" && s.accepted.is_none())
        });
        let mut losses_accepted = Vec::new();
        let mut accepted_at: Vec<(String, u64)> = Vec::new();
        for log in [&logs.readings, &logs.ledger] {
            for segment in &log.manifest().segments {
                let Some(accepted) = &segment.accepted else {
                    continue;
                };
                accepted_at.push((log.name.clone(), segment.start_seq));
                losses_accepted.push(json!({
                    "log": log.name,
                    "file": segment.file_name(),
                    "startSeq": segment.start_seq,
                    "endSeq": segment.end_seq,
                    "kind": accepted.kind,
                    "acceptedAt": accepted.at_ms,
                    "note": accepted.note,
                }));
            }
        }
        drop(logs);
        let db_bytes = fs::metadata(self.dir.join(REDB_FILE)).map(|m| m.len()).unwrap_or(0);
        let db_stats = match self.measured_stats() {
            Some(m) => {
                let mut redb = m["redb"].clone();
                redb["measuredAt"] = m["measuredAt"].clone();
                redb
            }
            None => json!({ "measuredAt": null }),
        };
        let (checkpoints, meta) = self.with_db(|db| {
            let read = db.begin_read()?;
            let table = read.open_table(db::CHECKPOINT)?;
            let mut checkpoints = serde_json::Map::new();
            for item in table.iter()? {
                let (k, v) = item?;
                let cp: Checkpoint = crate::msgpack::from_bytes(v.value())?;
                checkpoints.insert(
                    k.value().to_string(),
                    json!({
                        "lastSequence": cp.last_sequence_id,
                        "projectorVersion": cp.projector_schema_version,
                    }),
                );
            }
            let meta_table = read.open_table(db::META)?;
            let mut meta = serde_json::Map::new();
            for key in [
                "created_ms",
                "last_backup_ms",
                "last_share_backup_ms",
                "last_verify_ms",
                "last_compact_ms",
                "closed_through_day",
                "backfill",
            ] {
                if let Some(v) = meta_table.get(key)? {
                    meta.insert(
                        key.to_string(),
                        Json::String(String::from_utf8_lossy(v.value()).into_owned()),
                    );
                }
            }
            Ok((checkpoints, meta))
        })?;
        let accepted_here = |finding: &Finding| {
            accepted_at
                .iter()
                .any(|(log, at)| &finding.log == log && finding.start_seq == Some(*at))
        };
        let not_there: Vec<Finding> = self
            .files_not_there
            .lock()
            .unwrap()
            .iter()
            .filter(|finding| !accepted_here(finding))
            .cloned()
            .collect();
        let mut findings = self.findings.lock().unwrap().clone();
        merge_findings(&mut findings, not_there.iter().cloned());
        findings.retain(|finding| !accepted_here(finding));
        Ok(json!({
            "state": if persisted_loss || !not_there.is_empty() || findings.iter().any(|f| is_loss(&f.kind)) {
                "degraded"
            } else {
                "ready"
            },
            "storeSchemaVersion": db::STORE_SCHEMA_VERSION,
            "instanceId": self.instance_id,
            "openedAt": self.opened_ms,
            "cacheBytes": self.config.cache_bytes,
            "retentionDays": self.config.retention_days,
            "redbBytes": db_bytes,
            "redbStats": db_stats,
            "integrity": *self.integrity.lock().unwrap(),
            "logs": log_info,
            "checkpoints": checkpoints,
            "meta": meta,
            "findings": findings,
            "lossesAccepted": losses_accepted,
        }))
    }

    pub fn measured_stats(&self) -> Option<Json> {
        self.measured_stats.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn stats_due(&self, now: u64) -> bool {
        if self.stats_refreshing.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        match self.measured_stats() {
            Some(m) => now.saturating_sub(m["measuredAt"].as_u64().unwrap_or(0)) >= STATS_REFRESH_MS,
            None => true,
        }
    }

    pub fn refresh_stats(&self) -> Result<()> {
        use std::sync::atomic::Ordering;
        if self.stats_refreshing.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let measured = self.with_db(|db| {
            let txn = begin(db)?;
            let stats = txn.stats()?;
            let (revision_bytes, content_bytes) = {
                use redb::ReadableTableMetadata;
                let revisions = txn.open_table(crate::capture::REVISION)?;
                let contents = txn.open_table(crate::capture::CONTENT)?;
                (revisions.stats()?.stored_bytes(), contents.stats()?.stored_bytes())
            };
            let record = json!({
                "redb": {
                    "allocatedPages": stats.allocated_pages(),
                    "pageSize": stats.page_size(),
                    "storedBytes": stats.stored_bytes(),
                    "metadataBytes": stats.metadata_bytes(),
                    "fragmentedBytes": stats.fragmented_bytes(),
                },
                "capture": { "revisionBytes": revision_bytes, "contentBytes": content_bytes },
                "measuredAt": now_ms(),
            });
            db::set_meta(&txn, STATS_META, &record.to_string())?;
            txn.commit()?;
            Ok(record)
        });
        if let Ok(record) = &measured {
            *self.measured_stats.lock().unwrap_or_else(|p| p.into_inner()) = Some(record.clone());
        }
        self.stats_refreshing.store(false, Ordering::Release);
        measured.map(|_| ())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let _logs = self.lock_logs()?;
        self.with_db(|db| {
            let txn = begin(db)?;
            db::set_meta(&txn, key, value)?;
            txn.commit()?;
            Ok(())
        })
    }

    #[cfg(feature = "parity-fixtures")]
    fn drill_checkpoint(&self, point: &str) {
        let arm = self.dir.join(format!(".r3-pause-{point}"));
        if !arm.is_file() {
            return;
        }
        let _ = fs::write(arm.with_extension("ready"), point);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while arm.is_file() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        self.with_db(|db| {
            let read = db.begin_read()?;
            let table = read.open_table(db::META)?;
            Ok(table.get(key)?.map(|v| String::from_utf8_lossy(v.value()).into_owned()))
        })
    }

    pub fn seal_and_compress(&self, now: u64) -> Result<Json> {
        let _job = self.gate.job()?;
        let mut candidates = Vec::new();
        let mut noted = Vec::new();
        {
            let mut logs = self.lock_logs()?;
            for id in LogId::ALL {
                let log = logs.get(id);
                if let Some(active) = &log.manifest().active
                    && active.start_ms / DAY_MS < now / DAY_MS
                {
                    log.seal()?;
                }
                noted.extend(log.proven_losses());
                for c in log.compress_candidates() {
                    candidates.push((id, c));
                }
            }
        }
        #[cfg(feature = "parity-fixtures")]
        self.drill_checkpoint("maintain-sealed");
        merge_findings(&mut self.findings.lock().unwrap(), noted);
        let mut compressed = 0;
        for (id, (start, raw, sha)) in candidates {
            self.gate.ask()?;
            match Log::compress_file(&raw, &sha) {
                Ok((temp, bytes)) => {
                    let mut logs = self.lock_logs().inspect_err(|_| {
                        let _ = fs::remove_file(&temp);
                    })?;
                    logs.get(id).finish_compress(start, &temp, bytes)?;
                    compressed += 1;
                }
                Err(e) => {
                    let failed = Finding {
                        start_seq: Some(start),
                        ..finding(id.name(), "compress_failed", &e.message)
                    };
                    merge_findings(&mut self.findings.lock().unwrap(), [failed]);
                }
            }
        }
        Ok(json!({ "compressed": compressed }))
    }

    pub(crate) fn leaving_by_retention(&self, segments: &[SegmentEntry], now: u64, through: u64) -> Option<u64> {
        if self.config.retention_days == 0 {
            return None;
        }
        let cutoff = now.saturating_sub(self.config.retention_days * DAY_MS);
        let leaving = segments
            .iter()
            .take_while(|s| s.end_ms < cutoff && s.end_seq <= through);
        leaving.last().map(|s| s.start_seq)
    }

    pub(crate) fn day_close_waits_for(&self, now: u64) -> Result<Option<String>> {
        let filled_without = self.with_db(|db| readings_filled_without(&db.begin_read()?.open_table(db::META)?))?;
        if filled_without.is_empty() {
            return Ok(None);
        }
        let backed_up: Option<u64> = self.get_meta("backup_readings_seq")?.and_then(|v| v.parse().ok());
        let through = self.with_db(readings_consumed)?.min(backed_up.unwrap_or(0));
        let logs = self.lock_logs()?;
        let log = logs.peek(LogId::Readings);
        let segments = &log.manifest().segments;
        let Some(last) = segments
            .iter()
            .rfind(|s| filled_without.contains(&s.start_seq) && s.accepted.is_none())
        else {
            return Ok(None);
        };
        if self.leaving_by_retention(segments, now, through) < Some(last.start_seq) {
            return Ok(Some(last.file_name()));
        }
        Ok(log.retirement(last.start_seq, &|| self.gate.ask())?.waits_for)
    }

    pub fn accept_loss(&self, file: &str, note: &str) -> Result<Json> {
        let filled_without = self.with_db(|db| readings_filled_without(&db.begin_read()?.open_table(db::META)?))?;
        let mut logs = self.lock_logs()?;
        let log = logs.peek(LogId::Readings);
        let Some(entry) = log.segment_named(file) else {
            fail!("no_such_file", "{file} is not a readings file of this store");
        };
        if let Some(already) = &entry.accepted {
            return Ok(
                json!({ "file": file, "already": true, "acceptedAt": already.at_ms, "startSeq": entry.start_seq, "endSeq": entry.end_seq }),
            );
        }
        match entry.content(log.dir()) {
            Content::Gone => {}
            Content::NotNow(error) => fail!("held", "{file} is only held right now, not lost: {}", error.message),
            _ => fail!("not_lost", "{file} is here, not lost"),
        }
        if !filled_without.contains(&entry.start_seq) {
            fail!("not_lost", "nothing was read without {file}, so nothing is lost");
        }
        let accepted = Accepted {
            at_ms: now_ms(),
            kind: SEGMENT_MISSING.to_string(),
            note: note.to_string(),
        };
        let payload = json!({
            "log": "readings",
            "file": file,
            "start_seq": entry.start_seq,
            "end_seq": entry.end_seq,
            "kind": &accepted.kind,
            "atMs": accepted.at_ms,
            "note": &accepted.note,
        });
        let event = Event::new("store.loss_accepted", now_ms(), crate::msgpack::from_json(&payload)?);
        let (start, end) = (entry.start_seq, entry.end_seq);
        self.commit_locked(&mut logs, LogId::Ledger, |batch| batch.push(event).map(|_| ()))?;
        logs.get(LogId::Readings).accept(start, accepted.clone())?;
        Ok(
            json!({ "file": file, "startSeq": start, "endSeq": end, "acceptedAt": accepted.at_ms, "kind": accepted.kind }),
        )
    }

    pub fn verify(&self) -> Result<Json> {
        let mut found = Vec::new();
        {
            let mut logs = self.lock_logs()?;
            for id in LogId::ALL {
                found.append(&mut logs.get(id).verify_sealed(&|| self.gate.ask())?);
            }
        }
        let (damaged, not_there): (Vec<Finding>, Vec<Finding>) =
            found.iter().cloned().partition(|f| f.kind == SEGMENT_DEGRADED);
        self.disclose(damaged)?;
        let read_everything = not_there.is_empty();
        *self.files_not_there.lock().unwrap() = not_there;
        let checked_at = now_ms().to_string();
        self.set_meta("last_verify_try_ms", &checked_at)?;
        if read_everything {
            self.set_meta("last_verify_ms", &checked_at)?;
        }
        for known in self.findings.lock().unwrap().iter().filter(|f| is_loss(&f.kind)) {
            if !found.iter().any(|f| finding_key(f) == finding_key(known)) {
                found.push(known.clone());
            }
        }
        Ok(json!({ "findings": found }))
    }

    pub fn compact(&self) -> Result<bool> {
        let _logs = self.lock_logs()?;
        let mut guard = self.gate.database_alone()?;
        let Some(db) = guard.as_mut() else {
            fail!("closed", "the store is closed")
        };
        let used = {
            let txn = begin_alone(db)?;
            let stats = txn.stats()?;
            let bytes = stats.allocated_pages() * stats.page_size() as u64;
            txn.abort()?;
            bytes
        };
        if fs::metadata(self.dir.join(REDB_FILE))?.len() <= used * 2 {
            return Ok(false);
        }
        let mut done = false;
        for _ in 0..16 {
            self.gate.ask()?;
            if !db.compact().map_err(|e| Error::new("io", e.to_string()))? {
                break;
            }
            done = true;
        }
        drop(guard);
        drop(_logs);
        if done {
            self.write_seq.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        self.set_meta("last_compact_ms", &now_ms().to_string())?;
        Ok(done)
    }

    pub fn close_refusing_work(&self) -> Result<()> {
        self.gate.refuse();
        self.close()
    }

    pub fn close(&self) -> Result<()> {
        let mut closing = self.gate.close();
        let logs = &mut closing.logs;
        logs.readings.seal()?;
        logs.ledger.seal()?;
        let mut noted = logs.readings.proven_losses();
        noted.extend(logs.ledger.proven_losses());
        #[cfg(feature = "parity-fixtures")]
        self.drill_checkpoint("maintain-sealed");
        merge_findings(&mut self.findings.lock().unwrap(), noted);
        if let Some(db) = closing.database() {
            let txn = begin_alone(db)?;
            db::set_meta(&txn, "clean_shutdown", "true")?;
            let checkpoints = checkpoint_digest(&txn.open_table(db::CHECKPOINT)?)?;
            let mut recorded = serde_json::Map::new();
            for id in LogId::ALL {
                if let Some(fingerprint) = closing.logs.peek(id).verified_fingerprint() {
                    recorded.insert(id.name().to_string(), Json::String(fingerprint));
                }
            }
            let record =
                json!({ "logs": recorded, "checkpoints": checkpoints, "closedAt": now_ms(), "rule": VERIFIED_RULE });
            db::set_meta(&txn, VERIFIED_GENERATION_META, &record.to_string())?;
            txn.commit()?;
        }
        closing.finish();
        self.runs_history.lock().unwrap_or_else(|p| p.into_inner()).clear();
        Ok(())
    }

    pub fn backup(&self, roots: &[PathBuf], with_redb: bool, keep_daily: usize, keep_with_redb: usize) -> Result<Json> {
        let Some(primary) = roots.first() else {
            fail!("invalid", "no backup root")
        };
        let _job = self.gate.job()?;
        let id = format!("{}-{}", iso_compact(now_ms()), fsx::random_hex(2));
        let staging = Staging::new(primary, &id)?;
        let ask = || self.gate.ask();
        let mut files: Vec<Json> = Vec::new();
        let mut logs_json = serde_json::Map::new();
        let readings_sealed_through;
        {
            let logs = self.lock_logs()?;
            readings_sealed_through = logs
                .readings
                .manifest()
                .segments
                .iter()
                .map(|s| s.end_seq)
                .max()
                .unwrap_or(0);
            for log_id in LogId::ALL {
                let log = logs.peek(log_id);
                let pool = primary.join("pool").join(log_id.name());
                fsx::private_dir(&pool)?;
                let mut from_pool = std::collections::HashSet::new();
                for entry in &log.manifest().segments {
                    ask()?;
                    match entry.content(log.dir()) {
                        Content::AsSealed(_) => {}
                        Content::NotNow(cause) => match entry.content(&pool) {
                            Content::AsSealed(_) => {
                                from_pool.insert(entry.file_name());
                            }
                            _ => return Err(cause),
                        },
                        Content::Gone => fail!("backup_unverified", "live segment is missing"),
                        Content::Damaged(_) | Content::Undecodable(_) => {
                            fail!("backup_unverified", "live segment does not match its sealed hash")
                        }
                    }
                }
                let (sealed, active) = log.backup_files();
                let mut segments = Vec::new();
                for (name, path, _raw_sha, _) in sealed {
                    ask()?;
                    let dest = pool.join(&name);
                    let source = if from_pool.contains(&name) { &dest } else { &path };
                    let (source_sha, bytes) = fsx::sha256_file(source)?;
                    if dest.exists() {
                        if fsx::sha256_file(&dest)?.0 != source_sha {
                            fail!(
                                "backup_unverified",
                                "pooled segment differs; existing backup left intact"
                            );
                        }
                    } else {
                        fsx::copy_atomic(&path, &dest)?;
                    }
                    let rel = format!("pool/{}/{}", log_id.name(), name);
                    files.push(json!({ "path": rel, "sha256": source_sha, "bytes": bytes }));
                    segments.push(Json::String(name));
                }
                let manifest_name = format!("{}.manifest.v1.msgpack", log_id.name());
                let manifest_bytes = log.manifest_bytes()?;
                fsx::write_atomic(&staging.join(&manifest_name), &manifest_bytes)?;
                files.push(json!({ "path": format!("sets/{id}/{manifest_name}"), "sha256": fsx::sha256_hex(&manifest_bytes), "bytes": manifest_bytes.len() }));
                let mut active_json = Json::Null;
                if let Some((name, path, len)) = active {
                    let mut bytes = fs::read(&path)?;
                    bytes.truncate(len as usize);
                    let dest_name = format!("{}.{}", log_id.name(), name);
                    fsx::write_atomic(&staging.join(&dest_name), &bytes)?;
                    files.push(json!({ "path": format!("sets/{id}/{dest_name}"), "sha256": fsx::sha256_hex(&bytes), "bytes": bytes.len() }));
                    active_json = json!({ "name": name, "file": dest_name, "bytes": len });
                }
                logs_json.insert(log_id.name().into(), json!({ "manifest": manifest_name, "segments": segments, "active": active_json, "lastSequence": log.last_seq() }));
            }
            if with_redb {
                let mut guard = self.gate.database_alone()?;
                let db = guard.take();
                drop(db);
                #[cfg(feature = "parity-fixtures")]
                self.drill_checkpoint("backup-db-closed");
                let result = fsx::copy_atomic_while(&self.dir.join(REDB_FILE), &staging.join(REDB_FILE), &ask);
                let reopened = open_database(&self.dir.join(REDB_FILE), &self.config)
                    .map_err(|e| Error::new("db_unavailable", e.to_string()))?;
                *guard = Some(reopened);
                result?;
                let (sha, bytes) = fsx::sha256_file_while(&staging.join(REDB_FILE), &ask)?;
                files.push(json!({ "path": format!("sets/{id}/{REDB_FILE}"), "sha256": sha, "bytes": bytes }));
            }
        }
        let manifest = json!({
            "schema": "aac-store-backup@1",
            "id": id,
            "createdAt": now_ms(),
            "instanceId": self.instance_id,
            "storeSchemaVersion": db::STORE_SCHEMA_VERSION,
            "storeRelease": STORE_RELEASE,
            "withRedb": with_redb,
            "logs": logs_json,
            "files": files,
        });
        for file in manifest["files"].as_array().unwrap() {
            let rel = file["path"].as_str().unwrap();
            let path = if let Some(rest) = rel.strip_prefix(&format!("sets/{id}/")) {
                staging.join(rest)
            } else {
                primary.join(rel)
            };
            let (sha, _) = fsx::sha256_file_while(&path, &ask)?;
            if Some(sha.as_str()) != file["sha256"].as_str() {
                fail!("backup_unverified", "{rel} does not match its hash");
            }
        }
        fsx::write_atomic(
            &staging.join("backup.json"),
            serde_json::to_string_pretty(&manifest)?.as_bytes(),
        )?;
        ask()?;
        staging.publish(primary, &id)?;
        prune_backups(primary, keep_daily, keep_with_redb, &ask)?;

        let mut mirrors = Vec::new();
        for root in &roots[1..] {
            match mirror_backup(primary, root, &id, &manifest, &ask) {
                Ok(()) => {
                    prune_backups(root, keep_daily, keep_with_redb, &ask)?;
                    mirrors.push(json!({ "root": root.display().to_string(), "ok": true }));
                }
                Err(e) => {
                    ask()?;
                    mirrors.push(json!({ "root": root.display().to_string(), "ok": false, "error": e.to_string() }))
                }
            }
        }
        let event = Event::new(
            "store.backup_verified",
            now_ms(),
            crate::msgpack::from_json(&json!({
                "backup_id": id, "with_redb": with_redb, "files": manifest["files"].as_array().unwrap().len(),
                "mirrors": mirrors.iter().filter(|m| m["ok"] == true).count(),
            }))?,
        );
        self.commit(LogId::Ledger, |batch| batch.push(event).map(|_| ()))?;
        self.set_meta("last_backup_ms", &now_ms().to_string())?;
        self.set_meta("backup_readings_seq", &readings_sealed_through.to_string())?;
        if mirrors.iter().any(|m| m["ok"] == true) {
            self.set_meta("last_share_backup_ms", &now_ms().to_string())?;
        }
        let readings_last = manifest["logs"]["readings"]["segments"]
            .as_array()
            .map(|s| s.len())
            .unwrap_or(0);
        Ok(
            json!({ "id": id, "files": manifest["files"].as_array().unwrap().len(), "readingsSegments": readings_last, "mirrors": mirrors }),
        )
    }
}

pub struct Batch<'a> {
    pub txn: &'a WriteTransaction,
    log: &'a mut Log,
    log_id: LogId,
    engine: &'a Engine,
    checkpoints: Vec<(usize, Checkpoint)>,
    events: Vec<BufferedEvent>,
}

impl Batch<'_> {
    pub fn push(&mut self, event: Event) -> Result<u64> {
        self.push_event(event, false)
    }

    pub(crate) fn push_compact(&mut self, event: Event) -> Result<u64> {
        self.push_event(event, true)
    }

    fn push_event(&mut self, mut event: Event, compact: bool) -> Result<u64> {
        self.engine.gate.ask()?;
        if self.events.len() >= PROJECTOR_BATCH {
            fail!("too_large", "a batch holds at most {PROJECTOR_BATCH} events");
        }
        self.log.assign(&mut event)?;
        for (i, cp) in self.checkpoints.iter_mut() {
            let set_aside = self.engine.projectors[*i].apply(self.txn, self.log_id, &event)?;
            let ledgered = event.event_type == "store.integrity_detected";
            for f in &set_aside {
                keep_finding(self.txn, f, ledgered)?;
            }
            if !set_aside.is_empty() {
                merge_findings(&mut self.engine.findings.lock().unwrap(), set_aside);
            }
            cp.advance(event.sequence_id, &event.event_id);
        }
        let seq = event.sequence_id;
        self.events.push(if compact {
            BufferedEvent::Encoded(EncodedEvent::new(&event)?)
        } else {
            BufferedEvent::Decoded(event)
        });
        Ok(seq)
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

#[derive(Default)]
struct Checked {
    lost: Vec<usize>,
    findings: Vec<Finding>,
    read: Vec<LogId>,
    unanchored: Vec<LogId>,
}

const PROJECTION_MISSING: &str = "projection_missing_events";

fn ended_losses(log: &Log, now: &[Finding], saved: &[Finding]) -> Vec<Finding> {
    let losses = || saved.iter().filter(|f| f.log == log.name && is_loss(&f.kind));
    let file_is_whole = |loss: &Finding| {
        [SEGMENT_MISSING, SEGMENT_DEGRADED, SEGMENT_UNREADABLE].contains(&loss.kind.as_str())
            && log.is_whole(loss)
            && !now
                .iter()
                .any(|f| (&f.log, f.range()) == (&loss.log, loss.range()) && is_loss(&f.kind))
    };
    let has_ended = |loss: &&Finding| {
        let mut causes = losses()
            .filter(|f| f.kind != PROJECTION_MISSING && f.start_seq <= loss.end_seq && loss.start_seq <= f.end_seq)
            .peekable();
        match loss.end_seq {
            Some(end) if loss.kind == PROJECTION_MISSING => {
                causes.peek().is_some() && causes.all(file_is_whole) && log.holds(end)
            }
            _ => file_is_whole(loss),
        }
    };
    losses().filter(has_ended).cloned().collect()
}

pub(crate) fn readings_consumed(db: &Db<'_>) -> Result<u64> {
    let read = db.begin_read()?;
    let table = read.open_table(db::CHECKPOINT)?;
    let mut consumed = u64::MAX;
    for name in ["usage/readings", "activity/readings"] {
        consumed = consumed.min(db::read_checkpoint(&table, name)?.map_or(0, |cp| cp.last_sequence_id));
    }
    Ok(consumed)
}

fn readings_that_may_return(findings: &[Finding]) -> impl Iterator<Item = u64> {
    let may_return = |f: &&Finding| f.log == LogId::Readings.name() && f.ends_when_the_file_is_back();
    findings.iter().filter(may_return).filter_map(|f| f.start_seq)
}

fn readings_filled_without(meta: &impl ReadableTable<&'static str, &'static [u8]>) -> Result<BTreeSet<u64>> {
    match meta.get(FILLED_WITHOUT_META)? {
        Some(starts) => Ok(serde_json::from_slice(starts.value())?),
        None => Ok(BTreeSet::new()),
    }
}

fn write_filled_without(txn: &WriteTransaction, starts: &BTreeSet<u64>) -> Result<()> {
    if readings_filled_without(&txn.open_table(db::META)?)? != *starts {
        db::set_meta(txn, FILLED_WITHOUT_META, &serde_json::to_string(starts)?)?;
    }
    Ok(())
}

pub(crate) fn forget_findings(txn: &WriteTransaction, cleared: &Json) -> Result<()> {
    let mut table = txn.open_table(db::FINDING)?;
    for finding in cleared["findings"].as_array().into_iter().flatten() {
        table.remove(finding_key(&finding_from_json(finding)).as_str())?;
    }
    Ok(())
}

pub fn is_loss(kind: &str) -> bool {
    kind.contains("degraded") || kind.contains("missing") || kind == "segment_unreadable"
}

pub fn finding(log: &str, kind: &str, detail: &str) -> Finding {
    Finding {
        log: log.into(),
        kind: kind.into(),
        detail: detail.into(),
        start_seq: None,
        end_seq: None,
    }
}

fn finding_key(f: &Finding) -> String {
    format!(
        "{}:{}:{}:{}",
        f.log,
        f.kind,
        f.start_seq.unwrap_or(0),
        f.end_seq.unwrap_or(0)
    )
}

fn keep_finding(txn: &WriteTransaction, f: &Finding, ledgered: bool) -> Result<()> {
    let key = finding_key(f);
    let mut table = txn.open_table(db::FINDING)?;
    let already = table
        .get(key.as_str())?
        .and_then(|v| crate::msgpack::from_bytes::<Json>(v.value()).ok())
        .is_some_and(|v| v["ledgered"] == true);
    let value = json!({ "finding": serde_json::to_value(f)?, "ledgered": ledgered || already });
    table.insert(
        key.as_str(),
        crate::msgpack::encode(&crate::msgpack::from_json(&value)?)?.as_slice(),
    )?;
    Ok(())
}

fn kept_findings(db: &Db<'_>) -> Result<Vec<(Finding, bool)>> {
    let read = db.begin_read()?;
    let table = read.open_table(db::FINDING)?;
    let mut out = Vec::new();
    for item in table.iter()? {
        let (_, v) = item?;
        let value: Json = crate::msgpack::from_bytes(v.value())?;
        out.push((finding_from_json(&value["finding"]), value["ledgered"] == true));
    }
    Ok(out)
}

pub fn finding_from_json(v: &Json) -> Finding {
    Finding {
        log: v["log"].as_str().unwrap_or_default().to_string(),
        kind: v["kind"].as_str().unwrap_or_default().to_string(),
        detail: v["detail"].as_str().unwrap_or_default().to_string(),
        start_seq: v["start_seq"].as_u64(),
        end_seq: v["end_seq"].as_u64(),
    }
}

fn merge_findings(into: &mut Vec<Finding>, more: impl IntoIterator<Item = Finding>) {
    for f in more {
        let key = finding_key(&f);
        if !into.iter().any(|g| finding_key(g) == key) {
            into.push(f);
        }
    }
}

fn quarantine(dir: &Path, path: &Path, reason: &str) -> Result<()> {
    let parent = dir.join("quarantine");
    fsx::private_dir(&parent)?;
    let base = format!("{}-{reason}", iso_compact(now_ms()));
    let mut attempt = 0u32;
    let target = loop {
        let name = if attempt == 0 {
            base.clone()
        } else {
            format!("{base}-{attempt}-{}", fsx::random_hex(4))
        };
        let candidate = parent.join(name);
        match fs::create_dir(&candidate) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
                }
                break candidate;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                attempt += 1;
                if attempt >= 100 {
                    return Err(e.into());
                }
            }
            Err(e) => return Err(e.into()),
        }
    };
    if path.exists() {
        fs::rename(path, target.join(path.file_name().unwrap()))?;
    }
    fsx::sync_dir(dir)
}

fn read_instance_file(dir: &Path) -> Result<Option<String>> {
    match fs::read_to_string(dir.join("log").join("instance-id")) {
        Ok(s) if s.trim().len() == 32 => Ok(Some(s.trim().to_string())),
        _ => Ok(None),
    }
}

fn write_instance_file(dir: &Path, id: &str) -> Result<()> {
    fsx::private_dir(&dir.join("log"))?;
    let path = dir.join("log").join("instance-id");
    if fs::read_to_string(&path).map(|s| s.trim() == id).unwrap_or(false) {
        return Ok(());
    }
    fsx::write_atomic(&path, id.as_bytes())
}

pub fn iso_compact(ms: u64) -> String {
    let secs = ms / 1000;
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

struct Staging(PathBuf);

impl Staging {
    fn new(root: &Path, id: &str) -> Result<Self> {
        fsx::private_dir(&root.join("sets"))?;
        let staging = Self(root.join("sets").join(format!(".{id}.partial")));
        fsx::private_dir(&staging.0)?;
        Ok(staging)
    }

    fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }

    fn publish(self, root: &Path, id: &str) -> Result<()> {
        fs::rename(&self.0, root.join("sets").join(id))?;
        fsx::sync_dir(&root.join("sets"))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mirror_backup(primary: &Path, root: &Path, id: &str, manifest: &Json, ask: Ask<'_>) -> Result<()> {
    let staging = Staging::new(root, id)?;
    for file in manifest["files"].as_array().unwrap() {
        let rel = file["path"].as_str().unwrap();
        let sha = file["sha256"].as_str().unwrap();
        if !backup_rel_ok(rel, id) {
            fail!("invalid", "a backup file path is outside the backup");
        }
        let (source, dest) = if let Some(rest) = rel.strip_prefix(&format!("sets/{id}/")) {
            (primary.join("sets").join(id).join(rest), staging.join(rest))
        } else {
            (primary.join(rel), root.join(rel))
        };
        if let Some(parent) = dest.parent() {
            fsx::private_dir(parent)?;
        }
        ask()?;
        let present = dest.exists()
            && match fsx::sha256_file_while(&dest, ask) {
                Ok((held, _)) => held == sha,
                Err(_) => {
                    ask()?;
                    false
                }
            };
        if !present {
            if dest.exists() {
                fail!(
                    "backup_unverified",
                    "mirror segment differs; existing backup left intact"
                );
            }
            fsx::copy_atomic_while(&source, &dest, ask)?;
            if fsx::sha256_file_while(&dest, ask)?.0 != sha {
                fail!("backup_unverified", "mirror copy of {rel} does not match");
            }
        }
    }
    fsx::copy_atomic(
        &primary.join("sets").join(id).join("backup.json"),
        &staging.join("backup.json"),
    )?;
    ask()?;
    staging.publish(root, id)
}

fn prune_backups(root: &Path, keep_daily: usize, keep_with_redb: usize, ask: Ask<'_>) -> Result<()> {
    let dir = root.join("sets");
    let mut backups: Vec<(String, Json)> = Vec::new();
    for entry in fs::read_dir(&dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        ask()?;
        if name.starts_with('.') {
            if name.ends_with(".partial") {
                let _ = fs::remove_dir_all(entry.path());
            }
            continue;
        }
        if let Ok(text) = fs::read_to_string(entry.path().join("backup.json"))
            && let Ok(json) = serde_json::from_str::<Json>(&text)
        {
            backups.push((name, json));
        }
    }
    backups.sort_by(|a, b| b.0.cmp(&a.0));
    let mut keep = std::collections::HashSet::new();
    for (name, _) in backups.iter().take(keep_daily) {
        keep.insert(name.clone());
    }
    for (name, _) in backups
        .iter()
        .filter(|(_, j)| j["withRedb"] == true)
        .take(keep_with_redb)
    {
        keep.insert(name.clone());
    }
    let mut referenced = std::collections::HashSet::new();
    for (name, json) in &backups {
        if keep.contains(name) {
            for file in json["files"].as_array().into_iter().flatten() {
                if let Some(path) = file["path"].as_str() {
                    referenced.insert(path.to_string());
                }
            }
        } else {
            ask()?;
            fs::remove_dir_all(dir.join(name))?;
        }
    }
    for log in ["readings", "ledger"] {
        let pool = root.join("pool").join(log);
        if let Ok(entries) = fs::read_dir(&pool) {
            for entry in entries.flatten() {
                let rel = format!("pool/{log}/{}", entry.file_name().to_string_lossy());
                if !referenced.contains(&rel) {
                    ask()?;
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
    Ok(())
}

fn backup_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

fn backup_rel_ok(rel: &str, id: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    match parts.as_slice() {
        ["pool", log, name] => ["readings", "ledger"].contains(log) && backup_name_ok(name),
        ["sets", set, name] => *set == id && backup_name_ok(name),
        _ => false,
    }
}

fn plain_file_under(root: &Path, path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    let mut at = path.parent();
    while let Some(dir) = at {
        if dir == root {
            break;
        }
        match fs::symlink_metadata(dir) {
            Ok(m) if m.file_type().is_dir() => at = dir.parent(),
            _ => return false,
        }
    }
    match (fs::canonicalize(root), fs::canonicalize(path)) {
        (Ok(r), Ok(f)) => f.starts_with(r),
        _ => false,
    }
}

struct RestorePlan {
    id: String,
    instance: Option<String>,
    copies: Vec<(PathBuf, PathBuf, String)>,
}

fn plan_restore(backup_dir: &Path) -> Result<RestorePlan> {
    let refuse = |why: &str| -> Result<RestorePlan> { fail!("invalid", "the backup manifest {why}") };
    let text = fs::read_to_string(backup_dir.join("backup.json"))?;
    let manifest: Json = serde_json::from_str(&text)?;
    if manifest["schema"] != "aac-store-backup@1" {
        fail!("invalid", "not an AAC store backup");
    }
    if manifest["storeSchemaVersion"].as_u64().unwrap_or(u64::MAX) > db::STORE_SCHEMA_VERSION {
        fail!("newer_store", "the backup is from a newer store");
    }
    match manifest["storeRelease"].as_u64() {
        Some(n) if n == STORE_RELEASE as u64 => {}
        Some(n) if n > STORE_RELEASE as u64 => fail!("newer_store", "the backup is from a newer store"),
        _ => fail!("unreleased_store", "{UNRELEASED}"),
    }
    let Some(id) = manifest["id"].as_str().filter(|id| backup_name_ok(id)) else {
        return refuse("has an invalid id");
    };
    let sets = backup_dir.parent();
    if backup_dir.file_name().and_then(|n| n.to_str()) != Some(id)
        || sets.and_then(|p| p.file_name()).and_then(|n| n.to_str()) != Some("sets")
    {
        return refuse("does not match its folder");
    }
    let root = sets.and_then(|p| p.parent()).unwrap().to_path_buf();
    let instance = match &manifest["instanceId"] {
        Json::Null => None,
        Json::String(v) if v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()) => Some(v.clone()),
        _ => return refuse("has an invalid instance id"),
    };
    let mut hashes: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for file in manifest["files"].as_array().into_iter().flatten() {
        let (Some(rel), Some(sha)) = (file["path"].as_str(), file["sha256"].as_str()) else {
            return refuse("lists a file without a path or a hash");
        };
        if !backup_rel_ok(rel, id) || sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return refuse("lists a file outside the backup");
        }
        hashes.insert(rel.to_string(), sha.to_ascii_lowercase());
    }
    let mut copies = Vec::new();
    let mut want = |rel: String, dest: PathBuf| -> Result<()> {
        let Some(sha) = hashes.get(&rel) else {
            fail!(
                "invalid",
                "the backup manifest restores a file it does not list with a hash"
            );
        };
        copies.push((
            root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)),
            dest,
            sha.clone(),
        ));
        Ok(())
    };
    for log in ["readings", "ledger"] {
        let info = &manifest["logs"][log];
        let log_dir = PathBuf::from("log").join(log);
        for seg in info["segments"].as_array().into_iter().flatten() {
            let Some(name) = seg.as_str().filter(|n| backup_name_ok(n) && n.starts_with("seg-")) else {
                return refuse("names an invalid segment");
            };
            want(format!("pool/{log}/{name}"), log_dir.join(name))?;
        }
        let Some(name) = info["manifest"].as_str().filter(|n| backup_name_ok(n)) else {
            return refuse("names an invalid log manifest");
        };
        want(format!("sets/{id}/{name}"), log_dir.join("manifest.v1.msgpack"))?;
        match &info["active"] {
            Json::Null => {}
            Json::Object(active) => {
                let file = active
                    .get("file")
                    .and_then(|v| v.as_str())
                    .filter(|n| backup_name_ok(n));
                let name = active
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|n| backup_name_ok(n) && n.starts_with("seg-") && n.ends_with(".active"));
                let (Some(file), Some(name)) = (file, name) else {
                    return refuse("names an invalid active segment");
                };
                want(format!("sets/{id}/{file}"), log_dir.join(name))?;
            }
            _ => return refuse("names an invalid active segment"),
        }
    }
    match &manifest["withRedb"] {
        Json::Bool(true) => want(format!("sets/{id}/{REDB_FILE}"), PathBuf::from(REDB_FILE))?,
        Json::Bool(false) => {}
        _ => return refuse("has an invalid redb flag"),
    }
    for (source, _, _) in &copies {
        if !plain_file_under(&root, source) {
            return refuse("restores a file that is missing, a link, or outside the backup");
        }
    }
    Ok(RestorePlan {
        id: id.to_string(),
        instance,
        copies,
    })
}

pub fn restore(dir: &Path, backup_dir: &Path) -> Result<Json> {
    let plan = plan_restore(backup_dir)?;
    for (source, _, sha) in &plan.copies {
        let (actual, _) = fsx::sha256_file(source)?;
        if actual != *sha {
            fail!("backup_unverified", "a backup file does not match its hash");
        }
    }
    fsx::private_dir(dir)?;
    let _lock = fsx::lock_store(dir)?;
    admit_release(dir, true)?;
    finish_restore(dir)?;
    fsx::private_dir(&dir.join("tmp"))?;
    let staging = dir
        .join("tmp")
        .join(format!("{RESTORE_STAGING_PREFIX}{}", fsx::random_hex(8)));
    fs::create_dir(&staging)?;
    for (source, dest, sha) in &plan.copies {
        let target = staging.join(dest);
        if let Some(parent) = target.parent() {
            fsx::private_dir(parent)?;
        }
        fsx::copy_atomic(source, &target)?;
        if fsx::sha256_file(&target)?.0 != *sha {
            fs::remove_dir_all(&staging)?;
            fail!("backup_unverified", "a backup file changed while it was copied");
        }
    }
    for log in ["readings", "ledger"] {
        fsx::private_dir(&staging.join("log").join(log))?;
    }
    if let Some(instance) = &plan.instance {
        fsx::write_atomic(&staging.join("log").join("instance-id"), instance.as_bytes())?;
    }
    let quarantine_dir =
        dir.join("quarantine")
            .join(format!("{}-pre-restore-{}", iso_compact(now_ms()), fsx::random_hex(2)));
    let intent = json!({ "staging": staging.display().to_string(), "quarantine": quarantine_dir.display().to_string(), "backup": plan.id });
    fsx::write_atomic(&dir.join(RESTORE_INTENT), intent.to_string().as_bytes())?;
    finish_restore(dir)?;
    Ok(json!({ "restored": plan.id, "quarantine": quarantine_dir.display().to_string() }))
}

fn finish_restore(dir: &Path) -> Result<()> {
    let intent_path = dir.join(RESTORE_INTENT);
    let Ok(text) = fs::read_to_string(&intent_path) else {
        return Ok(());
    };
    let intent: Json = serde_json::from_str(&text)?;
    let staging = PathBuf::from(intent["staging"].as_str().unwrap_or_default());
    let quarantine_dir = PathBuf::from(intent["quarantine"].as_str().unwrap_or_default());
    let inside = |path: &Path, parent: &str, prefix: &str| {
        path.parent() == Some(dir.join(parent).as_path())
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && backup_name_ok(n))
    };
    if !inside(&staging, "tmp", RESTORE_STAGING_PREFIX) || !inside(&quarantine_dir, "quarantine", "") {
        fail!("invalid", "the restore intent names folders outside the store");
    }
    fsx::private_dir(&quarantine_dir)?;
    if staging.join("log").exists() {
        if dir.join("log").exists() {
            fs::rename(dir.join("log"), quarantine_dir.join("log"))?;
        }
        fs::rename(staging.join("log"), dir.join("log"))?;
    }
    if dir.join(REDB_FILE).exists() && !quarantine_dir.join(REDB_FILE).exists() {
        fs::rename(dir.join(REDB_FILE), quarantine_dir.join(REDB_FILE))?;
    }
    if staging.join(REDB_FILE).exists() {
        fs::rename(staging.join(REDB_FILE), dir.join(REDB_FILE))?;
    }
    fsx::sync_dir(dir)?;
    let _ = fs::remove_dir_all(&staging);
    fs::remove_file(&intent_path)?;
    fsx::sync_dir(dir)
}
