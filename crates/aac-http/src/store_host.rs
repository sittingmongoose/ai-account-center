use aac_store::engine::Engine;
use aac_store::ops::{self, Slot};
use aac_views::decline::Decline;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;

const STORE_PERMITS: usize = 4;
#[cfg(unix)]
pub(crate) const STORE_INPUT_CAP: usize = 16 * 1024 * 1024;

const MINUTE_MS: u64 = 60_000;
const DAY_MS: u64 = 86_400_000;
const FIRST_PASS_MS: u64 = 3 * MINUTE_MS;
const MAINTAIN_EVERY_MS: u64 = 15 * MINUTE_MS;
const BACKUP_EVERY_MS: u64 = DAY_MS;
const REDB_BACKUP_EVERY_MS: u64 = 7 * DAY_MS;
const VERIFY_EVERY_MS: u64 = 7 * DAY_MS;
const VERIFY_AGAIN_MS: u64 = DAY_MS;
const READY_WAIT: Duration = Duration::from_secs(2);
const CLOSE_BUDGET: Duration = Duration::from_secs(20);
const STORE_CLOSE_RESERVE: Duration = Duration::from_millis(700);
const CLOSE_POLL: Duration = Duration::from_millis(10);
const BOOT_LOCK_WINDOW: Duration = Duration::from_secs(10);
const BOOT_LOCK_RETRY: Duration = Duration::from_millis(100);
const OPEN_RETRY_EVERY: Duration = Duration::from_secs(3);
const OPEN_RETRY_REST: u32 = 9;

/// The boot's store config, resolved once by TS at start: the open arguments it would have
/// given the NAPI module, plus the backup job's share inputs. Absent in the boot JSON, the
/// store stays in the TS process exactly as before.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoreBoot {
    /// The Node module's compiled identity: checked before opening or migrating any files.
    #[serde(default)]
    pub binding_identity: Value,
    /// `<ccsDir>/store`, checked in `Boot::validate`.
    pub dir: PathBuf,
    /// `OpenArgs.retentionDays` (TS's raw-retention constant).
    pub retention_days: u64,
    /// `OpenArgs.cacheBytes`, when `AAC_STORE_CACHE_MB` named one.
    #[serde(default)]
    pub cache_bytes: Option<usize>,
    /// `OpenArgs.activityRetentionDays`, the opt-in Analytics retention.
    #[serde(default)]
    pub activity_retention_days: Option<u64>,
    /// The agent-usage snapshot folder the share backup derives from, when set.
    #[serde(default)]
    pub snapshot_directory: Option<PathBuf>,
    /// `AAC_STORE_SHARE_BACKUP_DIR` as a folder, when it named one.
    #[serde(default)]
    pub share_backup_dir: Option<PathBuf>,
    /// `AAC_STORE_SHARE_BACKUP_DIR=off`: no share copy, and no derivation either.
    #[serde(default)]
    pub share_backup_off: bool,
}

impl StoreBoot {
    pub(crate) fn for_public(root: &std::path::Path) -> Option<Self> {
        if disabled_for_public(root) {
            return None;
        }
        let positive = |name| {
            let value = std::env::var(name).ok()?.trim().parse::<f64>().ok()?;
            (value.is_finite() && value > 0.0).then_some(value.round() as u64)
        };
        let share = std::env::var("AAC_STORE_SHARE_BACKUP_DIR").unwrap_or_default();
        let share = share.trim();
        let share_backup_off = share.eq_ignore_ascii_case("off");
        Some(Self {
            binding_identity: aac_store::build_identity(),
            dir: root.join("store"),
            retention_days: 0,
            cache_bytes: positive("AAC_STORE_CACHE_MB")
                .and_then(|mb| usize::try_from(mb).ok()?.checked_mul(1024 * 1024)),
            activity_retention_days: positive("AAC_ANALYTICS_RETENTION_DAYS"),
            snapshot_directory: crate::registered::snapshot_settings(root)
                .map(|settings| settings.directory.into()),
            share_backup_dir: (!share.is_empty() && !share_backup_off)
                .then(|| std::path::absolute(share).ok())
                .flatten(),
            share_backup_off,
        })
    }

    fn open_args(&self) -> String {
        let mut args = json!({
            "dir": self.dir.to_string_lossy(),
            "retentionDays": self.retention_days,
        });
        if let Some(bytes) = self.cache_bytes {
            args["cacheBytes"] = json!(bytes);
        }
        if let Some(days) = self.activity_retention_days {
            args["activityRetentionDays"] = json!(days);
        }
        args.to_string()
    }

    fn share_root(&self, instance_id: &str) -> Option<PathBuf> {
        if let Some(dir) = &self.share_backup_dir {
            return Some(dir.clone());
        }
        if self.share_backup_off {
            return None;
        }
        let snapshot = self.snapshot_directory.as_ref()?;
        if instance_id.len() != 32
            || !instance_id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return None;
        }
        let project = snapshot.parent()?.join("share").join("ai-account-center");
        if !project.is_dir() {
            return None;
        }
        Some(project.join("store-backups").join(instance_id))
    }
}

pub(crate) fn disabled() -> bool {
    std::env::var("AAC_STORE").is_ok_and(|value| value.trim().eq_ignore_ascii_case("off"))
}

pub(crate) fn disabled_for_public(root: &std::path::Path) -> bool {
    if disabled() {
        return true;
    }
    if let Ok(value) = std::env::var("AAC_RUST_STORE") {
        return value != "on";
    }
    use aac_files::read::{Ancestors, Read, ReadPolicy, read};
    let policy = ReadPolicy::capped(4 * 1024 * 1024).ancestors(Ancestors::NoLinkBelow(root));
    let Read::Bytes(bytes, _) = read(&root.join("config.yaml"), &policy) else {
        return false;
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| aac_config::split_active(text).ok())
        .is_some_and(|(config, _)| {
            config["rustService"]
                .get("store")
                .is_some_and(|value| value != "on")
        })
}

#[derive(Clone)]
struct JobFailure {
    seq: u64,
    code: Option<String>,
    ms: u64,
    persisted: bool,
}

#[derive(Default)]
struct Jobs {
    passes: u64,
    last_pass_ms: Option<u64>,
    last_error: Option<String>,
    last_error_record: Option<JobFailure>,
    last_share_record: Option<JobFailure>,
    known_error_seq: u64,
    known_share_seq: u64,
}

struct State {
    ready: bool,
    boot_error: Option<String>,
    instance: String,
    jobs: Jobs,
}

enum OpenAttempt {
    Opened,
    NotYet(String),
    Failed(String),
    Closed,
}

struct OpenRetry {
    thread: std::thread::JoinHandle<()>,
    ended: std::sync::mpsc::Receiver<()>,
}

pub(crate) fn unhurried_stop() -> std::time::Instant {
    std::time::Instant::now() + CLOSE_BUDGET
}

fn work_ends(stop_by: std::time::Instant) -> std::time::Instant {
    stop_by
        .checked_sub(STORE_CLOSE_RESERVE)
        .unwrap_or_else(std::time::Instant::now)
}

#[cfg(unix)]
pub(crate) async fn until_store_close<T>(
    stop_by: &tokio::sync::watch::Receiver<Option<std::time::Instant>>,
    work: impl Future<Output = T>,
) -> Option<T> {
    let mut stop_by = stop_by.clone();
    let close_is_due = async move {
        let stop_by = match stop_by.wait_for(Option::is_some).await {
            Ok(stop_by) => *stop_by,
            Err(_) => None,
        };
        match stop_by {
            Some(stop_by) => tokio::time::sleep_until(work_ends(stop_by).into()).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        done = work => Some(done),
        () = close_is_due => None,
    }
}

fn retry_delay(elapsed: Duration, attempt_took: Duration) -> Duration {
    let pause = if elapsed < BOOT_LOCK_WINDOW {
        BOOT_LOCK_RETRY
    } else {
        OPEN_RETRY_EVERY
    };
    pause.max(attempt_took * OPEN_RETRY_REST)
}

type AcceptedReceiptsReply = Result<(u64, u64, Vec<aac_store::runs::AcceptedReceipt>), String>;

enum StoreCall {
    Json {
        method: String,
        args: String,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    RunsHistory {
        reply: tokio::sync::oneshot::Sender<
            Result<(u64, Arc<aac_store::runs::ResolvedHistory>), String>,
        >,
    },
    ScoreboardRead {
        filter: aac_store::scoreboard_agg::ScoreboardFilter,
        extra_problems: Vec<(String, Option<i64>)>,
        safe_paths: std::collections::HashMap<String, String>,
        reply:
            tokio::sync::oneshot::Sender<Result<aac_store::scoreboard_agg::ScoreboardRead, String>>,
    },
    AcceptedReceipts {
        reply: tokio::sync::oneshot::Sender<AcceptedReceiptsReply>,
    },
}

pub(crate) struct StoreHost {
    boot: StoreBoot,
    slot: Slot,
    sender: mpsc::Sender<StoreCall>,
    queue: Arc<Mutex<mpsc::Receiver<StoreCall>>>,
    state: Mutex<State>,
    ready_changed: Condvar,
    stats_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    open_retry: Mutex<Option<OpenRetry>>,
    closed: AtomicBool,
    retiring: Mutex<Option<Arc<Engine>>>,
}

fn meta_ms(value: Option<String>) -> i64 {
    value
        .as_deref()
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or(0)
}

fn host_instance() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("{}-{started:x}-{count:x}", std::process::id())
}

impl StoreHost {
    #[cfg(all(test, windows))]
    pub(crate) fn boot_for_test(&self) -> &StoreBoot {
        &self.boot
    }

    pub(crate) fn new(boot: StoreBoot) -> Arc<Self> {
        let (sender, receiver) = mpsc::channel();
        let host = Arc::new(Self {
            boot,
            slot: Slot::new(None),
            sender,
            queue: Arc::new(Mutex::new(receiver)),
            state: Mutex::new(State {
                ready: false,
                boot_error: None,
                instance: host_instance(),
                jobs: Jobs::default(),
            }),
            ready_changed: Condvar::new(),
            stats_thread: Mutex::new(None),
            open_retry: Mutex::new(None),
            closed: AtomicBool::new(false),
            retiring: Mutex::new(None),
        });
        if let Some(root) = host.boot.dir.parent() {
            crate::analytics_storage::attach(root, &host);
        }
        for _ in 0..STORE_PERMITS {
            let queue = Arc::clone(&host.queue);
            let weak = Arc::downgrade(&host);
            let spawned = std::thread::Builder::new()
                .name("aac-store".to_string())
                .spawn(move || {
                    loop {
                        let call = {
                            let guard = queue.lock().unwrap_or_else(|p| p.into_inner());
                            match guard.recv() {
                                Ok(call) => call,
                                Err(_) => return,
                            }
                        };
                        let Some(host) = weak.upgrade() else { return };
                        match call {
                            StoreCall::Json {
                                method,
                                args,
                                reply,
                            } => {
                                let result = host.call_blocking(&method, &args);
                                let _ = reply.send(result);
                            }
                            StoreCall::RunsHistory { reply } => {
                                let result = host.runs_history_blocking();
                                let _ = reply.send(result);
                            }
                            StoreCall::ScoreboardRead {
                                filter,
                                extra_problems,
                                safe_paths,
                                reply,
                            } => {
                                let result = host.scoreboard_read_blocking(
                                    &filter,
                                    &extra_problems,
                                    &safe_paths,
                                );
                                let _ = reply.send(result);
                            }
                            StoreCall::AcceptedReceipts { reply } => {
                                let result = host.accepted_receipts_blocking();
                                let _ = reply.send(result);
                            }
                        }
                    }
                });
            if spawned.is_err() {
                tracing::warn!(target: "aac_http", "store host could not start a worker thread");
            }
        }
        host
    }

    pub(crate) fn open_at_boot(self: &Arc<Self>) {
        let started = std::time::Instant::now();
        let (retry, error) = match self.attempt_open_at_boot() {
            OpenAttempt::Opened => (false, None),
            OpenAttempt::NotYet(error) => (true, Some(error)),
            OpenAttempt::Failed(error) => (false, Some(error)),
            OpenAttempt::Closed => return,
        };
        self.publish_boot_open(error);
        if retry {
            self.keep_opening_store(started.elapsed());
        }
    }

    fn attempt_open_at_boot(&self) -> OpenAttempt {
        if self.engine().is_some() {
            return OpenAttempt::Opened;
        }
        if self.closed.load(Ordering::Acquire) {
            return OpenAttempt::Closed;
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ops::open_slot(&self.slot, &self.boot.open_args()).map(|_| ())
        }));
        let attempt = match outcome {
            Ok(Ok(())) => OpenAttempt::Opened,
            Ok(Err(error)) if ["lock_held", aac_store::log::UNREADABLE].contains(&error.code) => {
                OpenAttempt::NotYet(error.to_string())
            }
            Ok(Err(error)) => OpenAttempt::Failed(error.to_string()),
            Err(_) => OpenAttempt::Failed("panic: the store stopped this call".to_string()),
        };
        if self.closed.load(Ordering::Acquire)
            && let Some(engine) = self.slot.take()
        {
            let _ = engine.close();
            return OpenAttempt::Closed;
        }
        attempt
    }

    fn boot_error(&self) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.boot_error.clone()
    }

    fn publish_boot_open(&self, error: Option<String>) {
        let (error_seq, share_seq) = if error.is_none() {
            self.engine()
                .as_ref()
                .map(|engine| {
                    (
                        persisted_failure_seq(engine, "ts:host_job_last_error"),
                        persisted_failure_seq(engine, "ts:host_job_last_share_failure"),
                    )
                })
                .unwrap_or((0, 0))
        } else {
            (0, 0)
        };
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.ready = true;
        state.boot_error = error.clone();
        state.jobs.known_error_seq = state.jobs.known_error_seq.max(error_seq);
        state.jobs.known_share_seq = state.jobs.known_share_seq.max(share_seq);
        drop(state);
        self.ready_changed.notify_all();
        if let Some(error) = &error {
            tracing::warn!(target: "aac_http", "store host open failed: {error}");
        }
    }

    fn keep_opening_store(self: &Arc<Self>, mut attempt_took: Duration) {
        let weak = Arc::downgrade(self);
        let (running, ended) = std::sync::mpsc::channel::<()>();
        let spawned = std::thread::Builder::new()
            .name("aac-store-open".to_string())
            .spawn(move || {
                let _running = running;
                let started = std::time::Instant::now();
                loop {
                    std::thread::park_timeout(retry_delay(started.elapsed(), attempt_took));
                    let Some(host) = weak.upgrade() else { return };
                    let attempted = std::time::Instant::now();
                    let attempt = host.attempt_open_at_boot();
                    attempt_took = attempted.elapsed();
                    match attempt {
                        OpenAttempt::NotYet(error) => {
                            if host.boot_error().as_ref() != Some(&error) {
                                host.publish_boot_open(Some(error));
                            }
                        }
                        OpenAttempt::Opened => {
                            host.publish_boot_open(None);
                            return;
                        }
                        OpenAttempt::Failed(error) => {
                            host.publish_boot_open(Some(error));
                            return;
                        }
                        OpenAttempt::Closed => return,
                    }
                }
            });
        match spawned {
            Ok(thread) => {
                *self.open_retry.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(OpenRetry { thread, ended });
            }
            Err(_) => {
                tracing::warn!(target: "aac_http", "store host could not start its open retry");
            }
        }
    }

    fn stop_open_retry(&self, until: std::time::Instant) -> Result<(), String> {
        self.closed.store(true, Ordering::Release);
        let mut held = self.open_retry.lock().unwrap_or_else(|p| p.into_inner());
        let Some(retry) = held.as_ref() else {
            return Ok(());
        };
        retry.thread.thread().unpark();
        let left = until.saturating_duration_since(std::time::Instant::now());
        if retry.ended.recv_timeout(left) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            return Err("timeout: the store is still opening".to_string());
        }
        if held
            .take()
            .is_some_and(|retry| retry.thread.join().is_err())
        {
            tracing::warn!(target: "aac_http", "store open retry panicked");
        }
        Ok(())
    }

    fn seed_failure_floors(&self, engine: &Engine) {
        let error_seq = persisted_failure_seq(engine, "ts:host_job_last_error");
        let share_seq = persisted_failure_seq(engine, "ts:host_job_last_share_failure");
        if error_seq > 0 || share_seq > 0 {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.jobs.known_error_seq = state.jobs.known_error_seq.max(error_seq);
            state.jobs.known_share_seq = state.jobs.known_share_seq.max(share_seq);
        }
    }

    pub(crate) fn wait_ready(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        while !state.ready {
            state = self
                .ready_changed
                .wait(state)
                .unwrap_or_else(|p| p.into_inner());
        }
    }

    fn ready_within(&self, wait: Duration) -> bool {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let (state, _) = self
            .ready_changed
            .wait_timeout_while(state, wait, |state| !state.ready)
            .unwrap_or_else(|p| p.into_inner());
        state.ready
    }

    fn read_ready(&self) -> Result<(), String> {
        if self.ready_within(READY_WAIT) {
            Ok(())
        } else {
            Err("busy: the store is still opening".to_string())
        }
    }

    pub(crate) async fn usage_read_ready(self: &Arc<Self>) -> Result<(), Decline> {
        if self.engine().is_some() {
            return Ok(());
        }
        let host = Arc::clone(self);
        let ready = tokio::task::spawn_blocking(move || host.ready_within(READY_WAIT))
            .await
            .unwrap_or(false);
        match (self.engine().is_some(), ready) {
            (true, _) => Ok(()),
            (false, true) => Err(Decline::Unsupported),
            (false, false) => Err(Decline::Busy),
        }
    }

    pub(crate) fn analytics_engine(&self) -> Option<Arc<Engine>> {
        self.engine()
    }

    pub(crate) fn scoreboard_engine(&self) -> Option<Arc<Engine>> {
        self.engine()
    }

    pub(crate) fn engine_incarnation(&self) -> Option<u64> {
        self.engine().map(|engine| engine.incarnation())
    }

    pub(crate) fn runs_file_rev(&self) -> Option<u64> {
        self.engine().map(|engine| engine.runs_file_rev())
    }

    #[cfg(test)]
    pub(crate) fn engine_for_test(&self) -> Option<Arc<aac_store::engine::Engine>> {
        self.engine()
    }

    pub(crate) fn engine_unavailable_cause(&self) -> &'static str {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.ready && state.boot_error.is_some() {
            "store_unsafe"
        } else {
            "read_in_progress"
        }
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.slot.engine()
    }

    pub(crate) async fn call(&self, method: String, args: String) -> Result<String, String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.sender
            .send(StoreCall::Json {
                method,
                args,
                reply,
            })
            .map_err(|_| "service_down: the store host is stopping".to_string())?;
        answer
            .await
            .map_err(|_| "service_down: the store host is stopping".to_string())?
    }

    pub(crate) async fn runs_history(
        &self,
    ) -> Result<(u64, Arc<aac_store::runs::ResolvedHistory>), String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.sender
            .send(StoreCall::RunsHistory { reply })
            .map_err(|_| "service_down: the store host is stopping".to_string())?;
        answer
            .await
            .map_err(|_| "service_down: the store host is stopping".to_string())?
    }

    fn runs_history_blocking(
        &self,
    ) -> Result<(u64, Arc<aac_store::runs::ResolvedHistory>), String> {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.read_ready()?;
            let engine = self
                .engine()
                .ok_or_else(|| "stale_engine: the store host is closed".to_string())?;
            let incarnation = engine.incarnation();
            let snapshot =
                aac_store::runs::scoreboard_history_snapshot(&engine).map_err(|e| e.to_string())?;
            Ok((incarnation, snapshot))
        }));
        outcome.unwrap_or_else(|_| Err("panic: the store stopped this call".to_string()))
    }

    pub(crate) fn load_run_doc_for(
        &self,
        expected_incarnation: u64,
        fact: &aac_store::runs::RunFact,
    ) -> Result<Value, String> {
        let engine = self
            .engine()
            .ok_or_else(|| "stale_engine: the store host is closed".to_string())?;
        if engine.incarnation() != expected_incarnation {
            return Err("stale_engine: the store engine was replaced".to_string());
        }
        match aac_store::runs::load_run_doc(&engine, fact).map_err(|e| e.to_string())? {
            Some(doc) => Ok(doc),
            None => Err(format!("missing_doc: run payload missing for {}", fact.id)),
        }
    }

    pub(crate) fn for_each_run_doc_for<F>(
        &self,
        expected_incarnation: u64,
        facts: &[&aac_store::runs::RunFact],
        mut f: F,
    ) -> Result<(), String>
    where
        F: FnMut(usize, Value) -> Result<(), String>,
    {
        let engine = self
            .engine()
            .ok_or_else(|| "stale_engine: the store host is closed".to_string())?;
        if engine.incarnation() != expected_incarnation {
            return Err("stale_engine: the store engine was replaced".to_string());
        }
        aac_store::runs::for_each_run_doc(&engine, facts, |index, doc| {
            f(index, doc).map_err(|msg| aac_store::error::Error::new("doc_callback", msg))
        })
        .map_err(|e| e.to_string())
    }

    pub(crate) async fn scoreboard_read(
        &self,
        filter: aac_store::scoreboard_agg::ScoreboardFilter,
        extra_problems: Vec<(String, Option<i64>)>,
        safe_paths: std::collections::HashMap<String, String>,
    ) -> Result<aac_store::scoreboard_agg::ScoreboardRead, String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.sender
            .send(StoreCall::ScoreboardRead {
                filter,
                extra_problems,
                safe_paths,
                reply,
            })
            .map_err(|_| "service_down: the store host is stopping".to_string())?;
        answer
            .await
            .map_err(|_| "service_down: the store host is stopping".to_string())?
    }

    fn scoreboard_read_blocking(
        &self,
        filter: &aac_store::scoreboard_agg::ScoreboardFilter,
        extra_problems: &[(String, Option<i64>)],
        safe_paths: &std::collections::HashMap<String, String>,
    ) -> Result<aac_store::scoreboard_agg::ScoreboardRead, String> {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.read_ready()?;
            let engine = self
                .engine()
                .ok_or_else(|| "service_down: the store host is closed".to_string())?;
            aac_store::scoreboard_agg::read_for_scoreboard(
                &engine,
                filter,
                extra_problems,
                safe_paths,
            )
            .map_err(|e| e.to_string())
        }));
        outcome.unwrap_or_else(|_| Err("panic: the store stopped this call".to_string()))
    }

    pub(crate) async fn accepted_receipts(
        &self,
    ) -> Result<(u64, u64, Vec<aac_store::runs::AcceptedReceipt>), String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.sender
            .send(StoreCall::AcceptedReceipts { reply })
            .map_err(|_| "service_down: the store host is stopping".to_string())?;
        answer
            .await
            .map_err(|_| "service_down: the store host is stopping".to_string())?
    }

    fn accepted_receipts_blocking(
        &self,
    ) -> Result<(u64, u64, Vec<aac_store::runs::AcceptedReceipt>), String> {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.read_ready()?;
            let engine = self
                .engine()
                .ok_or_else(|| "service_down: the store host is closed".to_string())?;
            aac_store::scoreboard_agg::accepted_receipts_with_rev(&engine)
                .map_err(|e| e.to_string())
        }));
        outcome.unwrap_or_else(|_| Err("panic: the store stopped this call".to_string()))
    }

    fn record_dashboard(&self, args: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Tick {
            now: i64,
            accounts: Vec<Value>,
        }
        let tick: Tick = crate::json_object::from_slice(args.as_bytes(), &["now", "accounts"])
            .map_err(|_| "invalid: invalid dashboard sample".to_string())?;
        let observations =
            crate::dashboard_observations::observations(&tick.accounts, tick.now, i64::MIN)
                .map_err(|_| "invalid: unproved dashboard observation".to_string())?;
        let engine = self
            .engine()
            .ok_or_else(|| "service_down: the store host is closed".to_string())?;
        let result = aac_store::usage::record(&engine, observations).map_err(|e| e.to_string())?;
        serde_json::to_string(&result).map_err(|_| "invalid: dashboard sample reply".to_string())
    }

    pub(crate) async fn submit_login_events(&self, records: &[aac_store::logins::Record]) -> bool {
        let Ok(body) = serde_json::to_string(records) else {
            return false;
        };
        self.call("recordLoginEvents".into(), body).await.is_ok()
    }

    fn record_login_events(&self, args: &str) -> Result<String, String> {
        if args.len() > 128 * 1024 {
            return Err("too_large: login event request too large".into());
        }
        let records: Vec<aac_store::logins::Record> = serde_json::from_str(args)
            .map_err(|_| "invalid: invalid login event request".to_string())?;
        let engine = self
            .engine()
            .ok_or_else(|| "service_down: the store host is closed".to_string())?;
        let stored = aac_store::logins::record(&engine, &records).map_err(|e| e.to_string())?;
        Ok(json!({ "stored": stored }).to_string())
    }

    fn call_blocking(&self, method: &str, args: &str) -> Result<String, String> {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if method == "recordLoginEvents" {
                self.read_ready()?;
                return self.record_login_events(args);
            }
            self.wait_ready();
            match method {
                "open" => self.open_idempotent(args),
                "close" => self
                    .close_store(unhurried_stop(), ops::Slot::take_once_opened)
                    .map(|()| r#"{"closed":true}"#.into()),
                "recordDashboard" => self.record_dashboard(args),
                "hostJobs" => Ok(self.jobs_json()),
                "hostIdentity" => Ok(aac_store::build_identity().to_string()),
                "activityPricingFacts" => self.pricing_facts_json(),
                _ => ops::dispatch(&self.slot, method, args).map_err(|e| e.to_string()),
            }
        }));
        outcome.unwrap_or_else(|_| Err("panic: the store stopped this call".to_string()))
    }

    fn pricing_facts_json(&self) -> Result<String, String> {
        let engine = self
            .engine()
            .ok_or_else(|| "invalid: the store is not open".to_string())?;
        let dict = aac_store::activity::models(&engine).map_err(|e| e.to_string())?;
        let strings = |key: &str| -> Vec<String> {
            dict[key]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let models = strings("models");
        let routes = strings("routes");
        if models.len() * (routes.len() + 1) > 8_000 {
            return Ok("null".to_string());
        }
        let ccs_dir = self.boot.dir.parent().unwrap_or(&self.boot.dir);
        let mut resolver = aac_views::pricing::Resolver::new(ccs_dir);
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        let table = resolver.facts_table(&models, &routes, at);
        Ok(Value::Object(table).to_string())
    }

    fn open_idempotent(&self, args: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Dir {
            dir: String,
        }
        let dir: Dir = serde_json::from_str(args)
            .map_err(|e| aac_store::error::Error::new("invalid", e.to_string()).to_string())?;
        if !aac_store::fsx::same_dir(std::path::Path::new(&dir.dir), &self.boot.dir) {
            return Err("invalid: the store dir differs from the boot's store dir".to_string());
        }
        let engine = ops::open_slot(&self.slot, args).map_err(|e| e.to_string())?;
        self.seed_failure_floors(&engine);
        ops::call(&engine, "status", "{}")
            .map(|value| value.to_string())
            .map_err(|e| e.to_string())
    }

    fn jobs_json(&self) -> String {
        let engine = self.engine();
        let (error, share) = engine
            .as_ref()
            .map(|engine| {
                (
                    failure_record(engine, "ts:host_job_last_error"),
                    failure_record(engine, "ts:host_job_last_share_failure"),
                )
            })
            .unwrap_or((Value::Null, Value::Null));
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let persisted_error_seq = error["seq"].as_u64().unwrap_or(0);
        state.jobs.known_error_seq = state.jobs.known_error_seq.max(persisted_error_seq);
        let (error_code, error_ms, error_seq, error_persisted) = match &state.jobs.last_error_record
        {
            Some(mem) if mem.seq > persisted_error_seq => (
                mem.code.as_deref().map_or(Value::Null, |c| json!(c)),
                json!(mem.ms),
                json!(mem.seq),
                json!(mem.persisted),
            ),
            _ => (
                error["code"].clone(),
                error["ms"].clone(),
                error["seq"].clone(),
                error["seq"].as_u64().map_or(Value::Null, |_| json!(true)),
            ),
        };
        let persisted_share_seq = share["seq"].as_u64().unwrap_or(0);
        state.jobs.known_share_seq = state.jobs.known_share_seq.max(persisted_share_seq);
        let (share_ms, share_seq, share_persisted) = match &state.jobs.last_share_record {
            Some(mem) if mem.seq > persisted_share_seq => {
                (json!(mem.ms), json!(mem.seq), json!(mem.persisted))
            }
            _ => (
                share["ms"].clone(),
                share["seq"].clone(),
                share["seq"].as_u64().map_or(Value::Null, |_| json!(true)),
            ),
        };
        json!({
            "open": engine.is_some(),
            "bootError": state.boot_error,
            "instance": state.instance,
            "jobs": {
                "passes": state.jobs.passes,
                "lastPassMs": state.jobs.last_pass_ms,
                "lastError": state.jobs.last_error,
                "lastErrorCode": error_code,
                "lastErrorMs": error_ms,
                "lastErrorSeq": error_seq,
                "lastErrorPersisted": error_persisted,
                "lastShareFailedMs": share_ms,
                "lastShareSeq": share_seq,
                "lastSharePersisted": share_persisted,
            },
        })
        .to_string()
    }

    pub(crate) fn status_value(&self) -> Result<Value, Decline> {
        self.status_value_measuring(|engine| {
            if let Err(error) = engine.refresh_stats() {
                tracing::warn!(target: "aac_http", code = error.code, "store stats not measured");
            }
        })
    }

    fn status_value_measuring(
        &self,
        measure: impl FnOnce(&Engine) + Send + 'static,
    ) -> Result<Value, Decline> {
        if !self.ready_within(READY_WAIT) {
            return Err(Decline::Busy);
        }
        let mut stats_thread = self.stats_thread.lock().unwrap_or_else(|p| p.into_inner());
        let Some(engine) = self.engine() else {
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let error = state.boot_error.as_deref().ok_or(Decline::Unsupported)?;
            let reason = error.split_once(": ").map_or("unknown", |(code, _)| code);
            return Ok(json!({"state": "unavailable", "reason": reason}));
        };
        let status = ops::call(&engine, "status", "{}").map_err(|_| Decline::Internal)?;
        if stats_thread
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
            && engine.stats_due(aac_store::engine::now_ms())
        {
            let measuring = Arc::clone(&engine);
            match std::thread::Builder::new()
                .name("aac-store-stats".to_string())
                .spawn(move || measure(&measuring))
            {
                Ok(thread) => *stats_thread = Some(thread),
                Err(_) => tracing::warn!(target: "aac_http", "store stats thread could not start"),
            }
        }
        aac_store::read_status::from_writer(&status).ok_or(Decline::Unsupported)
    }

    pub(crate) async fn jobs(self: Arc<Self>, stop: Arc<AtomicBool>) {
        tokio::time::sleep(Duration::from_millis(FIRST_PASS_MS)).await;
        while !stop.load(Ordering::Acquire) {
            let host = Arc::clone(&self);
            let _ = tokio::task::spawn_blocking(move || host.job_pass(aac_store::engine::now_ms()))
                .await;
            tokio::time::sleep(Duration::from_millis(MAINTAIN_EVERY_MS)).await;
        }
    }

    pub(crate) fn job_pass(&self, now: u64) {
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.job_pass_inner(now)));
        let (error, share_failed) = match outcome {
            Ok(Ok(share_failed)) => (None, share_failed),
            Ok(Err(error)) => (Some(error), false),
            Err(_) => (
                Some("panic: the store stopped this call".to_string()),
                false,
            ),
        };
        self.record_job_outcome(now, error, share_failed);
    }

    fn record_job_outcome(&self, now: u64, error: Option<String>, share_failed: bool) {
        let (prior_error_seq, prior_share_seq) = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.jobs.passes += 1;
            state.jobs.last_pass_ms = Some(now);
            if let Some(error) = &error {
                state.jobs.last_error = Some(error.clone());
            }
            (
                state
                    .jobs
                    .last_error_record
                    .as_ref()
                    .map_or(0, |r| r.seq)
                    .max(state.jobs.known_error_seq),
                state
                    .jobs
                    .last_share_record
                    .as_ref()
                    .map_or(0, |r| r.seq)
                    .max(state.jobs.known_share_seq),
            )
        };
        let engine = self.engine();
        let stamp = |key: &str, record: Value| -> bool {
            let Some(engine) = engine.as_ref() else {
                return false;
            };
            match engine.set_meta(key, &record.to_string()) {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!(target: "aac_http", "store job diagnostic not persisted: {error}");
                    false
                }
            }
        };
        let next_error = error.as_ref().map(|error| {
            let persisted_seq = engine
                .as_ref()
                .map_or(0, |e| persisted_failure_seq(e, "ts:host_job_last_error"));
            let seq = persisted_seq.max(prior_error_seq) + 1;
            let code = job_error_code(error);
            let persisted = stamp(
                "ts:host_job_last_error",
                json!({"seq": seq, "code": &code, "ms": now}),
            );
            JobFailure {
                seq,
                code: Some(code),
                ms: now,
                persisted,
            }
        });
        let next_share = share_failed.then(|| {
            let persisted_seq = engine.as_ref().map_or(0, |e| {
                persisted_failure_seq(e, "ts:host_job_last_share_failure")
            });
            let seq = persisted_seq.max(prior_share_seq) + 1;
            let persisted = stamp(
                "ts:host_job_last_share_failure",
                json!({"seq": seq, "ms": now}),
            );
            JobFailure {
                seq,
                code: None,
                ms: now,
                persisted,
            }
        });
        if next_error.is_some() || next_share.is_some() {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(record) = next_error {
                state.jobs.known_error_seq = state.jobs.known_error_seq.max(record.seq);
                state.jobs.last_error_record = Some(record);
            }
            if let Some(record) = next_share {
                state.jobs.known_share_seq = state.jobs.known_share_seq.max(record.seq);
                state.jobs.last_share_record = Some(record);
            }
        }
    }

    fn job_pass_inner(&self, now: u64) -> Result<bool, String> {
        let Some(engine) = self.engine() else {
            return Ok(false);
        };
        let at = now as i64;
        let last_verify = engine
            .get_meta("last_verify_ms")
            .map_err(|e| e.to_string())?;
        let last_try = engine
            .get_meta("last_verify_try_ms")
            .map_err(|e| e.to_string())?;
        let last_backup = engine
            .get_meta("last_backup_ms")
            .map_err(|e| e.to_string())?;
        let weekly = at - meta_ms(last_verify) >= VERIFY_EVERY_MS as i64
            && at - meta_ms(last_try) >= VERIFY_AGAIN_MS as i64;
        ops::call(
            &engine,
            "maintain",
            &json!({ "nowMs": now, "verify": weekly, "compact": weekly }).to_string(),
        )
        .map_err(|e| e.to_string())?;
        if at - meta_ms(last_backup) < BACKUP_EVERY_MS as i64 {
            return Ok(false);
        }
        let last_redb: i64 = engine
            .get_meta("ts:last_redb_backup_ms")
            .map_err(|e| e.to_string())?
            .and_then(|text| text.parse().ok())
            .unwrap_or(0);
        let with_redb = at - last_redb >= REDB_BACKUP_EVERY_MS as i64;
        let share = self.boot.share_root(&engine.instance_id);
        let mut roots = vec![engine.dir.join("backups")];
        if let Some(share) = &share {
            roots.push(share.clone());
        }
        let result = ops::call(
            &engine,
            "backup",
            &json!({ "roots": roots, "withRedb": with_redb }).to_string(),
        )
        .map_err(|e| e.to_string())?;
        if with_redb {
            engine
                .set_meta("ts:last_redb_backup_ms", &now.to_string())
                .map_err(|e| e.to_string())?;
        }
        let share_failed = share.is_some()
            && !result["mirrors"]
                .as_array()
                .is_some_and(|mirrors| mirrors.iter().all(|m| m["ok"] == true));
        Ok(share_failed)
    }

    #[cfg(test)]
    pub(crate) fn close_engine(&self) -> Result<(), String> {
        self.close_engine_by(unhurried_stop())
    }

    pub(crate) fn close_engine_by(&self, stop_by: std::time::Instant) -> Result<(), String> {
        self.slot.retire();
        let closed = self.close_engine_once_idle(work_ends(stop_by));
        let mut retiring = self.retiring.lock().unwrap_or_else(|p| p.into_inner());
        let Some(engine) = retiring.as_ref() else {
            return closed;
        };
        tracing::warn!(target: "aac_http", "the store closes while work still holds it");
        engine
            .close_refusing_work()
            .map_err(|error| error.to_string())?;
        *retiring = None;
        Ok(())
    }

    fn close_engine_once_idle(&self, until: std::time::Instant) -> Result<(), String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = self.ready_within(until.saturating_duration_since(std::time::Instant::now()));
            self.close_store(until, ops::Slot::take)
        }))
        .unwrap_or_else(|_| Err("panic: the store stopped this call".to_string()))
    }

    fn close_store(
        &self,
        until: std::time::Instant,
        take: impl FnOnce(&ops::Slot) -> Option<Arc<Engine>>,
    ) -> Result<(), String> {
        self.stop_open_retry(until)?;
        let mut retiring = self.retiring.lock().unwrap_or_else(|p| p.into_inner());
        {
            let _admission = self.stats_thread.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(engine) = take(&self.slot) {
                *retiring = Some(engine);
            }
        }
        while retiring
            .as_ref()
            .is_some_and(|engine| Arc::strong_count(engine) > 1)
        {
            if std::time::Instant::now() >= until {
                return Err(
                    "timeout: Store work still holds the engine; the writer stays held".to_string(),
                );
            }
            std::thread::sleep(CLOSE_POLL);
        }
        let stats_thread = self
            .stats_thread
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(thread) = stats_thread
            && thread.join().is_err()
        {
            tracing::warn!(target: "aac_http", "store stats thread panicked");
        }
        let Some(engine) = retiring.take() else {
            return Ok(());
        };
        engine.close().map_err(|error| error.to_string())
    }
}

fn job_error_code(error: &str) -> String {
    let code = error.split(": ").next().unwrap_or("");
    if !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
        code.to_string()
    } else {
        "unknown".to_string()
    }
}

fn failure_record(engine: &Engine, key: &str) -> Value {
    engine
        .get_meta(key)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn persisted_failure_seq(engine: &Engine, key: &str) -> u64 {
    failure_record(engine, key)["seq"].as_u64().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boot(dir: PathBuf) -> StoreBoot {
        StoreBoot {
            binding_identity: aac_store::build_identity(),
            dir,
            retention_days: 0,
            cache_bytes: None,
            activity_retention_days: None,
            snapshot_directory: None,
            share_backup_dir: None,
            share_backup_off: false,
        }
    }

    fn observation(t: u64) -> String {
        json!({ "observations": [{
            "account": { "identity": "a".repeat(64), "provider": "codex", "account_id": "codex:first",
                         "plan": null, "platform": "ubuntu", "source": "host test", "status": "ok", "is_active": true },
            "sampled_at_ms": t, "observed_at_ms": t, "import_ref": null,
            "windows": [{ "identity": "[\"five_hour\",null,null]", "key": "five_hour", "label": "5 hour",
                          "used_pct": 10, "remaining_pct": 90, "reset_at_ms": t + 3_600_000 }],
        }]})
        .to_string()
    }

    #[test]
    fn login_events_are_admitted_by_the_store_host() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(root.path().join("store")));
        host.open_at_boot();
        let mut records = json!([{
            "transition": "delivered",
            "observedAtMs": 1_796_169_600_000u64,
            "operation": "0123456789abcdef0123456789abcdef",
            "fact": {
                "loginId": "01234567",
                "kind": "claude-token",
                "account": "0".repeat(64),
                "computer": "ubuntu",
                "fingerprint": "sha256:0000000000000000",
                "expiresAt": null,
            }
        }]);
        let record =
            |records: &Value| host.call_blocking("recordLoginEvents", &records.to_string());
        assert_eq!(record(&records)?, r#"{"stored":1}"#);
        assert_eq!(record(&records)?, r#"{"stored":0}"#);
        records[0]["fact"]["unrecognized"] = json!("fixture");
        assert!(record(&records).is_err());
        host.close_engine()?;
        Ok(())
    }

    #[test]
    fn api_credits_are_filtered_before_the_hosted_record_digest_and_append() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let t = 1_790_000_000_000u64;
        let mut args: Value = serde_json::from_str(&observation(t)).expect("mixed sample");
        let sample = &mut args["observations"][0];
        let credit = json!({"identity":"credit-id","key":"api_credits","label":"API credits","kind":"balance","remaining":42,"unit":"USD"});
        sample["windows"]
            .as_array_mut()
            .expect("windows")
            .push(credit.clone());
        let call = |method: &str, body: &Value| -> Result<Value, String> {
            serde_json::from_str(&host.call_blocking(method, &body.to_string())?)
                .map_err(|e| e.to_string())
        };
        let mut only = args.clone();
        only["observations"][0]["windows"] = json!([credit]);
        assert_eq!(call("record", &only)?["skipped"], 1);
        assert_eq!(call("record", &args)?["sampled"], 1);
        args["observations"][0]["windows"][1]["remaining"] = json!(40);
        assert_eq!(call("record", &args)?["skipped"], 1);
        assert_eq!(call("counts", &json!({}))?["reading"], 1);
        host.close_engine()?;
        let (readings, _) = aac_store::log::Log::open(&dir.join("log/readings"), "readings", "r")
            .expect("readings");
        let mut windows = Vec::new();
        readings
            .read_after(None, |event| {
                if event.event_type == "usage.sampled" {
                    let payload = aac_store::msgpack::to_json(&event.payload);
                    for row in payload["observations"].as_array().expect("observations") {
                        for window in row["windows"].as_array().expect("windows") {
                            windows.push(window["key"].clone());
                        }
                    }
                }
                Ok(())
            })
            .expect("read events");
        assert_eq!(windows, vec![json!("five_hour")]);
        Ok(())
    }

    #[test]
    fn the_host_opens_once_and_answers_the_method_contract() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let opened = host.call_blocking("open", &json!({ "dir": dir }).to_string())?;
        assert!(opened.contains("\"state\":\"ready\""), "{opened}");
        let other = root.path().join("other");
        let refused = host.call_blocking("open", &json!({ "dir": other }).to_string());
        assert!(
            matches!(&refused, Err(e) if e.starts_with("invalid:")),
            "{refused:?}"
        );
        let second = ops::open_engine(&dir.to_string_lossy(), None, None);
        assert!(second.is_err_and(|e| e.code == "lock_held"));
        let t = 1_790_000_000_000u64;
        host.call_blocking("record", &observation(t))?;
        let history = host.call_blocking(
            "historyRecords",
            &json!({ "fromMs": 0, "toMs": t + 3_600_000, "nowMs": t, "thinning": { "kind": "none" } })
                .to_string(),
        )?;
        assert!(history.contains("codex:first"), "{history}");
        let unknown = host.call_blocking("noSuchMethod", "{}");
        assert!(
            matches!(&unknown, Err(e) if e.starts_with("invalid:")),
            "{unknown:?}"
        );
        let status = host
            .status_value()
            .expect("status while the engine is open");
        assert_eq!(status["state"], "ready", "{status}");
        host.close_engine()?;
        assert!(host.status_value().is_err());
        assert!(ops::open_engine(&dir.to_string_lossy(), None, None).is_ok());
        Ok(())
    }

    #[test]
    fn closing_the_host_waits_for_an_in_flight_stats_measurement() {
        let root = tempfile::tempdir().expect("Store fixture directory");
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let (started, measuring) = mpsc::channel();
        let (release, finish) = mpsc::channel();
        let (finished, measured) = mpsc::channel();
        let status = host
            .status_value_measuring(move |engine| {
                started.send(()).expect("test waits for stats to start");
                finish.recv().expect("test releases the stats thread");
                finished
                    .send(engine.refresh_stats())
                    .expect("test checks the stats result");
            })
            .expect("Store status while stats are pending");
        assert_eq!(status["state"], "ready");
        measuring
            .recv_timeout(Duration::from_secs(30))
            .expect("stats worker started");

        let (closed, done) = mpsc::channel();
        let closer = std::thread::spawn(move || {
            host.close_engine().expect("Store closed");
            let reopened = ops::open_engine(&dir.to_string_lossy(), None, None).map(|_| ());
            closed
                .send(reopened)
                .expect("test checks the reopen result");
        });
        let early = done.recv_timeout(Duration::from_millis(500));
        release.send(()).expect("stats worker waits to be released");
        closer.join().expect("Store close thread completed");
        assert!(
            matches!(early, Err(mpsc::RecvTimeoutError::Timeout)),
            "close returned before stats released the store: {early:?}"
        );
        measured
            .recv()
            .expect("stats worker reported its result")
            .expect("stats completed before Store close");
        done.recv()
            .expect("close thread reported its result")
            .expect("Store reopened immediately");
    }

    #[test]
    fn a_stats_worker_that_outlasts_the_close_budget_times_out_and_keeps_the_writer() {
        let root = tempfile::tempdir().expect("Store fixture directory");
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let (started, measuring) = mpsc::channel();
        let (release, finish) = mpsc::channel();
        let (finished, measured) = mpsc::channel();
        host.status_value_measuring(move |engine| {
            started.send(()).expect("test waits for stats to start");
            finish.recv().expect("test releases the stats thread");
            finished
                .send(engine.refresh_stats())
                .expect("test checks the stats result");
        })
        .expect("Store status while stats are pending");
        measuring
            .recv_timeout(Duration::from_secs(30))
            .expect("stats worker started");

        let (closed, done) = mpsc::channel();
        let closer = {
            let host = Arc::clone(&host);
            std::thread::spawn(move || {
                closed
                    .send(host.close_engine_once_idle(
                        std::time::Instant::now() + Duration::from_millis(200),
                    ))
                    .expect("test checks the close result");
            })
        };
        let first = done.recv_timeout(Duration::from_secs(30));
        let held = ops::open_engine(&dir.to_string_lossy(), None, None).map(|_| ());
        release.send(()).expect("stats worker waits to be released");
        closer.join().expect("Store close thread completed");
        let first = first.expect("close returned within its budget");
        assert!(
            first
                .as_ref()
                .is_err_and(|error| error.starts_with("timeout:")),
            "{first:?}"
        );
        assert!(
            held.as_ref().is_err_and(|error| error.code == "lock_held"),
            "the writer stays held after a timed-out close: {held:?}"
        );
        measured
            .recv()
            .expect("stats worker reported its result")
            .expect("stats completed");
        host.close_engine()
            .expect("Store closed after the worker finished");
        ops::open_engine(&dir.to_string_lossy(), None, None).expect("Store reopened immediately");
    }

    #[test]
    fn a_stop_that_refused_a_worker_frees_the_folder_as_soon_as_the_worker_ends() {
        let root = tempfile::tempdir().expect("Store fixture directory");
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let worker = host.analytics_engine().expect("analytics engine");
        host.close_engine_by(std::time::Instant::now())
            .expect("the stop refuses the worker and closes");
        assert!(
            worker
                .set_meta("test:late", "1")
                .is_err_and(|error| error.code == "closed")
        );
        let held = ops::open_engine(&dir.to_string_lossy(), None, None).map(|_| ());
        assert!(
            held.as_ref().is_err_and(|error| error.code == "lock_held"),
            "{held:?}"
        );
        drop(worker);
        let reopened = ops::open_engine(&dir.to_string_lossy(), None, None)
            .expect("the folder opens while the stopped host still lives");
        assert_eq!(
            reopened.status().expect("status")["findings"],
            json!([]),
            "the refused worker left the Store whole"
        );
        drop(host);
    }

    #[test]
    fn a_stop_ends_at_its_own_deadline_while_the_store_is_still_opening() {
        let root = tempfile::tempdir().expect("Store fixture directory");
        let host = StoreHost::new(boot(root.path().join("store")));
        let (release, opening) = mpsc::channel::<()>();
        let (end, ended) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _end = end;
            let _ = opening.recv();
        });
        *host.open_retry.lock().expect("open retry") = Some(OpenRetry { thread, ended });
        let (stopped, answer) = mpsc::channel();
        let stopping = Arc::clone(&host);
        let stop = std::thread::spawn(move || {
            stopped
                .send(stopping.close_engine_by(std::time::Instant::now()))
                .expect("test reads the stop's answer");
        });
        let first = answer.recv_timeout(Duration::from_secs(5));
        release.send(()).expect("the opener waits to be released");
        stop.join().expect("stop thread");
        assert_eq!(
            first.expect("the stop kept its deadline"),
            Err("timeout: the store is still opening".to_owned())
        );
        host.close_engine()
            .expect("a later stop waits for the opener and closes");
    }

    #[test]
    fn a_close_waits_for_an_active_analytics_pass_and_the_store_reopens_with_its_records()
    -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let engine = host.analytics_engine().ok_or("analytics engine")?;
        engine
            .set_meta("test:committed", "before")
            .map_err(|e| e.to_string())?;
        let (started, pass_started) = mpsc::channel();
        let pass = std::thread::spawn(move || {
            started.send(()).expect("test waits for the pass to start");
            std::thread::sleep(Duration::from_millis(300));
            let late = engine.set_meta("test:late", "during");
            drop(engine);
            late
        });
        pass_started
            .recv_timeout(Duration::from_secs(30))
            .map_err(|e| e.to_string())?;
        host.close_engine()?;
        let reopened =
            ops::open_engine(&dir.to_string_lossy(), None, None).map_err(|e| e.to_string())?;
        assert_eq!(
            reopened
                .get_meta("test:committed")
                .map_err(|e| e.to_string())?,
            Some("before".to_string())
        );
        assert_eq!(
            reopened.get_meta("test:late").map_err(|e| e.to_string())?,
            Some("during".to_string())
        );
        reopened.close().map_err(|e| e.to_string())?;
        pass.join()
            .map_err(|_| "the Analytics pass panicked".to_string())?
            .map_err(|e| e.to_string())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_maintenance_pass_reads_only_meta_not_the_whole_store() -> Result<(), String> {
        fn thread_rchar() -> Option<u64> {
            let text = std::fs::read_to_string("/proc/thread-self/io").ok()?;
            text.lines()
                .find_map(|line| line.strip_prefix("rchar: "))?
                .trim()
                .parse()
                .ok()
        }

        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let engine = host.engine().ok_or("engine")?;
        let now = aac_store::engine::now_ms();
        let blob = vec![0x5au8; 64 * 1024 * 1024];
        aac_store::analytics_cache::put(&engine, "live/scanner/ubuntu", &blob)
            .map_err(|e| e.to_string())?;
        drop(blob);
        engine
            .set_meta("last_verify_ms", &now.to_string())
            .map_err(|e| e.to_string())?;
        engine
            .set_meta("last_backup_ms", &now.to_string())
            .map_err(|e| e.to_string())?;
        drop(engine);

        let before = thread_rchar().ok_or("rchar before")?;
        host.job_pass(now);
        let after = thread_rchar().ok_or("rchar after")?;
        let read = after.saturating_sub(before);
        assert!(
            read < 32 * 1024 * 1024,
            "maintenance pass read {read} bytes; it must not walk the 64 MiB store"
        );
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["passes"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorMs"], Value::Null, "{jobs}");
        Ok(())
    }

    #[test]
    fn reads_answer_busy_while_the_boot_open_runs() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(root.path().join("store")));
        let (done, answers) = std::sync::mpsc::channel();
        let reader = Arc::clone(&host);
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let status = reader.status_value();
            let runs = reader.runs_history_blocking().map(|_| ());
            let _ = done.send((started.elapsed(), status.err(), runs.err()));
        });
        let (took, status, runs) = answers
            .recv_timeout(Duration::from_secs(20))
            .map_err(|_| "a read parked until the boot open finished".to_string())?;
        assert!(took < Duration::from_secs(8), "{took:?}");
        assert_eq!(status, Some(Decline::Busy));
        assert!(
            matches!(&runs, Some(e) if e.starts_with("busy:")),
            "{runs:?}"
        );
        host.open_at_boot();
        assert!(host.status_value().is_ok());
        assert!(host.runs_history_blocking().is_ok());
        host.close_engine()?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_usage_read_during_the_boot_open_is_never_a_missing_store() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(root.path().join("never")));
        assert_eq!(host.usage_read_ready().await, Err(Decline::Busy));
        let host = StoreHost::new(boot(root.path().join("store")));
        let opener = Arc::clone(&host);
        let open = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            opener.open_at_boot();
        });
        let started = std::time::Instant::now();
        let mut answers = Vec::new();
        loop {
            match host.usage_read_ready().await {
                Ok(()) => break,
                Err(Decline::Busy) => answers.push("Busy"),
                Err(other) => {
                    return Err(format!(
                        "a usage read during the boot open answered {other:?} after {:?}; answers: {answers:?}",
                        started.elapsed()
                    ));
                }
            }
            if started.elapsed() >= Duration::from_secs(60) {
                return Err(format!(
                    "a usage read during the boot open was not ready within {:?}; answers: {answers:?}",
                    started.elapsed()
                ));
            }
        }
        open.join().map_err(|_| "the open panicked".to_string())?;
        assert_eq!(host.usage_read_ready().await, Ok(()));
        host.close_engine()?;
        let blocked = root.path().join("a-file");
        std::fs::write(&blocked, b"x").map_err(|e| e.to_string())?;
        let failed = StoreHost::new(boot(blocked));
        failed.open_at_boot();
        assert_eq!(failed.usage_read_ready().await, Err(Decline::Unsupported));
        Ok(())
    }

    #[test]
    fn asking_for_the_engine_never_waits_behind_the_boot_open() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        {
            let engine =
                ops::open_engine(&dir.to_string_lossy(), None, None).map_err(|e| e.to_string())?;
            for batch in 0..24u64 {
                engine
                    .commit(aac_store::engine::LogId::Ledger, |events| {
                        for i in 0..4000u64 {
                            let payload =
                                aac_store::msgpack::from_json(&json!({ "n": batch * 4000 + i }))?;
                            let mut event = aac_store::event::Event::new(
                                "test.boot",
                                1_794_564_000_000 + i,
                                payload,
                            );
                            event.idempotency_key = None;
                            events.push(event)?;
                        }
                        Ok(())
                    })
                    .map_err(|e| e.to_string())?;
            }
            engine.close().map_err(|e| e.to_string())?;
        }
        std::fs::remove_file(dir.join("aac.redb")).map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(dir));
        let opener = Arc::clone(&host);
        let started = std::time::Instant::now();
        let open = std::thread::spawn(move || opener.open_at_boot());
        let mut slowest = Duration::ZERO;
        let mut asked_while_opening = 0;
        while !open.is_finished() {
            let asked = std::time::Instant::now();
            let engine = host.analytics_engine();
            slowest = slowest.max(asked.elapsed());
            if engine.is_none() && !open.is_finished() {
                asked_while_opening += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        open.join().map_err(|_| "the open panicked".to_string())?;
        let opened_in = started.elapsed();
        assert!(
            asked_while_opening > 0,
            "the open finished before any read ({opened_in:?})"
        );
        assert!(
            opened_in > Duration::from_millis(300),
            "the open was too quick to show a wait ({opened_in:?})"
        );
        assert!(
            slowest < Duration::from_millis(100),
            "a read waited {slowest:?} of a {opened_in:?} open"
        );
        assert!(host.analytics_engine().is_some());
        host.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_status_read_measures_byte_statistics_off_the_read() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(root.path().join("store")));
        host.open_at_boot();
        let first = host.status_value().map_err(|e| format!("{e:?}"))?;
        assert!(first["redbStats"]["measuredAt"].is_null(), "{first}");
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let measured = loop {
            let status = host.status_value().map_err(|e| format!("{e:?}"))?;
            if status["redbStats"]["measuredAt"].is_u64() {
                break status;
            }
            if std::time::Instant::now() > deadline {
                return Err("the measurement never landed".to_string());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            measured["redbStats"]["allocatedPages"].as_u64() > Some(0),
            "{measured}"
        );
        host.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_job_pass_backs_up_and_stamps_the_ts_meta_keys() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        let share = root.path().join("share-copy");
        let mut config = boot(dir.clone());
        config.share_backup_dir = Some(share.clone());
        let host = StoreHost::new(config);
        host.open_at_boot();
        let now = aac_store::engine::now_ms();
        host.job_pass(now);
        let engine = host.engine().ok_or("engine")?;
        assert!(
            engine
                .get_meta("last_backup_ms")
                .map_err(|e| e.to_string())?
                .is_some_and(|v| v.parse::<u64>().is_ok_and(|ms| ms > 0)),
            "the daily backup stamped last_backup_ms"
        );
        assert_eq!(
            engine
                .get_meta("ts:last_redb_backup_ms")
                .map_err(|e| e.to_string())?,
            Some(now.to_string()),
            "the weekly redb stamp is TS's key, so a fallback resumes on it"
        );
        assert!(dir.join("backups").join("sets").is_dir());
        assert!(share.join("sets").is_dir(), "the share copy was mirrored");
        let jobs = host.jobs_json();
        assert!(jobs.contains("\"passes\":1"), "{jobs}");
        let jobs: Value = serde_json::from_str(&jobs).map_err(|e| e.to_string())?;
        assert_eq!(
            jobs["jobs"]["lastErrorMs"],
            Value::Null,
            "a healthy pass names no failure"
        );
        assert_eq!(jobs["jobs"]["lastShareFailedMs"], Value::Null);
        assert_eq!(jobs["jobs"]["lastErrorSeq"], Value::Null);
        assert_eq!(jobs["jobs"]["lastShareSeq"], Value::Null);
        drop(engine);
        host.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_failed_share_backup_keeps_its_warning_across_a_host_restart() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        let share = root.path().join("share-copy");
        std::fs::write(&share, b"not a folder").map_err(|e| e.to_string())?;
        let mut config = boot(dir.clone());
        config.share_backup_dir = Some(share.clone());
        let host = StoreHost::new(config);
        host.open_at_boot();
        let now = aac_store::engine::now_ms();
        host.job_pass(now);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareFailedMs"], json!(now));
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(1));
        assert_eq!(
            jobs["jobs"]["lastErrorMs"],
            Value::Null,
            "the pass itself finished"
        );
        assert!(
            dir.join("backups").join("sets").is_dir(),
            "the local backup is intact"
        );
        host.close_engine()?;
        drop(host);
        let reopened = StoreHost::new(boot(dir.clone()));
        reopened.open_at_boot();
        let jobs: Value = serde_json::from_str(&reopened.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["passes"], json!(0), "a fresh boot ran no pass");
        assert_eq!(jobs["jobs"]["lastShareFailedMs"], json!(now));
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(1));
        reopened.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_failed_job_pass_persists_its_fixed_code_not_the_message() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = root.path().join("store");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("backups"), b"not a folder").map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        let now = aac_store::engine::now_ms();
        host.job_pass(now);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now));
        let code = jobs["jobs"]["lastErrorCode"].as_str().ok_or("code")?;
        assert!(
            !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{code}"
        );
        assert_eq!(jobs["jobs"]["lastShareFailedMs"], Value::Null);
        let engine = host.engine().ok_or("engine")?;
        let persisted = engine
            .get_meta("ts:host_job_last_error")
            .map_err(|e| e.to_string())?
            .ok_or("persisted")?;
        let record: Value = serde_json::from_str(&persisted).map_err(|e| e.to_string())?;
        assert_eq!(record["code"], json!(code));
        assert_eq!(record["ms"], json!(now));
        assert_eq!(record["seq"], json!(1));
        assert!(
            !persisted.contains(root.path().to_str().ok_or("root")?),
            "no private path: {persisted}"
        );
        drop(engine);
        host.close_engine()?;
        drop(host);
        let reopened = StoreHost::new(boot(dir.clone()));
        reopened.open_at_boot();
        let jobs: Value = serde_json::from_str(&reopened.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now));
        assert_eq!(jobs["jobs"]["lastErrorCode"], json!(code));
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(1));
        reopened.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_backward_clock_still_names_a_new_failure() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let now = aac_store::engine::now_ms();
        let dir = root.path().join("store");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("backups"), b"not a folder").map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        host.job_pass(now);
        host.job_pass(now - 1_000);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(2));
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now - 1_000));
        host.close_engine()?;
        drop(host);
        let reopened = StoreHost::new(boot(dir.clone()));
        reopened.open_at_boot();
        let jobs: Value = serde_json::from_str(&reopened.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(2));
        reopened.close_engine()?;
        let dir = root.path().join("store-share");
        let share = root.path().join("share-copy");
        std::fs::write(&share, b"not a folder").map_err(|e| e.to_string())?;
        let mut config = boot(dir.clone());
        config.share_backup_dir = Some(share.clone());
        let host = StoreHost::new(config);
        host.open_at_boot();
        host.job_pass(now + DAY_MS);
        let engine = host.engine().ok_or("engine")?;
        engine
            .set_meta("last_backup_ms", "0")
            .map_err(|e| e.to_string())?;
        drop(engine);
        host.job_pass(now + DAY_MS - 1_000);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(2));
        assert_eq!(
            jobs["jobs"]["lastShareFailedMs"],
            json!(now + DAY_MS - 1_000)
        );
        host.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_failed_meta_write_still_publishes_the_job_failure_with_a_monotonic_sequence()
    -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let now = aac_store::engine::now_ms();
        let dir = root.path().join("store-unpersisted");
        let host = StoreHost::new(boot(dir));
        host.open_at_boot();
        let engine = host.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);

        host.job_pass(now);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorCode"], json!("closed"), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(false), "{jobs}");

        host.job_pass(now + 1_000);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(2), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now + 1_000), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(false), "{jobs}");
        host.close_engine()?;

        let dir = root.path().join("store-after-persisted");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("backups"), b"not a folder").map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(dir));
        host.open_at_boot();
        host.job_pass(now);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(true), "{jobs}");

        let engine = host.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);
        host.job_pass(now + 2_000);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(2), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now + 2_000), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorCode"], json!("closed"), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(false), "{jobs}");
        host.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_reopened_host_names_a_new_instance_and_keeps_its_persisted_failure() -> Result<(), String>
    {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let now = aac_store::engine::now_ms();
        let dir = root.path().join("store-instance");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("backups"), b"not a folder").map_err(|e| e.to_string())?;
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        host.job_pass(now);
        let first: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        let instance = first["instance"].as_str().ok_or("instance")?.to_string();
        assert!(!instance.is_empty(), "{first}");
        let again: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(again["instance"], json!(instance), "{again}");
        host.close_engine()?;
        drop(host);

        let reopened = StoreHost::new(boot(dir));
        reopened.open_at_boot();
        let restarted: Value =
            serde_json::from_str(&reopened.jobs_json()).map_err(|e| e.to_string())?;
        assert_ne!(restarted["instance"], json!(instance), "{restarted}");
        assert_eq!(restarted["jobs"]["lastErrorSeq"], json!(1), "{restarted}");
        assert_eq!(restarted["jobs"]["lastErrorPersisted"], json!(true));
        reopened.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_restarted_host_keeps_unpersisted_failure_sequences_monotonic() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let now = aac_store::engine::now_ms();

        let dir1 = root.path().join("store-restart-seq1");
        std::fs::create_dir_all(&dir1).map_err(|e| e.to_string())?;
        std::fs::write(dir1.join("backups"), b"not a folder").map_err(|e| e.to_string())?;
        let host1 = StoreHost::new(boot(dir1.clone()));
        host1.open_at_boot();
        host1.job_pass(now);
        let jobs: Value = serde_json::from_str(&host1.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(true), "{jobs}");
        host1.close_engine()?;
        drop(host1);

        let host2 = StoreHost::new(boot(dir1));
        host2.open_at_boot();
        let jobs: Value = serde_json::from_str(&host2.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(true), "{jobs}");
        let engine = host2.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);
        host2.job_pass(now + 2_000);
        let jobs: Value = serde_json::from_str(&host2.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(2), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorCode"], json!("closed"), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now + 2_000), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(false), "{jobs}");
        host2.close_engine()?;

        let dir2 = root.path().join("store-restart-seq2");
        std::fs::create_dir_all(&dir2).map_err(|e| e.to_string())?;
        std::fs::write(dir2.join("backups"), b"not a folder").map_err(|e| e.to_string())?;
        let host1 = StoreHost::new(boot(dir2.clone()));
        host1.open_at_boot();
        host1.job_pass(now);
        host1.job_pass(now + 1_000);
        let jobs: Value = serde_json::from_str(&host1.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(2), "{jobs}");
        host1.close_engine()?;
        drop(host1);

        let holder =
            ops::open_engine(&dir2.to_string_lossy(), None, None).map_err(|e| e.to_string())?;
        let host2 = StoreHost::new(boot(dir2.clone()));
        host2.open_at_boot();
        assert!(host2.engine().is_none(), "boot open fails while lock held");
        holder.close().map_err(|e| e.to_string())?;
        drop(holder);
        host2.call_blocking("open", &json!({ "dir": dir2 }).to_string())?;
        let engine = host2.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);
        host2.job_pass(now + 3_000);
        let jobs: Value = serde_json::from_str(&host2.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(3), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorCode"], json!("closed"), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorMs"], json!(now + 3_000), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(false), "{jobs}");
        host2.close_engine()?;

        let dir3 = root.path().join("store-ratchet");
        let host3 = StoreHost::new(boot(dir3));
        host3.open_at_boot();
        let engine = host3.engine().ok_or("engine")?;
        engine
            .set_meta(
                "ts:host_job_last_error",
                &json!({"seq": 5, "code": "io", "ms": now}).to_string(),
            )
            .map_err(|e| e.to_string())?;
        drop(engine);
        let jobs: Value = serde_json::from_str(&host3.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(5), "{jobs}");
        let engine = host3.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);
        host3.job_pass(now + 4_000);
        let jobs: Value = serde_json::from_str(&host3.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastErrorSeq"], json!(6), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorPersisted"], json!(false), "{jobs}");
        host3.close_engine()?;
        Ok(())
    }

    #[test]
    fn a_failed_meta_write_still_publishes_the_share_failure_with_a_monotonic_sequence()
    -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let now = aac_store::engine::now_ms();

        let dir_fresh = root.path().join("store-share-unpersisted");
        let host = StoreHost::new(boot(dir_fresh));
        host.open_at_boot();
        let engine = host.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);

        host.record_job_outcome(now, None, true);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastShareFailedMs"], json!(now), "{jobs}");
        assert_eq!(jobs["jobs"]["lastSharePersisted"], json!(false), "{jobs}");
        assert_eq!(jobs["jobs"]["lastErrorSeq"], Value::Null, "{jobs}");

        host.record_job_outcome(now + 1_000, None, true);
        let jobs: Value = serde_json::from_str(&host.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(2), "{jobs}");
        assert_eq!(
            jobs["jobs"]["lastShareFailedMs"],
            json!(now + 1_000),
            "{jobs}"
        );
        assert_eq!(jobs["jobs"]["lastSharePersisted"], json!(false), "{jobs}");
        host.close_engine()?;

        let dir_restart = root.path().join("store-share-restart");
        let share = root.path().join("share-copy-file");
        std::fs::write(&share, b"not a folder").map_err(|e| e.to_string())?;
        let mut config = boot(dir_restart.clone());
        config.share_backup_dir = Some(share.clone());
        let host1 = StoreHost::new(config);
        host1.open_at_boot();
        host1.job_pass(now);
        let jobs: Value = serde_json::from_str(&host1.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(1), "{jobs}");
        assert_eq!(jobs["jobs"]["lastSharePersisted"], json!(true), "{jobs}");
        host1.close_engine()?;
        drop(host1);

        let host2 = StoreHost::new(boot(dir_restart.clone()));
        host2.open_at_boot();
        let engine = host2.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);
        host2.record_job_outcome(now + 2_000, None, true);
        let jobs: Value = serde_json::from_str(&host2.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(2), "{jobs}");
        assert_eq!(
            jobs["jobs"]["lastShareFailedMs"],
            json!(now + 2_000),
            "{jobs}"
        );
        assert_eq!(jobs["jobs"]["lastSharePersisted"], json!(false), "{jobs}");
        host2.close_engine()?;
        drop(host2);

        let mut config3 = boot(dir_restart.clone());
        config3.share_backup_dir = Some(share);
        let host3 = StoreHost::new(config3);
        host3.open_at_boot();
        let engine = host3.engine().ok_or("engine")?;
        engine
            .set_meta("last_backup_ms", "0")
            .map_err(|e| e.to_string())?;
        drop(engine);
        host3.job_pass(now + DAY_MS);
        let jobs: Value = serde_json::from_str(&host3.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(2), "{jobs}");
        assert_eq!(jobs["jobs"]["lastSharePersisted"], json!(true), "{jobs}");
        host3.close_engine()?;
        drop(host3);

        let host4 = StoreHost::new(boot(dir_restart));
        host4.open_at_boot();
        let engine = host4.engine().ok_or("engine")?;
        engine.close().map_err(|e| e.to_string())?;
        drop(engine);
        host4.record_job_outcome(now + DAY_MS + 1_000, None, true);
        let jobs: Value = serde_json::from_str(&host4.jobs_json()).map_err(|e| e.to_string())?;
        assert_eq!(jobs["jobs"]["lastShareSeq"], json!(3), "{jobs}");
        assert_eq!(
            jobs["jobs"]["lastShareFailedMs"],
            json!(now + DAY_MS + 1_000),
            "{jobs}"
        );
        assert_eq!(jobs["jobs"]["lastSharePersisted"], json!(false), "{jobs}");
        host4.close_engine()?;
        Ok(())
    }

    #[test]
    fn the_share_root_derives_like_ts_or_stays_off() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let snapshot = root.path().join("snapshots");
        let mut config = boot(root.path().join("store"));
        config.snapshot_directory = Some(snapshot.clone());
        let instance = "0123456789abcdef0123456789abcdef";
        assert_eq!(config.share_root(instance), None);
        let project = root.path().join("share").join("ai-account-center");
        std::fs::create_dir_all(&project).map_err(|e| e.to_string())?;
        assert_eq!(
            config.share_root(instance),
            Some(project.join("store-backups").join(instance))
        );
        config.share_backup_off = true;
        assert_eq!(config.share_root(instance), None);
        config.share_backup_off = false;
        assert_eq!(config.share_root("not-an-instance"), None);
        Ok(())
    }

    fn boot_status(host: &StoreHost) -> Value {
        host.status_value()
            .unwrap_or_else(|decline| json!({ "state": format!("{decline:?}") }))
    }

    const LOCK_RELEASE_WAIT: Duration = Duration::from_secs(60);

    fn wait_for_open(host: &StoreHost) -> bool {
        let deadline = std::time::Instant::now() + LOCK_RELEASE_WAIT;
        while std::time::Instant::now() < deadline {
            if host.engine().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn holding_the_store_lock(root: &std::path::Path) -> (PathBuf, aac_store::engine::Engine) {
        let dir = root.join("store");
        let holder =
            ops::open_engine(&dir.to_string_lossy(), None, None).expect("the holder opens");
        (dir, holder)
    }

    #[test]
    fn a_store_lock_released_after_the_boot_still_opens_the_store() {
        let root = tempfile::tempdir().expect("scratch");
        let (dir, holder) = holding_the_store_lock(root.path());
        let host = StoreHost::new(boot(dir));
        host.open_at_boot();
        assert!(
            host.engine().is_none(),
            "the held lock keeps the boot closed"
        );
        assert_eq!(boot_status(&host)["reason"], json!("lock_held"));
        std::thread::sleep(Duration::from_millis(1_000));
        drop(holder);
        assert!(
            wait_for_open(&host),
            "the boot opened the store after the holder left: {:?}",
            boot_status(&host)
        );
        assert_eq!(boot_status(&host)["state"], json!("ready"));
        host.close_engine().expect("closed");
    }

    #[test]
    fn a_held_store_lock_reads_unavailable_lock_held_and_opens_when_released() {
        let root = tempfile::tempdir().expect("scratch");
        let (dir, holder) = holding_the_store_lock(root.path());
        let host = StoreHost::new(boot(dir));
        host.open_at_boot();
        let jobs: Value = serde_json::from_str(&host.jobs_json()).expect("jobs");
        assert_eq!(jobs["open"], json!(false), "{jobs}");
        assert!(
            jobs["bootError"]
                .as_str()
                .is_some_and(|error| error.starts_with("lock_held:")),
            "{jobs}"
        );
        assert_eq!(boot_status(&host)["state"], json!("unavailable"));
        assert_eq!(boot_status(&host)["reason"], json!("lock_held"));
        assert_eq!(host.engine_unavailable_cause(), "store_unsafe");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            boot_status(&host)["reason"],
            json!("lock_held"),
            "a held lock keeps its honest reason"
        );
        drop(holder);
        assert!(
            wait_for_open(&host),
            "the boot opened the store once the lock was free: {:?}",
            boot_status(&host)
        );
        assert_eq!(boot_status(&host)["state"], json!("ready"));
        let jobs: Value = serde_json::from_str(&host.jobs_json()).expect("jobs");
        assert_eq!(jobs["bootError"], Value::Null, "{jobs}");
        host.close_engine().expect("closed");
    }

    #[test]
    fn the_boot_returns_at_once_while_the_store_lock_is_held_and_opens_it_later() {
        let root = tempfile::tempdir().expect("scratch");
        let (dir, holder) = holding_the_store_lock(root.path());
        let host = StoreHost::new(boot(dir));
        let started = std::time::Instant::now();
        host.open_at_boot();
        let took = started.elapsed();
        assert!(
            took < Duration::from_secs(1),
            "the boot waited for the retry window: {took:?}"
        );
        drop(holder);
        assert!(
            wait_for_open(&host),
            "the retry opened the store after the boot returned"
        );
        host.close_engine().expect("closed");
    }

    #[test]
    fn a_closed_store_host_never_reopens_the_store_its_retry_was_waiting_for() {
        let root = tempfile::tempdir().expect("scratch");
        let (dir, holder) = holding_the_store_lock(root.path());
        let host = StoreHost::new(boot(dir.clone()));
        host.open_at_boot();
        assert!(
            host.engine().is_none(),
            "the held lock keeps the boot closed"
        );
        host.close_engine().expect("closed");
        drop(holder);
        std::thread::sleep(BOOT_LOCK_RETRY * 15);
        assert!(
            host.engine().is_none(),
            "the closed host reopened the store: {:?}",
            boot_status(&host)
        );
        let reopened = ops::open_engine(&dir.to_string_lossy(), None, None);
        assert!(
            reopened.is_ok(),
            "the closed host kept the writer lock its retry took: {}",
            reopened
                .as_ref()
                .err()
                .map(ToString::to_string)
                .unwrap_or_default()
        );
    }

    fn sealed_segment(dir: &std::path::Path) -> PathBuf {
        std::fs::read_dir(dir.join("log").join("ledger"))
            .expect("ledger folder")
            .map(|entry| entry.expect("ledger entry").path())
            .find(|path| path.extension().is_some_and(|ext| ext == "seglog"))
            .expect("a sealed segment")
    }

    struct HeldFile {
        #[cfg(unix)]
        path: PathBuf,
        #[cfg(windows)]
        _file: std::fs::File,
    }

    impl HeldFile {
        fn hold(path: &std::path::Path) -> HeldFile {
            #[cfg(unix)]
            {
                HeldFile::allow(path, 0);
                HeldFile {
                    path: path.to_path_buf(),
                }
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                HeldFile {
                    _file: std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(path)
                        .expect("hold the segment"),
                }
            }
        }

        #[cfg(unix)]
        fn allow(path: &std::path::Path, mode: u32) {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .expect("segment permissions");
        }
    }

    #[cfg(unix)]
    impl Drop for HeldFile {
        fn drop(&mut self) {
            HeldFile::allow(&self.path, 0o600);
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_weekly_check_that_could_not_read_a_file_is_repeated_the_next_day() {
        const HOUR_MS: u64 = 60 * MINUTE_MS;
        let root = tempfile::tempdir().expect("scratch");
        let (dir, holder) = holding_the_store_lock(root.path());
        holder.close().expect("closed");
        drop(holder);
        let segment = sealed_segment(&dir);
        let host = StoreHost::new(boot(dir));
        host.open_at_boot();
        let engine = host.engine().expect("engine");
        let pass = |at: u64| {
            engine
                .set_meta("last_backup_ms", &at.to_string())
                .expect("backed up");
            host.job_pass(at);
            let jobs: Value = serde_json::from_str(&host.jobs_json()).expect("jobs");
            assert_eq!(jobs["jobs"]["lastErrorMs"], Value::Null, "{jobs}");
            let meta = |key| engine.get_meta(key).expect("meta");
            (meta("last_verify_try_ms"), meta("last_verify_ms"))
        };
        let state = || engine.status().expect("status")["state"].clone();
        let held = HeldFile::hold(&segment);
        let now = aac_store::engine::now_ms();
        let (tried, finished) = pass(now);
        assert!(tried.is_some());
        assert_eq!(finished, None);
        assert_eq!(state(), json!("degraded"));
        drop(held);
        assert_eq!(pass(now + HOUR_MS), (tried, None));
        let (_, finished) = pass(now + 25 * HOUR_MS);
        assert!(finished.is_some());
        assert_eq!(state(), json!("ready"));
        drop(engine);
        host.close_engine().expect("closed");
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_log_that_cannot_be_read_keeps_the_boot_closed_and_opens_when_it_can() {
        let root = tempfile::tempdir().expect("scratch");
        let (dir, holder) = holding_the_store_lock(root.path());
        holder.close().expect("closed");
        drop(holder);
        std::fs::remove_file(dir.join("aac.redb")).expect("a new database");
        let segment = sealed_segment(&dir);
        let held = HeldFile::hold(&segment);
        let host = StoreHost::new(boot(dir));
        host.open_at_boot();
        assert!(host.engine().is_none());
        assert_eq!(boot_status(&host)["state"], json!("unavailable"));
        assert_eq!(boot_status(&host)["reason"], json!("unreadable"));
        let error = host.boot_error().expect("a boot error");
        let name = segment
            .file_name()
            .expect("segment name")
            .to_string_lossy()
            .into_owned();
        assert!(
            error.contains(&name) && !error.contains(&*root.path().to_string_lossy()),
            "{error}"
        );
        drop(held);
        assert!(wait_for_open(&host), "{:?}", boot_status(&host));
        assert_eq!(boot_status(&host)["state"], json!("ready"));
        host.close_engine().expect("closed");
    }

    #[test]
    fn a_boot_error_that_is_not_a_held_lock_is_kept_and_never_retried() {
        let root = tempfile::tempdir().expect("scratch");
        let blocked = root.path().join("a-file");
        std::fs::write(&blocked, b"x").expect("a file where the store folder goes");
        let host = StoreHost::new(boot(blocked.clone()));
        host.open_at_boot();
        assert_eq!(boot_status(&host)["reason"], json!("unsafe_path"));
        std::fs::remove_file(&blocked).expect("the file is gone");
        std::thread::sleep(Duration::from_millis(600));
        assert!(host.engine().is_none(), "only a held lock is retried");
        assert_eq!(boot_status(&host)["reason"], json!("unsafe_path"));
    }

    #[test]
    fn the_open_retry_is_short_inside_the_boot_window_then_every_few_seconds() {
        assert_eq!(retry_delay(Duration::ZERO, Duration::ZERO), BOOT_LOCK_RETRY);
        assert_eq!(
            retry_delay(BOOT_LOCK_WINDOW - Duration::from_millis(1), Duration::ZERO),
            BOOT_LOCK_RETRY
        );
        assert_eq!(
            retry_delay(BOOT_LOCK_WINDOW, Duration::ZERO),
            OPEN_RETRY_EVERY
        );
        assert_eq!(
            retry_delay(BOOT_LOCK_WINDOW + Duration::from_secs(600), Duration::ZERO),
            OPEN_RETRY_EVERY
        );
        assert!(
            BOOT_LOCK_WINDOW >= Duration::from_secs(9)
                && BOOT_LOCK_WINDOW <= Duration::from_secs(11),
            "the boot keeps trying for about ten seconds"
        );
        assert!(
            OPEN_RETRY_EVERY <= Duration::from_secs(10),
            "the background retry keeps trying every few seconds"
        );
        assert_eq!(
            retry_delay(Duration::ZERO, Duration::from_secs(1)),
            Duration::from_secs(9),
            "an attempt that reads the whole log takes at most a tenth of the time"
        );
    }
}
