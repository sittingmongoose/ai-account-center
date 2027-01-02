use crate::analytics_live::Live;
use crate::answers_owned::AnswersOwned;
use crate::compact_share::registry::CompactRegistrySnapshot;
use crate::compact_share::reports::CompactAgentReportsState;
use crate::compact_share::status_docs::CompactStatusDocsState;
use crate::feed::{Feeds, Generation};
use crate::limits::Limits;
use crate::status_compose::{OwnedReportsView, RegistrySource};
use crate::status_fed::StatusCompose;
#[cfg(test)]
use crate::status_owned::Scan;
use crate::status_run::{
    RunCancel, deadline_budget, run, run_machine_cancellable, run_sync, ssh_argv,
};
use crate::status_tools;
use crate::usage_findings::ByComputer;
use aac_num::intl::Zone;
use aac_status::answers_engine::closing_card_versions;
use aac_status::produce::answered::{ResolvedWaits, resolved_card_waits};
use aac_status::produce::answers_feed::AnswersFeed;
use aac_status::produce::browsers::{self, BrowserMachine};
use aac_status::produce::facts::ZoneFacts;
use aac_status::produce::graphics::GraphicsCard;
use aac_status::produce::machines::{self as machines_produce, HostOs, Platform, Sample};
use aac_status::produce::pinned_input;
use aac_status::produce::simlock::{self, Status as SimlockStatus};
pub(crate) use aac_status::produce::usage::UsageInput;
use aac_status::share::js_text;
use aac_status::usage_findings::Finding;
use sha2::Digest;

mod publish_turns;

#[derive(Default)]
pub(crate) struct UsageSamples(aac_snapshot::history::RecentReadings);

impl UsageSamples {
    pub(crate) fn project(
        &mut self,
        root: &Path,
        cache: &crate::account_usage::AccountUsageCache,
    ) -> Option<UsageInput> {
        let now = i64::try_from(now_ms()).ok()?;
        let timestamp = chrono::DateTime::from_timestamp_millis(now)?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let accounts = cache.merged_accounts(&timestamp, now).ok()?;
        self.0.add(&accounts, now);
        let event = aac_snapshot::SampleEvent {
            accounts,
            sampled_at: now,
            history: None,
            long_burn: None,
        };
        let refresh = crate::account_usage::coordinator::read_refresh_seconds(root);
        let (mut snapshot, _) =
            aac_snapshot::build_snapshot_files(&event, refresh, Some(&self.0), &[], None);
        let accounts = std::mem::take(snapshot["accounts"].as_array_mut()?);
        (!accounts.is_empty()).then_some(UsageInput {
            accounts,
            sampled_at: now,
            stale_after_seconds: aac_snapshot::snapshot::stale_after_seconds(refresh) as i64,
        })
    }
}
use aac_status::produce::pin_lists::{PinList, PinLists};
use aac_status::produce::{Collected, ReadProblem, next_problem};
use aac_views::decline::Decline;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const COLLECT_EVERY_MS: u64 = 60_000;
const MACHINES_JSON: &str = "machines.json";
const MACHINES_MARKDOWN: &str = "machines.md";
const MACHINES_STALE_AFTER_MS: i64 = 5 * 60_000;
const MACHINE_PASS_DEADLINE_MS: u64 = 45_000;
const MACHINE_PROBE_CONCURRENCY: usize = 3;
const GIB: f64 = 1_073_741_824.0;
const HINT_GAP_MS: u64 = 5_000;
const PINNED_CACHE_FILE: &str = "pinned-threads.json";
const PINNED_CACHE_CAP: u64 = 16 * 1024 * 1024;

const PINNED_CACHE_AGE_KEPT_WITHIN_MS: i64 = 10 * 60_000;

const REPORTS: &str = "status-reports";
const QUOTA: &str = "status-quota";
const PINNED: &str = "status-pinned";
const COLLECTED: &str = "status-collected";
const ANSWERS: &str = "status-answers";
const FACTS: &str = "status-facts";
const OWNED_PINS: &str = "owned-pins";

type MachineRead = (String, Option<HostOs>, Option<String>, bool);
type PinReadFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<aac_status::pins::PinsRead, String>> + Send>>;

#[cfg(test)]
type PinRowReader = Arc<dyn Fn(String) -> PinReadFuture + Send + Sync>;

static LOCAL_SAMPLE_RUNNING: AtomicBool = AtomicBool::new(false);

struct LocalSamplePermit;

impl LocalSamplePermit {
    fn take() -> Option<Self> {
        LOCAL_SAMPLE_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for LocalSamplePermit {
    fn drop(&mut self) {
        LOCAL_SAMPLE_RUNNING.store(false, Ordering::Release);
    }
}

#[cfg(test)]
type MachineProbeOverride = Arc<
    dyn Fn(
            String,
            Option<HostOs>,
            Option<String>,
            bool,
            RunCancel,
        ) -> futures_util::future::BoxFuture<'static, Result<Sample, String>>
        + Send
        + Sync,
>;

#[cfg(test)]
type MachineShareWriteHook = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
type BrowserStateReader = Arc<
    dyn Fn(
            String,
            bool,
        )
            -> futures_util::future::BoxFuture<'static, Result<status_tools::BrowserState, String>>
        + Send
        + Sync,
>;

#[cfg(test)]
type SimlockReaderOverride = Arc<
    dyn Fn() -> futures_util::future::BoxFuture<'static, Result<SimlockReading, (String, bool)>>
        + Send
        + Sync,
>;

type StreamedBrowserResult = Result<
    Option<(
        Json,
        BTreeMap<String, Result<status_tools::BrowserState, String>>,
    )>,
    (String, bool),
>;

struct MachineReadings {
    samples: BTreeMap<String, Collected<Sample>>,
    graphics: BTreeMap<String, GraphicsReading>,
    fleet: BTreeMap<String, FleetHeld>,
    fleet_problems: Vec<String>,
}

#[derive(Debug)]
struct FleetRow {
    id: String,
    label: String,
    ssh: Option<String>,
    problems: Vec<String>,
}

struct FleetReading(Arc<std::sync::atomic::AtomicBool>);

impl Drop for FleetReading {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct FleetRead {
    rows: Vec<FleetRow>,
    problems: Vec<String>,
}

fn fleet_file_path(ccs_dir: &Path) -> std::path::PathBuf {
    if cfg!(test) {
        return ccs_dir.join("ops-fleet.test.json");
    }
    status_tools::browser_fleet_path()
}

#[derive(Clone)]
struct FleetHeld {
    label: String,
    ssh: Option<String>,
    problems: Vec<String>,
    system: Option<HostOs>,
    collected: Collected<Sample>,
}

struct GraphicsReading {
    cards: Vec<GraphicsCard>,
    read_at: i64,
}

struct MachineShareQueue {
    running: bool,
    generation: u64,
    pending: bool,
}

#[cfg(test)]
#[derive(Clone, Copy, Default)]
struct MachineShareEvent {
    requests: u64,
    running: bool,
    pending: bool,
    passes: u64,
    requests_at_release: u64,
}

struct MachineShareWriterGuard<'a> {
    queue: &'a Mutex<MachineShareQueue>,
    generation: u64,
    #[cfg(test)]
    events: &'a tokio::sync::watch::Sender<MachineShareEvent>,
}

impl Drop for MachineShareWriterGuard<'_> {
    fn drop(&mut self) {
        let mut queue = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        if queue.running && queue.generation == self.generation {
            queue.running = false;
            #[cfg(test)]
            self.events.send_modify(|event| {
                event.running = false;
                event.pending = queue.pending;
            });
        }
    }
}

#[cfg(test)]
type ZoneWalkGate =
    Arc<Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>>;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
fn test_clock_seed() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    4_000_000_000_000_000_u64 + NEXT.fetch_add(1, Ordering::Relaxed) * 1_000_000
}

fn clamp_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedPinsFile {
    version: u32,
    machines: Vec<SavedMachinePins>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedMachinePins {
    machine: String,
    read_at_ms: i64,
    #[serde(default)]
    not_shown: usize,
    pinned: Vec<aac_status::pins::PinnedThread>,
}

#[derive(Clone)]
struct RequestZone {
    name: String,
    zone: Zone,
    sample_now: u64,
}

#[derive(Clone)]
struct Published {
    zone_name: String,
    zone: Zone,
    generations: [Arc<Generation>; 6],
}

#[derive(Clone)]
enum PublishedState {
    Ready(Arc<Published>),
    Declined {
        zone_name: String,
        zone: Zone,
        reason: Decline,
    },
}

impl PublishedState {
    fn matches_zone(&self, time_zone: &str, zone: &Zone) -> bool {
        match self {
            PublishedState::Ready(published) => {
                published.zone_name == time_zone && published.zone == *zone
            }
            PublishedState::Declined {
                zone_name,
                zone: held,
                ..
            } => zone_name == time_zone && held == zone,
        }
    }
}

struct State {
    quota: Arc<Json>,
    registry: Arc<CompactRegistrySnapshot>,
    reports_rows: Arc<CompactAgentReportsState>,
    scan_times: crate::status_owned::ScanTimes,
    docs_rows: Arc<CompactStatusDocsState>,
    machines: BTreeMap<String, Collected<Sample>>,
    browsers: Collected<Vec<BrowserMachine>>,
    simlock: Collected<SimlockStatus>,
    simlock_workers: Option<Vec<&'static str>>,
    usage: Option<Arc<UsageInput>>,
    usage_findings: Arc<ByComputer>,
    answers: Arc<AnswersFeed>,
    pins: Arc<PinLists>,
    pinned: Arc<Json>,
    pinned_at: u64,
    pinned_offset: Option<i64>,
    pinned_dirty: bool,
    answers_dirty: bool,
    sources_dirty: bool,
    answers_gen: u64,
    pinned_gen: u64,
    sources_gen: u64,
    zone: Option<RequestZone>,
    hinted_at: Option<tokio::time::Instant>,
    hint_pending: bool,
    hint_timer: u64,
    hint_token: u64,
}

struct PublishSnapshot {
    quota: Arc<Json>,
    registry: Arc<CompactRegistrySnapshot>,
    reports_rows: Arc<CompactAgentReportsState>,
    scan_times: crate::status_owned::ScanTimes,
    docs_rows: Arc<CompactStatusDocsState>,
    machines: BTreeMap<String, Collected<Sample>>,
    browsers: Collected<Vec<BrowserMachine>>,
    simlock: Collected<SimlockStatus>,
    usage: Option<Arc<UsageInput>>,
    usage_findings: Arc<ByComputer>,
    answers: Arc<AnswersFeed>,
    pins: Arc<PinLists>,
    pinned: Arc<Json>,
    pinned_offset: Option<i64>,
    pinned_dirty: bool,
    answers_dirty: bool,
    sources_dirty: bool,
    answers_gen: u64,
    pinned_gen: u64,
    sources_gen: u64,
    zone: Option<RequestZone>,
}

type HeldSource = ([u8; 32], [u8; 32], Arc<Generation>);
type ChangedSource = (usize, &'static str, [u8; 32], [u8; 32], Arc<Generation>);

#[derive(Default)]
struct PublisherCache {
    held: HashMap<&'static str, HeldSource>,
    login_attention: crate::public_auth::native_owners::LoginAttention,
}

struct CollectingGuard<'a> {
    flag: &'a AtomicBool,
    #[cfg(test)]
    machine_share_events: Option<&'a tokio::sync::watch::Sender<MachineShareEvent>>,
}

impl<'a> CollectingGuard<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        Self {
            flag,
            #[cfg(test)]
            machine_share_events: None,
        }
    }

    #[cfg(test)]
    fn watching(mut self, events: &'a tokio::sync::watch::Sender<MachineShareEvent>) -> Self {
        self.machine_share_events = Some(events);
        self
    }
}

impl Drop for CollectingGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
        #[cfg(test)]
        if let Some(events) = self.machine_share_events {
            events.send_modify(|event| {
                event.passes += 1;
                event.requests_at_release = event.requests;
            });
        }
    }
}

impl State {
    fn new(default_zone: Option<RequestZone>) -> Self {
        Self {
            reports_rows: Arc::new(CompactAgentReportsState::empty()),
            scan_times: crate::status_owned::ScanTimes::default(),
            quota: Arc::new(Json::Null),
            registry: Arc::new(CompactRegistrySnapshot::initial()),
            docs_rows: Arc::new(CompactStatusDocsState::empty()),
            machines: aac_status::computers::machine_ids()
                .into_iter()
                .map(|machine| (machine.to_owned(), Collected::empty()))
                .collect(),
            browsers: Collected::empty(),
            simlock: Collected::empty(),
            simlock_workers: None,
            usage: None,
            usage_findings: Arc::default(),
            answers: Arc::new(AnswersFeed {
                answers: Vec::new(),
                sends: Vec::new(),
                problem: None,
            }),
            pins: Arc::new(unanswered_pins()),
            pinned: Arc::new(unread_pinned_panel()),
            pinned_at: 0,
            pinned_offset: None,
            pinned_dirty: true,
            answers_dirty: true,
            sources_dirty: true,
            answers_gen: 0,
            pinned_gen: 0,
            sources_gen: 0,
            zone: default_zone,
            hinted_at: None,
            hint_pending: false,
            hint_timer: 0,
            hint_token: 0,
        }
    }

    fn snapshot(&self) -> PublishSnapshot {
        PublishSnapshot {
            quota: Arc::clone(&self.quota),
            registry: Arc::clone(&self.registry),
            reports_rows: Arc::clone(&self.reports_rows),
            scan_times: self.scan_times.clone(),
            docs_rows: Arc::clone(&self.docs_rows),
            machines: self.machines.clone(),
            browsers: self.browsers.clone(),
            simlock: self.simlock.clone(),
            usage: self.usage.clone(),
            usage_findings: Arc::clone(&self.usage_findings),
            answers: Arc::clone(&self.answers),
            pins: Arc::clone(&self.pins),
            pinned: Arc::clone(&self.pinned),
            pinned_offset: self.pinned_offset,
            pinned_dirty: self.pinned_dirty,
            answers_dirty: self.answers_dirty,
            sources_dirty: self.sources_dirty,
            answers_gen: self.answers_gen,
            pinned_gen: self.pinned_gen,
            sources_gen: self.sources_gen,
            zone: self.zone.clone(),
        }
    }
}

#[cfg(test)]
fn empty_reports() -> CompactAgentReportsState {
    CompactAgentReportsState::empty()
}

fn default_request_zone(ccs_dir: &Path, now: u64) -> Option<RequestZone> {
    #[cfg(test)]
    return default_request_zone_inner(ccs_dir, now, None, None);
    #[cfg(not(test))]
    return default_request_zone_inner(ccs_dir, now);
}

#[cfg(test)]
fn default_request_zone_inner(
    ccs_dir: &Path,
    now: u64,
    record: Option<&Arc<Mutex<Vec<std::thread::ThreadId>>>>,
    walk_gate: Option<&ZoneWalkGate>,
) -> Option<RequestZone> {
    if let Some(record) = record
        && let Ok(mut threads) = record.lock()
    {
        threads.push(std::thread::current().id());
    }
    if let Some(gate) = walk_gate {
        let held = gate.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some((ready, resume)) = held {
            let _ = ready.send(());
            resume
                .recv_timeout(Duration::from_secs(90))
                .expect("the zone-walk test gate was not released within 90 seconds");
        }
    }
    zone_request(ccs_dir, now)
}

#[cfg(not(test))]
fn default_request_zone_inner(ccs_dir: &Path, now: u64) -> Option<RequestZone> {
    zone_request(ccs_dir, now)
}

fn zone_request(ccs_dir: &Path, now: u64) -> Option<RequestZone> {
    let now_i64 = clamp_i64(now);
    let (name, offsets) = crate::zone_facts::status_zone(ccs_dir, now_i64)?;
    Some(RequestZone {
        name,
        zone: offsets.zone,
        sample_now: now,
    })
}

pub(crate) struct Produce {
    feeds: Feeds,
    answers: Arc<AnswersOwned>,
    ccs_dir: PathBuf,
    agents: Option<Arc<crate::agent_transport::Agents>>,
    state: Mutex<State>,
    publisher: Mutex<PublisherCache>,
    published: Mutex<Option<PublishedState>>,
    published_tx: tokio::sync::watch::Sender<u64>,
    published_rx: tokio::sync::watch::Receiver<u64>,
    compose: StatusCompose,
    clock: AtomicU64,
    last_collect: AtomicU64,
    last_pins_collect: AtomicU64,
    last_machines_collect: AtomicU64,
    collecting: AtomicBool,
    collecting_pins: AtomicBool,
    collecting_machines: AtomicBool,
    pins_read_lock: tokio::sync::Mutex<()>,
    saved_pins: Mutex<Option<SavedPinsFile>>,
    last_owned_pins_hash: Mutex<Option<[u8; 32]>>,
    machine_share_queue: Mutex<MachineShareQueue>,
    fleet: Mutex<BTreeMap<String, FleetHeld>>,
    fleet_file: Mutex<std::path::PathBuf>,
    fleet_reading: Arc<std::sync::atomic::AtomicBool>,
    fleet_problems: Mutex<Vec<String>>,
    publish_turns: publish_turns::PublishTurns,
    zone_checked_day: AtomicU64,
    #[cfg(test)]
    publish_delay_ms: AtomicU64,
    #[cfg(test)]
    publish_panic_once: AtomicBool,
    #[cfg(test)]
    publish_entered: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(test)]
    pin_cache_writes: AtomicU64,
    #[cfg(test)]
    zone_checks: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(test)]
    before_commit: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    #[cfg(test)]
    jobs_now_override: Arc<AtomicU64>,
    #[cfg(test)]
    zone_walk_threads: Arc<Mutex<Vec<std::thread::ThreadId>>>,
    #[cfg(test)]
    jobs_ticks: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(test)]
    jobs_tick_ms: Arc<std::sync::atomic::AtomicU64>,
    #[cfg(test)]
    pins_reader_override: Mutex<Option<Arc<dyn Fn() -> PinLists + Send + Sync>>>,
    #[cfg(test)]
    pin_row_override: Mutex<Option<PinRowReader>>,
    #[cfg(test)]
    skip_background_pins: AtomicBool,
    #[cfg(test)]
    background_collects: AtomicU64,
    #[cfg(test)]
    machine_probe_override: Mutex<Option<MachineProbeOverride>>,
    #[cfg(test)]
    browser_state_override: Mutex<Option<BrowserStateReader>>,
    #[cfg(test)]
    machine_share_write_hook: Mutex<Option<MachineShareWriteHook>>,
    #[cfg(test)]
    machine_pass_deadline_ms: AtomicU64,
    #[cfg(test)]
    machine_probe_concurrency: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    machine_collects: AtomicU64,
    #[cfg(test)]
    machine_share_events: tokio::sync::watch::Sender<MachineShareEvent>,
    #[cfg(test)]
    hold_side_reads: AtomicBool,
    #[cfg(test)]
    simlock_override: Mutex<Option<SimlockReaderOverride>>,
    #[cfg(test)]
    collect_test_gate: tokio::sync::Mutex<()>,
    #[cfg(test)]
    collect_attempts: AtomicU64,
    #[cfg(test)]
    collect_queue_ticks: Mutex<Vec<u64>>,
    #[cfg(test)]
    jobs_clock_hook: Mutex<Option<Arc<dyn Fn() -> u64 + Send + Sync>>>,
    #[cfg(test)]
    zone_walk_gate: ZoneWalkGate,
}

impl Produce {
    #[cfg(test)]
    pub(crate) fn new(feeds: Feeds, answers: Arc<AnswersOwned>, ccs_dir: PathBuf) -> Arc<Self> {
        Self::with_agents(feeds, answers, ccs_dir, None)
    }

    pub(crate) fn with_agents(
        feeds: Feeds,
        answers: Arc<AnswersOwned>,
        ccs_dir: PathBuf,
        agents: Option<Arc<crate::agent_transport::Agents>>,
    ) -> Arc<Self> {
        let default_zone = default_request_zone(&ccs_dir, now_ms());
        let fleet_file = fleet_file_path(&ccs_dir);
        let (published_tx, published_rx) = tokio::sync::watch::channel(0u64);
        let produce = Arc::new(Self {
            feeds,
            answers,
            ccs_dir,
            agents,
            state: Mutex::new(State::new(default_zone)),
            publisher: Mutex::new(PublisherCache::default()),
            published: Mutex::new(None),
            published_tx,
            published_rx,
            compose: StatusCompose::default(),
            #[cfg(test)]
            clock: AtomicU64::new(test_clock_seed()),
            #[cfg(not(test))]
            clock: AtomicU64::new(0),
            last_collect: AtomicU64::new(0),
            last_pins_collect: AtomicU64::new(0),
            last_machines_collect: AtomicU64::new(0),
            collecting: AtomicBool::new(false),
            collecting_pins: AtomicBool::new(false),
            collecting_machines: AtomicBool::new(false),
            pins_read_lock: tokio::sync::Mutex::new(()),
            saved_pins: Mutex::new(None),
            last_owned_pins_hash: Mutex::new(None),
            machine_share_queue: Mutex::new(MachineShareQueue {
                running: false,
                generation: 0,
                pending: false,
            }),
            fleet: Mutex::new(BTreeMap::new()),
            fleet_file: Mutex::new(fleet_file),
            fleet_reading: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fleet_problems: Mutex::new(Vec::new()),
            publish_turns: publish_turns::PublishTurns::default(),
            #[cfg(test)]
            publish_delay_ms: AtomicU64::new(0),
            #[cfg(test)]
            publish_panic_once: AtomicBool::new(false),
            #[cfg(test)]
            publish_entered: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            #[cfg(test)]
            pin_cache_writes: AtomicU64::new(0),
            zone_checked_day: AtomicU64::new(0),
            #[cfg(test)]
            zone_checks: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            #[cfg(test)]
            before_commit: Mutex::new(None),
            #[cfg(test)]
            jobs_now_override: Arc::new(AtomicU64::new(0)),
            #[cfg(test)]
            zone_walk_threads: Arc::new(Mutex::new(Vec::new())),
            #[cfg(test)]
            jobs_ticks: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            #[cfg(test)]
            jobs_tick_ms: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            #[cfg(test)]
            pins_reader_override: Mutex::new(None),
            #[cfg(test)]
            pin_row_override: Mutex::new(None),
            #[cfg(test)]
            skip_background_pins: AtomicBool::new(false),
            #[cfg(test)]
            background_collects: AtomicU64::new(0),
            #[cfg(test)]
            machine_probe_override: Mutex::new(None),
            #[cfg(test)]
            browser_state_override: Mutex::new(None),
            #[cfg(test)]
            machine_share_write_hook: Mutex::new(None),
            #[cfg(test)]
            machine_pass_deadline_ms: AtomicU64::new(0),
            #[cfg(test)]
            machine_probe_concurrency: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            machine_collects: AtomicU64::new(0),
            #[cfg(test)]
            machine_share_events: tokio::sync::watch::channel(MachineShareEvent::default()).0,
            #[cfg(test)]
            hold_side_reads: AtomicBool::new(false),
            #[cfg(test)]
            simlock_override: Mutex::new(None),
            #[cfg(test)]
            collect_test_gate: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            collect_attempts: AtomicU64::new(0),
            #[cfg(test)]
            collect_queue_ticks: Mutex::new(Vec::new()),
            #[cfg(test)]
            jobs_clock_hook: Mutex::new(None),
            #[cfg(test)]
            zone_walk_gate: Arc::new(Mutex::new(None)),
        });
        produce.load_saved_pins(now_ms());
        produce.state().answers_dirty = false;
        produce.publish(None, true);
        produce
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn next_generation(&self, now: u64) -> u64 {
        let mut last = self.clock.load(Ordering::Relaxed);
        loop {
            let next = (last + 1).max(now.saturating_mul(1000));
            match self
                .clock
                .compare_exchange(last, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return next,
                Err(held) => last = held,
            }
        }
    }

    pub(crate) fn set_usage(self: &Arc<Self>, usage: Option<UsageInput>) {
        {
            let mut state = self.state();
            state.usage = usage.map(Arc::new);
            state.sources_dirty = true;
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
        self.trigger_publish();
    }

    pub(crate) async fn follow_usage_findings(self: Arc<Self>, live: Arc<Live>) {
        let mut findings = live.findings().subscribe();
        drop(live);
        loop {
            let found = Arc::clone(&findings.borrow_and_update());
            self.set_usage_findings(found);
            if findings.changed().await.is_err() {
                return;
            }
        }
    }

    fn set_usage_findings(self: &Arc<Self>, found: Arc<ByComputer>) {
        {
            let mut state = self.state();
            if state.usage_findings == found {
                return;
            }
            state.usage_findings = found;
            state.sources_dirty = true;
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
        self.trigger_publish();
    }

    pub(crate) fn mark_answers(self: &Arc<Self>) {
        {
            let mut state = self.state();
            state.answers_dirty = true;
            state.pinned_dirty = true;
            state.sources_dirty = true;
            state.answers_gen = state.answers_gen.wrapping_add(1);
            state.pinned_gen = state.pinned_gen.wrapping_add(1);
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
        self.trigger_publish();
    }

    pub(crate) fn poll_answers(self: &Arc<Self>) {
        {
            let mut state = self.state();
            state.answers_dirty = true;
            state.answers_gen = state.answers_gen.wrapping_add(1);
        }
        self.trigger_publish();
    }

    fn machine_share_snapshot(&self) -> Option<(MachineReadings, i64)> {
        let state = self.state();
        if !state
            .machines
            .values()
            .any(|machine| machine.data.is_some() || machine.error.is_some())
        {
            return None;
        }
        Some((
            MachineReadings {
                samples: state.machines.clone(),
                graphics: graphics_readings(state.browsers.data.as_deref().unwrap_or_default()),
                fleet: (*self.fleet_lock()).clone(),
                fleet_problems: self
                    .fleet_problems
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            },
            clamp_i64(self.jobs_clock()),
        ))
    }

    fn request_machines_share_write(self: &Arc<Self>) {
        let generation = {
            let mut queue = self
                .machine_share_queue
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            queue.pending = true;
            let generation = if queue.running {
                None
            } else {
                queue.running = true;
                queue.generation = queue.generation.wrapping_add(1);
                Some(queue.generation)
            };
            #[cfg(test)]
            self.machine_share_events.send_modify(|event| {
                event.requests += 1;
                event.running = queue.running;
                event.pending = queue.pending;
            });
            generation
        };
        let Some(generation) = generation else {
            return;
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let owner = Arc::clone(self);
            handle.spawn_blocking(move || owner.run_machine_share_writer(generation));
        } else {
            let owner = Arc::clone(self);
            std::thread::spawn(move || owner.run_machine_share_writer(generation));
        }
    }

    fn run_machine_share_writer(self: &Arc<Self>, generation: u64) {
        let _guard = MachineShareWriterGuard {
            queue: &self.machine_share_queue,
            generation,
            #[cfg(test)]
            events: &self.machine_share_events,
        };
        loop {
            let wanted = {
                let mut queue = self
                    .machine_share_queue
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                if queue.pending {
                    queue.pending = false;
                } else {
                    queue.running = false;
                }
                let running = queue.running;
                #[cfg(test)]
                self.machine_share_events.send_modify(|event| {
                    event.running = running;
                    event.pending = false;
                });
                running
            };
            if !wanted {
                break;
            }
            let Some((readings, now)) = self.machine_share_snapshot() else {
                continue;
            };
            publish_machines(&self.ccs_dir, &readings, now);
            #[cfg(test)]
            {
                let hook = self
                    .machine_share_write_hook
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                if let Some(hook) = hook {
                    hook();
                }
            }
        }
    }

    fn trigger_publish(self: &Arc<Self>) {
        if self.publish_turns.ask() {
            let owner = Arc::clone(self);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn_blocking(move || owner.run_publish_loop());
            } else {
                std::thread::spawn(move || owner.run_publish_loop());
            }
        }
    }

    fn run_publish_loop(self: &Arc<Self>) {
        while self.publish_turns.pass(|| {
            let prewarm = self.current_published().is_some();
            self.publish_once_and_hint(prewarm);
        }) {}
    }

    pub(crate) async fn jobs(self: Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) {
        loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            #[cfg(test)]
            self.jobs_ticks.fetch_add(1, Ordering::SeqCst);
            let now = self.jobs_clock();
            let day = now.div_euclid(86_400_000);
            if day != self.zone_checked_day.load(Ordering::Acquire) {
                self.zone_checked_day.store(day, Ordering::Release);
                let ccs_dir = self.ccs_dir.clone();
                #[cfg(test)]
                let record = Arc::clone(&self.zone_walk_threads);
                #[cfg(test)]
                let walk_gate = Arc::clone(&self.zone_walk_gate);
                let zone_walk = tokio::task::spawn_blocking(move || {
                    #[cfg(test)]
                    {
                        default_request_zone_inner(&ccs_dir, now, Some(&record), Some(&walk_gate))
                    }
                    #[cfg(not(test))]
                    {
                        default_request_zone(&ccs_dir, now)
                    }
                })
                .await
                .unwrap_or(None);
                if let Some(next_zone) = zone_walk {
                    #[cfg(test)]
                    self.zone_checks.fetch_add(1, Ordering::SeqCst);
                    let rolled = {
                        let mut state = self.state();
                        if state.zone.as_ref().is_some_and(|held| {
                            held.name == next_zone.name && held.zone != next_zone.zone
                        }) {
                            state.zone = Some(next_zone);
                            state.pinned_dirty = true;
                            state.sources_dirty = true;
                            state.pinned_gen = state.pinned_gen.wrapping_add(1);
                            state.sources_gen = state.sources_gen.wrapping_add(1);
                            true
                        } else {
                            false
                        }
                    };
                    if rolled {
                        self.trigger_publish();
                    }
                }
            }
            let now = self.jobs_clock();
            let machines_collected = self.last_machines_collect.load(Ordering::Relaxed);
            let machines_wanted = now.saturating_sub(machines_collected) >= COLLECT_EVERY_MS
                && !self.collecting_machines.load(Ordering::Acquire);
            if machines_wanted {
                let owner = Arc::clone(&self);
                if owner.try_reserve_machines_pass(now) {
                    tokio::spawn(async move { owner.collect_machines_reserved().await });
                }
            }
            let collected = self.last_collect.load(Ordering::Relaxed);
            let wanted = now.saturating_sub(collected) >= COLLECT_EVERY_MS
                && !self.collecting.load(Ordering::Acquire);
            if wanted {
                #[cfg(test)]
                self.collect_queue_ticks
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(self.jobs_ticks.load(Ordering::SeqCst));
                let owner = Arc::clone(&self);
                tokio::spawn(async move { owner.collect().await });
            } else {
                #[cfg(test)]
                let skip_pins = self.skip_background_pins.load(Ordering::Acquire);
                #[cfg(not(test))]
                let skip_pins = false;
                let pins_collected = self.last_pins_collect.load(Ordering::Relaxed);
                let pins_due = !skip_pins
                    && now.saturating_sub(pins_collected) >= COLLECT_EVERY_MS
                    && !self.collecting.load(Ordering::Acquire)
                    && !self.collecting_pins.load(Ordering::Acquire);
                if pins_due {
                    let owner = Arc::clone(&self);
                    tokio::spawn(async move { owner.collect_pins().await });
                }
            }
            #[cfg(test)]
            let tick_ms = match self.jobs_tick_ms.load(Ordering::SeqCst) {
                0 => 5_000,
                ms => ms,
            };
            #[cfg(not(test))]
            let tick_ms = 5_000u64;
            tokio::time::sleep(Duration::from_millis(tick_ms)).await;
        }
    }

    fn jobs_clock(&self) -> u64 {
        #[cfg(test)]
        {
            let hook = self
                .jobs_clock_hook
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(hook) = hook {
                return hook();
            }
            let override_now = self.jobs_now_override.load(Ordering::SeqCst);
            if override_now > 0 {
                return override_now;
            }
        }
        now_ms()
    }

    fn maybe_collect(self: &Arc<Self>) {
        let now = self.jobs_clock();
        let machines_collected = self.last_machines_collect.load(Ordering::Relaxed);
        if now.saturating_sub(machines_collected) >= COLLECT_EVERY_MS
            && !self.collecting_machines.load(Ordering::Acquire)
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let owner = Arc::clone(self);
            if owner.try_reserve_machines_pass(now) {
                handle.spawn(async move { owner.collect_machines_reserved().await });
            }
        }
        let collected = self.last_collect.load(Ordering::Relaxed);
        if now.saturating_sub(collected) < COLLECT_EVERY_MS {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if self
            .collecting
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if now.saturating_sub(self.last_collect.load(Ordering::Relaxed)) < COLLECT_EVERY_MS {
            self.collecting.store(false, Ordering::Release);
            return;
        }
        self.last_collect.store(now, Ordering::Relaxed);
        let owner = Arc::clone(self);
        handle.spawn(async move { owner.collect_running().await });
    }

    pub(crate) async fn collect(self: &Arc<Self>) {
        #[cfg(test)]
        self.collect_attempts.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        let _collect_gate = self.collect_test_gate.lock().await;
        if self
            .collecting
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let now = self.jobs_clock();
        if now.saturating_sub(self.last_collect.load(Ordering::Relaxed)) < COLLECT_EVERY_MS {
            self.collecting.store(false, Ordering::Release);
            return;
        }
        self.last_collect.store(now, Ordering::Relaxed);
        #[cfg(test)]
        {
            self.background_collects.fetch_add(1, Ordering::SeqCst);
            self.collecting.store(false, Ordering::Release);
            if !self.skip_background_pins.load(Ordering::Acquire) {
                self.collect_pins().await;
            }
        }
        #[cfg(not(test))]
        self.collect_running().await;
    }

    pub(crate) async fn collect_pins(self: &Arc<Self>) {
        if self
            .collecting_pins
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let _guard = CollectingGuard::new(&self.collecting_pins);
        let rows = computers_rows();
        let local = local_machine();
        let now = now_ms();
        self.last_pins_collect.store(now, Ordering::Relaxed);
        self.collect_pins_locked(&rows, &local, now).await;
        let owner = Arc::clone(self);
        let _ = tokio::task::spawn_blocking(move || owner.publish_once_and_hint(true)).await;
    }

    async fn collect_pins_locked(
        self: &Arc<Self>,
        rows: &[(String, String, Option<String>)],
        local: &str,
        now: u64,
    ) {
        let _lock = self.pins_read_lock.lock().await;
        let previous = self.state().pins.as_ref().clone();
        #[cfg(test)]
        let full_reader = self
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        #[cfg(test)]
        if let Some(reader) = full_reader {
            let pins = reader();
            self.last_pins_collect.store(now, Ordering::Relaxed);
            self.push_owned_pins(&pins, now);
            self.hold_pins(pins);
            return;
        }
        let owner = Arc::clone(self);
        let on_update = move |pins: &PinLists, first_answer: bool| {
            owner.hold_pins(pins.clone());
            if first_answer {
                owner.trigger_publish();
            }
        };
        #[cfg(test)]
        let row_reader = self
            .pin_row_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        #[cfg(test)]
        let pins = if let Some(reader) = row_reader {
            read_pins_streaming(
                rows,
                local,
                previous,
                move |machine, _host, _alias, _is_local| (reader)(machine),
                on_update,
            )
            .await
        } else {
            read_pins(rows, local, previous, self.agents.as_ref(), on_update).await
        };
        #[cfg(not(test))]
        let pins = read_pins(rows, local, previous, self.agents.as_ref(), on_update).await;
        self.save_pins(&pins);
        self.last_pins_collect.store(now, Ordering::Relaxed);
        self.push_owned_pins(&pins, now);
        self.hold_pins(pins);
    }

    fn hold_pins(&self, pins: PinLists) {
        let mut state = self.state();
        state.pins = Arc::new(pins);
        state.pinned_dirty = true;
        state.sources_dirty = true;
        state.pinned_gen = state.pinned_gen.wrapping_add(1);
        state.sources_gen = state.sources_gen.wrapping_add(1);
    }

    fn hold_browsers(&self, rows: Vec<BrowserMachine>, fleet: &HashSet<String>, now: i64) {
        let waiting = aac_status::computers::machine_ids()
            .into_iter()
            .filter(|id| fleet.contains(*id) && !rows.iter().any(|row| row.machine == *id))
            .map(str::to_owned)
            .collect();
        let problems = browsers::problems(&rows);
        let mut state = self.state();
        state.browsers = Collected::succeeded(rows, now)
            .with_problems(problems)
            .still_waiting_for(waiting);
        state.sources_dirty = true;
        state.sources_gen = state.sources_gen.wrapping_add(1);
    }

    fn load_saved_pins(&self, now: u64) {
        let Some(file) = read_saved_pins(&self.ccs_dir) else {
            return;
        };
        let mut pins = unanswered_pins();
        for (machine, list) in saved_lists(&file, clamp_i64(now)) {
            pins.put(&machine, list);
        }
        *self.saved_pins.lock().unwrap_or_else(|p| p.into_inner()) = Some(file);
        self.hold_pins(pins);
    }

    fn save_pins(&self, pins: &PinLists) {
        let file = SavedPinsFile {
            version: 1,
            machines: pins
                .iter()
                .filter_map(|(machine, state)| {
                    let (list, read_at_ms) = state.list()?;
                    Some(SavedMachinePins {
                        machine: machine.to_owned(),
                        read_at_ms,
                        not_shown: list.not_shown,
                        pinned: list.pinned.clone(),
                    })
                })
                .collect(),
        };
        let mut held = self.saved_pins.lock().unwrap_or_else(|p| p.into_inner());
        let unchanged = held
            .as_ref()
            .map_or(file.machines.is_empty(), |held| held.still_tells(&file));
        if unchanged {
            return;
        }
        let Ok(text) = serde_json::to_string(&file) else {
            return;
        };
        let directory = self.ccs_dir.join("status");
        if std::fs::create_dir_all(&directory).is_err() {
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(test)]
        self.pin_cache_writes.fetch_add(1, Ordering::Relaxed);
        if aac_files::share::write_atomically(&directory, PINNED_CACHE_FILE, &text, 0o600).is_ok() {
            *held = Some(file);
        }
    }

    #[cfg(test)]
    fn machine_probe(&self) -> Option<MachineProbeOverride> {
        self.machine_probe_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    async fn probe_machine(
        &self,
        _machine: String,
        host: Option<HostOs>,
        alias: Option<String>,
        is_local: bool,
        cancel: RunCancel,
    ) -> Result<Sample, String> {
        #[cfg(test)]
        if let Some(probe) = self.machine_probe() {
            return probe(_machine, host, alias, is_local, cancel).await;
        }
        if is_local {
            if cancel.is_cancelled() {
                return Err("The machine did not answer in time.".to_owned());
            }
            let Some(permit) = LocalSamplePermit::take() else {
                return Err("The machine did not answer in time.".to_owned());
            };
            return tokio::task::spawn_blocking(move || {
                let _permit = permit;
                local_sample()
            })
            .await
            .unwrap_or_else(|_| Err("The machine did not answer.".to_owned()));
        }
        match (host, alias) {
            (Some(host), Some(alias)) => read_remote(host, &alias, cancel).await,
            (None, Some(ssh)) => self.read_fleet_machine(&_machine, &ssh, cancel).await,
            _ => Err("No ssh host is configured for this machine.".to_owned()),
        }
    }

    fn fleet_lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, FleetHeld>> {
        self.fleet.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn fleet_file(&self) -> std::path::PathBuf {
        self.fleet_file
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    #[cfg(test)]
    fn set_fleet_file(&self, path: std::path::PathBuf) {
        *self.fleet_file.lock().unwrap_or_else(|p| p.into_inner()) = path;
    }

    fn set_fleet_problems(&self, problems: Vec<String>) {
        *self
            .fleet_problems
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = problems;
    }

    fn start_fleet_read(self: &Arc<Self>) -> Option<tokio::task::JoinHandle<Result<Json, String>>> {
        if self.fleet_reading.swap(true, Ordering::AcqRel) {
            return None;
        }
        let path = self.fleet_file();
        let reading = Arc::clone(&self.fleet_reading);
        Some(tokio::task::spawn_blocking(move || {
            let _done = FleetReading(reading);
            status_tools::read_browser_fleet_at(&path)
        }))
    }

    fn replace_fleet(&self, rows: &[FleetRow]) {
        let mut held = self.fleet_lock();
        let prior = std::mem::take(&mut *held);
        *held = rows
            .iter()
            .map(|row| {
                let before = prior.get(&row.id);
                (
                    row.id.clone(),
                    FleetHeld {
                        label: row.label.clone(),
                        ssh: row.ssh.clone(),
                        problems: row.problems.clone(),
                        system: before.and_then(|before| before.system),
                        collected: before
                            .map(|before| before.collected.clone())
                            .unwrap_or_else(Collected::empty),
                    },
                )
            })
            .collect();
    }

    fn fleet_system(&self, id: &str) -> Option<HostOs> {
        self.fleet_lock().get(id).and_then(|held| held.system)
    }

    fn remember_fleet_system(&self, id: &str, system: HostOs) {
        let mut held = self.fleet_lock();
        if let Some(entry) = held.get_mut(id) {
            entry.system = Some(system);
        }
    }

    fn hold_fleet_result(&self, id: &str, result: &Result<Sample, String>, now: i64) {
        let mut held = self.fleet_lock();
        if let Some(entry) = held.get_mut(id) {
            entry.collected = apply_machine(entry.collected.clone(), result.clone(), now);
        }
    }

    fn finish_fleet(&self, rows: &[FleetRow], finished: &HashSet<String>, now: i64) {
        let mut held = self.fleet_lock();
        for row in rows {
            if row.ssh.is_none() || finished.contains(&row.id) {
                continue;
            }
            if let Some(entry) = held.get_mut(&row.id) {
                entry.collected = apply_machine(
                    entry.collected.clone(),
                    Err("The machine did not answer in time.".to_owned()),
                    now,
                );
            }
        }
    }

    async fn read_fleet_machine(
        &self,
        machine: &str,
        ssh: &str,
        cancel: RunCancel,
    ) -> Result<Sample, String> {
        let (result, system) = fleet_sample_with(
            self.fleet_system(machine),
            |host| read_remote(host, ssh, cancel.clone()),
            &mut || Box::pin(ask_remote_system(ssh.to_owned(), cancel.clone())),
        )
        .await;
        if let Some(system) = system {
            self.remember_fleet_system(machine, system);
        }
        result
    }

    async fn read_machine_results_with(
        &self,
        reads: Vec<MachineRead>,
        deadline_ms: u64,
        concurrency: usize,
        mut on_result: impl FnMut(String, &Result<Sample, String>),
    ) -> Vec<(String, Result<Sample, String>)> {
        use futures_util::stream::{FuturesUnordered, StreamExt};
        let mut queued = reads.into_iter();
        let mut pending = FuturesUnordered::new();
        let mut finished = Vec::new();
        let started = tokio::time::Instant::now();
        let (active_budget, _cleanup_budget) = deadline_budget(deadline_ms);
        let active_deadline = started + active_budget;
        let hard_deadline = started + Duration::from_millis(deadline_ms);
        let limit = concurrency.max(1);
        let cancel_token = aac_transport::CancellationToken::new();
        'collect: loop {
            while pending.len() < limit {
                let Some((machine, host, alias, is_local)) = queued.next() else {
                    break;
                };
                let probe_cancel = RunCancel::new(cancel_token.clone(), Some(hard_deadline));
                pending.push(async move {
                    let sample = self
                        .probe_machine(machine.clone(), host, alias, is_local, probe_cancel)
                        .await;
                    (machine, sample)
                });
            }
            if pending.is_empty() {
                break 'collect;
            }
            tokio::select! {
                _ = tokio::time::sleep_until(active_deadline) => {
                    cancel_token.cancel();
                    break 'collect;
                }
                result = pending.next() => {
                    match result {
                        Some((machine, outcome)) => {
                            on_result(machine.clone(), &outcome);
                            finished.push((machine, outcome));
                        }
                        None => break 'collect,
                    }
                }
            }
        }
        if !pending.is_empty() {
            cancel_token.cancel();
            let drain = async { while pending.next().await.is_some() {} };
            let _ = tokio::time::timeout_at(hard_deadline, drain).await;
        }
        drop(pending);
        finished
    }

    fn try_reserve_machines_pass(&self, now: u64) -> bool {
        if self
            .collecting_machines
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        if now.saturating_sub(self.last_machines_collect.load(Ordering::Relaxed)) < COLLECT_EVERY_MS
        {
            self.collecting_machines.store(false, Ordering::Release);
            return false;
        }
        self.last_machines_collect.store(now, Ordering::Relaxed);
        true
    }

    async fn collect_machines_reserved(self: &Arc<Self>) {
        let guard = CollectingGuard::new(&self.collecting_machines);
        #[cfg(test)]
        if self.machine_probe().is_none() && !self.ccs_dir.join("machine-probes.test").is_file() {
            return;
        }
        #[cfg(test)]
        let guard = guard.watching(&self.machine_share_events);
        #[cfg(test)]
        self.machine_collects.fetch_add(1, Ordering::SeqCst);
        let rows = computers_rows();
        let fleet_task = self.start_fleet_read();
        let local = local_machine();
        let now = self.jobs_clock();
        let mut reads = Vec::new();
        for (machine, os, alias) in &rows {
            reads.push((
                machine.clone(),
                HostOs::of(os),
                alias.clone(),
                *machine == local,
            ));
        }
        let machine_ids: Vec<String> = rows.iter().map(|(machine, _, _)| machine.clone()).collect();
        #[cfg(test)]
        let deadline_ms = match self.machine_pass_deadline_ms.load(Ordering::SeqCst) {
            0 => MACHINE_PASS_DEADLINE_MS,
            ms => ms,
        };
        #[cfg(not(test))]
        let deadline_ms = MACHINE_PASS_DEADLINE_MS;
        #[cfg(test)]
        let concurrency = match self.machine_probe_concurrency.load(Ordering::SeqCst) {
            0 => MACHINE_PROBE_CONCURRENCY,
            value => value,
        };
        #[cfg(not(test))]
        let concurrency = MACHINE_PROBE_CONCURRENCY;
        let now_i64 = clamp_i64(now);
        let pass_deadline = tokio::time::Instant::now() + Duration::from_millis(deadline_ms);
        let owner = Arc::clone(self);
        let seven = self.read_machine_results_with(
            reads,
            deadline_ms,
            concurrency,
            move |machine, result| {
                let mut state = owner.state();
                let before = state
                    .machines
                    .get(&machine)
                    .cloned()
                    .unwrap_or_else(Collected::empty);
                let first_answer = before.data.is_none() && before.error.is_none();
                state
                    .machines
                    .insert(machine, apply_machine(before, result.clone(), now_i64));
                state.sources_dirty = true;
                state.sources_gen = state.sources_gen.wrapping_add(1);
                drop(state);
                if first_answer {
                    owner.trigger_publish();
                }
            },
        );
        let fleet_owner = Arc::clone(self);
        let fleet_beside = async move {
            let read = match fleet_task {
                Some(task) => match tokio::time::timeout_at(pass_deadline, task).await {
                    Ok(Ok(read)) => Some(read),
                    _ => None,
                },
                None => None,
            };
            let mut fleet_problems = Vec::new();
            let fleet: Vec<FleetRow> = match read {
                Some(Ok(fleet)) => {
                    let read = fleet_extra_rows(&fleet);
                    fleet_problems = read.problems;
                    read.rows
                }
                Some(Err(_)) => Vec::new(),
                None => {
                    fleet_problems.push(
                        "The fleet file was not read in time; the computers it lists are not listed this time."
                            .to_owned(),
                    );
                    Vec::new()
                }
            };
            fleet_owner.replace_fleet(&fleet);
            fleet_owner.set_fleet_problems(fleet_problems);
            let fleet_reads: Vec<MachineRead> = fleet
                .iter()
                .filter_map(|row| {
                    row.ssh
                        .as_ref()
                        .map(|ssh| (row.id.clone(), None, Some(ssh.clone()), false))
                })
                .collect();
            let mut fleet_finished: HashSet<String> = HashSet::new();
            if !fleet_reads.is_empty() {
                let left = pass_deadline
                    .saturating_duration_since(tokio::time::Instant::now())
                    .as_millis() as u64;
                if left > 0 {
                    let owner = Arc::clone(&fleet_owner);
                    let read = fleet_owner
                        .read_machine_results_with(
                            fleet_reads,
                            left,
                            concurrency,
                            move |machine, result| {
                                owner.hold_fleet_result(&machine, result, now_i64);
                            },
                        )
                        .await;
                    fleet_finished = read.into_iter().map(|(machine, _)| machine).collect();
                }
            }
            (fleet, fleet_finished)
        };
        let (finished, (fleet, fleet_finished)) = tokio::join!(seven, fleet_beside);
        let mut finished_ids: HashSet<String> =
            finished.into_iter().map(|(machine, _)| machine).collect();
        {
            let mut state = self.state();
            for machine in machine_ids {
                if finished_ids.remove(&machine) {
                    continue;
                }
                let result = Err("The machine did not answer in time.".to_owned());
                let before = state
                    .machines
                    .get(&machine)
                    .cloned()
                    .unwrap_or_else(Collected::empty);
                state
                    .machines
                    .insert(machine, apply_machine(before, result, now_i64));
            }
            state.sources_dirty = true;
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
        self.finish_fleet(&fleet, &fleet_finished, now_i64);
        self.request_machines_share_write();
        drop(guard);
        self.trigger_publish();
    }

    #[cfg(test)]
    pub(crate) async fn collect_machines(self: &Arc<Self>) {
        let now = self.jobs_clock();
        if !self.try_reserve_machines_pass(now) {
            return;
        }
        self.collect_machines_reserved().await;
    }

    #[cfg(test)]
    async fn collect_machines_running(self: &Arc<Self>) {
        if self
            .collecting_machines
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.collect_machines_reserved().await;
    }

    async fn collect_running(self: &Arc<Self>) {
        let _guard = CollectingGuard::new(&self.collecting);
        let rows = computers_rows();
        let local = local_machine();
        let now = now_ms();
        let cached_workers = self.state().simlock_workers.clone();
        let now_i64 = clamp_i64(now);
        let browser_local = local.clone();
        let workers_for_browsers = cached_workers.clone();
        #[cfg(test)]
        let override_read = self
            .simlock_override
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let sides_fut = {
            let owner = Arc::clone(self);
            async move {
                #[cfg(test)]
                let simlock_owner = Arc::clone(&owner);
                let simlock_fut = async move {
                    #[cfg(test)]
                    if let Some(read) = override_read {
                        return read().await;
                    }
                    #[cfg(test)]
                    {
                        let mut held = false;
                        while simlock_owner.hold_side_reads.load(Ordering::Acquire) {
                            held = true;
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        if held {
                            return Err((
                                "The Simlock route is held by the test.".to_owned(),
                                false,
                            ));
                        }
                    }
                    read_simlock().await
                };
                let browsers_fut = async move {
                    #[cfg(test)]
                    {
                        let mut held = false;
                        while owner.hold_side_reads.load(Ordering::Acquire) {
                            held = true;
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        if held {
                            return Err((
                                "The browser route is held by the test.".to_owned(),
                                false,
                            ));
                        }
                    }
                    read_browsers_streaming(
                        &owner,
                        &browser_local,
                        workers_for_browsers.as_deref(),
                        None,
                        now_i64,
                    )
                    .await
                };
                tokio::join!(simlock_fut, browsers_fut)
            }
        };
        let pins_fut = self.collect_pins_locked(&rows, &local, now);
        let ((simlock_result, browsers_result), ()) = tokio::join!(sides_fut, pins_fut);
        let browser_failure = match browsers_result {
            Ok(Some((fleet, states))) => {
                if let Ok(reading) = &simlock_result {
                    let fresh_workers = reading.workers.clone();
                    let workers = fresh_workers.or(cached_workers);
                    if let Err((reason, missing)) = finish_browser_rows_with_simlock(
                        self,
                        &fleet,
                        states,
                        &local,
                        workers.as_deref(),
                        Some(&reading.raw),
                        now_i64,
                    )
                    .await
                    {
                        Some((reason, missing))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            Ok(None) => None,
            Err(failure) => Some(failure),
        };
        {
            let mut state = self.state();
            if let Some((reason, missing)) = browser_failure {
                let before = state.browsers.clone();
                state.browsers = before.failed(&reason, now_i64, missing);
            }
            match simlock_result {
                Ok(reading) => {
                    if let Some(workers) = reading.workers {
                        state.simlock_workers = Some(workers);
                    }
                    let problems = simlock_problems(
                        &reading.status,
                        reading.worker_only,
                        state.simlock.problems.as_deref(),
                        now_i64,
                    );
                    state.simlock =
                        Collected::succeeded(reading.status, now_i64).with_problems(problems);
                }
                Err((reason, missing)) => {
                    let before = state.simlock.clone();
                    state.simlock = before.failed(&reason, now_i64, missing);
                }
            }
            state.sources_dirty = true;
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
        self.request_machines_share_write();
        let owner = Arc::clone(self);
        let _ = tokio::task::spawn_blocking(move || owner.publish_once_and_hint(true)).await;
    }

    #[cfg(test)]
    pub(crate) async fn after_scan(self: &Arc<Self>, scan: Scan) {
        self.after_scan_shared(
            Arc::new(scan.reports),
            Arc::new(scan.docs),
            Arc::new(scan.quota),
            Arc::new(scan.registry),
            true,
            crate::status_owned::ScanTimes::default(),
        )
        .await;
    }

    pub(crate) async fn after_scan_shared(
        self: &Arc<Self>,
        reports: Arc<CompactAgentReportsState>,
        docs: Arc<CompactStatusDocsState>,
        quota: Arc<Json>,
        registry: Arc<CompactRegistrySnapshot>,
        emit_hint: bool,
        scan_times: crate::status_owned::ScanTimes,
    ) {
        {
            let mut state = self.state();
            state.reports_rows = reports;
            state.scan_times = scan_times;
            state.docs_rows = docs;
            state.quota = quota;
            state.registry = registry;
            state.answers_dirty = true;
            state.pinned_dirty = true;
            state.sources_dirty = true;
            state.answers_gen = state.answers_gen.wrapping_add(1);
            state.pinned_gen = state.pinned_gen.wrapping_add(1);
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
        let owner = Arc::clone(self);
        let _ = tokio::task::spawn_blocking(move || {
            if owner.publish(None, true) && emit_hint {
                owner.hint();
            }
        })
        .await;
    }

    fn push_owned_pins(&self, pins: &PinLists, now: u64) {
        let owned = pins.owned();
        if owned.answered.is_empty() && self.feeds.latest(OWNED_PINS).is_err() {
            return;
        }
        let data = aac_views::js_json::write(&json!(owned));
        let digest: [u8; 32] = sha2::Sha256::digest(&data).into();
        let mut last = self
            .last_owned_pins_hash
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if *last == Some(digest) {
            return;
        }
        let generation = self.next_generation(now);
        let body = format!(
            "{{\"generation\":\"{generation}\",\"data\":{},\"facts\":null}}",
            String::from_utf8_lossy(&data)
        );
        if self.feeds.put(OWNED_PINS, body.as_bytes()).is_ok() {
            *last = Some(digest);
        }
    }

    fn current_published(&self) -> Option<PublishedState> {
        self.published
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn set_published(&self, next: PublishedState) {
        *self.published.lock().unwrap_or_else(|p| p.into_inner()) = Some(next);
        self.published_tx.send_modify(|seq| {
            *seq = seq.wrapping_add(1);
        });
    }

    fn decline_published(&self, zone: &RequestZone, reason: Decline) {
        if matches!(
            self.current_published(),
            Some(PublishedState::Ready(published))
                if published.zone_name == zone.name && published.zone == zone.zone
        ) {
            tracing::warn!(
                reason = reason.as_str(),
                zone = zone.name.as_str(),
                "Status pass could not publish; serving the last good answer"
            );
            return;
        }
        self.set_published(PublishedState::Declined {
            zone_name: zone.name.clone(),
            zone: zone.zone.clone(),
            reason,
        });
    }

    fn publish(&self, zone_override: Option<(&str, &Zone, u64)>, prewarm_compose: bool) -> bool {
        let mut cache = self.publisher.lock().unwrap_or_else(|p| p.into_inner());
        #[cfg(test)]
        self.publish_entered.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        if self.publish_panic_once.swap(false, Ordering::SeqCst) {
            panic!("flicker-lows: injected publish panic");
        }
        let snap = {
            let mut state = self.state();
            if let Some((name, zone, sample_now)) = zone_override
                && state
                    .zone
                    .as_ref()
                    .is_none_or(|held| held.name != name || held.zone != *zone)
            {
                state.zone = Some(RequestZone {
                    name: name.to_owned(),
                    zone: zone.clone(),
                    sample_now,
                });
                state.pinned_dirty = true;
                state.sources_dirty = true;
                state.pinned_gen = state.pinned_gen.wrapping_add(1);
                state.sources_gen = state.sources_gen.wrapping_add(1);
            }
            state.snapshot()
        };
        let mut answers = snap.answers;
        let mut need_sources = snap.sources_dirty;
        let mut answers_changed = false;
        if snap.answers_dirty {
            let fresh = Arc::new(self.answers.feed(&snap.reports_rows.cards));
            answers_changed = *fresh != *answers;
            {
                let mut state = self.state();
                if state.answers_gen == snap.answers_gen {
                    if answers_changed {
                        state.answers = Arc::clone(&fresh);
                    }
                    state.answers_dirty = false;
                }
            }
            if answers_changed {
                answers = fresh;
                need_sources = true;
            }
        }
        let Some(zone) = snap.zone else {
            return false;
        };
        let wall_now = now_ms();
        let now = if zone.zone.words(clamp_i64(wall_now)).is_some() {
            wall_now
        } else {
            zone.sample_now
        };
        let offset = zone.zone.offset_minutes(clamp_i64(now)).unwrap_or(0);
        let mut pinned = snap.pinned;
        if (answers_changed || snap.pinned_dirty || snap.pinned_offset != Some(offset))
            && let Some(panel) = pinned_panel(
                &snap.reports_rows,
                &snap.docs_rows,
                &snap.pins,
                &answers,
                clamp_i64(now),
            )
        {
            let panel = Arc::new(panel);
            self.push_owned_pins(&snap.pins, now);
            {
                let mut state = self.state();
                if state.pinned_gen == snap.pinned_gen {
                    state.pinned = Arc::clone(&panel);
                    state.pinned_at = now;
                    state.pinned_offset = Some(offset);
                    state.pinned_dirty = false;
                }
            }
            pinned = panel;
            need_sources = true;
        }
        let matches_published = self
            .current_published()
            .as_ref()
            .is_some_and(|held| held.matches_zone(&zone.name, &zone.zone));
        let login_attention =
            crate::public_auth::native_owners::login_attention(&self.ccs_dir, clamp_i64(now));
        if !need_sources && matches_published && cache.login_attention == login_attention {
            return false;
        }
        let owned_reports = Arc::new(OwnedReportsView::new(
            Arc::clone(&snap.reports_rows),
            &closing_card_versions(&answers.answers),
        ));
        #[cfg(test)]
        {
            let delay = self.publish_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
        }
        let spend_panel = match crate::status_compose::spend_by_stream_compact(
            &snap.quota,
            &snap.reports_rows.tasks,
            &zone.zone,
            clamp_i64(now),
            offset,
            snap.usage
                .as_deref()
                .map(UsageInput::account_order)
                .unwrap_or_default(),
        ) {
            Ok(panel) => panel,
            Err(why) => {
                let reason = match why {
                    "zone" => Decline::Locale,
                    "date" | "facts" => Decline::Date,
                    _ => Decline::Unsupported,
                };
                self.decline_published(&zone, reason);
                let mut state = self.state();
                if state.sources_gen == snap.sources_gen {
                    state.sources_dirty = false;
                }
                return false;
            }
        };
        let quota_text = js_text(&json!({
            "quota": snap.quota.as_ref(),
            "spendByStream": spend_panel,
        }));
        let mut pinned_data = json!({"pinned": pinned.as_ref()});
        if !login_attention.is_empty() {
            pinned_data["loginAttention"] = json!(login_attention);
        }
        let pinned_text = js_text(&pinned_data);
        let answers_text = js_text(&answers.to_json());
        let facts_data = aac_status::produce::sources::facts_data(&zone.name);
        let facts_data_text = js_text(&facts_data);

        let machines = machines_json(&snap.machines, &snap.usage_findings);
        let browsers = json!(snap.browsers);
        let simlock = json!(snap.simlock);
        let usage_value = snap
            .usage
            .as_deref()
            .map(|usage| serde_json::to_value(usage).unwrap_or(Json::Null))
            .unwrap_or(Json::Null);
        let collected_hash: [u8; 32] = {
            let mut h = sha2::Sha256::new();
            h.update(b"compact-collected-v1:");
            h.update(snap.registry.content_hash);
            for val in [&machines, &browsers, &simlock, &usage_value] {
                let encoded = js_text(val);
                h.update((encoded.len() as u64).to_le_bytes());
                h.update(encoded.as_bytes());
            }
            h.finalize().into()
        };
        let collected_view = Arc::new(crate::status_fed::CollectedView {
            registry: Some(RegistrySource::Compact(Arc::clone(&snap.registry))),
            machines: Some(Arc::new(machines)),
            browsers: Some(Arc::new(browsers)),
            simlock: Some(Arc::new(simlock)),
            usage: Some(Arc::new(usage_value)),
        });
        let collected_valid = crate::status_fed::collected_proven(&collected_view);
        let reports_valid = snap.reports_rows.is_valid_wire();
        let reports_hash = snap.reports_rows.content_hash(&owned_reports.cleared);
        let empty_facts_hash: [u8; 32] = sha2::Sha256::digest(b"{}").into();
        let zone_facts_hash: [u8; 32] = {
            let mut h = sha2::Sha256::new();
            h.update(b"owned-zone-v1:");
            h.update(format!("{:?}", zone.zone).as_bytes());
            h.finalize().into()
        };
        let reports_count = snap.reports_rows.threads.len()
            + snap.reports_rows.tasks.len()
            + snap.reports_rows.cards.len();
        let registry_count = snap.registry.data.as_deref().map_or(0, <[_]>::len);

        enum SourceSpec {
            CompactReports {
                hash: [u8; 32],
                len: usize,
            },
            CompactCollected {
                hash: [u8; 32],
                len: usize,
            },
            OwnedFacts {
                text: String,
                data: Json,
                facts_hash: [u8; 32],
            },
            WireJson {
                text: String,
            },
        }

        let specs = [
            (
                REPORTS,
                SourceSpec::CompactReports {
                    hash: reports_hash,
                    len: reports_count,
                },
            ),
            (QUOTA, SourceSpec::WireJson { text: quota_text }),
            (PINNED, SourceSpec::WireJson { text: pinned_text }),
            (
                COLLECTED,
                SourceSpec::CompactCollected {
                    hash: collected_hash,
                    len: registry_count,
                },
            ),
            (ANSWERS, SourceSpec::WireJson { text: answers_text }),
            (
                FACTS,
                SourceSpec::OwnedFacts {
                    text: facts_data_text,
                    data: facts_data,
                    facts_hash: zone_facts_hash,
                },
            ),
        ];

        let mut existing: [Option<Arc<Generation>>; 6] = [None, None, None, None, None, None];
        let mut changed_meta: Vec<ChangedSource> = Vec::new();
        for (index, (source, spec)) in specs.into_iter().enumerate() {
            let (text_hash, facts_hash) = match &spec {
                SourceSpec::CompactReports { hash, .. } => (*hash, empty_facts_hash),
                SourceSpec::CompactCollected { hash, .. } => (*hash, empty_facts_hash),
                SourceSpec::OwnedFacts {
                    text, facts_hash, ..
                } => (sha2::Sha256::digest(text.as_bytes()).into(), *facts_hash),
                SourceSpec::WireJson { text } => (
                    sha2::Sha256::digest(text.as_bytes()).into(),
                    empty_facts_hash,
                ),
            };
            if let Some((held_text, held_facts, held_gen)) = cache.held.get(source)
                && *held_text == text_hash
                && *held_facts == facts_hash
                && (matches_published || !matches!(source, REPORTS | COLLECTED))
            {
                existing[index] = Some(Arc::clone(held_gen));
                continue;
            }
            let generation_id = self.next_generation(now);
            let prepared = match spec {
                SourceSpec::CompactReports { hash, len } => Feeds::prepare_owned_reports_compact(
                    generation_id.to_string(),
                    hash,
                    len,
                    Arc::clone(&owned_reports),
                    reports_valid,
                    (snap.scan_times.reports.clone(), zone.zone.clone()),
                ),
                SourceSpec::CompactCollected { hash, len } => {
                    Feeds::prepare_collected_owned_compact(
                        generation_id.to_string(),
                        hash,
                        len,
                        Arc::clone(&collected_view),
                        collected_valid,
                        (snap.scan_times.registry.clone(), zone.zone.clone()),
                    )
                }
                SourceSpec::OwnedFacts {
                    text,
                    data,
                    facts_hash,
                } => Feeds::prepare_owned_facts(
                    generation_id.to_string(),
                    &text,
                    data,
                    zone.zone.clone(),
                    facts_hash,
                ),
                SourceSpec::WireJson { text } => {
                    let body = format!(
                        "{{\"generation\":\"{generation_id}\",\"data\":{text},\"facts\":{{}}}}"
                    );
                    self.feeds
                        .prepare_generation_with_scan(source, body.as_bytes(), None)
                }
            };
            let prepared = match prepared {
                Ok(generation) => generation,
                Err(reason) => {
                    self.decline_published(&zone, reason);
                    let mut state = self.state();
                    if state.sources_gen == snap.sources_gen {
                        state.sources_dirty = false;
                    }
                    return false;
                }
            };
            changed_meta.push((index, source, text_hash, facts_hash, prepared));
        }
        let any_changed = !changed_meta.is_empty();
        if any_changed {
            let commit_input: Vec<(&str, Arc<Generation>)> = changed_meta
                .iter()
                .map(|(_, source, _, _, generation)| (*source, Arc::clone(generation)))
                .collect();
            #[cfg(test)]
            {
                let mut hook = self.before_commit.lock().unwrap_or_else(|p| p.into_inner());
                if let Some((ready, resume)) = hook.take() {
                    let _ = ready.send(());
                    resume
                        .recv_timeout(Duration::from_secs(90))
                        .expect("the before-commit test gate was not released within 90 seconds");
                }
            }
            let committed = match self.feeds.commit_generations(&commit_input) {
                Ok(committed) => committed,
                Err(reason) => {
                    self.decline_published(&zone, reason);
                    let mut state = self.state();
                    if state.sources_gen == snap.sources_gen {
                        state.sources_dirty = false;
                    }
                    return false;
                }
            };
            for ((index, source, text_hash, facts_hash, prepared), held_gen) in
                changed_meta.into_iter().zip(committed)
            {
                let (committed_text_hash, committed_facts_hash) =
                    if Arc::ptr_eq(&held_gen, &prepared) {
                        (text_hash, facts_hash)
                    } else {
                        (held_gen.data_hash, held_gen.facts_hash)
                    };
                cache.held.insert(
                    source,
                    (
                        committed_text_hash,
                        committed_facts_hash,
                        Arc::clone(&held_gen),
                    ),
                );
                existing[index] = Some(held_gen);
            }
        }
        let generations: Option<[Arc<Generation>; 6]> = existing
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .and_then(|vec| vec.try_into().ok());
        if let Some(generations) = generations {
            cache.login_attention = login_attention;
            if prewarm_compose
                && (any_changed || !matches_published)
                && let Some((clock, day)) = zone.zone.words(clamp_i64(now))
            {
                crate::status_fed::prewarm_generations(&generations, clamp_i64(now), clock, day);
            }
            self.set_published(PublishedState::Ready(Arc::new(Published {
                zone_name: zone.name,
                zone: zone.zone,
                generations,
            })));
        }
        {
            let mut state = self.state();
            if state.sources_gen == snap.sources_gen {
                state.sources_dirty = false;
            }
        }
        any_changed
    }

    fn publish_once_and_hint(self: &Arc<Self>, prewarm_compose: bool) {
        if self.publish(None, prewarm_compose) {
            self.hint();
        }
    }

    fn set_request_zone(&self, now: u64, time_zone: &str, zone: &Zone) {
        let mut state = self.state();
        if state
            .zone
            .as_ref()
            .is_none_or(|held| held.name != time_zone || held.zone != *zone)
        {
            state.zone = Some(RequestZone {
                name: time_zone.to_owned(),
                zone: zone.clone(),
                sample_now: now,
            });
            state.pinned_dirty = true;
            state.sources_dirty = true;
            state.pinned_gen = state.pinned_gen.wrapping_add(1);
            state.sources_gen = state.sources_gen.wrapping_add(1);
        }
    }

    async fn published_for_async(
        self: &Arc<Self>,
        now: u64,
        time_zone: &str,
        zone: &Zone,
    ) -> Result<Arc<Published>, Decline> {
        if let Some(current) = self.current_published()
            && current.matches_zone(time_zone, zone)
        {
            return match current {
                PublishedState::Ready(published) => Ok(published),
                PublishedState::Declined { reason, .. } => Err(reason),
            };
        }
        let mut rx = self.published_rx.clone();
        loop {
            let _ = rx.borrow_and_update();
            if let Some(current) = self.current_published()
                && current.matches_zone(time_zone, zone)
            {
                return match current {
                    PublishedState::Ready(published) => Ok(published),
                    PublishedState::Declined { reason, .. } => Err(reason),
                };
            }
            self.set_request_zone(now, time_zone, zone);
            self.trigger_publish();
            if rx.changed().await.is_err() {
                return Err(Decline::Internal);
            }
        }
    }

    pub(crate) async fn view_async_encoded(
        self: &Arc<Self>,
        limits: Option<&Limits>,
        now: u64,
        time_zone: &str,
        zone_facts: &ZoneFacts,
        accept_gzip: bool,
        if_none_match: Option<&str>,
    ) -> Result<crate::view_reply::EncodedView, Decline> {
        self.maybe_collect();
        let zone = zone_facts.zone().ok_or(Decline::Locale)?;
        let now_i64 = clamp_i64(now);
        let (clock, day) = zone.words(now_i64).ok_or(Decline::Locale)?;
        let published = self.published_for_async(now, time_zone, &zone).await?;
        self.compose
            .answer_generations_encoded(
                limits,
                published.generations.clone(),
                now_i64,
                clock,
                day,
                true,
                accept_gzip,
                if_none_match,
            )
            .await
    }

    #[cfg(test)]
    pub(crate) async fn view_async(
        self: &Arc<Self>,
        limits: Option<&Limits>,
        now: u64,
        time_zone: &str,
        zone_facts: &ZoneFacts,
    ) -> Result<(Vec<u8>, String), Decline> {
        match self
            .view_async_encoded(limits, now, time_zone, zone_facts, false, None)
            .await?
        {
            crate::view_reply::EncodedView::Payload { bytes, etag, .. } => {
                Ok((bytes.to_vec(), etag))
            }
            crate::view_reply::EncodedView::NotModified { .. } => Err(Decline::Internal),
        }
    }

    #[cfg(test)]
    pub(crate) fn view(
        self: &Arc<Self>,
        now: u64,
        time_zone: &str,
        zone_facts: &ZoneFacts,
    ) -> Result<(Vec<u8>, String), Decline> {
        self.maybe_collect();
        let zone = zone_facts.zone().ok_or(Decline::Locale)?;
        let now_i64 = clamp_i64(now);
        let (clock, day) = zone.words(now_i64).ok_or(Decline::Locale)?;
        let published = match self.current_published() {
            Some(PublishedState::Ready(published))
                if published.zone_name == time_zone && published.zone == zone =>
            {
                published
            }
            Some(PublishedState::Declined {
                zone_name,
                zone: held,
                reason,
            }) if zone_name == time_zone && held == zone => return Err(reason),
            _ => {
                self.publish(Some((time_zone, &zone, now)), false);
                match self.current_published() {
                    Some(PublishedState::Ready(published))
                        if published.zone_name == time_zone && published.zone == zone =>
                    {
                        published
                    }
                    Some(PublishedState::Declined { reason, .. }) => return Err(reason),
                    _ => return Err(Decline::Unsupported),
                }
            }
        };
        crate::status_fed::answer_generations(&published.generations, now_i64, clock, day)
    }

    pub(crate) fn answers_view(&self, limit: usize) -> Json {
        let (answers, dirty_inputs) = {
            let state = self.state();
            let dirty = state.answers_dirty.then(|| Arc::clone(&state.reports_rows));
            (Arc::clone(&state.answers), dirty)
        };
        let answers = if let Some(reports_rows) = dirty_inputs {
            Arc::new(self.answers.feed(&reports_rows.cards))
        } else {
            answers
        };
        crate::status_answers_route::history_json(&answers.answers, &answers.sends, limit)
    }

    fn hint(self: &Arc<Self>) {
        let now = tokio::time::Instant::now();
        let gap = Duration::from_millis(HINT_GAP_MS);
        let mut send_now = false;
        let mut trailing = None;
        {
            let mut state = self.state();
            match state.hinted_at {
                Some(sent) if now.saturating_duration_since(sent) < gap => {
                    state.hint_pending = true;
                    if state.hint_timer == 0 {
                        state.hint_token = state.hint_token.wrapping_add(1).max(1);
                        state.hint_timer = state.hint_token;
                        trailing = Some((state.hint_token, sent + gap));
                    }
                }
                _ => {
                    state.hinted_at = Some(now);
                    state.hint_pending = false;
                    state.hint_timer = 0;
                    send_now = true;
                }
            }
        }
        if send_now {
            self.send_status_hint();
        }
        if let Some((token, deadline)) = trailing {
            let owner = Arc::clone(self);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    tokio::time::sleep_until(deadline).await;
                    owner.flush_hint(token);
                });
            } else {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                std::thread::spawn(move || {
                    std::thread::sleep(remaining);
                    owner.flush_hint(token);
                });
            }
        }
    }

    fn flush_hint(&self, token: u64) {
        let send = {
            let mut state = self.state();
            if state.hint_timer != token {
                false
            } else {
                state.hint_timer = 0;
                if state.hint_pending {
                    state.hint_pending = false;
                    state.hinted_at = Some(tokio::time::Instant::now());
                    true
                } else {
                    false
                }
            }
        };
        if send {
            self.send_status_hint();
        }
    }

    fn send_status_hint(&self) {
        let generation = self.next_generation(now_ms());
        self.feeds.publish_event(json!({
            "event": "status-changed",
            "generation": generation,
        }));
    }
}

fn graphics_readings(browsers: &[BrowserMachine]) -> BTreeMap<String, GraphicsReading> {
    browsers
        .iter()
        .filter_map(|row| {
            Some((
                row.machine.clone(),
                GraphicsReading {
                    cards: row.graphics.clone()?,
                    read_at: row.read_at.flatten()?,
                },
            ))
        })
        .collect()
}

fn graphics_json(reading: &GraphicsReading, now: i64) -> Json {
    let stale = past_the_stale_limit(reading.read_at, now);
    reading
        .cards
        .iter()
        .map(|card| {
            json!({
                "name": card.name.as_deref().map(ascii_text),
                "busyPercent": card.busy_percent,
                "memoryFreeBytes": card.memory_free_bytes,
                "memoryTotalBytes": card.memory_total_bytes,
                "temperatureC": card.temperature_c,
                "readAt": iso_at(reading.read_at),
                "stale": stale,
            })
        })
        .collect()
}

fn graphics_words(card: &GraphicsCard, read_at: i64, now: i64) -> String {
    let mut words = format!(
        "GPU {}",
        card.name
            .as_deref()
            .map_or_else(|| "?".to_owned(), ascii_text)
    );
    match card.busy_percent {
        Some(busy) => words.push_str(&format!(" {busy}% busy")),
        None => words.push_str(" busy not reported"),
    }
    if let (Some(free), Some(total)) = (card.memory_free_bytes, card.memory_total_bytes) {
        words.push_str(&format!(
            ", {:.1} GiB free of {:.1} GiB",
            free as f64 / GIB,
            total as f64 / GIB
        ));
    }
    if let Some(degrees) = card.temperature_c {
        words.push_str(&format!(", {degrees} C"));
    }
    if past_the_stale_limit(read_at, now) {
        words.push_str(&format!(
            " (STALE: read {} ago)",
            age_words(now.saturating_sub(read_at))
        ));
    }
    words
}

fn publish_machines(ccs_dir: &Path, readings: &MachineReadings, now: i64) {
    let Some(settings) = crate::registered::snapshot_settings(ccs_dir) else {
        return;
    };
    let directory = PathBuf::from(settings.directory);
    if !directory.is_dir() {
        return;
    }
    let (json_text, markdown) = machines_files(readings, now);
    let _ = aac_files::share::write_atomically(&directory, MACHINES_JSON, &json_text, 0o644);
    let _ = aac_files::share::write_atomically(&directory, MACHINES_MARKDOWN, &markdown, 0o644);
}

fn iso_at(ms: i64) -> String {
    crate::claude_open::markers::iso_from_ms(u64::try_from(ms).unwrap_or(0))
}

fn used_percent(free: f64, total: f64) -> Option<i64> {
    (total > 0.0).then(|| (((total - free) / total) * 100.0).round().clamp(0.0, 100.0) as i64)
}

fn percent_words(percent: Option<i64>) -> String {
    percent.map_or_else(|| "?".to_owned(), |percent| percent.to_string())
}

fn ascii_text(text: &str) -> String {
    text.chars()
        .map(|c| if (' '..='~').contains(&c) { c } else { '?' })
        .collect()
}

struct MetricAge {
    read_at: Option<i64>,
    stale: bool,
    words: String,
}

fn past_the_stale_limit(read_at: i64, now: i64) -> bool {
    now.saturating_sub(read_at) > MACHINES_STALE_AFTER_MS
}

fn metric_age(row_read_at: Option<i64>, metric_read_at: Option<i64>, now: i64) -> MetricAge {
    let read_at = metric_read_at.or(row_read_at);
    let stale = read_at.is_none_or(|at| past_the_stale_limit(at, now));
    let words = match (read_at, row_read_at) {
        (Some(at), Some(row)) if at < row => {
            let age = age_words(now.saturating_sub(at));
            if stale {
                format!(" (STALE: kept from a reading {age} ago)")
            } else {
                format!(" (kept from a reading {age} ago)")
            }
        }
        _ => String::new(),
    };
    MetricAge {
        read_at,
        stale,
        words,
    }
}

fn age_words(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, 0) => format!("{seconds}s"),
        (0, minutes) => format!("{minutes}m"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

fn machines_files(readings: &MachineReadings, now: i64) -> (String, String) {
    let machines = &readings.samples;
    let fleet = &readings.fleet;
    let mut labels: BTreeMap<String, String> = aac_status::computers::machine_labels()
        .into_iter()
        .map(|(id, label)| (id.to_owned(), label.to_owned()))
        .collect();
    let mut ids: Vec<String> = aac_status::computers::machine_ids()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for id in machines.keys() {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    for (id, held) in fleet {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
        labels.insert(id.clone(), held.label.clone());
    }
    let stamp = iso_at(now);
    let mut lines = vec![
        "# AI Account Center machines".to_owned(),
        String::new(),
        format!(
            "Snapshot {} {} UTC. AI Account Center reads CPU, memory, disk and NVIDIA graphics cards on every machine about every minute; a machine read more than {} minutes ago is marked STALE and its numbers are old. Machine-readable: machines.json, or run aac-usage machines.",
            &stamp[..10],
            &stamp[11..16],
            MACHINES_STALE_AFTER_MS / 60_000
        ),
        String::new(),
    ];
    let problems: Vec<String> = readings
        .fleet_problems
        .iter()
        .map(|problem| ascii_text(problem))
        .collect();
    for problem in &problems {
        lines.push(format!("- {problem}"));
    }
    if !problems.is_empty() {
        lines.push(String::new());
    }
    let mut rows = Vec::new();
    for id in &ids {
        let label = ascii_text(labels.get(id).map_or(id.as_str(), String::as_str));
        let listed = fleet.get(id);
        let held = machines
            .get(id)
            .or_else(|| listed.map(|listed| &listed.collected));
        let graphics = readings.graphics.get(id);
        let id = ascii_text(id);
        let sample = held.and_then(|collected| collected.data.as_ref());
        let read_at = held.and_then(|collected| collected.as_of);
        let stale = read_at.is_none_or(|at| past_the_stale_limit(at, now));
        let mut problems: Vec<String> = Vec::new();
        for problem in listed
            .map(|listed| listed.problems.as_slice())
            .unwrap_or_default()
        {
            problems.push(ascii_text(problem));
        }
        if let Some(error) = held.and_then(|collected| collected.error.as_ref()) {
            problems.push(ascii_text(&error.reason));
        }
        for problem in held
            .and_then(|collected| collected.problems.as_deref())
            .unwrap_or_default()
        {
            problems.push(ascii_text(&format!("{}: {}", problem.item, problem.reason)));
        }
        let memory =
            sample.and_then(|sample| Some((sample.mem_available_bytes?, sample.mem_total_bytes?)));
        let disk = sample.and_then(|sample| sample.disk.as_ref());
        let cpu_age = metric_age(read_at, sample.and_then(|sample| sample.cpu_read_at), now);
        let memory_age = metric_age(
            read_at,
            sample.and_then(|sample| sample.memory_read_at),
            now,
        );
        let disk_age = metric_age(read_at, sample.and_then(|sample| sample.disk_read_at), now);
        let mut row = json!({
            "id": id,
            "label": label,
            "readAt": read_at.map(iso_at),
            "stale": stale,
            "cpu": {
                "cores": sample.and_then(|sample| sample.cores),
                "busyPercent": sample.and_then(|sample| sample.busy_pct),
                "load1": sample.and_then(|sample| sample.load1),
                "readAt": cpu_age.read_at.map(iso_at),
                "stale": cpu_age.stale,
            },
            "memory": memory.map(|(free, total)| json!({
                "availableBytes": free,
                "totalBytes": total,
                "usedPercent": used_percent(free, total),
                "readAt": memory_age.read_at.map(iso_at),
                "stale": memory_age.stale,
            })),
            "disk": disk.map(|disk| json!({
                "freeBytes": disk.free_bytes,
                "totalBytes": disk.total_bytes,
                "usedPercent": used_percent(disk.free_bytes, disk.total_bytes),
                "readAt": disk_age.read_at.map(iso_at),
                "stale": disk_age.stale,
            })),
            "gpus": graphics.map(|reading| graphics_json(reading, now)),
            "problems": problems,
        });
        if let Some(ssh) = listed.and_then(|listed| listed.ssh.as_deref()) {
            row["ssh"] = json!(ascii_text(ssh));
        }
        rows.push(row);
        let mut parts = Vec::new();
        if let Some(sample) = sample {
            let cores = sample
                .cores
                .map_or(String::new(), |cores| format!(" of {cores} cores"));
            let load = sample
                .load1
                .map_or(String::new(), |load| format!(", load {load:.2}"));
            parts.push(match sample.busy_pct {
                Some(busy) => format!("CPU {busy}% busy{cores}{load}{}", cpu_age.words),
                None => format!("CPU busy not measured yet{cores}{load}"),
            });
            if let Some((free, total)) = memory {
                parts.push(format!(
                    "memory {:.1} GiB free of {:.1} GiB ({}% used){}",
                    free / GIB,
                    total / GIB,
                    percent_words(used_percent(free, total)),
                    memory_age.words
                ));
            }
            if let Some(disk) = disk {
                parts.push(format!(
                    "disk {:.1} GiB free of {:.1} GiB ({}% used){}",
                    disk.free_bytes / GIB,
                    disk.total_bytes / GIB,
                    percent_words(used_percent(disk.free_bytes, disk.total_bytes)),
                    disk_age.words
                ));
            }
        }
        if let Some(reading) = graphics {
            parts.extend(
                reading
                    .cards
                    .iter()
                    .map(|card| graphics_words(card, reading.read_at, now)),
            );
        }
        let when = match read_at {
            Some(at) if stale => format!("STALE: read {} ago", age_words(now.saturating_sub(at))),
            Some(at) => format!("read {} ago", age_words(now.saturating_sub(at))),
            None => "not read yet".to_owned(),
        };
        let mut line = format!("- **{label}** ({id}): ");
        if parts.is_empty() {
            line.push_str(&when);
        } else {
            line.push_str(&parts.join("; "));
            line.push_str("; ");
            line.push_str(&when);
        }
        if !problems.is_empty() {
            line.push_str(". Problems: ");
            line.push_str(&problems.join("; "));
        }
        lines.push(line);
    }
    let document = json!({
        "version": 1,
        "generatedAt": stamp,
        "readEverySeconds": COLLECT_EVERY_MS / 1000,
        "staleAfterSeconds": MACHINES_STALE_AFTER_MS / 1000,
        "problems": problems,
        "machines": rows,
    });
    let json_text = serde_json::to_string_pretty(&document).unwrap_or_default() + "\n";
    (json_text, lines.join("\n") + "\n")
}

fn plain_fleet_host(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
}

fn plain_fleet_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn plain_fleet_route(value: &str) -> bool {
    let mut parts = value.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(host), None, _) => plain_fleet_host(host),
        (Some(user), Some(host), None) => plain_fleet_name(user) && plain_fleet_host(host),
        _ => false,
    }
}

fn fleet_slug(value: &str) -> String {
    let mut id = String::new();
    for c in value.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let trimmed = id.trim_matches('-');
    let id: String = trimmed.chars().take(255).collect();
    id.trim_matches('-').to_owned()
}

fn fleet_extra_rows(fleet: &Json) -> FleetRead {
    let mut rows: Vec<FleetRow> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for (place, machine) in fleet["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let place = place + 1;
        if status_tools::fleet_computer(machine).is_some() {
            continue;
        }
        let name = machine["name"].as_str().map(str::trim).unwrap_or_default();
        let mut row_problems = Vec::new();
        let named = match &machine["aacId"] {
            serde_json::Value::Null => name,
            serde_json::Value::String(aac_id) if plain_fleet_name(aac_id.trim()) => aac_id.trim(),
            _ => {
                row_problems.push(
                    "The fleet entry's aacId is not a plain name; its name is used.".to_owned(),
                );
                name
            }
        };
        let (id, renamed) = if plain_fleet_name(named) {
            (named.to_owned(), false)
        } else {
            (fleet_slug(named), true)
        };
        if id.is_empty() {
            problems.push(format!(
                "Entry {place} of the fleet file has no usable name; it is not listed."
            ));
            continue;
        }
        if aac_status::computers::exact_computer(&id).is_some()
            || rows.iter().any(|row| row.id.eq_ignore_ascii_case(&id))
        {
            problems.push(format!(
                "Entry {place} of the fleet file names a computer that is already listed; it is not listed twice."
            ));
            continue;
        }
        if renamed {
            row_problems.push(format!(
                "The fleet entry's name is not a plain name; it is listed as {id}."
            ));
        }
        let label = machine["label"]
            .as_str()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(&id)
            .to_owned();
        let ssh = match machine["ssh"].as_str().map(str::trim) {
            Some(ssh) if plain_fleet_route(ssh) => Some(ssh.to_owned()),
            Some(_) => {
                row_problems.push(
                    "The fleet entry's ssh is not a plain name or user@host; it was not used."
                        .to_owned(),
                );
                None
            }
            None => {
                row_problems.push("The fleet entry gives no ssh route.".to_owned());
                None
            }
        };
        rows.push(FleetRow {
            id,
            label,
            ssh,
            problems: row_problems,
        });
    }
    FleetRead { rows, problems }
}

fn computers_rows() -> Vec<(String, String, Option<String>)> {
    aac_status::computers::machine_rows()
        .into_iter()
        .map(|(machine, os, alias)| (machine.to_owned(), os.to_owned(), alias.map(str::to_owned)))
        .collect()
}

fn local_machine() -> String {
    local_machine_at(crate::dashboard_host::this_computer())
}

fn local_machine_at(here: Option<&str>) -> String {
    here.and_then(|id| aac_status::computers::registry()[id]["machineId"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn read_file(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[cfg(not(windows))]
fn statfs_at(path: &str) -> Option<(f64, f64)> {
    let result = run_sync(
        Path::new("df"),
        &["-Pk".to_owned(), path.to_owned()],
        5_000,
        64 * 1024,
    );
    if result.code != Some(0) {
        return None;
    }
    let row = result.stdout.lines().nth(1)?;
    let fields: Vec<&str> = row.split_whitespace().collect();
    let total: f64 = fields.get(1)?.parse().ok()?;
    let available: f64 = fields.get(3)?.parse().ok()?;
    Some((available * 1024.0, total * 1024.0))
}

#[cfg(not(windows))]
fn home_dir() -> Option<String> {
    std::env::home_dir().map(|home| home.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
fn linux_cpus() -> usize {
    read_file("/proc/cpuinfo")
        .map(|text| {
            text.lines()
                .filter(|line| line.starts_with("processor"))
                .count()
        })
        .filter(|count| *count > 0)
        .unwrap_or(0)
}

#[cfg(not(windows))]
fn linux_total_memory() -> (Option<f64>, Option<f64>) {
    let Some(text) = read_file("/proc/meminfo") else {
        return (None, None);
    };
    let field = |name: &str| -> Option<f64> {
        for line in text.lines() {
            let Some(rest) = line.strip_prefix(name) else {
                continue;
            };
            let digits: String = rest
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if digits.is_empty() {
                return None;
            }
            return digits.parse::<f64>().ok().map(|kb| kb * 1024.0);
        }
        None
    };
    (
        field("MemTotal:"),
        machines_produce::mem_available_from(&text),
    )
}

#[cfg(not(windows))]
fn mac_probe(command: &str, timeout: Duration) -> Option<String> {
    let result = run_sync(
        Path::new("/bin/sh"),
        &["-c".to_owned(), command.to_owned()],
        timeout.as_millis().try_into().unwrap_or(5_000),
        64 * 1024,
    );
    (result.code == Some(0)).then_some(result.stdout)
}

fn local_sample() -> Result<Sample, String> {
    #[cfg(windows)]
    {
        Ok(windows_sample())
    }
    #[cfg(not(windows))]
    {
        unix_sample()
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_sample() -> Sample {
    use windows_sys::Win32::{
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    };
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let has_memory = unsafe { GlobalMemoryStatusEx(&mut memory) } != 0;
    machines_produce::local_sample(&machines_produce::LocalReads {
        platform: Platform::Windows,
        cpus: std::thread::available_parallelism().map_or(0, usize::from),
        total_mem: has_memory.then_some(memory.ullTotalPhys as f64),
        free_mem: has_memory.then_some(memory.ullAvailPhys as f64),
        load1: None,
        read_file: &|_| None,
        home: &home_dir,
        statfs: &|path| {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = std::ffi::OsStr::new(path)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let (mut free, mut total) = (0u64, 0u64);
            let ok = unsafe {
                GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
            };
            (ok != 0).then_some((free as f64, total as f64))
        },
        mac_memory: None,
    })
}

#[cfg(windows)]
fn home_dir() -> Option<String> {
    std::env::home_dir().map(|home| home.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
fn unix_sample() -> Result<Sample, String> {
    let platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Linux
    };
    if platform == Platform::Mac {
        let probe = mac_probe(
            &format!("export LC_ALL=C; {}", machines_produce::MAC_MEMORY_PROBE),
            Duration::from_millis(5_000),
        )
        .and_then(|out| machines_produce::parse_probe(HostOs::Mac, &out));
        let cpus = probe.as_ref().and_then(|sample| sample.cores).unwrap_or(0);
        let load1 = probe.as_ref().and_then(|sample| sample.load1);
        return Ok(machines_produce::local_sample(
            &machines_produce::LocalReads {
                platform,
                cpus: usize::try_from(cpus).unwrap_or(0),
                total_mem: None,
                free_mem: None,
                load1,
                read_file: &read_file,
                home: &home_dir,
                statfs: &statfs_at,
                mac_memory: probe,
            },
        ));
    }
    let (total, available) = linux_total_memory();
    let load1 = read_file("/proc/loadavg")
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok());
    Ok(machines_produce::local_sample(
        &machines_produce::LocalReads {
            platform,
            cpus: linux_cpus(),
            total_mem: total,
            free_mem: available,
            load1,
            read_file: &read_file,
            home: &home_dir,
            statfs: &statfs_at,
            mac_memory: None,
        },
    ))
}

fn command_failure(tool: &str, result: &crate::status_run::Run) -> String {
    if result.missing {
        return format!("{tool} is not installed here.");
    }
    if result.timed_out {
        return format!("{tool} did not answer in time.");
    }
    format!("{tool} failed.")
}

async fn read_remote(host: HostOs, alias: &str, cancel: RunCancel) -> Result<Sample, String> {
    let args = ssh_argv(alias, &machines_produce::probe_command(host), Some((5, 2)));
    let result = run_machine_cancellable(Path::new("ssh"), &args, 20_000, 64 * 1024, cancel).await;
    if result.code != Some(0) {
        return Err(command_failure("ssh", &result));
    }
    machines_produce::parse_probe(host, &result.stdout)
        .ok_or_else(|| "The machine answered without a reading.".to_owned())
}

type FleetAskFuture =
    futures_util::future::BoxFuture<'static, Result<(HostOs, Option<Sample>), String>>;

fn uname_system(answer: &str) -> Option<HostOs> {
    let word = answer.lines().next()?.trim();
    if word.eq_ignore_ascii_case("linux") {
        Some(HostOs::Linux)
    } else if word.eq_ignore_ascii_case("darwin") {
        Some(HostOs::Mac)
    } else {
        None
    }
}

async fn ask_remote_system(
    ssh: String,
    cancel: RunCancel,
) -> Result<(HostOs, Option<Sample>), String> {
    if cancel.is_cancelled() {
        return Err("The machine did not answer in time.".to_owned());
    }
    let asked = run_machine_cancellable(
        Path::new("ssh"),
        &ssh_argv(&ssh, "uname -s", Some((5, 2))),
        20_000,
        64 * 1024,
        cancel.clone(),
    )
    .await;
    if asked.code == Some(0)
        && let Some(host) = uname_system(&asked.stdout)
    {
        return Ok((host, None));
    }
    let answered = run_machine_cancellable(
        Path::new("ssh"),
        &ssh_argv(
            &ssh,
            &machines_produce::probe_command(HostOs::Windows),
            Some((5, 2)),
        ),
        20_000,
        64 * 1024,
        cancel,
    )
    .await;
    if answered.code == Some(0)
        && let Some(sample) = machines_produce::parse_probe(HostOs::Windows, &answered.stdout)
    {
        return Ok((HostOs::Windows, Some(sample)));
    }
    if asked.code == Some(0) {
        return Err("The machine answered as a system AI Account Center does not read.".to_owned());
    }
    Err(command_failure("ssh", &answered))
}

async fn fleet_sample_with<RF, RFut>(
    held: Option<HostOs>,
    mut read: RF,
    ask: &mut (dyn FnMut() -> FleetAskFuture + Send),
) -> (Result<Sample, String>, Option<HostOs>)
where
    RF: FnMut(HostOs) -> RFut,
    RFut: std::future::Future<Output = Result<Sample, String>>,
{
    if let Some(known) = held {
        match read(known).await {
            Ok(sample) => return (Ok(sample), Some(known)),
            Err(reason) => {
                return match ask().await {
                    Ok((answered, Some(sample))) => (Ok(sample), Some(answered)),
                    Ok((answered, None)) if answered != known => {
                        (read(answered).await, Some(answered))
                    }
                    _ => (Err(reason), Some(known)),
                };
            }
        }
    }
    match ask().await {
        Ok((answered, Some(sample))) => (Ok(sample), Some(answered)),
        Ok((answered, None)) => (read(answered).await, Some(answered)),
        Err(reason) => (Err(reason), None),
    }
}

fn apply_machine(
    before: Collected<Sample>,
    result: Result<Sample, String>,
    now: i64,
) -> Collected<Sample> {
    let sample = match result {
        Ok(sample) => sample,
        Err(reason) => return before.failed(&reason, now, false),
    };
    let earlier = before.data.clone();
    let busy = machines_produce::busy_between(
        earlier.as_ref().and_then(|sample| sample.cpu_times),
        sample.cpu_times,
    );
    let busy_pct = busy.or(sample.busy_pct);
    let mut data = sample.clone();
    data.busy_pct = busy_pct;
    data.cpu_read_at = if busy_pct.is_none() {
        earlier.as_ref().and_then(|held| held.cpu_read_at)
    } else {
        Some(now)
    };
    data.disk_read_at = sample.disk.is_some().then_some(now);
    data.memory_read_at = sample.memory_error.is_none().then_some(now);
    let mut problems = Vec::new();
    if sample.disk.is_none() && sample.disk_error.is_some() {
        if let Some(held) = &earlier {
            data.disk = held.disk.clone();
            data.disk_read_at = if held.disk.is_some() {
                held.disk_read_at.or(before.as_of)
            } else {
                None
            };
        }
        problems.push(next_problem(
            before
                .problems
                .as_ref()
                .and_then(|list| list.iter().find(|p| p.item == "disk")),
            "disk",
            sample.disk_error.as_deref().unwrap_or(""),
            now,
        ));
    }
    if sample.cpu_error.is_some() {
        if let Some(held) = &earlier {
            data.busy_pct = held.busy_pct;
            data.cpu_times = held.cpu_times;
            data.cpu_read_at = held.cpu_read_at.or(held.busy_pct.and(before.as_of));
        }
        problems.push(next_problem(
            before
                .problems
                .as_ref()
                .and_then(|list| list.iter().find(|p| p.item == "cpu")),
            "cpu",
            sample.cpu_error.as_deref().unwrap_or(""),
            now,
        ));
    }
    if sample.memory_error.is_some() {
        if let Some(held) = &earlier {
            data.mem_available_bytes = held.mem_available_bytes;
            data.mem_total_bytes = held.mem_total_bytes;
            data.memory_read_at = held
                .memory_read_at
                .or(held.mem_available_bytes.and(before.as_of));
        }
        problems.push(next_problem(
            before
                .problems
                .as_ref()
                .and_then(|list| list.iter().find(|p| p.item == "memory")),
            "memory",
            sample.memory_error.as_deref().unwrap_or(""),
            now,
        ));
    }
    if problems.is_empty() {
        Collected::succeeded(data, now)
    } else {
        Collected::succeeded(data, now).with_problems(problems)
    }
}

type BrowserStateFuture =
    futures_util::future::BoxFuture<'static, (String, Result<status_tools::BrowserState, String>)>;

fn browser_rows_for_one(
    machine: &Json,
    computer: &str,
    outcome: Result<status_tools::BrowserState, String>,
    local: &str,
    workers: Option<&[&str]>,
    simlock: Option<&Json>,
    now_secs: f64,
) -> Result<Vec<BrowserMachine>, &'static str> {
    let fleet = json!({"machines": [machine.clone()]});
    let states: BTreeMap<String, Result<status_tools::BrowserState, String>> =
        [(computer.to_owned(), outcome)].into_iter().collect();
    let raw = status_tools::browser_slots_json(&fleet, local, states, simlock, now_secs);
    browsers::parse_slots_with_workers(&raw, workers)
}

fn browser_fleet_computers(fleet: &Json) -> HashSet<String> {
    fleet["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(status_tools::fleet_computer)
        .map(str::to_owned)
        .collect()
}

fn merge_browser_rows(
    all: &mut Vec<BrowserMachine>,
    rows: Vec<BrowserMachine>,
    allowed: &HashSet<String>,
    now: i64,
) {
    all.retain(|row| allowed.contains(&row.machine));
    let merged = browsers::merge_rows(Some(all.as_slice()), rows, now);
    for row in merged {
        if let Some(existing) = all.iter_mut().find(|held| held.machine == row.machine) {
            *existing = row;
        } else {
            all.push(row);
        }
    }
    let order = aac_status::computers::machine_ids();
    all.sort_by_key(|row| {
        order
            .iter()
            .position(|id| *id == row.machine)
            .unwrap_or(usize::MAX)
    });
}

async fn read_browsers_streaming(
    produce: &Arc<Produce>,
    local: &str,
    workers: Option<&[&str]>,
    simlock: Option<&Json>,
    now_i64: i64,
) -> StreamedBrowserResult {
    let (fleet, fleet_error) = match status_tools::read_browser_fleet_at(&produce.fleet_file()) {
        Ok(fleet) => (fleet, None),
        Err(reason) => (status_tools::fallback_browser_fleet(), Some(reason)),
    };
    let now_secs = now_ms() as f64 / 1000.0;
    let machines = fleet["machines"].as_array().cloned().unwrap_or_default();
    let allowed = browser_fleet_computers(&fleet);
    if let Some(reason) = fleet_error {
        let mut states = BTreeMap::new();
        for machine in &machines {
            if let Some(computer) = status_tools::fleet_computer(machine) {
                states.insert(
                    computer.to_owned(),
                    Err(format!("browser-check state is unavailable: {reason}")),
                );
            }
        }
        let raw = status_tools::browser_slots_json(&fleet, local, states, simlock, now_secs);
        let rows = browsers::parse_slots_with_workers(&raw, workers)
            .map_err(|reason| (reason.to_owned(), false))?;
        let mut all = produce.state().browsers.data.clone().unwrap_or_default();
        merge_browser_rows(&mut all, rows, &allowed, now_i64);
        produce.hold_browsers(all, &allowed, now_i64);
        return Ok(None);
    }
    use futures_util::stream::{FuturesUnordered, StreamExt};
    let rows = computers_rows();
    let mut by_computer: HashMap<String, Json> = HashMap::new();
    let mut pending: FuturesUnordered<BrowserStateFuture> = FuturesUnordered::new();
    for machine in &machines {
        let Some(computer) = status_tools::fleet_computer(machine) else {
            continue;
        };
        let computer = computer.to_owned();
        by_computer.insert(computer.clone(), machine.clone());
        let is_local = computer == local;
        #[cfg(test)]
        {
            let reader = produce
                .browser_state_override
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(reader) = reader {
                let computer_copy = computer.clone();
                pending.push(Box::pin(async move {
                    let state = reader(computer_copy.clone(), is_local).await;
                    (computer_copy, state)
                }));
                continue;
            }
        }
        if is_local {
            let machine_copy = machine.clone();
            pending.push(Box::pin(async move {
                (
                    computer,
                    status_tools::read_local_browser_state(&machine_copy).await,
                )
            }));
            continue;
        }
        let route = rows
            .iter()
            .find(|(id, _, _)| id == &computer)
            .and_then(|(_, os, alias)| HostOs::of(os).zip(alias.clone()));
        let Some((host, alias)) = route else {
            pending.push(Box::pin(async move {
                (
                    computer,
                    Err("browser-check state was not read for this machine.".to_owned()),
                )
            }));
            continue;
        };
        pending.push(Box::pin(async move {
            (
                computer,
                status_tools::read_remote_browser_state(host, &alias).await,
            )
        }));
    }
    let mut states: BTreeMap<String, Result<status_tools::BrowserState, String>> = BTreeMap::new();
    let mut applied = false;
    while let Some((computer, outcome)) = pending.next().await {
        states.insert(computer.clone(), outcome.clone());
        let Some(machine) = by_computer.get(&computer) else {
            continue;
        };
        let rows = browser_rows_for_one(
            machine, &computer, outcome, local, workers, simlock, now_secs,
        )
        .map_err(|reason| (reason.to_owned(), false))?;
        let mut all = produce.state().browsers.data.clone().unwrap_or_default();
        let first_answer = !all.iter().any(|row| row.machine == computer);
        merge_browser_rows(&mut all, rows, &allowed, now_i64);
        produce.hold_browsers(all, &allowed, now_i64);
        if first_answer {
            produce.trigger_publish();
        }
        applied = true;
    }
    if !applied {
        let all = produce.state().browsers.data.clone().unwrap_or_default();
        produce.hold_browsers(all, &allowed, now_i64);
    }
    Ok(Some((fleet, states)))
}

async fn finish_browser_rows_with_simlock(
    produce: &Arc<Produce>,
    fleet: &Json,
    states: BTreeMap<String, Result<status_tools::BrowserState, String>>,
    local: &str,
    workers: Option<&[&str]>,
    simlock: Option<&Json>,
    now_i64: i64,
) -> Result<(), (String, bool)> {
    let raw =
        status_tools::browser_slots_json(fleet, local, states, simlock, now_ms() as f64 / 1000.0);
    let rows = browsers::parse_slots_with_workers(&raw, workers)
        .map_err(|reason| (reason.to_owned(), false))?;
    let allowed = browser_fleet_computers(fleet);
    let mut all = produce.state().browsers.data.clone().unwrap_or_default();
    merge_browser_rows(&mut all, rows, &allowed, now_i64);
    produce.hold_browsers(all, &allowed, now_i64);
    Ok(())
}

struct SimlockReading {
    raw: Json,
    status: SimlockStatus,
    worker_only: bool,
    workers: Option<Vec<&'static str>>,
}

async fn read_simlock() -> Result<SimlockReading, (String, bool)> {
    let local = if std::env::var_os("SIMLOCK_HOME").is_some() {
        "local".to_owned()
    } else {
        local_machine()
    };
    let rows = computers_rows();
    read_simlock_with(
        &local,
        &rows,
        read_local_simlock,
        |machine, alias| async move {
            status_tools::read_remote_simlock_gateway(&alias, &machine)
                .await
                .map_err(|error| (error, false))
        },
    )
    .await
}

async fn read_simlock_with<LF, LFut, RF, RFut>(
    local: &str,
    rows: &[(String, String, Option<String>)],
    local_reader: LF,
    remote_reader: RF,
) -> Result<SimlockReading, (String, bool)>
where
    LF: FnOnce() -> LFut,
    LFut: std::future::Future<Output = Result<(Json, bool), (String, bool)>>,
    RF: FnOnce(String, String) -> RFut,
    RFut: std::future::Future<Output = Result<Json, (String, bool)>>,
{
    let (raw, worker_only) = if local.is_empty() {
        let Some((machine, _, Some(alias))) = rows.iter().find(|(id, _, _)| id == "vm") else {
            return Err((
                "No ssh host is configured for the Simlock gateway.".to_owned(),
                false,
            ));
        };
        let raw = remote_reader(machine.clone(), alias.clone()).await?;
        (raw, false)
    } else {
        local_reader().await?
    };
    parse_simlock_reading(raw, worker_only)
}

fn parse_simlock_reading(raw: Json, worker_only: bool) -> Result<SimlockReading, (String, bool)> {
    let status =
        simlock::parse_status(&raw).map_err(|error| (error.message().to_owned(), false))?;
    let workers = raw["workers"]
        .as_array()
        .filter(|_| !worker_only)
        .map(|workers| {
            workers
                .iter()
                .filter_map(|worker| {
                    aac_status::computers::exact_computer(worker["label"].as_str()?)
                })
                .collect()
        });
    Ok(SimlockReading {
        raw,
        status,
        worker_only,
        workers,
    })
}

async fn read_local_simlock() -> Result<(Json, bool), (String, bool)> {
    let home = if let Some(home) = std::env::var_os("SIMLOCK_HOME") {
        std::path::PathBuf::from(home)
    } else {
        std::env::home_dir()
            .map(|home| home.join(".simlock"))
            .ok_or_else(|| {
                (
                    "Simlock state is unavailable: no home directory.".to_owned(),
                    false,
                )
            })?
    };
    let gateway = home.join("gateway");
    let worker_home = home.clone();
    tokio::task::spawn_blocking(move || {
        let gateway_result = status_tools::read_simlock_gateway(
            &gateway.join("config.json"),
            &gateway.join("admin.token"),
        );
        match gateway_result {
            Ok(raw) => Ok((raw, false)),
            Err(gateway_error) => {
                #[cfg(unix)]
                if crate::antigravity_probes::socket_state(&worker_home.join("daemon.sock"), 1_000)
                    == crate::antigravity_probes::SocketState::Listening
                {
                    return status_tools::read_simlock_worker(
                        &worker_home.join("state.db"),
                        &worker_home.join("config.json"),
                        true,
                    )
                    .map(|raw| (raw, true))
                    .map_err(|error| (error, false));
                }
                Err((gateway_error, false))
            }
        }
    })
    .await
    .map_err(|_| ("Simlock state is unavailable.".to_owned(), false))?
}

fn simlock_problems(
    status: &SimlockStatus,
    worker_only: bool,
    before: Option<&[ReadProblem]>,
    now: i64,
) -> Vec<ReadProblem> {
    let mut problems = Vec::with_capacity(status.problems.len() + usize::from(worker_only));
    if worker_only {
        problems.push(next_problem(
            before.and_then(|list| list.iter().find(|held| held.item == "Simlock")),
            "Simlock",
            "Read this computer's Simlock worker only; the fleet gateway did not answer",
            now,
        ));
    }
    problems.extend(status.problems.iter().map(|problem| {
        if let Some(seen) = problem
            .last_seen_at
            .as_deref()
            .and_then(aac_num::ecma::parse_instant)
        {
            return ReadProblem {
                item: problem.item.clone(),
                reason: problem.reason.clone(),
                since: seen,
            };
        }
        next_problem(
            before.and_then(|list| list.iter().find(|held| held.item == problem.item)),
            &problem.item,
            &problem.reason,
            now,
        )
    }));
    problems
}

#[cfg(test)]
mod simlock_tests {
    use super::simlock_problems;

    #[test]
    fn a_worker_only_answer_names_the_gateway_problem_once() {
        let status = aac_status::produce::simlock::Status {
            capacity: Vec::new(),
            leases: Vec::new(),
            problems: Vec::new(),
        };
        let problems = simlock_problems(&status, true, None, 100);
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].reason,
            "Read this computer's Simlock worker only; the fleet gateway did not answer"
        );
        assert_eq!(
            simlock_problems(&status, true, Some(&problems), 200)[0].since,
            100
        );
        assert!(simlock_problems(&status, false, None, 100).is_empty());
    }
}

async fn read_pins<U>(
    rows: &[(String, String, Option<String>)],
    local: &str,
    pins: PinLists,
    agents: Option<&Arc<crate::agent_transport::Agents>>,
    on_update: U,
) -> PinLists
where
    U: FnMut(&PinLists, bool),
{
    let agents = agents.cloned();
    read_pins_streaming(
        rows,
        local,
        pins,
        move |machine, host, alias, is_local| -> PinReadFuture {
            let agents = agents.clone();
            Box::pin(async move {
                if is_local {
                    tokio::task::spawn_blocking(local_pins)
                        .await
                        .unwrap_or_else(|_| Err("io".to_owned()))
                } else {
                    match (host, alias) {
                        (Some(host), Some(alias)) => {
                            remote_pins(&machine, host, &alias, agents.as_ref()).await
                        }
                        _ => Err("did_not_answer".to_owned()),
                    }
                }
            })
        },
        on_update,
    )
    .await
}

async fn read_pins_streaming<F, U>(
    rows: &[(String, String, Option<String>)],
    local: &str,
    mut pins: PinLists,
    read: F,
    mut on_update: U,
) -> PinLists
where
    F: Fn(String, Option<HostOs>, Option<String>, bool) -> PinReadFuture + Send + Sync,
    U: FnMut(&PinLists, bool),
{
    use futures_util::StreamExt;
    use futures_util::stream::FuturesUnordered;
    let mut pending = FuturesUnordered::new();
    for (machine, os, alias) in rows {
        let machine_name = machine.clone();
        let host = HostOs::of(os);
        let is_local = machine == local;
        let read = read(machine_name.clone(), host, alias.clone(), is_local);
        pending.push(async move {
            let outcome = read.await;
            (machine_name, outcome)
        });
    }
    while let Some((machine, outcome)) = pending.next().await {
        let first_answer = pins.answer(&machine, outcome, clamp_i64(now_ms()));
        on_update(&pins, first_answer);
    }
    pins
}

fn unanswered_pins() -> PinLists {
    PinLists::not_answered(aac_status::computers::machine_ids())
}

fn unread_pinned_panel() -> Json {
    json!({"unavailable": aac_status::pinned::PINS_NOT_READ_YET})
}

impl SavedPinsFile {
    fn still_tells(&self, next: &Self) -> bool {
        self.machines.len() == next.machines.len()
            && self
                .machines
                .iter()
                .zip(&next.machines)
                .all(|(held, next)| {
                    held.machine == next.machine
                        && held.not_shown == next.not_shown
                        && held.pinned == next.pinned
                        && next.read_at_ms.abs_diff(held.read_at_ms)
                            < PINNED_CACHE_AGE_KEPT_WITHIN_MS.unsigned_abs()
                })
    }
}

fn read_saved_pins(ccs_dir: &Path) -> Option<SavedPinsFile> {
    let directory = ccs_dir.join("status");
    let policy = aac_files::read::ReadPolicy::capped(PINNED_CACHE_CAP)
        .ancestors(aac_files::read::Ancestors::NoLinkBelow(&directory));
    let bytes = match aac_files::read::read(&directory.join(PINNED_CACHE_FILE), &policy) {
        aac_files::read::Read::Bytes(bytes, _) => bytes,
        _ => return None,
    };
    let file: SavedPinsFile = serde_json::from_slice(&bytes).ok()?;
    (file.version == 1).then_some(file)
}

fn saved_lists(file: &SavedPinsFile, now: i64) -> BTreeMap<String, PinList> {
    let latest = now.saturating_add(5 * 60_000);
    let mut lists = BTreeMap::new();
    for entry in &file.machines {
        if entry.read_at_ms < 0
            || entry.read_at_ms > latest
            || entry.not_shown > aac_status::pins::MAX_PINNED_ROWS
            || entry.pinned.len() > aac_status::pins::MAX_PINNED_ROWS
        {
            continue;
        }
        lists
            .entry(entry.machine.clone())
            .or_insert_with(|| PinList::Saved {
                list: aac_status::pins::PinsRead {
                    pinned: entry.pinned.clone(),
                    not_shown: entry.not_shown,
                },
                read_at: entry.read_at_ms,
                missed: false,
            });
    }
    lists
}

fn local_pins() -> Result<aac_status::pins::PinsRead, String> {
    let Some(path) = aac_status::pins::default_db_path(None) else {
        return Err("missing".to_owned());
    };
    aac_status::pins::read_pinned_threads(&path).map_err(|error| match error.code {
        "missing" | "shape" | "limit" | "io" => error.code.to_owned(),
        _ => "io".to_owned(),
    })
}

async fn remote_pins(
    machine: &str,
    host: HostOs,
    alias: &str,
    agents: Option<&Arc<crate::agent_transport::Agents>>,
) -> Result<aac_status::pins::PinsRead, String> {
    remote_pins_with(
        machine,
        host,
        alias,
        |platform, alias| {
            let agents = agents.cloned();
            async move {
                let agents = agents?;
                agents
                    .call_value(
                        "t3-pins",
                        crate::agent_transport::Selector::usage(platform, Some(&alias)),
                        json!({}),
                        25_000,
                        30_000,
                        1024 * 1024,
                    )
                    .await
            }
        },
        |host, alias| async move {
            let args = ssh_argv(&alias, &remote_pins_command(host), Some((5, 2)));
            let result = run(Path::new("ssh"), &args, 30_000, 1024 * 1024).await;
            if result.code != Some(0) {
                return Err("did_not_answer".to_owned());
            }
            Ok(result.stdout)
        },
    )
    .await
}

async fn remote_pins_with<FA, AFut, FS, SFut>(
    machine: &str,
    host: HostOs,
    alias: &str,
    try_agent: FA,
    try_ssh: FS,
) -> Result<aac_status::pins::PinsRead, String>
where
    FA: FnOnce(&'static str, String) -> AFut,
    AFut: std::future::Future<Output = Option<Json>>,
    FS: FnOnce(HostOs, String) -> SFut,
    SFut: std::future::Future<Output = Result<String, String>>,
{
    let platform = match host {
        HostOs::Linux => "ubuntu",
        HostOs::Mac => "mac",
        HostOs::Windows => "windows",
    };
    if let Some(value) = try_agent(platform, alias.to_owned()).await
        && value.is_array()
    {
        let text = serde_json::to_string(&value).map_err(|_| "shape".to_owned())?;
        return aac_status::pins::parse_remote_pins(machine, &text).map_err(|_| "shape".to_owned());
    }
    let stdout = try_ssh(host, alias.to_owned()).await?;
    aac_status::pins::parse_remote_pins(machine, &stdout).map_err(|_| "shape".to_owned())
}

const PINNED_THREADS_QUERY: &str = "SELECT thread_id, title, json_extract(payload_json, '$.pinnedAt') AS pinnedAt, json_type(payload_json, '$.pinnedAt') AS pinnedType, json_extract(payload_json, '$.pinOrderKey') AS pinOrderKey, json_type(payload_json, '$.pinOrderKey') AS orderType, json_type(payload_json) AS rootType, json_type(payload_json, '$.lineage') AS lineageType, json_type(payload_json, '$.lineage.parentThreadId') AS parentType, json_extract(payload_json, '$.createdAt') AS createdAt, json_type(payload_json, '$.createdAt') AS createdType FROM orchestration_v2_projection_threads WHERE archived_at IS NULL AND deleted_at IS NULL AND json_extract(payload_json, '$.pinnedAt') IS NOT NULL AND (json_type(payload_json, '$.lineage') IS NOT 'object' OR json_type(payload_json, '$.lineage.parentThreadId') IS NOT 'text' OR (json_type(payload_json, '$.pinnedAt') = 'text' AND json_type(payload_json, '$.createdAt') = 'text' AND (julianday(json_extract(payload_json, '$.pinnedAt')) - julianday(json_extract(payload_json, '$.createdAt'))) * 86400.0 > 59.999)) ORDER BY (json_extract(payload_json, '$.pinOrderKey') IS NULL) ASC, json_extract(payload_json, '$.pinOrderKey') ASC, json_extract(payload_json, '$.pinnedAt') ASC, thread_id ASC";

fn remote_pins_command(host: HostOs) -> String {
    if host == HostOs::Windows {
        let script = format!(
            "& 'C:\\ProgramData\\chocolatey\\bin\\sqlite3.exe' -readonly -json (Join-Path $env:USERPROFILE '.t3\\userdata\\statev2.sqlite') '{}'",
            PINNED_THREADS_QUERY.replace('\'', "''")
        );
        let encoded = {
            use base64::Engine as _;
            let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            base64::engine::general_purpose::STANDARD.encode(bytes)
        };
        return format!("powershell.exe -NoProfile -NonInteractive -EncodedCommand {encoded}");
    }
    format!(
        "for s in /usr/bin/sqlite3 /usr/local/bin/sqlite3 /opt/homebrew/bin/sqlite3 \"$HOME/Android/Sdk/platform-tools/sqlite3\" \"$(command -v sqlite3)\"; do [ -n \"$s\" ] && [ -x \"$s\" ] && exec \"$s\" -readonly -json \"file:$HOME/.t3/userdata/statev2.sqlite?mode=ro\" \"{PINNED_THREADS_QUERY}\"; done; exit 127"
    )
}

fn machine_findings(machine: &str, found: &ByComputer) -> Vec<Finding> {
    let computers = aac_status::computers::registry();
    let labels = aac_views::analytics_usage::source_tools();
    found
        .iter()
        .filter(|(computer, _)| computers[computer.as_str()]["machineId"] == machine)
        .flat_map(|(_, found)| found.iter().cloned())
        .map(|mut finding| {
            if let Some((_, label)) = labels.iter().find(|(tool, _)| *tool == finding.tool) {
                finding.tool = (*label).to_owned();
            }
            finding
        })
        .collect()
}

fn machines_json(machines: &BTreeMap<String, Collected<Sample>>, found: &ByComputer) -> Json {
    let mut out = Map::new();
    for machine in aac_status::computers::machine_ids() {
        let Some(collected) = machines.get(machine) else {
            continue;
        };
        let mut value = Map::new();
        value.insert(
            "data".into(),
            collected
                .data
                .as_ref()
                .map_or(Json::Null, Sample::to_collected_json),
        );
        value.insert(
            "asOf".into(),
            collected.as_of.map_or(Json::Null, Json::from),
        );
        value.insert(
            "error".into(),
            collected.error.as_ref().map_or(
                Json::Null,
                |error| json!({"reason": error.reason, "since": error.since}),
            ),
        );
        if let Some(missing) = collected.missing {
            value.insert("missing".into(), Json::Bool(missing));
        }
        if let Some(problems) = &collected.problems {
            value.insert("problems".into(), json!(problems));
        }
        let findings = machine_findings(machine, found);
        if !findings.is_empty() {
            value.insert("findings".into(), json!(findings));
        }
        out.insert(machine.to_owned(), Json::Object(value));
    }
    Json::Object(out)
}

fn pinned_panel(
    reports_rows: &CompactAgentReportsState,
    docs_rows: &CompactStatusDocsState,
    pins: &PinLists,
    answers: &AnswersFeed,
    now: i64,
) -> Option<Json> {
    if pins.nothing_known() {
        return Some(unread_pinned_panel());
    }
    let transient_reports = reports_rows.to_pinned_reports();
    let transient_docs = docs_rows.to_status_docs_state();
    let closed = closing_card_versions(&answers.answers);
    let cards: Vec<aac_status::produce::answered::CardRow<'_>> = transient_reports
        .cards
        .iter()
        .map(|row| aac_status::produce::answered::CardRow {
            writer: &row.writer,
            doc: &row.doc,
            sha256: &row.sha256,
        })
        .collect();
    let waits: ResolvedWaits = resolved_card_waits(&cards, &closed);
    let mut input = pinned_input::compose_input(
        &transient_reports,
        &transient_docs,
        &pins.merged(),
        &pins.problems(),
        now,
        &closed,
        &waits,
    )?;
    input.computers = pins.iter().count();
    input.lists = pins.not_current();
    aac_status::pinned::compose(&input).panel()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod flicker_tests {
    use super::*;
    use crate::compact_share::primitives::CompactSha;
    use crate::compact_share::reports::{CompactSeenReport, ReportKind};
    use crate::limits::Limits;

    async fn wait_until(mut cond: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !cond() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "condition never became true"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub(super) fn stop_background_reads(produce: &Arc<Produce>) {
        produce.last_collect.store(u64::MAX, Ordering::Relaxed);
        produce
            .last_machines_collect
            .store(u64::MAX, Ordering::Relaxed);
        produce.last_pins_collect.store(u64::MAX, Ordering::Relaxed);
    }

    fn utc_zone(now: u64) -> ZoneFacts {
        let now = clamp_i64(now);
        let span = 30 * 86_400_000;
        ZoneFacts {
            from: now - span,
            to: now + span,
            offsets: vec![[now - span, 0]],
        }
    }

    pub(super) fn scan_with_thread_doc(writer: &str, now: u64, doc: Json) -> Scan {
        let mut reports = empty_reports();
        reports.state = "ok";
        reports.scanned_at = Some(now);
        reports.complete = true;
        reports.threads = vec![Arc::new(CompactSeenReport::from_projected(
            ReportKind::Thread,
            &format!("writers/{writer}/thread.json"),
            writer,
            &doc,
            CompactSha::from_hex_or_str(&"a".repeat(64)),
            now,
            clamp_i64(now),
            None,
        ))]
        .into_boxed_slice();
        let mut docs = CompactStatusDocsState::empty();
        docs.state = "ok";
        docs.scanned_at = Some(now);
        Scan {
            reports,
            docs,
            quota: Json::Null,
            registry: CompactRegistrySnapshot::initial(),
        }
    }

    pub(super) fn scan_with_thread(writer: &str, now: u64) -> Scan {
        scan_with_thread_doc(
            writer,
            now,
            json!({
                "schema": "agent-reports/thread@1",
                "writer": writer,
                "seq": 1,
                "writtenAt": "2026-11-24T00:00:00.000Z",
                "project": "aac",
                "stream": "status",
                "state": "active",
                "summary": format!("Thread {writer}"),
                "blockedOn": null,
                "ttlSeconds": 3600,
                "links": [],
            }),
        )
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_clock_ahead_is_a_warning_on_its_machine_until_the_usage_pass_clears_it() {
        use crate::usage_findings::Judged;
        use aac_status::usage_findings::FindingKind;

        let scratch = tempfile::tempdir().expect("scratch");
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).expect("ccs folder");
        std::fs::create_dir_all(&reports).expect("reports folder");
        let answers = AnswersOwned::new(ccs.clone(), reports);
        let produce = Produce::new(Feeds::new(), answers, ccs);
        stop_background_reads(&produce);
        let live = Arc::new(Live::default());
        let now = 1_795_000_000_000_u64;
        let since = clamp_i64(now) - 60_000;
        let mut published = produce.published_rx.clone();
        let warnings = |produce: &Arc<Produce>| {
            let produce = Arc::clone(produce);
            async move {
                let (body, _) = tokio::task::spawn_blocking(move || {
                    produce.view(now, "UTC", &utc_zone(now)).expect("Status")
                })
                .await
                .expect("the Status read");
                let view: Json = serde_json::from_slice(&body).expect("Status JSON");
                view["machines"]["rows"]
                    .as_array()
                    .expect("machine rows")
                    .iter()
                    .filter(|row| row["warnings"] != json!([]))
                    .map(|row| (row["id"].clone(), row["warnings"].clone()))
                    .collect::<Vec<_>>()
            }
        };
        assert!(warnings(&produce).await.is_empty());

        let follower = tokio::spawn(Arc::clone(&produce).follow_usage_findings(Arc::clone(&live)));
        let judged = |count| {
            vec![Judged {
                kind: FindingKind::ClockAhead,
                tool: "codex".to_owned(),
                count,
            }]
        };
        for (count, expected) in [
            (
                3,
                vec![(
                    json!("mac"),
                    json!([
                        "Clock ahead since 11:05 AM: 3 Codex usage records wait until their time has come and this computer answers"
                    ]),
                )],
            ),
            (0, vec![]),
        ] {
            live.findings().judge("mac", judged(count), since, |_| None);
            tokio::time::timeout(Duration::from_secs(30), async {
                while warnings(&produce).await != expected {
                    published.changed().await.expect("the publisher runs");
                }
            })
            .await
            .expect("Status shows what the last usage pass found");
        }
        drop(live);
        follower.await.expect("the follower ends with its source");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn status_read_does_not_decline_during_a_slow_producer_pass() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let feeds = Feeds::new();
        let answers = AnswersOwned::new(ccs.clone(), reports);
        let produce = Produce::new(feeds, Arc::clone(&answers), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);

        let initial = {
            let produce = Arc::clone(&produce);
            let zone = zone.clone();
            limits
                .blocking_status(move || produce.view(now, "UTC", &zone))
                .await
        };
        assert!(initial.is_ok(), "initial read failed: {initial:?}");

        let (hold_ready_tx, hold_ready_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let hold_answers = Arc::clone(&answers);
        let holder = std::thread::spawn(move || {
            let _guard = hold_answers.lock_engine_for_test();
            let _ = hold_ready_tx.send(());
            let _ = release_rx.recv();
        });
        hold_ready_rx.recv().unwrap();

        let entered = Arc::clone(&produce.publish_entered);
        let before = entered.load(Ordering::SeqCst);
        produce.mark_answers();
        let publisher = {
            let produce = Arc::clone(&produce);
            tokio::task::spawn_blocking(move || produce.publish(None, true))
        };
        wait_until(|| entered.load(Ordering::SeqCst) > before).await;

        for attempt in 0..5 {
            let produce = Arc::clone(&produce);
            let zone = zone.clone();
            let read_now = now + attempt * 10;
            let outcome = tokio::time::timeout(
                Duration::from_millis(400),
                limits.blocking_status(move || produce.view(read_now, "UTC", &zone)),
            )
            .await;
            match outcome {
                Ok(Ok((bytes, etag))) => {
                    assert!(!bytes.is_empty());
                    assert!(etag.starts_with("W/\""));
                }
                Ok(Err(reason)) => panic!("attempt {attempt} declined with {reason:?}"),
                Err(_) => panic!("attempt {attempt} hit 400ms deadline during slow producer pass"),
            }
        }

        let _ = release_tx.send(());
        let _ = holder.join();
        let _ = publisher.await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn status_read_answers_from_last_good_generation_during_slow_source_build_then_swaps() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let feeds = Feeds::new();
        let answers = AnswersOwned::new(ccs.clone(), reports);
        let produce = Produce::new(feeds, Arc::clone(&answers), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);

        produce.after_scan(scan_with_thread("vm.first", now)).await;
        let (first_bytes, _) = produce
            .view_async(Some(&limits), now, "UTC", &zone)
            .await
            .expect("first view");
        let first_text = String::from_utf8(first_bytes).unwrap();
        assert!(
            first_text.contains("\"writer\":\"vm.first\""),
            "{first_text}"
        );

        produce.publish_delay_ms.store(600, Ordering::SeqCst);
        let entered = Arc::clone(&produce.publish_entered);
        let before = entered.load(Ordering::SeqCst);
        let scan_task = {
            let produce = Arc::clone(&produce);
            tokio::spawn(async move {
                produce
                    .after_scan(scan_with_thread("vm.second", now + 1000))
                    .await;
            })
        };
        wait_until(|| entered.load(Ordering::SeqCst) > before).await;

        for i in 0..6 {
            let read = tokio::time::timeout(
                Duration::from_millis(400),
                produce.view_async(Some(&limits), now + 100 + i * 5, "UTC", &zone),
            )
            .await
            .expect("read must not hit 400ms deadline")
            .expect("read must not decline");
            let text = String::from_utf8(read.0).unwrap();
            assert!(
                text.contains("\"writer\":\"vm.first\""),
                "expected last good generation: {text}"
            );
        }

        scan_task.await.unwrap();
        produce.publish_delay_ms.store(0, Ordering::SeqCst);

        let (swapped_bytes, _) = produce
            .view_async(Some(&limits), now + 2000, "UTC", &zone)
            .await
            .expect("swapped view");
        let swapped_text = String::from_utf8(swapped_bytes).unwrap();
        assert!(
            swapped_text.contains("\"writer\":\"vm.second\""),
            "{swapped_text}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_status_reads_share_one_compose_singleflight() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let feeds = Feeds::new();
        let answers = AnswersOwned::new(ccs.clone(), reports);
        let produce = Produce::new(feeds, Arc::clone(&answers), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);

        produce.after_scan(scan_with_thread("vm.sf", now)).await;
        produce
            .view_async(Some(&limits), now, "UTC", &zone)
            .await
            .expect("prime zone");
        let before = produce.compose.compose_count();

        produce.compose.set_compose_delay_ms(1000);
        let base_now = now + 5_000;
        let mut tasks = Vec::new();
        let mut spawn_reader = |offset: u64| {
            let produce = Arc::clone(&produce);
            let limits = limits.clone();
            let zone = zone.clone();
            tasks.push(tokio::spawn(async move {
                tokio::time::timeout(
                    Duration::from_secs(30),
                    produce.view_async(Some(&limits), base_now + offset, "UTC", &zone),
                )
                .await
            }));
        };
        spawn_reader(0);
        wait_until(|| produce.compose.compose_count() > before).await;
        for offset in 1..12_u64 {
            spawn_reader(offset);
        }
        for (idx, task) in tasks.into_iter().enumerate() {
            let result = task.await.unwrap();
            match result {
                Ok(Ok((bytes, etag))) => {
                    assert!(!bytes.is_empty(), "reader {idx}");
                    assert!(etag.starts_with("W/\""), "reader {idx}");
                }
                Ok(Err(reason)) => panic!("reader {idx} declined with {reason:?}"),
                Err(_) => panic!("reader {idx} hung"),
            }
        }
        produce.compose.set_compose_delay_ms(0);
        assert_eq!(
            produce.compose.compose_count() - before,
            1,
            "all 12 concurrent reads must share one singleflight compose"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_producer_answers_the_first_poll_with_a_starting_state() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let now = now_ms();
        let (tz_name, offsets) =
            crate::zone_facts::status_zone(&ccs, clamp_i64(now)).expect("default zone");
        let zone = ZoneFacts {
            from: offsets.from,
            to: offsets.to,
            offsets: offsets.offsets,
        };
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        produce.publish_delay_ms.store(600, Ordering::SeqCst);
        let limits = Limits::new();
        let first = tokio::time::timeout(
            Duration::from_secs(30),
            produce.view_async(Some(&limits), now, &tz_name, &zone),
        )
        .await
        .expect("the first poll must not wait for a slow publish")
        .expect("the first poll must answer");
        let text = String::from_utf8(first.0).unwrap();
        assert!(text.contains("\"complete\":false"), "{text}");
        assert!(
            text.contains("Waiting for the first scan."),
            "the starting view must name the missing scan honestly: {text}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_pass_that_cannot_publish_keeps_the_last_good_answer() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let feeds = Feeds::new();
        let answers = AnswersOwned::new(ccs.clone(), reports);
        let produce = Produce::new(feeds, Arc::clone(&answers), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);

        produce.after_scan(scan_with_thread("vm.good", now)).await;
        let (good, _) = produce
            .view_async(Some(&limits), now, "UTC", &zone)
            .await
            .expect("the first good answer");
        assert!(
            String::from_utf8(good)
                .unwrap()
                .contains("\"writer\":\"vm.good\"")
        );

        let request_zone = RequestZone {
            name: "UTC".to_owned(),
            zone: zone.zone().expect("the proven zone"),
            sample_now: now,
        };
        produce.decline_published(&request_zone, Decline::Stale);

        let (last_good, _) = produce
            .view_async(Some(&limits), now + 1000, "UTC", &zone)
            .await
            .expect("the last good answer must still answer");
        assert!(
            String::from_utf8(last_good)
                .unwrap()
                .contains("\"writer\":\"vm.good\""),
            "the last good generation must keep answering"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_zone_with_no_good_answer_still_declines_by_name() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);

        let unprovable = scan_with_thread_doc(
            "vm.bad",
            now,
            json!({
                "schema": "agent-reports/thread@1",
                "writer": "vm.bad",
                "seq": 1,
                "writtenAt": "2026-11-24T00:00:00.000Z",
                "project": "aac",
                "stream": "status",
                "state": "active",
                "summary": "constructor",
                "blockedOn": null,
                "ttlSeconds": 3600,
                "links": [],
            }),
        );
        produce.after_scan(unprovable).await;
        assert_eq!(
            produce
                .view_async(Some(&limits), now, "Etc/UTC", &zone)
                .await
                .unwrap_err(),
            Decline::Shape,
            "an unprovable first pass is reported by name"
        );
        produce
            .after_scan(scan_with_thread("vm.good", now + 1000))
            .await;
        let (bytes, _) = produce
            .view_async(Some(&limits), now + 1000, "Etc/UTC", &zone)
            .await
            .expect("a provable pass for the same zone answers");
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("\"writer\":\"vm.good\""),
            "the zone answers from the provable pass"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_cold_read_waits_for_the_first_pass_within_the_status_route_budget() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let budget = crate::table::rows(crate::table::ROUTES)
            .expect("the embedded route table")
            .into_iter()
            .find(|row| {
                row.handler == crate::table::Handler::Status
                    && row.path == "/api/status"
                    && row.method == axum::http::Method::GET
            })
            .expect("the /api/status row")
            .budget_ms;
        assert!(
            (401..=9_000).contains(&budget),
            "/api/status must budget 401..=9000 ms for its in-flight compose, not {budget}"
        );

        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);
        const BUDGET_MARGIN: Duration = Duration::from_millis(500);
        let first_pass = Duration::from_millis(budget / 2);
        produce.publish_delay_ms.store(budget / 2, Ordering::SeqCst);
        let asked = tokio::time::Instant::now();
        let read = tokio::time::timeout(
            Duration::from_millis(budget) + BUDGET_MARGIN,
            produce.view_async(Some(&limits), now, "Etc/UTC", &zone),
        )
        .await
        .expect("the read must wait for the first pass within the route budget and its 500 ms timer margin")
        .expect("the first pass must answer the read");
        let waited = asked.elapsed();
        assert!(!read.0.is_empty());
        assert!(
            waited >= first_pass,
            "the read answered after {waited:?}, before the first pass was published"
        );
        produce.publish_delay_ms.store(0, Ordering::SeqCst);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn real_failures_still_decline_by_name() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let limits = Limits::new();
        let now = 1_795_000_000_000_u64;
        let zone = utc_zone(now);

        let bad_zone = ZoneFacts {
            from: 100,
            to: 50,
            offsets: vec![],
        };
        assert_eq!(
            produce
                .view_async(Some(&limits), now, "UTC", &bad_zone)
                .await
                .unwrap_err(),
            Decline::Locale
        );

        produce.after_scan(scan_with_thread("vm.good", now)).await;
        assert!(
            produce
                .view_async(Some(&limits), now, "UTC", &zone)
                .await
                .is_ok()
        );

        let bad_scan = scan_with_thread_doc(
            "vm.bad",
            now + 1000,
            json!({
                "schema": "agent-reports/thread@1",
                "writer": "vm.bad",
                "seq": 1,
                "writtenAt": "2026-11-24T00:00:00.000Z",
                "project": "aac",
                "stream": "status",
                "state": "active",
                "summary": "constructor",
                "blockedOn": null,
                "ttlSeconds": 3600,
                "links": [],
            }),
        );
        produce.after_scan(bad_scan).await;
        assert_eq!(
            produce
                .view_async(Some(&limits), now + 1000, "UTC", &zone)
                .await
                .unwrap_err(),
            Decline::Shape
        );

        produce
            .after_scan(scan_with_thread("vm.recovered", now + 2000))
            .await;
        let (bytes, _) = produce
            .view_async(Some(&limits), now + 2000, "UTC", &zone)
            .await
            .expect("recovered view");
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("\"writer\":\"vm.recovered\"")
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod low_tests {
    use super::flicker_tests::{scan_with_thread, stop_background_reads};
    use super::*;

    async fn wait_for(mut cond: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !cond() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "condition never became true"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn scratch() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();
        (scratch, ccs, reports)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_produced_status_adds_and_clears_login_attention() {
        let (_scratch, ccs, reports) = scratch();
        let produce = Produce::new(
            Feeds::new(),
            AnswersOwned::new(ccs.clone(), reports),
            ccs.clone(),
        );
        let now = now_ms();
        let at = clamp_i64(now);
        let end = chrono::DateTime::from_timestamp_millis(at + 100_000)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut registry = json!({"version": 1, "checkedAt": null, "logins": [{
            "loginId": "01234567",
            "kind": "api-key",
            "provider": "zai",
            "account": "zai:fixture",
            "fingerprint": "sha256:0000000000000000",
            "expiresAt": end,
            "createdAt": "2026-11-27T18:00:00Z",
            "holders": [{
                "computer": "ubuntu",
                "fingerprint": "sha256:0000000000000000",
                "deliveredAt": "2026-11-27T18:00:00Z",
                "seen": "seen",
                "expiresAt": end,
                "endSeen": true
            }],
        }]});
        let write_registry = |registry: &Json| {
            aac_files::share::write_atomically(
                &ccs,
                "logins-registry.json",
                &registry.to_string(),
                0o600,
            )
            .expect("write fixture login registry");
        };
        write_registry(&registry);
        produce
            .after_scan(scan_with_thread("vm.fixture", now))
            .await;
        let read = || {
            let PublishedState::Ready(published) = produce.current_published().expect("publish")
            else {
                panic!("expected a ready generation");
            };
            let (clock, day) = published.zone.words(at).expect("zone contains now");
            let (body, _) =
                crate::status_fed::answer_generations(&published.generations, at, clock, day)
                    .expect("compose held generation");
            serde_json::from_slice::<Json>(&body).expect("Status JSON")
        };
        let view = read();
        assert_eq!(view["loginAttention"]["endingSoon"], 1);
        let items = view["headline"]["strip"]["items"].as_array().unwrap();
        assert!(items.iter().any(|item| item["key"] == "login-attention"));
        registry["logins"] = json!([]);
        write_registry(&registry);
        assert!(produce.publish(None, false));
        let view = read();
        assert!(view.get("loginAttention").is_none());
        let items = view["headline"]["strip"]["items"].as_array().unwrap();
        assert!(items.iter().all(|item| item["key"] != "login-attention"));
        aac_files::share::write_atomically(&ccs, "logins-registry.json", "{\"version\":", 0o600)
            .expect("write a damaged login registry");
        assert!(produce.publish(None, false));
        let view = read();
        assert_eq!(view["loginAttention"]["unavailable"], true, "{view}");
        let items = view["headline"]["strip"]["items"].as_array().unwrap();
        let item = items
            .iter()
            .find(|item| item["key"] == "login-attention")
            .expect("an unreadable login list is named in the strip");
        assert_eq!(item["value"], "?");
        assert!(
            item["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("could not be read")),
            "{item}"
        );
    }

    async fn passes_after_a_second_change_waits(first_pass_panics: bool) -> u64 {
        let (_scratch, ccs, reports) = scratch();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        produce
            .after_scan(scan_with_thread("vm.l1", 1_795_000_000_000))
            .await;
        wait_for(|| produce.publish_turns.idle()).await;
        let entered = Arc::clone(&produce.publish_entered);
        let before = entered.load(Ordering::SeqCst);
        {
            let busy = produce.publisher.lock().unwrap_or_else(|p| p.into_inner());
            produce
                .publish_panic_once
                .store(first_pass_panics, Ordering::SeqCst);
            produce.mark_answers();
            produce.mark_answers();
            drop(busy);
        }
        wait_for(|| produce.publish_turns.idle()).await;
        assert!(!produce.state().answers_dirty);
        entered.load(Ordering::SeqCst) - before
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_change_waiting_behind_a_publish_is_published_even_when_that_one_panics() {
        assert_eq!(passes_after_a_second_change_waits(false).await, 2);
        assert_eq!(passes_after_a_second_change_waits(true).await, 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn publish_running_is_cleared_when_a_publish_panics() {
        let (_scratch, ccs, reports) = scratch();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let now = 1_795_000_000_000_u64;
        produce.after_scan(scan_with_thread("vm.l1", now)).await;
        assert!(produce.current_published().is_some(), "seed generation");

        produce.publish_panic_once.store(true, Ordering::SeqCst);
        let entered = Arc::clone(&produce.publish_entered);
        let before = entered.load(Ordering::SeqCst);
        produce.mark_answers();
        wait_for(|| entered.load(Ordering::SeqCst) > before).await;
        wait_for(|| produce.publish_turns.idle()).await;

        let before_next = entered.load(Ordering::SeqCst);
        produce.mark_answers();
        let ran = tokio::time::timeout(Duration::from_secs(30), async {
            wait_for(|| entered.load(Ordering::SeqCst) > before_next).await;
        })
        .await;
        assert!(
            ran.is_ok(),
            "the publish turn stayed taken after a publish panic; later publishes are no-ops"
        );
        wait_for(|| produce.publish_turns.idle()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn jobs_zone_walk_only_once_per_utc_day_off_the_workers() {
        let (_scratch, ccs, reports) = scratch();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        let checks = Arc::clone(&produce.zone_checks);
        let worker_ids = Arc::new(Mutex::new(std::collections::HashSet::new()));
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let mut probes = Vec::new();
        for _ in 0..2 {
            let ids = Arc::clone(&worker_ids);
            let barrier = Arc::clone(&barrier);
            probes.push(tokio::spawn(async move {
                ids.lock().unwrap().insert(std::thread::current().id());
                barrier.wait();
            }));
        }
        for probe in probes {
            probe.await.unwrap();
        }
        let worker_ids = worker_ids.lock().unwrap().clone();
        assert_eq!(worker_ids.len(), 2, "expected both runtime workers");
        produce.skip_background_pins.store(true, Ordering::Release);
        produce
            .jobs_now_override
            .store(1_795_000_000_000, Ordering::SeqCst);
        produce.jobs_tick_ms.store(50, Ordering::SeqCst);
        let stop = Arc::new(AtomicBool::new(false));
        let jobs = tokio::spawn(Produce::jobs(Arc::clone(&produce), Arc::clone(&stop)));
        let ticks = Arc::clone(&produce.jobs_ticks);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while ticks.load(Ordering::SeqCst) < 3 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the jobs loop fired only {} ticks before the deadline",
                ticks.load(Ordering::SeqCst)
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        stop.store(true, Ordering::Release);
        jobs.await.unwrap();
        assert_eq!(
            checks.load(Ordering::SeqCst),
            1,
            "the zone walk must run once per UTC day, not on every 5 s Tokio-worker tick"
        );
        let threads = produce.zone_walk_threads.lock().unwrap().clone();
        assert_eq!(threads.len(), 1, "exactly one zone walk: {threads:?}");
        assert!(
            !worker_ids.contains(&threads[0]),
            "the zone walk ran on a Tokio worker: {threads:?} (workers {worker_ids:?})"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn publisher_cache_pairs_text_with_the_committed_generation() {
        let (_scratch, ccs, reports) = scratch();
        let feeds = Feeds::new();
        let produce = Produce::new(feeds.clone(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let now = 1_795_000_000_000_u64;
        produce.after_scan(scan_with_thread("vm.l4", now)).await;
        let seed_data = r#"{"reports":{"threads":[],"tasks":[],"cards":[],"problems":[]}}"#;

        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        *produce.before_commit.lock().unwrap() = Some((ready_tx, resume_rx));
        let scan_task = {
            let produce = Arc::clone(&produce);
            tokio::spawn(async move {
                produce
                    .after_scan(scan_with_thread("vm.l4b", now + 1000))
                    .await;
            })
        };
        ready_rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let external = format!(
            "{{\"generation\":\"9000000000000000000\",\"data\":{seed_data},\"facts\":{{}}}}"
        );
        feeds.put(REPORTS, external.as_bytes()).unwrap();
        resume_tx.send(()).unwrap();
        scan_task.await.unwrap();

        let held_gen = feeds.latest(REPORTS).unwrap();
        assert_eq!(
            held_gen.id, "9000000000000000000",
            "the external generation stays"
        );
        let cache = produce.publisher.lock().unwrap_or_else(|p| p.into_inner());
        let (text_hash, _facts_hash, arc) = cache.held.get(REPORTS).unwrap();
        assert!(
            Arc::ptr_eq(arc, &held_gen),
            "cache holds the committed generation"
        );
        assert_eq!(
            *text_hash, held_gen.data_hash,
            "L4: cache digest must match the committed generation's data, not Produce's text"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_past_follower_never_receives_a_future_generated_at() {
        let (_scratch, ccs, reports) = scratch();
        let feeds = Feeds::new();
        let produce = Produce::new(feeds.clone(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let now = 1_795_000_000_000_u64;
        produce.after_scan(scan_with_thread("vm.l3", now)).await;
        let gens = match produce.current_published() {
            Some(PublishedState::Ready(published)) => published.generations.clone(),
            _ => panic!("expected a published generation"),
        };
        let now_i64 = clamp_i64(now);
        let span = 30 * 86_400_000;
        let zone =
            Zone::proven(now_i64 - span, now_i64 + span, &[[now_i64 - span, 0]]).expect("utc zone");
        let leader_now = clamp_i64(now + 60_500);
        let follower_now = clamp_i64(now + 59_900);
        let words = |ms: i64| zone.words(ms).expect("zone words");
        let (leader_clock, leader_day) = words(leader_now);
        let (follower_clock, follower_day) = words(follower_now);
        assert_eq!(
            (leader_clock.clone(), leader_day.clone()),
            (follower_clock.clone(), follower_day.clone()),
            "both instants must share one (clock, day) so they share a flight"
        );
        produce.compose.set_compose_delay_ms(150);
        let compose = produce.compose.clone();
        let compose_before = compose.compose_count();
        let leader_gens = gens.clone();
        let leader = tokio::spawn(async move {
            compose
                .answer_generations_async(
                    None,
                    leader_gens,
                    leader_now,
                    leader_clock,
                    leader_day,
                    true,
                )
                .await
        });
        wait_for(|| produce.compose.compose_count() > compose_before).await;
        let follower = produce
            .compose
            .answer_generations_async(None, gens, follower_now, follower_clock, follower_day, true)
            .await
            .expect("follower read");
        let _ = leader.await.unwrap();
        let follower_iso = aac_num::ecma::to_iso_string(follower_now).expect("follower iso");
        let leader_iso = aac_num::ecma::to_iso_string(leader_now).expect("leader iso");
        let text = String::from_utf8(follower.0).expect("utf8");
        assert!(
            text.contains(&format!("\"generatedAt\":\"{follower_iso}\"")),
            "L3: a past follower must get its own generatedAt, not the leader's future instant ({leader_iso}): {text}"
        );
    }

    #[tokio::test]
    async fn after_scan_shared_holds_the_one_shared_copy() {
        let (_scratch, ccs, reports) = scratch();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        let reports_rows = Arc::new(empty_reports());
        let docs_rows = Arc::new(CompactStatusDocsState::empty());
        let quota = Arc::new(json!({"state": "ok"}));
        let registry = Arc::new(CompactRegistrySnapshot::initial());
        produce
            .after_scan_shared(
                Arc::clone(&reports_rows),
                Arc::clone(&docs_rows),
                Arc::clone(&quota),
                Arc::clone(&registry),
                false,
                crate::status_owned::ScanTimes::default(),
            )
            .await;
        let state = produce.state();
        assert!(Arc::ptr_eq(&state.reports_rows, &reports_rows));
        assert!(Arc::ptr_eq(&state.docs_rows, &docs_rows));
        assert!(Arc::ptr_eq(&state.quota, &quota));
        assert!(Arc::ptr_eq(&state.registry, &registry));
    }

    #[tokio::test]
    async fn a_quiet_scan_refreshes_the_view_without_replacing_its_generation() {
        let (_scratch, ccs, reports) = scratch();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        let now = now_ms();
        let first_stamp = now - 12_000;
        let second_stamp = now - 2_000;
        let scan = super::flicker_tests::scan_with_thread("vm.freshness", first_stamp);
        let times = crate::status_owned::ScanTimes::default();
        times.reports.store(first_stamp, Ordering::Release);
        produce
            .after_scan_shared(
                Arc::new(scan.reports),
                Arc::new(scan.docs),
                Arc::new(scan.quota),
                Arc::new(scan.registry),
                false,
                times.clone(),
            )
            .await;
        let PublishedState::Ready(published) = produce.current_published().expect("publish") else {
            panic!("expected a ready generation");
        };
        let at = clamp_i64(now);
        let (clock, day) = published.zone.words(at).expect("zone contains now");
        let read = || {
            let (body, _) = crate::status_fed::answer_generations(
                &published.generations,
                at,
                clock.clone(),
                day.clone(),
            )
            .expect("compose held generation");
            serde_json::from_slice::<Json>(&body).expect("Status JSON")
        };
        let before = read();
        times.reports.store(second_stamp, Ordering::Release);
        let after = read();
        assert_eq!(before["sources"][0]["ageSeconds"], 12);
        assert_eq!(after["sources"][0]["ageSeconds"], 2);
        let PublishedState::Ready(current) = produce.current_published().expect("still published")
        else {
            panic!("expected the same ready generation");
        };
        assert!(Arc::ptr_eq(&published, &current));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_compose_propagates_to_every_follower_and_clears() {
        let (_scratch, ccs, reports) = scratch();
        let feeds = Feeds::new();
        let produce = Produce::new(feeds.clone(), AnswersOwned::new(ccs.clone(), reports), ccs);
        stop_background_reads(&produce);
        let now = 1_795_000_000_000_u64;
        produce.after_scan(scan_with_thread("vm.prop", now)).await;
        let gens = match produce.current_published() {
            Some(PublishedState::Ready(published)) => published.generations.clone(),
            _ => panic!("expected a published generation"),
        };
        let now_i64 = clamp_i64(now);
        let span = 30 * 86_400_000;
        let zone =
            Zone::proven(now_i64 - span, now_i64 + span, &[[now_i64 - span, 0]]).expect("utc zone");
        let (clock, day) = zone.words(now_i64).expect("zone words");

        let bad_facts = feeds
            .prepare_generation(
                FACTS,
                br#"{"generation":"9000000000000000001","data":{"timeZone":"UTC"},"facts":{"dates":{},"epochs":{},"order":{}}}"#,
            )
            .expect("bad facts prepare");
        let mut bad = gens.clone();
        bad[5] = bad_facts;

        produce.compose.set_compose_delay_ms(300);
        let compose_before = produce.compose.compose_count();
        let compose = produce.compose.clone();
        let bad_leader = bad.clone();
        let leader_clock = clock.clone();
        let leader_day = day.clone();
        let leader = tokio::spawn(async move {
            compose
                .answer_generations_async(None, bad_leader, now_i64, leader_clock, leader_day, true)
                .await
        });
        wait_for(|| produce.compose.compose_count() > compose_before).await;
        let mut followers = Vec::new();
        for _ in 0..5 {
            let compose = produce.compose.clone();
            let bad = bad.clone();
            let clock = clock.clone();
            let day = day.clone();
            followers.push(tokio::spawn(async move {
                compose
                    .answer_generations_async(None, bad, now_i64, clock, day, true)
                    .await
            }));
        }
        let lead = leader.await.unwrap();
        assert!(
            lead.is_err(),
            "a failed compose must decline by name, not serve bytes: {lead:?}"
        );
        for follower in followers {
            assert_eq!(
                follower.await.unwrap(),
                lead,
                "every follower must receive the leader's decline"
            );
        }

        produce.compose.set_compose_delay_ms(0);
        let again = produce
            .compose
            .answer_generations_async(None, bad.clone(), now_i64, clock.clone(), day.clone(), true)
            .await;
        assert_eq!(again, lead, "the same inputs must decline the same way");
        assert_eq!(
            produce.compose.compose_count() - compose_before,
            2,
            "the failed flight must not stay in the inflight map"
        );
        let (bytes, _) = produce
            .compose
            .answer_generations_async(None, gens, now_i64, clock, day, true)
            .await
            .expect("a healthy generation set recovers");
        assert!(!bytes.is_empty());
    }
}

#[cfg(test)]
mod machine_deadline_tests {
    use super::*;
    use std::collections::VecDeque;

    fn fixture_sample() -> Sample {
        Sample {
            cores: Some(4),
            load1: Some(0.25),
            busy_pct: Some(20),
            mem_available_bytes: Some(4.0 * GIB),
            mem_total_bytes: Some(8.0 * GIB),
            disk: Some(machines_produce::Disk {
                mount: "/".to_owned(),
                free_bytes: 50.0 * GIB,
                total_bytes: 100.0 * GIB,
            }),
            ..Sample::default()
        }
    }

    fn fast_probe() -> MachineProbeOverride {
        Arc::new(|_, _, _, _, _| Box::pin(async { Ok::<Sample, String>(fixture_sample()) }))
    }

    fn set_probe(produce: &Arc<Produce>, probe: MachineProbeOverride) {
        *produce
            .machine_probe_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(probe);
    }

    fn configure_share(produce: &Arc<Produce>, root: &Path) -> PathBuf {
        let share = root.join("share");
        std::fs::create_dir_all(&share).expect("create the machine share fixture");
        let settings = json!({"version": 1, "directory": share.to_string_lossy()});
        std::fs::write(
            produce.ccs_dir.join("agent-usage-snapshot.json"),
            serde_json::to_vec_pretty(&settings).expect("serialize share settings"),
        )
        .expect("write share settings");
        share
    }

    fn set_share_write_hook(produce: &Arc<Produce>, hook: MachineShareWriteHook) {
        *produce
            .machine_share_write_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(hook);
    }

    fn browser_fleet_for_vm() -> Json {
        json!({"machines": [{"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]}]})
    }

    fn browser_state_with_graphics() -> status_tools::BrowserState {
        status_tools::BrowserState {
            caps: json!({"max_browsers": 4, "max_recordings": 1}),
            browsers: Vec::new(),
            records: Vec::new(),
            graphics: aac_status::produce::graphics::parse_cards("Quadro P1000, 3, 4096, 3412, 44"),
            mem_gb: Some(8.0),
            display_problem: None,
            p1000: false,
            intel: false,
        }
    }

    fn unavailable_simlock(produce: &Arc<Produce>) {
        *produce
            .simlock_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(|| {
            Box::pin(async { Err(("Simlock state is unavailable.".to_owned(), false)) })
        }));
    }

    fn set_browser_side_reads(produce: &Arc<Produce>, state: status_tools::BrowserState) {
        set_fleet(produce, browser_fleet_for_vm());
        let state = Arc::new(Mutex::new(Some(state)));
        *produce
            .browser_state_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(move |computer, _| {
            let state = if computer == "vm" {
                state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .ok_or_else(|| "the fixture browser state was read twice".to_owned())
            } else {
                Err("the fixture browser fleet only lists vm".to_owned())
            };
            Box::pin(async move { state })
        }));
        unavailable_simlock(produce);
    }

    async fn wait_for_share_writer(produce: &Arc<Produce>) {
        let mut events = produce.machine_share_events.subscribe();
        wait_watch(
            &mut events,
            |event| !event.running,
            "the machine share writer did not finish",
        )
        .await;
    }

    fn read_machines_json(path: &Path) -> Json {
        let text = std::fs::read_to_string(path).expect("read machines.json");
        serde_json::from_str(&text).expect("parse machines.json")
    }

    fn machine_row<'a>(doc: &'a Json, id: &str) -> &'a Json {
        doc["machines"]
            .as_array()
            .expect("machines.json machine rows")
            .iter()
            .find(|row| row["id"] == id)
            .expect("a machines.json row for every computer")
    }

    struct SideReadsRelease<'a>(&'a AtomicBool);

    impl Drop for SideReadsRelease<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    struct SendUnitOnDrop(Option<std::sync::mpsc::Sender<()>>);

    impl Drop for SendUnitOnDrop {
        fn drop(&mut self) {
            if let Some(sender) = self.0.take() {
                let _ = sender.send(());
            }
        }
    }

    async fn wait_for_message(mut cond: impl FnMut() -> bool, message: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !cond() {
            assert!(tokio::time::Instant::now() < deadline, "{message}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn machines_json_carries_a_fleet_computer_that_aac_does_not_know() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]},
                {"name": "studio", "label": "Mac Studio", "aacId": "studio", "ssh": "studio"}
            ])),
        );
        let mut events = produce.machine_share_events.subscribe();
        produce.collect_machines_running().await;
        wait_watch(
            &mut events,
            |event| event.requests >= 1 && !event.running,
            "the machine pass did not write machines.json",
        )
        .await;
        let doc = read_machines_json(&share.join("machines.json"));
        let row = machine_row(&doc, "studio");
        assert_eq!(
            row["label"], "Mac Studio",
            "the fleet computer's label: {row}"
        );
        assert!(
            row["cpu"]["busyPercent"].is_number(),
            "the fleet computer answered without a reading: {row}"
        );
        assert_eq!(
            row["problems"],
            json!([]),
            "the fleet computer answered with a problem: {row}"
        );
        assert!(
            !produce.state().machines.contains_key("studio"),
            "the fleet computer reached the page's machine rows"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn machines_json_keeps_a_fleet_computer_that_did_not_answer_with_its_problem() {
        let (_scratch, _root, produce) = produce_in_scratch();
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "vm", "hostnames": ["vm"]},
                {"name": "studio", "label": "Mac Studio", "ssh": "studio"}
            ])),
        );
        set_probe(
            &produce,
            Arc::new(|machine, _, _, _, _| {
                let future: futures_util::future::BoxFuture<'static, Result<Sample, String>> =
                    Box::pin(async move {
                        if machine == "studio" {
                            Err("ssh failed.".to_owned())
                        } else {
                            Ok(fixture_sample())
                        }
                    });
                future
            }),
        );
        produce.collect_machines_running().await;
        let doc = machines_now(&produce);
        let row = machine_row(&doc, "studio");
        assert_eq!(
            row["problems"],
            json!(["ssh failed."]),
            "the fleet computer that did not answer: {row}"
        );
        assert!(
            row["readAt"].is_null(),
            "a fleet computer that never answered got a read time: {row}"
        );
        assert_eq!(
            machine_row(&doc, "vm")["problems"],
            json!([]),
            "the fleet computer's failure reached the VM: {doc}"
        );
        assert!(
            machine_row(&doc, "vm")["cpu"]["busyPercent"].is_number(),
            "the fleet computer's failure held the VM's reading: {doc}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_fleet_computer_holds_the_machine_pass_to_its_deadline_and_no_longer() {
        let (_scratch, _root, produce) = produce_in_scratch();
        produce
            .machine_pass_deadline_ms
            .store(120, Ordering::SeqCst);
        produce.machine_probe_concurrency.store(3, Ordering::SeqCst);
        produce
            .jobs_now_override
            .store(1_795_000_000_000, Ordering::SeqCst);
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "studio", "label": "Mac Studio", "ssh": "studio"}
            ])),
        );
        set_probe(
            &produce,
            Arc::new(|machine, _, _, _, cancel| {
                let future: futures_util::future::BoxFuture<'static, Result<Sample, String>> =
                    Box::pin(async move {
                        if machine == "studio" {
                            cancel.cancelled().await;
                            std::future::pending::<Result<Sample, String>>().await
                        } else {
                            Ok(fixture_sample())
                        }
                    });
                future
            }),
        );
        let started = tokio::time::Instant::now();
        produce.collect_machines_running().await;
        assert_eq!(
            started.elapsed(),
            Duration::from_millis(120),
            "the pass with a hung fleet computer did not stop at its deadline"
        );
        let doc = machines_now(&produce);
        assert_eq!(
            machine_row(&doc, "studio")["problems"],
            json!(["The machine did not answer in time."]),
            "the hung fleet computer was not listed with its problem: {doc}"
        );
        assert!(
            machine_row(&doc, "vm")["cpu"]["busyPercent"].is_number(),
            "the hung fleet computer held the seven: {doc}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn machines_json_lists_two_fleet_entries_with_one_id_once() {
        let (_scratch, _root, produce) = produce_in_scratch();
        set_probe(&produce, fast_probe());
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "studio", "label": "Mac Studio", "aacId": "studio", "ssh": "studio"},
                {"name": "studio-two", "label": "Studio again", "aacId": "studio", "ssh": "studio-two"}
            ])),
        );
        produce.collect_machines_running().await;
        let doc = machines_now(&produce);
        assert_eq!(
            rows_named(&doc, "studio").len(),
            1,
            "two fleet entries with one id wrote more than one row: {doc}"
        );
        assert_eq!(
            machine_row(&doc, "studio")["label"],
            "Mac Studio",
            "the first fleet entry with that id did not own the row: {doc}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_fleet_entry_that_names_one_of_the_seven_adds_no_row() {
        let (_scratch, _root, produce) = produce_in_scratch();
        set_probe(&produce, fast_probe());
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]},
                {"name": "nas-one", "label": "NAS by hostname", "hostnames": ["nas1"]},
                {"name": "another-box", "label": "NAS by aacId", "aacId": "nas1", "ssh": "another-box"}
            ])),
        );
        produce.collect_machines_running().await;
        let doc = machines_now(&produce);
        assert_eq!(
            machine_rows_of(&doc).len(),
            aac_status::computers::machine_ids().len(),
            "a fleet entry that names one of the seven added a second row: {doc}"
        );
        assert_eq!(rows_named(&doc, "nas1").len(), 1, "the NAS rows: {doc}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_missing_or_broken_fleet_file_leaves_the_seven_as_they_were() {
        let (_scratch, _root, produce) = produce_in_scratch();
        set_probe(&produce, fast_probe());
        produce
            .jobs_now_override
            .store(1_795_000_000_000, Ordering::SeqCst);
        unpublish_fleet(&produce);
        produce.collect_machines_running().await;
        let missing = machines_text_now(&produce);
        set_fleet(&produce, json!({"machines": "not a list"}));
        produce.collect_machines_running().await;
        let broken = machines_text_now(&produce);
        assert_eq!(missing, broken, "a broken fleet file changed machines.json");
        let doc: Json = serde_json::from_str(&missing).expect("parse machines.json");
        assert_eq!(
            machine_rows_of(&doc).len(),
            aac_status::computers::machine_ids().len(),
            "a missing fleet file did not leave the seven: {missing}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn machine_rows_of_a_fleet_entry_refuse_a_route_or_id_that_is_not_plain() {
        let (_scratch, _root, produce) = produce_in_scratch();
        let probed = Arc::new(AtomicBool::new(false));
        let reached = Arc::clone(&probed);
        set_probe(
            &produce,
            Arc::new(move |_, _, ssh, _, _| {
                if ssh.is_some_and(|ssh| ssh.contains("ProxyCommand") || ssh.contains(' ')) {
                    reached.store(true, Ordering::SeqCst);
                }
                let future: futures_util::future::BoxFuture<'static, Result<Sample, String>> =
                    Box::pin(async { Ok::<Sample, String>(fixture_sample()) });
                future
            }),
        );
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "dash", "label": "Dash host", "aacId": "dash", "ssh": "-oProxyCommand=x"},
                {"name": "space host", "label": "Space host", "aacId": "space-host", "ssh": "space host"},
                {"name": "hj", "label": "Control host", "aacId": "hj\u{0007}name", "ssh": "hj-host"}
            ])),
        );
        produce.collect_machines_running().await;
        let doc = machines_now(&produce);
        let dash = machine_row(&doc, "dash");
        assert!(
            !dash["problems"].as_array().expect("problems").is_empty(),
            "an ssh that starts with a dash was not refused: {dash}"
        );
        let space = machine_row(&doc, "space-host");
        assert!(
            !space["problems"].as_array().expect("problems").is_empty(),
            "an ssh with a space was not refused: {space}"
        );
        let control = machine_row(&doc, "hj");
        assert!(
            control["problems"]
                .as_array()
                .expect("problems")
                .contains(&json!(
                    "The fleet entry's aacId is not a plain name; its name is used."
                )),
            "an aacId with a control character was not refused: {control}"
        );
        assert_eq!(
            control["ssh"], "hj-host",
            "the refusal took its ssh: {control}"
        );
        assert_eq!(
            dash["ssh"],
            Json::Null,
            "a refused route reached the row: {dash}"
        );
        assert!(
            !probed.load(Ordering::SeqCst),
            "a refused fleet route was given to ssh"
        );
    }

    #[test]
    fn a_fleet_route_is_a_plain_name_or_user_at_host() {
        for good in ["studio", "studio.lan", "ops@studio", "a_b-c.d@10.0.0.4"] {
            assert!(plain_fleet_route(good), "{good}");
        }
        for bad in [
            "",
            "-oProxyCommand=x",
            "a b",
            "a\tb",
            "user@",
            "@host",
            "a@b@c",
            "a\nb",
            "a;b",
        ] {
            assert!(!plain_fleet_route(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_fleet_entry_aac_does_not_know_gets_its_id_label_and_route() {
        let rows = fleet_extra_rows(&json!({"machines": [
            {"name": "vm", "hostnames": ["vm"]},
            {"name": "studio", "label": "Mac Studio", "aacId": "studio-mac", "ssh": "ops@studio"},
            {"name": "plain-box", "ssh": "plain-box"}
        ]}))
        .rows;
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["studio-mac", "plain-box"]);
        assert_eq!(rows[0].label, "Mac Studio");
        assert_eq!(rows[0].ssh.as_deref(), Some("ops@studio"));
        assert!(rows[0].problems.is_empty(), "{:?}", rows[0].problems);
        assert_eq!(rows[1].label, "plain-box");
        assert_eq!(rows[1].ssh.as_deref(), Some("plain-box"));
    }

    #[test]
    fn a_fleet_entry_that_names_one_of_the_seven_is_not_an_extra_row() {
        let seven = aac_status::computers::machine_ids();
        let known = aac_status::computers::computer(seven[0]).expect("a computer row");
        let machine = known["machineId"].as_str().expect("a machine id");
        let mut machines = vec![json!({"name": machine})];
        if let Some(alias) = known["sshAlias"].as_str() {
            machines.push(json!({"name": alias}));
        }
        machines.push(json!({"name": "renamed", "aacId": machine, "ssh": "renamed"}));
        let rows = fleet_extra_rows(&json!({"machines": machines})).rows;
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert!(ids.is_empty(), "{ids:?}");
    }

    #[test]
    fn a_name_that_is_not_plain_becomes_an_id_and_keeps_its_row_and_its_problem() {
        let read = fleet_extra_rows(&json!({"machines": [
            {"name": "Mac Studio", "label": "Mac Studio", "ssh": "ops@studio"}
        ]}));
        assert_eq!(read.rows.len(), 1, "{:?}", read.rows);
        assert_eq!(read.rows[0].id, "mac-studio");
        assert_eq!(read.rows[0].label, "Mac Studio");
        assert_eq!(read.rows[0].ssh.as_deref(), Some("ops@studio"));
        assert_eq!(
            read.rows[0].problems,
            vec![
                "The fleet entry's name is not a plain name; it is listed as mac-studio."
                    .to_owned()
            ]
        );
        assert!(read.problems.is_empty(), "{:?}", read.problems);
    }

    #[test]
    fn a_refused_aac_id_has_its_problem_line_also_when_the_name_is_not_plain() {
        let read = fleet_extra_rows(&json!({"machines": [
            {"name": "lab box", "label": "Lab", "aacId": "-lab", "ssh": "ops@lab"}
        ]}));
        assert_eq!(read.rows.len(), 1, "{:?}", read.rows);
        assert_eq!(read.rows[0].id, "lab-box");
        assert!(
            read.rows[0]
                .problems
                .iter()
                .any(|problem| problem.contains("aacId is not a plain name")),
            "{:?}",
            read.rows[0].problems
        );
    }

    #[test]
    fn a_name_that_begins_with_a_dash_gets_an_id_that_begins_and_ends_with_none() {
        let read = fleet_extra_rows(&json!({"machines": [
            {"name": "-lab box", "ssh": "lab-box"}
        ]}));
        assert_eq!(read.rows.len(), 1, "{:?}", read.rows);
        let id = &read.rows[0].id;
        assert_eq!(id, "lab-box", "{:?}", read.rows);
        assert!(plain_fleet_name(id), "the id stands as a plain name: {id}");
        assert_eq!(
            read.rows[0].problems,
            vec!["The fleet entry's name is not a plain name; it is listed as lab-box.".to_owned()]
        );
    }

    #[test]
    fn an_aac_id_that_is_not_a_text_gets_its_problem_line() {
        let read = fleet_extra_rows(&json!({"machines": [
            {"name": "second-box", "aacId": 7, "ssh": "second-box"}
        ]}));
        assert_eq!(read.rows.len(), 1, "{:?}", read.rows);
        assert_eq!(read.rows[0].id, "second-box");
        assert_eq!(
            read.rows[0].problems,
            vec!["The fleet entry's aacId is not a plain name; its name is used.".to_owned()],
            "{:?}",
            read.rows[0].problems
        );
    }

    #[test]
    fn a_plain_name_is_listed_with_no_problem_at_all() {
        let read = fleet_extra_rows(&json!({"machines": [
            {"name": "mac-studio", "label": "Mac Studio", "ssh": "ops@studio"}
        ]}));
        assert_eq!(read.rows.len(), 1);
        assert!(
            read.rows[0].problems.is_empty(),
            "{:?}",
            read.rows[0].problems
        );
        assert!(read.problems.is_empty(), "{:?}", read.problems);
    }

    #[test]
    fn an_entry_with_nothing_usable_is_named_by_its_place_in_the_file() {
        let read = fleet_extra_rows(&json!({"machines": [
            {"name": "ok-box", "ssh": "ok-box"},
            {"name": "  ", "label": "nameless"}
        ]}));
        assert_eq!(read.rows.len(), 1, "{:?}", read.rows);
        assert_eq!(
            read.problems,
            vec!["Entry 2 of the fleet file has no usable name; it is not listed.".to_owned()]
        );
    }

    #[test]
    fn an_id_that_is_taken_is_named_by_its_place_and_never_listed_twice() {
        let seven = aac_status::computers::machine_ids();
        let spelled = vec![
            json!({"name": "first-box", "ssh": "first-box"}),
            json!({"name": "twin", "ssh": "twin"}),
            json!({"name": "Twin", "ssh": "twin-two"}),
            json!({"name": "other", "aacId": seven[0].to_uppercase(), "ssh": "other"}),
        ];
        let read = fleet_extra_rows(&json!({"machines": spelled}));
        let ids: Vec<&str> = read.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, vec!["first-box", "twin"], "{ids:?}");
        assert_eq!(read.problems.len(), 2, "{:?}", read.problems);
        assert_eq!(
            read.problems[0],
            "Entry 3 of the fleet file names a computer that is already listed; it is not listed twice."
        );
        assert_eq!(
            read.problems[1],
            "Entry 4 of the fleet file names a computer that is already listed; it is not listed twice."
        );
    }

    #[test]
    fn no_route_or_id_reaches_ssh_that_is_not_plain() {
        for bad in [
            "-l",
            "ops@-oProxyCommand=x",
            "-x@studio",
            "a b",
            "a\u{0}b",
            "a\u{7f}b",
            "a\u{a0}b",
            "stüdio",
            "a@b@c",
            "ssh://studio",
            "studio;id",
            "$(id)",
            "studio%h",
            "a/b",
            "a\\b",
            "'a'",
            "[::1]",
            "a\u{202e}b",
        ] {
            assert!(!plain_fleet_route(bad), "{bad:?}");
            assert!(!plain_fleet_name(bad), "{bad:?}");
        }
        for id in aac_status::computers::machine_ids() {
            for spelled in [id.to_owned(), id.to_uppercase(), format!(" {id} ")] {
                let read = fleet_extra_rows(&json!({"machines": [
                    {"name": "other-box", "aacId": spelled, "ssh": "other-box"}
                ]}));
                assert!(read.rows.is_empty(), "{spelled:?}: {:?}", read.rows);
                assert_eq!(read.problems.len(), 1, "{spelled:?}: {:?}", read.problems);
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_seven_are_read_whatever_the_fleet_file_does() {
        let (_scratch, root, produce) = produce_in_scratch();
        configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        produce
            .machine_pass_deadline_ms
            .store(500, Ordering::SeqCst);
        let fifo = root.join("slow-fleet.json");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(made.success(), "mkfifo ended {made:?}");
        produce.set_fleet_file(fifo.clone());
        let started = std::time::Instant::now();
        produce.collect_machines_running().await;
        let took = started.elapsed();
        assert!(
            took < Duration::from_secs(5),
            "the pass stood still in the fleet file for {took:?}"
        );
        let seven = produce
            .state()
            .machines
            .values()
            .filter(|machine| machine.data.is_some())
            .count();
        assert_eq!(seven, aac_status::computers::machine_ids().len());
        let doc = machines_now(&produce);
        assert_eq!(
            doc["problems"].as_array().map(Vec::len),
            Some(1),
            "the document does not say the file was not read: {doc}"
        );
        assert!(
            doc["problems"][0]
                .as_str()
                .is_some_and(|line| line.contains("not read in time")),
            "{doc}"
        );
        let started = std::time::Instant::now();
        produce.collect_machines_running().await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "a pass that finds the last read still hanging waited for a second"
        );
        let doc = machines_now(&produce);
        assert_eq!(doc["problems"].as_array().map(Vec::len), Some(1), "{doc}");
        assert_eq!(machine_rows_of(&doc).len(), 7, "{doc}");
        use std::os::unix::fs::OpenOptionsExt;
        drop(
            std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(0o4000)
                .open(&fifo),
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_fleet_file_that_answers_in_time_lists_its_computers_beside_the_seven() {
        let (_scratch, root, produce) = produce_in_scratch();
        configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        produce
            .machine_pass_deadline_ms
            .store(3_000, Ordering::SeqCst);
        set_fleet(
            &produce,
            fleet_of(json!([
                {"name": "studio", "label": "Mac Studio", "ssh": "studio"},
                {"name": "Mac Studio", "label": "Second Studio", "ssh": "studio-two"}
            ])),
        );
        produce.collect_machines_running().await;
        let doc = machines_now(&produce);
        let ids: Vec<String> = machine_rows_of(&doc)
            .iter()
            .filter_map(|row| row["id"].as_str())
            .map(str::to_owned)
            .collect();
        assert!(ids.iter().any(|id| id == "studio"), "{ids:?}");
        assert!(ids.iter().any(|id| id == "mac-studio"), "{ids:?}");
        assert_eq!(ids.len(), 9, "{ids:?}");
        assert_eq!(doc["problems"].as_array().map(Vec::len), Some(0), "{doc}");
        let row = machine_row(&doc, "mac-studio");
        assert!(row["readAt"].as_str().is_some(), "{row}");
        assert!(
            row["problems"]
                .as_array()
                .expect("row problems")
                .iter()
                .any(|problem| problem
                    .as_str()
                    .is_some_and(|problem| problem.contains("mac-studio"))),
            "{row}"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_computer_the_fleet_lists_is_asked_while_one_of_the_seven_hangs() {
        let mut lost = Vec::new();
        for (name, hung, each_ms) in [
            ("none hangs", 0usize, 0u64),
            ("one hangs 20 s of 45", 1, 2_000),
            ("one hangs the whole pass", 1, 60_000),
        ] {
            let (_scratch, root, produce) = produce_in_scratch();
            configure_share(&produce, &root);
            produce
                .machine_pass_deadline_ms
                .store(4_500, Ordering::SeqCst);
            produce.machine_probe_concurrency.store(3, Ordering::SeqCst);
            let slow: Vec<String> = aac_status::computers::machine_ids()
                .into_iter()
                .take(hung)
                .map(str::to_owned)
                .collect();
            set_probe(
                &produce,
                Arc::new(move |machine, _, _, _, _| {
                    let wait = slow.contains(&machine);
                    let future: futures_util::future::BoxFuture<'static, Result<Sample, String>> =
                        Box::pin(async move {
                            if wait {
                                tokio::time::sleep(Duration::from_millis(each_ms)).await;
                                return Err("The machine did not answer in time.".to_owned());
                            }
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            Ok(fixture_sample())
                        });
                    future
                }),
            );
            set_fleet(
                &produce,
                fleet_of(json!([{"name": "rev-extra", "ssh": "rev-extra"}])),
            );
            produce.collect_machines_running().await;
            let doc = machines_now(&produce);
            let row = machine_row(&doc, "rev-extra");
            println!(
                "{name}: readAt={} problems={}",
                row["readAt"], row["problems"]
            );
            if row["readAt"].as_str().is_none() {
                lost.push(name);
            }
        }
        assert!(
            lost.is_empty(),
            "the computer the fleet lists was not asked in {lost:?}"
        );
    }

    #[test]
    fn a_fleet_entry_that_gives_no_plain_route_is_listed_with_its_problem() {
        let rows = fleet_extra_rows(&json!({"machines": [
            {"name": "no-route", "label": "No route"},
            {"name": "dash-route", "ssh": "-oProxyCommand=x"}
        ]}))
        .rows;
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].ssh, None);
        assert_eq!(
            rows[0].problems,
            vec!["The fleet entry gives no ssh route.".to_owned()]
        );
        assert_eq!(rows[1].ssh, None);
        assert_eq!(
            rows[1].problems,
            vec![
                "The fleet entry's ssh is not a plain name or user@host; it was not used."
                    .to_owned()
            ]
        );
    }

    #[test]
    fn the_answer_of_uname_names_the_system_it_was_asked_of() {
        assert_eq!(uname_system("Linux\n"), Some(HostOs::Linux));
        assert_eq!(uname_system("Darwin\n"), Some(HostOs::Mac));
        assert_eq!(uname_system("Darwin"), Some(HostOs::Mac));
        assert_eq!(uname_system("FreeBSD\n"), None);
        assert_eq!(uname_system(""), None);
        assert_eq!(uname_system("\n"), None);
    }

    #[tokio::test]
    async fn a_fleet_computers_system_is_asked_once_and_kept_with_its_answer() {
        let asked = Arc::new(AtomicU64::new(0));
        let mut ask = {
            let asked = Arc::clone(&asked);
            move || -> FleetAskFuture {
                asked.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok((HostOs::Mac, None)) })
            }
        };
        let read_hosts = Arc::new(Mutex::new(Vec::new()));
        let read = {
            let read_hosts = Arc::clone(&read_hosts);
            move |host: HostOs| {
                let read_hosts = Arc::clone(&read_hosts);
                async move {
                    read_hosts
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(host);
                    Ok::<Sample, String>(fixture_sample())
                }
            }
        };
        let (result, system) = fleet_sample_with(None, read.clone(), &mut ask).await;
        assert!(result.is_ok());
        assert_eq!(system, Some(HostOs::Mac));
        let (result, system) = fleet_sample_with(system, read, &mut ask).await;
        assert!(result.is_ok());
        assert_eq!(system, Some(HostOs::Mac));
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "a kept system was asked again"
        );
        assert_eq!(
            *read_hosts.lock().unwrap_or_else(|p| p.into_inner()),
            vec![HostOs::Mac, HostOs::Mac]
        );
    }

    #[tokio::test]
    async fn a_fleet_computers_changed_system_is_read_as_the_one_it_answers_now() {
        let mut ask = {
            let answers = Arc::new(Mutex::new(VecDeque::from([HostOs::Mac])));
            move || -> FleetAskFuture {
                let next = answers
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .pop_front();
                Box::pin(async move { Ok((next.unwrap_or(HostOs::Linux), None)) })
            }
        };
        let mut reads = VecDeque::from([
            Err("ssh failed.".to_owned()),
            Ok::<Sample, String>(fixture_sample()),
        ]);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let reading = Arc::clone(&seen);
        let read = move |host: HostOs| {
            reading.lock().unwrap_or_else(|p| p.into_inner()).push(host);
            let next = reads.pop_front().expect("a scripted read");
            async move { next }
        };
        let (result, system) = fleet_sample_with(Some(HostOs::Linux), read, &mut ask).await;
        assert!(result.is_ok(), "the Mac answer was not read: {result:?}");
        assert_eq!(system, Some(HostOs::Mac));
        assert_eq!(
            *seen.lock().unwrap_or_else(|p| p.into_inner()),
            vec![HostOs::Linux, HostOs::Mac],
            "the changed system was not read as what it answers now"
        );
    }

    #[tokio::test]
    async fn a_fleet_computer_that_does_not_answer_as_its_system_keeps_it_and_its_problem() {
        let mut ask = move || -> FleetAskFuture { Box::pin(async { Ok((HostOs::Linux, None)) }) };
        let reads = Arc::new(AtomicU64::new(0));
        let read = {
            let reads = Arc::clone(&reads);
            move |_: HostOs| {
                reads.fetch_add(1, Ordering::SeqCst);
                async { Err("ssh failed.".to_owned()) }
            }
        };
        let (result, system) = fleet_sample_with(Some(HostOs::Linux), read, &mut ask).await;
        assert_eq!(result, Err("ssh failed.".to_owned()));
        assert_eq!(system, Some(HostOs::Linux));
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_windows_fleet_computer_answers_with_its_reading_in_the_same_trip() {
        let mut ask = move || -> FleetAskFuture {
            Box::pin(async { Ok((HostOs::Windows, Some(fixture_sample()))) })
        };
        let read = |_: HostOs| async { Err("the reading was asked for twice".to_owned()) };
        let (result, system) = fleet_sample_with(None, read, &mut ask).await;
        assert!(
            result.is_ok(),
            "the Windows reading was thrown away: {result:?}"
        );
        assert_eq!(system, Some(HostOs::Windows));
    }

    #[tokio::test]
    async fn a_fleet_computer_that_never_names_its_system_holds_no_system() {
        let mut ask =
            move || -> FleetAskFuture { Box::pin(async { Err("ssh failed.".to_owned()) }) };
        let read = |_: HostOs| async { Err::<Sample, String>("ssh failed.".to_owned()) };
        let (result, system) = fleet_sample_with(None, read, &mut ask).await;
        assert_eq!(result, Err("ssh failed.".to_owned()));
        assert_eq!(system, None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_machine_pass_with_eight_computers_is_as_prompt_as_with_seven() {
        let (_scratch, _root, produce) = produce_in_scratch();
        set_probe(&produce, fast_probe());
        unpublish_fleet(&produce);
        let started = std::time::Instant::now();
        produce.collect_machines_running().await;
        let seven = started.elapsed();
        set_fleet(
            &produce,
            fleet_of(json!([{"name": "studio", "label": "Mac Studio", "ssh": "studio"}])),
        );
        let started = std::time::Instant::now();
        produce.collect_machines_running().await;
        let eight = started.elapsed();
        println!("machine pass: seven {seven:?}, eight {eight:?}");
        assert_eq!(
            machine_rows_of(&machines_now(&produce)).len(),
            8,
            "the eighth computer is not in machines.json"
        );
        assert!(
            eight < seven + Duration::from_secs(1),
            "the eighth computer made the pass {eight:?} against {seven:?} for seven"
        );
    }

    fn set_fleet(produce: &Arc<Produce>, fleet: Json) {
        std::fs::write(
            produce.fleet_file(),
            serde_json::to_vec(&fleet).expect("an invented fleet file"),
        )
        .expect("write the invented fleet file");
    }

    fn fleet_of(machines: Json) -> Json {
        json!({"machines": machines})
    }

    fn unpublish_fleet(produce: &Arc<Produce>) {
        let _ = std::fs::remove_file(produce.fleet_file());
    }

    fn machines_text_now(produce: &Arc<Produce>) -> String {
        let (readings, now) = produce
            .machine_share_snapshot()
            .expect("a machine reading to write machines.json from");
        machines_files(&readings, now).0
    }

    fn machines_now(produce: &Arc<Produce>) -> Json {
        serde_json::from_str(&machines_text_now(produce)).expect("parse machines.json")
    }

    fn machine_rows_of(doc: &Json) -> Vec<Json> {
        doc["machines"]
            .as_array()
            .expect("machines.json machine rows")
            .clone()
    }

    fn rows_named<'a>(doc: &'a Json, id: &str) -> Vec<&'a Json> {
        doc["machines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["id"] == id)
            .collect()
    }

    async fn wait_watch<T: Copy>(
        rx: &mut tokio::sync::watch::Receiver<T>,
        pred: impl FnMut(&T) -> bool,
        message: &str,
    ) -> T {
        *tokio::time::timeout(Duration::from_secs(30), rx.wait_for(pred))
            .await
            .expect(message)
            .expect("the watch channel closed before the event arrived")
    }

    async fn recv_gate(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<tokio::sync::oneshot::Sender<()>>,
        message: &str,
    ) -> tokio::sync::oneshot::Sender<()> {
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect(message)
            .expect(message)
    }

    #[cfg(unix)]
    fn shell_quoted(path: &Path) -> String {
        let text = path.to_string_lossy();
        assert!(!text.contains('\''), "test path contains a single quote");
        format!("'{text}'")
    }

    #[cfg(unix)]
    fn poll_child_for(
        child: &mut std::process::Child,
        timeout: Duration,
    ) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => {}
                Err(error) => panic!("the machine test child could not be waited: {error}"),
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[cfg(unix)]
    fn command_status_capped(command: &mut std::process::Command, message: &str) -> bool {
        let Ok(mut child) = command.spawn() else {
            return false;
        };
        if let Some(status) = poll_child_for(&mut child, Duration::from_secs(30)) {
            return status.success();
        }
        let _ = child.kill();
        if poll_child_for(&mut child, Duration::from_secs(30)).is_none() {
            panic!("a killed machine test child did not exit within 30 seconds");
        }
        panic!("{message}");
    }

    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        let mut command = std::process::Command::new("/bin/kill");
        command
            .arg("-0")
            .arg(pid.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command_status_capped(
            &mut command,
            "the kill -0 liveness probe did not finish within 30 seconds",
        )
    }

    #[cfg(unix)]
    fn kill_machine_child_fixture(pid: u32) {
        let mut command = std::process::Command::new("/bin/kill");
        command
            .arg("-9")
            .arg(pid.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let _ = command_status_capped(
            &mut command,
            "the machine child fixture kill did not finish within 30 seconds",
        );
    }

    #[cfg(unix)]
    struct MachineChildFixture(u32);

    #[cfg(unix)]
    impl Drop for MachineChildFixture {
        fn drop(&mut self) {
            kill_machine_child_fixture(self.0);
        }
    }

    #[cfg(unix)]
    async fn read_machine_pid_capped(path: &Path) -> u32 {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(text) = tokio::fs::read_to_string(path).await
                && let Ok(pid) = text.trim().parse::<u32>()
            {
                return pid;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the machine probe child did not write its pid within 30 seconds"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn machine_pass_reaps_a_probe_child_before_returning() {
        const PASS_DEADLINE_MS: u64 = 300;
        const PASS_DEADLINE_MARGIN_MS: u64 = 5_000;
        let (_scratch, _root, produce) = produce_in_scratch();
        let pid_file = _root.join("machine-child.pid");
        let probe_pid_file = pid_file.clone();
        let probe: MachineProbeOverride = Arc::new(move |_, _, _, _, cancel| {
            let pid_file = probe_pid_file.clone();
            Box::pin(async move {
                let pid_path = shell_quoted(&pid_file);
                let script = format!("printf '%s' \"$$\" > {pid_path}; exec sleep 90");
                let args = vec!["-c".to_owned(), script];
                let result =
                    run_machine_cancellable(Path::new("/bin/sh"), &args, 5_000, 1024, cancel).await;
                if result.timed_out {
                    Err("The machine did not answer in time.".to_owned())
                } else {
                    Ok::<Sample, String>(fixture_sample())
                }
            })
        });
        set_probe(&produce, probe);
        let pass_produce = Arc::clone(&produce);
        let pass = tokio::spawn(async move {
            pass_produce
                .read_machine_results_with(
                    vec![(
                        "vm".to_owned(),
                        Some(HostOs::Linux),
                        Some("unused".to_owned()),
                        false,
                    )],
                    PASS_DEADLINE_MS,
                    1,
                    |_, _| {},
                )
                .await
        });
        let pid = read_machine_pid_capped(&pid_file).await;
        let fixture = MachineChildFixture(pid);
        let rows = tokio::time::timeout(
            Duration::from_millis(PASS_DEADLINE_MS + PASS_DEADLINE_MARGIN_MS),
            pass,
        )
        .await
        .expect("the machine pass did not return within its 300 ms deadline plus a 5 second margin")
        .expect("the machine pass task panicked");
        assert!(
            rows.is_empty(),
            "a probe cut by the machine deadline returned a row: {rows:?}"
        );
        let child_alive = process_exists(pid);
        drop(fixture);
        assert!(
            !child_alive,
            "the machine probe child was still present when the pass returned"
        );
    }

    fn produce_in_scratch() -> (tempfile::TempDir, PathBuf, Arc<Produce>) {
        let scratch = tempfile::tempdir().expect("machine test scratch");
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).expect("create the machine test ccs directory");
        std::fs::create_dir_all(&reports).expect("create the machine test reports directory");
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        let root = scratch.path().to_path_buf();
        (scratch, root, produce)
    }

    #[tokio::test(start_paused = true)]
    async fn machine_pass_ends_inside_its_deadline_with_one_probe_hung() {
        let (_scratch, _root, produce) = produce_in_scratch();
        produce
            .machine_pass_deadline_ms
            .store(120, Ordering::SeqCst);
        produce.machine_probe_concurrency.store(3, Ordering::SeqCst);
        produce
            .jobs_now_override
            .store(1_795_000_000_000, Ordering::SeqCst);
        set_probe(&produce, fast_probe());
        produce.collect_machines_running().await;
        let first_nas1 = produce.state().machines["nas1"]
            .as_of
            .expect("the first nas1 machine read time");
        let before = 1_795_000_060_000_u64;
        produce.jobs_now_override.store(before, Ordering::SeqCst);
        let nas1_cancel = Arc::new(Mutex::new(None));
        let nas1_cancelled_at = Arc::new(Mutex::new(None::<tokio::time::Instant>));
        let probe_cancel = Arc::clone(&nas1_cancel);
        let probe_cancelled_at = Arc::clone(&nas1_cancelled_at);
        let probe: MachineProbeOverride = Arc::new(move |machine, _, _, _, cancel| {
            let probe_cancel = Arc::clone(&probe_cancel);
            let probe_cancelled_at = Arc::clone(&probe_cancelled_at);
            let future: futures_util::future::BoxFuture<'static, Result<Sample, String>> =
                if machine == "nas1" {
                    *probe_cancel.lock().unwrap_or_else(|p| p.into_inner()) = Some(cancel.clone());
                    Box::pin(async move {
                        cancel.cancelled().await;
                        {
                            let mut held =
                                probe_cancelled_at.lock().unwrap_or_else(|p| p.into_inner());
                            *held = Some(tokio::time::Instant::now());
                        }
                        std::future::pending::<Result<Sample, String>>().await
                    })
                } else {
                    Box::pin(async { Ok::<Sample, String>(fixture_sample()) })
                };
            future
        });
        set_probe(&produce, probe);
        let started = tokio::time::Instant::now();
        tokio::time::timeout(Duration::from_secs(30), produce.collect_machines_running())
            .await
            .expect("the machine pass did not return within its own test timeout");
        let elapsed = started.elapsed();
        assert_eq!(
            elapsed,
            Duration::from_millis(120),
            "the machine pass took {elapsed:?} with a 120 ms deadline"
        );
        let cancel = nas1_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .expect("the hung nas1 probe never received a cancel handle");
        assert!(
            cancel.is_cancelled(),
            "the machine pass returned without cancelling the hung probe"
        );
        assert_eq!(
            cancel.deadline(),
            Some(started + Duration::from_millis(120)),
            "the hung probe did not receive the 120 ms hard deadline"
        );
        let cancelled_at = *nas1_cancelled_at.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(
            cancelled_at,
            Some(started + Duration::from_millis(96)),
            "the hung probe was not cancelled at the 96 ms active deadline"
        );
        let state = produce.state();
        let nas1 = &state.machines["nas1"];
        assert_eq!(nas1.as_of, Some(first_nas1));
        assert!(
            nas1.error
                .as_ref()
                .is_some_and(|error| { error.reason == "The machine did not answer in time." }),
            "the hung machine did not publish a timeout: {nas1:?}"
        );
        let mac = &state.machines["mac"];
        assert!(mac.error.is_none(), "a fresh machine has an error: {mac:?}");
        assert_eq!(
            mac.as_of,
            Some(clamp_i64(before)),
            "a fresh machine kept its old read time: {mac:?}"
        );
        assert_ne!(mac.as_of, nas1.as_of);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_hung_simlock_or_browser_route_does_not_delay_the_machines_publish() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        *produce
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        set_probe(&produce, fast_probe());
        let release_side_reads = SideReadsRelease(&produce.hold_side_reads);
        produce.hold_side_reads.store(true, Ordering::Release);
        let mut share_events = produce.machine_share_events.subscribe();
        produce.maybe_collect();
        assert!(
            produce.collecting.load(Ordering::Acquire),
            "the Status collect did not start"
        );
        let machines_file = share.join("machines.json");
        wait_watch(
            &mut share_events,
            |event| event.requests >= 1 && !event.running,
            "machines.json was not published while the Simlock and browser routes were held",
        )
        .await;
        assert!(
            produce.collecting.load(Ordering::Acquire),
            "the held Status collect finished early"
        );
        let text = std::fs::read_to_string(&machines_file).expect("read machines.json");
        let doc: Json = serde_json::from_str(&text).expect("parse machines.json");
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["readEverySeconds"], 60);
        assert!(doc["staleAfterSeconds"].is_number());
        assert!(
            doc["machines"]
                .as_array()
                .expect("machines.json machine rows")
                .iter()
                .any(|row| {
                    row["cpu"]["busyPercent"].is_number()
                        && row["memory"]["usedPercent"].is_number()
                        && row["disk"]["usedPercent"].is_number()
                }),
            "machines.json has no fresh machine row: {text}"
        );
        assert!(
            !text.contains("\"mount\""),
            "machines.json exposes a mount: {text}"
        );
        assert!(
            !text.contains("\"path\""),
            "machines.json exposes a path: {text}"
        );
        drop(release_side_reads);
        wait_for_message(
            || !produce.collecting.load(Ordering::Acquire),
            "the held Status collect did not finish after its release",
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_cards_the_browser_pass_read_reach_the_shared_computers_file_with_their_own_age() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        let read_at = clamp_i64(now_ms()) - 40_000;
        let raw = json!({"rows": [
            {"machine": {"name": "vm"}, "state": {
                "gpu_util": 3,
                "graphics": aac_status::produce::graphics::parse_cards("Quadro P1000, 3, 4096, 3412, 44"),
            }},
            {"machine": {"name": "nas1"}, "state": {"gpu_util": null, "graphics": null}},
        ]});
        let rows = browsers::parse_slots_with_workers(&raw, None).expect("browser rows");
        let first = browsers::merge_rows(None, rows, read_at);
        let failed = browsers::parse_slots_with_workers(
            &json!({"rows": [{"machine": {"name": "vm"}, "state": {"error": "no answer"}}]}),
            None,
        )
        .expect("a failed browser row");
        let kept = browsers::merge_rows(Some(&first), failed, read_at + 30_000);
        produce.state().browsers = Collected::succeeded(
            kept.into_iter().chain(first.into_iter().skip(1)).collect(),
            read_at + 30_000,
        );
        produce.collect_machines_running().await;
        wait_for_share_writer(&produce).await;
        let machines_file = share.join("machines.json");
        let text = std::fs::read_to_string(&machines_file).expect("read machines.json");
        let doc: Json = serde_json::from_str(&text).expect("parse machines.json");
        let row = |id: &str| {
            doc["machines"]
                .as_array()
                .expect("machines.json machine rows")
                .iter()
                .find(|row| row["id"] == id)
                .expect("a row for every computer")
                .clone()
        };
        assert_eq!(row("vm")["gpus"][0]["name"], "Quadro P1000");
        assert_eq!(row("vm")["gpus"][0]["busyPercent"], 3);
        assert_eq!(row("vm")["gpus"][0]["memoryFreeBytes"], 3_577_741_312_u64);
        assert_eq!(row("vm")["gpus"][0]["readAt"], iso_at(read_at));
        assert_eq!(row("vm")["gpus"][0]["stale"], false);
        assert!(row("vm")["cpu"]["busyPercent"].is_number());
        assert!(row("nas1").get("gpus").is_some_and(Json::is_null));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_browser_pass_requests_the_machine_share_write_with_its_graphics_cards() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        *produce
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        set_probe(&produce, fast_probe());
        produce.collect_machines_running().await;
        wait_for_share_writer(&produce).await;
        set_browser_side_reads(&produce, browser_state_with_graphics());
        produce.collect_running().await;
        wait_for_share_writer(&produce).await;
        let machines_file = share.join("machines.json");
        let doc = read_machines_json(&machines_file);
        let row = machine_row(&doc, "vm");
        assert_eq!(row["gpus"][0]["name"], "Quadro P1000");
        assert_eq!(row["gpus"][0]["busyPercent"], 3);
        assert!(row["cpu"]["busyPercent"].is_number());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restarted_browser_pass_keeps_the_old_machines_file_until_the_machine_pass_writes_cards()
     {
        let (scratch, root, first) = produce_in_scratch();
        let share = configure_share(&first, &root);
        *first
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        set_probe(&first, fast_probe());
        first.collect_machines_running().await;
        wait_for_share_writer(&first).await;
        set_browser_side_reads(&first, browser_state_with_graphics());
        first.collect_running().await;
        wait_for_share_writer(&first).await;
        let machines_file = share.join("machines.json");
        let machines_md = share.join("machines.md");
        let old_json = std::fs::read(&machines_file).expect("read the first machines.json");
        let old_md = std::fs::read(&machines_md).expect("read the first machines.md");
        let old_doc: Json =
            serde_json::from_slice(&old_json).expect("parse the first machines.json");
        assert_eq!(
            machine_row(&old_doc, "vm")["gpus"][0]["name"],
            "Quadro P1000"
        );

        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        let second = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        configure_share(&second, &root);
        *second
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        set_browser_side_reads(&second, browser_state_with_graphics());
        second.collect_running().await;
        wait_for_share_writer(&second).await;
        assert_eq!(
            std::fs::read(&machines_file)
                .expect("read machines.json after the restarted browser pass"),
            old_json,
            "the restarted browser pass replaced the previous run's readings before any machine pass"
        );
        assert_eq!(
            std::fs::read(&machines_md).expect("read machines.md after the restarted browser pass"),
            old_md,
            "the restarted browser pass replaced the previous run's machines.md before any machine pass"
        );

        set_probe(&second, fast_probe());
        second.collect_machines_running().await;
        wait_for_share_writer(&second).await;
        let doc = read_machines_json(&machines_file);
        assert_eq!(
            doc["machines"]
                .as_array()
                .expect("machines.json machine rows")
                .len(),
            aac_status::computers::machine_ids().len(),
            "the machine pass did not write every computer: {doc}"
        );
        let vm = machine_row(&doc, "vm");
        assert!(vm["cpu"]["busyPercent"].is_number(), "{doc}");
        assert!(vm["memory"]["usedPercent"].is_number(), "{doc}");
        assert!(vm["disk"]["usedPercent"].is_number(), "{doc}");
        assert_eq!(vm["gpus"][0]["name"], "Quadro P1000");
        assert_eq!(vm["gpus"][0]["busyPercent"], 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_machine_pass_finishing_during_a_browser_read_writes_a_later_generated_at() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        *produce
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let state = Arc::new(Mutex::new(Some(browser_state_with_graphics())));
        set_fleet(&produce, browser_fleet_for_vm());
        let entered_closure = Arc::clone(&entered);
        let release_closure = Arc::clone(&release);
        *produce
            .browser_state_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(move |computer, _| {
            let state = if computer == "vm" {
                state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                    .ok_or_else(|| "the fixture browser state was read twice".to_owned())
            } else {
                Err("the fixture browser fleet only lists vm".to_owned())
            };
            let entered = Arc::clone(&entered_closure);
            let release = Arc::clone(&release_closure);
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                state
            })
        }));
        unavailable_simlock(&produce);
        let browser_produce = Arc::clone(&produce);
        let browser = tokio::spawn(async move { browser_produce.collect_running().await });
        entered.notified().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        set_probe(&produce, fast_probe());
        produce.collect_machines_running().await;
        wait_for_share_writer(&produce).await;
        let machines_file = share.join("machines.json");
        let first_doc = read_machines_json(&machines_file);
        let first_read_at = machine_row(&first_doc, "vm")["readAt"]
            .as_str()
            .expect("the vm row has a readAt")
            .to_owned();
        let first_generated = first_doc["generatedAt"]
            .as_str()
            .expect("machines.json has a generatedAt")
            .to_owned();
        release.notify_one();
        tokio::time::timeout(Duration::from_secs(30), browser)
            .await
            .expect("the browser pass did not finish")
            .expect("the browser pass panicked");
        wait_for_share_writer(&produce).await;
        let final_doc = read_machines_json(&machines_file);
        let final_generated = final_doc["generatedAt"]
            .as_str()
            .expect("machines.json has a generatedAt");
        assert!(
            final_generated >= first_read_at.as_str(),
            "the browser pass wrote generatedAt {final_generated} before the vm row's readAt {first_read_at}: {final_doc}"
        );
        assert!(
            final_generated >= first_generated.as_str(),
            "the browser pass wrote an earlier generatedAt {final_generated} than the machine pass {first_generated}: {final_doc}"
        );
        let vm = machine_row(&final_doc, "vm");
        assert!(vm["cpu"]["busyPercent"].is_number(), "{final_doc}");
        assert_eq!(vm["gpus"][0]["name"], "Quadro P1000");
        assert_eq!(vm["gpus"][0]["busyPercent"], 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn collect_running_streams_browser_rows_then_finishes_them_with_simlock() {
        let (_scratch, root, produce) = produce_in_scratch();
        configure_share(&produce, &root);
        *produce
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        set_fleet(
            &produce,
            json!({"machines": [
                {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]},
                {"name": "mac", "label": "Mac", "hostnames": ["mac"]}
            ]}),
        );
        let (vm_tx, vm_rx) = tokio::sync::oneshot::channel();
        let (mac_tx, mac_rx) = tokio::sync::oneshot::channel();
        let receivers = Arc::new(Mutex::new(HashMap::from([
            ("vm".to_owned(), vm_rx),
            ("mac".to_owned(), mac_rx),
        ])));
        *produce
            .browser_state_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(move |computer, _| {
            let receiver: Option<
                tokio::sync::oneshot::Receiver<Result<status_tools::BrowserState, String>>,
            > = receivers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&computer);
            Box::pin(async move {
                match receiver {
                    Some(receiver) => receiver
                        .await
                        .unwrap_or_else(|_| Err("browser answer was cancelled".to_owned())),
                    None => Err("extra browser answer".to_owned()),
                }
            })
        }));
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let gateway = json!({
            "daemon": {"health": "running", "mode": "gateway"},
            "capacity": {
                "ios": {"running": 0, "reserved": 0, "maxRunning": 6},
                "android": {"running": 0, "reserved": 0, "maxRunning": 5},
                "global": {"running": 0, "reserved": 0, "maxRunning": 7}
            },
            "workers": [
                {
                    "id": "w-vm",
                    "label": "vm",
                    "connection": "connected",
                    "capacity": {
                        "ios": {"running": 0, "reserved": 0, "maxRunning": 1},
                        "android": {"running": 0, "reserved": 0, "maxRunning": 1},
                        "global": {"running": 0, "reserved": 0, "maxRunning": 1}
                    }
                },
                {
                    "id": "w-mac",
                    "label": "mac",
                    "connection": "connected",
                    "capacity": {
                        "ios": {"running": 0, "reserved": 0, "maxRunning": 2},
                        "android": {"running": 0, "reserved": 0, "maxRunning": 2},
                        "global": {"running": 0, "reserved": 0, "maxRunning": 2}
                    }
                }
            ],
            "devices": [],
            "leases": []
        });
        let entered_closure = Arc::clone(&entered);
        let release_closure = Arc::clone(&release);
        *produce
            .simlock_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(move || {
            let entered = Arc::clone(&entered_closure);
            let release = Arc::clone(&release_closure);
            let gateway = gateway.clone();
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                parse_simlock_reading(gateway, false)
            })
        }));
        let browser_state = |max: i64| status_tools::BrowserState {
            caps: json!({"max_browsers": max, "max_recordings": 0}),
            browsers: Vec::new(),
            records: Vec::new(),
            graphics: None,
            mem_gb: Some(8.0),
            display_problem: None,
            p1000: false,
            intel: false,
        };
        produce.collecting.store(true, Ordering::Release);
        let collect = {
            let produce = Arc::clone(&produce);
            tokio::spawn(async move { produce.collect_running().await })
        };
        tokio::time::timeout(Duration::from_secs(30), entered.notified())
            .await
            .expect("collect_running did not start the Simlock read");
        vm_tx
            .send(Ok(browser_state(2)))
            .expect("vm browser test receiver");
        wait_for_message(
            || {
                produce
                    .state()
                    .browsers
                    .data
                    .as_deref()
                    .is_some_and(|rows| rows.iter().any(|row| row.machine == "vm"))
            },
            "the vm browser row did not stream while Simlock was still waiting",
        )
        .await;
        assert!(produce.collecting.load(Ordering::Acquire));
        mac_tx
            .send(Ok(browser_state(3)))
            .expect("mac browser test receiver");
        wait_for_message(
            || {
                produce
                    .state()
                    .browsers
                    .data
                    .as_deref()
                    .is_some_and(|rows| rows.iter().any(|row| row.machine == "mac"))
            },
            "the mac browser row did not stream while Simlock was still waiting",
        )
        .await;
        assert!(
            produce.collecting.load(Ordering::Acquire),
            "the browser stream must finish before the Simlock join releases the pass"
        );
        release.notify_one();
        tokio::time::timeout(Duration::from_secs(30), collect)
            .await
            .expect("collect_running finished after Simlock answered")
            .expect("collect_running panicked");
        let state = produce.state();
        assert_eq!(state.simlock_workers, Some(vec!["vm", "mac"]));
        assert!(state.simlock.error.is_none(), "{:?}", state.simlock);
        let rows = state.browsers.data.as_deref().unwrap_or_default();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter().all(|row| row.phones.is_some()),
            "the Simlock finish did not add phone counts to the streamed browser rows: {rows:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reading_that_crosses_the_stale_limit_during_a_browser_read_is_written_stale() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        *produce
            .pins_reader_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(unanswered_pins));
        let start = clamp_i64(now_ms());
        let old_at = start - MACHINES_STALE_AFTER_MS + 2_000;
        let mut sample = fixture_sample();
        sample.cpu_read_at = Some(old_at);
        sample.memory_read_at = Some(old_at);
        sample.disk_read_at = Some(old_at);
        produce
            .state()
            .machines
            .insert("vm".to_owned(), Collected::succeeded(sample, old_at));
        let release_side_reads = SideReadsRelease(&produce.hold_side_reads);
        produce.hold_side_reads.store(true, Ordering::Release);
        produce.maybe_collect();
        assert!(
            produce.collecting.load(Ordering::Acquire),
            "the Status collect did not start"
        );
        tokio::time::sleep(Duration::from_millis(2_200)).await;
        drop(release_side_reads);
        wait_for_message(
            || !produce.collecting.load(Ordering::Acquire),
            "the held Status collect did not finish after its release",
        )
        .await;
        wait_for_share_writer(&produce).await;
        let doc = read_machines_json(&share.join("machines.json"));
        let vm = machine_row(&doc, "vm");
        assert_eq!(vm["readAt"], iso_at(old_at));
        assert_eq!(vm["stale"], true, "the row was written as fresh: {doc}");
        assert_eq!(
            vm["cpu"]["stale"], true,
            "the cpu was written as fresh: {doc}"
        );
        assert_eq!(
            vm["memory"]["stale"], true,
            "the memory was written as fresh: {doc}"
        );
        assert_eq!(
            vm["disk"]["stale"], true,
            "the disk was written as fresh: {doc}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slow_machine_probes_respect_the_bound_and_passes_do_not_overlap() {
        let (_scratch, _root, produce) = produce_in_scratch();
        produce
            .machine_pass_deadline_ms
            .store(1_000, Ordering::SeqCst);
        produce.machine_probe_concurrency.store(2, Ordering::SeqCst);
        let starts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let most_active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (entered_tx, mut entered_rx) =
            tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<()>>();
        let probe_starts = Arc::clone(&starts);
        let probe_active = Arc::clone(&active);
        let probe_most = Arc::clone(&most_active);
        let probe: MachineProbeOverride = Arc::new(move |_, _, _, _, _| {
            let starts = Arc::clone(&probe_starts);
            let active = Arc::clone(&probe_active);
            let most_active = Arc::clone(&probe_most);
            let entered = entered_tx.clone();
            Box::pin(async move {
                starts.fetch_add(1, Ordering::SeqCst);
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                most_active.fetch_max(now, Ordering::SeqCst);
                let (release_tx, release_rx) = tokio::sync::oneshot::channel();
                let _ = entered.send(release_tx);
                let _ = release_rx.await;
                active.fetch_sub(1, Ordering::SeqCst);
                Ok::<Sample, String>(fixture_sample())
            })
        });
        set_probe(&produce, probe);
        let machine_count = aac_status::computers::machine_ids().len();
        let bounded = {
            let produce = Arc::clone(&produce);
            tokio::spawn(async move { produce.collect_machines_running().await })
        };
        let gate_one = recv_gate(&mut entered_rx, "the first machine probe never entered").await;
        let gate_two =
            recv_gate(&mut entered_rx, "the machine probes did not overlap at all").await;
        tokio::task::yield_now().await;
        assert_eq!(
            active.load(Ordering::SeqCst),
            2,
            "machine probes exceeded the bound: {}",
            active.load(Ordering::SeqCst)
        );
        assert!(
            entered_rx.try_recv().is_err(),
            "machine probes exceeded the bound"
        );
        let _ = gate_one.send(());
        let _ = gate_two.send(());
        for _ in 2..machine_count {
            let gate = recv_gate(&mut entered_rx, "a remaining machine probe never entered").await;
            let _ = gate.send(());
        }
        tokio::time::timeout(Duration::from_secs(2), bounded)
            .await
            .expect("the bounded machine pass did not finish")
            .expect("the bounded machine pass task panicked");
        assert_eq!(starts.load(Ordering::SeqCst), machine_count);
        assert!(
            most_active.load(Ordering::SeqCst) <= 2,
            "machine probes exceeded the bound: {}",
            most_active.load(Ordering::SeqCst)
        );
        assert!(
            most_active.load(Ordering::SeqCst) > 1,
            "the machine probes did not overlap at all"
        );
        starts.store(0, Ordering::SeqCst);
        let first = {
            let produce = Arc::clone(&produce);
            tokio::spawn(async move { produce.collect_machines_running().await })
        };
        let gate = recv_gate(
            &mut entered_rx,
            "the first machine pass never started a probe",
        )
        .await;
        produce.collect_machines_running().await;
        assert!(
            active.load(Ordering::SeqCst) >= 1,
            "the first machine pass exited its probes before the overlap check finished"
        );
        assert_eq!(
            produce.machine_collects.load(Ordering::SeqCst),
            2,
            "a second machine pass entered while the first was running"
        );
        let _ = gate.send(());
        for _ in 1..machine_count {
            let next = recv_gate(
                &mut entered_rx,
                "a probe in the first machine pass never entered",
            )
            .await;
            let _ = next.send(());
        }
        tokio::time::timeout(Duration::from_secs(2), first)
            .await
            .expect("the first machine pass did not finish")
            .expect("the first machine pass task panicked");
        assert_eq!(starts.load(Ordering::SeqCst), machine_count);
        assert_eq!(produce.machine_collects.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_blocked_status_publisher_does_not_stop_the_next_machine_pass() {
        let (_scratch, root, produce) = produce_in_scratch();
        configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        produce.skip_background_pins.store(true, Ordering::Release);
        produce.jobs_tick_ms.store(20, Ordering::SeqCst);
        let write_count = Arc::new(AtomicU64::new(0));
        let hook_count = Arc::clone(&write_count);
        set_share_write_hook(
            &produce,
            Arc::new(move || {
                hook_count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let (publisher_ready_tx, publisher_ready_rx) = std::sync::mpsc::channel();
        let (publisher_release_tx, publisher_release_rx) = std::sync::mpsc::channel();
        let release_publisher = SendUnitOnDrop(Some(publisher_release_tx));
        let publisher_produce = Arc::clone(&produce);
        let publisher_hold = tokio::task::spawn_blocking(move || {
            let _publisher = publisher_produce
                .publisher
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let _ = publisher_ready_tx.send(());
            assert!(
                publisher_release_rx
                    .recv_timeout(Duration::from_secs(90))
                    .is_ok(),
                "the held Status publisher was not released within 90 seconds"
            );
        });
        tokio::task::spawn_blocking(move || {
            publisher_ready_rx.recv_timeout(Duration::from_secs(30))
        })
        .await
        .expect("the publisher-hold wait task ended early")
        .expect("the Status publisher did not enter its test hold");
        let stop = Arc::new(AtomicBool::new(false));
        let mut share_events = produce.machine_share_events.subscribe();
        let jobs = tokio::spawn(Produce::jobs(Arc::clone(&produce), Arc::clone(&stop)));
        wait_watch(
            &mut share_events,
            |event| event.passes >= 1 && event.requests >= 1 && !event.running,
            "the first machine share write did not finish behind the held Status publisher",
        )
        .await;
        assert!(
            !produce.collecting_machines.load(Ordering::Acquire),
            "the first machine pass kept its guard after committing the machine state"
        );
        let first_writes = write_count.load(Ordering::SeqCst);
        assert_eq!(
            first_writes, 1,
            "one machine pass wrote {first_writes} machine files instead of one"
        );
        let first_stamp = produce.last_machines_collect.load(Ordering::Relaxed);
        produce
            .jobs_now_override
            .store(first_stamp + COLLECT_EVERY_MS, Ordering::SeqCst);
        wait_watch(
            &mut share_events,
            |event| event.passes >= 2 && event.requests >= 2 && !event.running,
            "the next machine share write did not finish while the Status publisher was held",
        )
        .await;
        assert_eq!(
            write_count.load(Ordering::SeqCst),
            2,
            "two machine passes wrote a different number of machine files"
        );
        assert!(
            produce.machine_collects.load(Ordering::SeqCst) >= 2,
            "the held Status publisher suppressed the next machine pass"
        );
        drop(release_publisher);
        tokio::time::timeout(Duration::from_secs(30), publisher_hold)
            .await
            .expect("the held Status publisher task did not finish within 30 seconds")
            .expect("the Status publisher test task panicked");
        stop.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(30), jobs)
            .await
            .expect("the jobs loop did not stop within 30 seconds")
            .expect("the jobs task panicked");
        wait_for_message(
            || produce.publish_turns.idle(),
            "the Status publisher did not finish after its test lock released",
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stuck_machine_share_write_does_not_stop_sampling_or_pile_up() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        produce.skip_background_pins.store(true, Ordering::Release);
        produce.jobs_tick_ms.store(20, Ordering::SeqCst);
        let write_starts = Arc::new(AtomicU64::new(0));
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_writer = SendUnitOnDrop(Some(release_tx));
        let release_rx = Arc::new(Mutex::new(release_rx));
        let hook_starts = Arc::clone(&write_starts);
        let hook_entered = Arc::clone(&entered_tx);
        let hook_release = Arc::clone(&release_rx);
        set_share_write_hook(
            &produce,
            Arc::new(move || {
                hook_starts.fetch_add(1, Ordering::SeqCst);
                if let Some(entered) = hook_entered
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                {
                    let _ = entered.send(());
                    let released = hook_release
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .recv_timeout(Duration::from_secs(90));
                    assert!(
                        released.is_ok(),
                        "the stuck share writer was not released within 90 seconds"
                    );
                }
            }),
        );
        let mut share_events = produce.machine_share_events.subscribe();
        let requests_per_pass = 1;
        let stop = Arc::new(AtomicBool::new(false));
        let jobs = tokio::spawn(Produce::jobs(Arc::clone(&produce), Arc::clone(&stop)));
        tokio::time::timeout(Duration::from_secs(30), entered_rx)
            .await
            .expect("the first machine share writer never entered its test hold")
            .expect("the first machine share writer dropped its entry signal");
        let first_release = wait_watch(
            &mut share_events,
            |event| event.passes >= 1,
            "the machine pass guard stayed held behind the stuck share writer",
        )
        .await;
        assert_eq!(
            first_release.requests_at_release, requests_per_pass,
            "the first machine pass did not queue its share write before releasing its guard"
        );
        assert!(
            !produce.collecting_machines.load(Ordering::Acquire),
            "the machine pass guard stayed held behind the stuck share writer"
        );
        let first_stamp = produce.last_machines_collect.load(Ordering::Relaxed);
        produce
            .jobs_now_override
            .store(first_stamp + COLLECT_EVERY_MS, Ordering::SeqCst);
        let second_release = wait_watch(
            &mut share_events,
            |event| event.passes >= 2,
            "the stuck share writer stopped the second machine sample",
        )
        .await;
        assert_eq!(
            second_release.requests_at_release,
            requests_per_pass * 2,
            "the second machine pass did not queue its share write before releasing its guard"
        );
        wait_watch(
            &mut share_events,
            |event| event.requests >= requests_per_pass * 2 && event.pending,
            "the second machine sample was not queued behind the stuck share writer",
        )
        .await;
        let second_stamp = produce.last_machines_collect.load(Ordering::Relaxed);
        let third_now = second_stamp + COLLECT_EVERY_MS;
        produce.jobs_now_override.store(third_now, Ordering::SeqCst);
        let third_release = wait_watch(
            &mut share_events,
            |event| event.passes >= 3,
            "the stuck share writer stopped the third machine sample",
        )
        .await;
        wait_watch(
            &mut share_events,
            |event| event.requests >= requests_per_pass * 3 && event.pending,
            "the third machine sample was not queued behind the stuck share writer",
        )
        .await;
        assert_eq!(
            third_release.requests_at_release,
            requests_per_pass * 3,
            "the third machine pass did not queue its share write before releasing its guard"
        );
        let queued = wait_watch(
            &mut share_events,
            |event| event.requests >= requests_per_pass * 3,
            "the third machine pass did not queue its share write",
        )
        .await;
        assert!(
            !produce.collecting_machines.load(Ordering::Acquire),
            "the third machine pass kept its guard behind the stuck share writer"
        );
        assert_eq!(queued.requests, requests_per_pass * 3);
        assert!(queued.running);
        assert!(queued.pending);
        assert_eq!(
            write_starts.load(Ordering::SeqCst),
            1,
            "blocked machine share writes piled up behind the writer"
        );
        drop(release_writer);
        wait_watch(
            &mut share_events,
            |event| !event.running && !event.pending,
            "the machine share writer did not drain after release",
        )
        .await;
        assert_eq!(
            write_starts.load(Ordering::SeqCst),
            2,
            "superseded machine share writes were not coalesced"
        );
        let text = std::fs::read_to_string(share.join(MACHINES_JSON))
            .expect("read machines.json after the share writer drained");
        let doc: Json = serde_json::from_str(&text)
            .expect("parse machines.json after the share writer drained");
        let expected_stamp = iso_at(clamp_i64(third_now));
        assert_eq!(
            doc["generatedAt"].as_str(),
            Some(expected_stamp.as_str()),
            "the drained share write did not publish the newest machine pass: {text}"
        );
        let rows = doc["machines"]
            .as_array()
            .expect("machines.json machine rows");
        assert!(
            !rows.is_empty(),
            "machines.json has no machine rows: {text}"
        );
        assert!(
            rows.iter()
                .all(|row| row["readAt"].as_str() == Some(expected_stamp.as_str())),
            "the drained share write published a superseded machine sample: {text}"
        );
        stop.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(30), jobs)
            .await
            .expect("the jobs loop did not stop within 30 seconds")
            .expect("the jobs task panicked");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_burst_of_seven_machine_answers_writes_at_most_two_machine_files_and_none_before() {
        let (_scratch, root, produce) = produce_in_scratch();
        let share = configure_share(&produce, &root);
        let machine_ids: Vec<String> = aac_status::computers::machine_ids()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut senders = HashMap::new();
        let mut receivers = HashMap::new();
        for machine in &machine_ids {
            let (sender, receiver) = tokio::sync::oneshot::channel();
            senders.insert(machine.clone(), sender);
            receivers.insert(machine.clone(), receiver);
        }
        let receivers = Arc::new(Mutex::new(receivers));
        let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let probe: MachineProbeOverride = Arc::new(move |machine, _, _, _, _| {
            let receiver = receivers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&machine);
            let started = started_tx.clone();
            Box::pin(async move {
                let _ = started.send(machine);
                match receiver {
                    Some(receiver) => receiver
                        .await
                        .unwrap_or_else(|_| Err("machine probe cancelled".to_owned())),
                    None => Err("machine probe answer missing".to_owned()),
                }
            })
        });
        set_probe(&produce, probe);
        produce.machine_probe_concurrency.store(8, Ordering::SeqCst);
        let write_starts = Arc::new(AtomicU64::new(0));
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let entered_tx = Arc::new(Mutex::new(Some(entered_tx)));
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_writer = SendUnitOnDrop(Some(release_tx));
        let release_rx = Arc::new(Mutex::new(release_rx));
        let hook_starts = Arc::clone(&write_starts);
        let hook_entered = Arc::clone(&entered_tx);
        let hook_release = Arc::clone(&release_rx);
        set_share_write_hook(
            &produce,
            Arc::new(move || {
                hook_starts.fetch_add(1, Ordering::SeqCst);
                if let Some(entered) = hook_entered
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                {
                    let _ = entered.send(());
                    let released = hook_release
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .recv_timeout(Duration::from_secs(90));
                    assert!(
                        released.is_ok(),
                        "the burst machine share write was not released within 90 seconds"
                    );
                }
            }),
        );
        let share_events = produce.machine_share_events.subscribe();
        let pass = {
            let produce = Arc::clone(&produce);
            tokio::spawn(async move { produce.collect_machines_running().await })
        };
        let mut started = Vec::new();
        while started.len() < machine_ids.len() {
            let machine = tokio::time::timeout(Duration::from_secs(30), started_rx.recv())
                .await
                .expect("all seven machine probes started")
                .expect("the machine probe start channel stayed open");
            started.push(machine);
        }
        assert_eq!(write_starts.load(Ordering::SeqCst), 0);
        assert_eq!(share_events.borrow().requests, 0);
        assert!(
            !share.join("machines.json").is_file(),
            "machines.json was written before the first real machine answer"
        );
        for machine in &machine_ids {
            senders
                .remove(machine)
                .expect("one answer sender per machine")
                .send(Ok(fixture_sample()))
                .expect("the machine probe was still waiting");
        }
        tokio::time::timeout(Duration::from_secs(30), entered_rx)
            .await
            .expect("the first machine share write entered its hold")
            .expect("the first machine share write hook signal was dropped");
        tokio::time::timeout(Duration::from_secs(30), pass)
            .await
            .expect("the burst machine pass finished")
            .expect("the burst machine pass task panicked");
        drop(release_writer);
        wait_for_share_writer(&produce).await;
        let writes = write_starts.load(Ordering::SeqCst);
        assert_eq!(
            writes, 1,
            "a burst of seven machine answers wrote {writes} machine files instead of one"
        );
        let text = std::fs::read_to_string(share.join("machines.json"))
            .expect("read machines.json after the burst drain");
        let doc: Json = serde_json::from_str(&text).expect("parse machines.json after the burst");
        let rows = doc["machines"]
            .as_array()
            .expect("machines.json machine rows after the burst");
        assert_eq!(
            rows.len(),
            machine_ids.len(),
            "the burst did not finish with every machine row: {text}"
        );
        assert!(
            rows.iter().all(|row| row["readAt"].is_string()),
            "the burst finished with an unread machine row: {text}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_settled_machine_pass_publishes_and_writes_the_share_once_at_the_end() {
        let (_scratch, root, produce) = produce_in_scratch();
        configure_share(&produce, &root);
        set_probe(&produce, fast_probe());
        let write_count = Arc::new(AtomicU64::new(0));
        let hook_count = Arc::clone(&write_count);
        set_share_write_hook(
            &produce,
            Arc::new(move || {
                hook_count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        produce.collect_machines_running().await;
        wait_for_message(
            || produce.publish_turns.idle(),
            "the first machine pass publish did not finish",
        )
        .await;
        wait_for_share_writer(&produce).await;
        let first_writes = write_count.load(Ordering::SeqCst);
        assert_eq!(first_writes, 1);
        let mut published = produce.published_rx.clone();
        let before = *published.borrow_and_update();
        let mut share_events = produce.machine_share_events.subscribe();
        let requests_before = share_events.borrow().requests;
        produce.collect_machines_running().await;
        wait_watch(
            &mut share_events,
            |event| event.requests > requests_before && !event.running,
            "the settled machine pass did not write its share once",
        )
        .await;
        wait_for_message(
            || produce.publish_turns.idle(),
            "the settled machine pass publish did not finish",
        )
        .await;
        assert_eq!(
            *published.borrow(),
            before + 1,
            "a settled machine pass must publish once at the end"
        );
        assert_eq!(
            write_count.load(Ordering::SeqCst),
            first_writes + 1,
            "a settled machine pass must write machines.json once"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_losing_machine_pass_cannot_stamp_the_due_time() {
        let (_scratch, _root, produce) = produce_in_scratch();
        set_probe(&produce, fast_probe());
        let start = 1_795_000_000_000_u64;
        produce
            .jobs_now_override
            .store(start + COLLECT_EVERY_MS, Ordering::SeqCst);
        produce
            .last_machines_collect
            .store(start, Ordering::Relaxed);
        let losing_reservation = CollectingGuard::new(&produce.collecting_machines);
        produce.collecting_machines.store(true, Ordering::Release);
        produce.collect_machines().await;
        assert_eq!(
            produce.last_machines_collect.load(Ordering::Relaxed),
            start,
            "a losing machine pass stamped the machine collection time"
        );
        drop(losing_reservation);
        produce.collect_machines().await;
        assert_eq!(
            produce.last_machines_collect.load(Ordering::Relaxed),
            start + COLLECT_EVERY_MS,
            "the machine pass winner did not stamp its admission time"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn jobs_refresh_the_clock_after_the_zone_walk_before_admitting_a_collect() {
        let (_scratch, _root, produce) = produce_in_scratch();
        produce.skip_background_pins.store(true, Ordering::Release);
        produce.jobs_tick_ms.store(20, Ordering::SeqCst);
        let start = 1_795_000_000_000_u64;
        let clock = Arc::new(AtomicU64::new(start));
        let hook_clock = Arc::clone(&clock);
        *produce
            .jobs_clock_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner()) =
            Some(Arc::new(move || hook_clock.load(Ordering::SeqCst)));
        produce.last_collect.store(start, Ordering::Relaxed);
        produce.last_pins_collect.store(start, Ordering::Relaxed);
        produce
            .last_machines_collect
            .store(start, Ordering::Relaxed);
        let collect_gate = produce.collect_test_gate.lock().await;
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        *produce
            .zone_walk_gate
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some((ready_tx, resume_rx));
        let stop = Arc::new(AtomicBool::new(false));
        let jobs = tokio::spawn(Produce::jobs(Arc::clone(&produce), Arc::clone(&stop)));
        tokio::task::spawn_blocking(move || ready_rx.recv_timeout(Duration::from_secs(30)))
            .await
            .expect("the zone-walk wait task ended early")
            .expect("the daily zone walk never reached its test gate");
        let zone_walk_tick = produce.jobs_ticks.load(Ordering::SeqCst);
        clock.store(start + COLLECT_EVERY_MS, Ordering::SeqCst);
        resume_tx.send(()).expect("release the zone-walk test gate");
        wait_for_message(
            || {
                !produce
                    .collect_queue_ticks
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_empty()
            },
            "no collect was queued after the zone walk; the post-walk clock refresh is missing",
        )
        .await;
        let queued_ticks = produce
            .collect_queue_ticks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        assert_eq!(
            queued_ticks.first(),
            Some(&zone_walk_tick),
            "the collect was queued outside the zone-walk iteration: {queued_ticks:?}"
        );
        wait_for_message(
            || produce.collect_attempts.load(Ordering::SeqCst) > 0,
            "the queued collect never reached its test gate",
        )
        .await;
        assert_eq!(produce.background_collects.load(Ordering::SeqCst), 0);
        assert!(!produce.collecting.load(Ordering::Acquire));
        let admitted_wanted = start + COLLECT_EVERY_MS + 7_000;
        clock.store(admitted_wanted, Ordering::SeqCst);
        drop(collect_gate);
        wait_for_message(
            || produce.background_collects.load(Ordering::SeqCst) == 1,
            "the queued collect was not admitted after the gate opened",
        )
        .await;
        let admitted_at = produce.last_collect.load(Ordering::Relaxed);
        assert_eq!(admitted_at, admitted_wanted);
        clock.store(admitted_at + COLLECT_EVERY_MS - 1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(90)).await;
        assert_eq!(
            produce.background_collects.load(Ordering::SeqCst),
            1,
            "the next collect started before a minute had passed from the admitted read"
        );
        clock.store(admitted_at + COLLECT_EVERY_MS, Ordering::SeqCst);
        wait_for_message(
            || produce.background_collects.load(Ordering::SeqCst) == 2,
            "the next collect did not start a minute after the admitted read",
        )
        .await;
        stop.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(30), jobs)
            .await
            .expect("the jobs loop did not stop within 30 seconds")
            .expect("the jobs task panicked");
    }
}

#[cfg(test)]
mod dashboard_host_tests {
    #[test]
    fn status_reads_the_vm_in_place_only_on_the_vm() {
        assert_eq!(super::local_machine_at(Some("ubuntu")), "vm");
        assert_eq!(super::local_machine_at(Some("nas1")), "nas1");
        assert_eq!(super::local_machine_at(None), "");
        let vm = aac_status::computers::machine_rows()
            .into_iter()
            .find(|row| row.0 == "vm")
            .expect("the VM row");
        assert_eq!(vm.2, Some("ubuntu-vm"), "the VM has an ssh route");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pins_tests {
    use super::*;

    fn fixture_t3_db(path: &Path) {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE orchestration_v2_projection_threads (
                thread_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                archived_at TEXT,
                deleted_at TEXT,
                payload_json TEXT NOT NULL
            );",
        )
        .unwrap();
        let insert = |id: &str, title: &str, archived: Option<&str>, payload: Json| {
            conn.execute(
                "INSERT INTO orchestration_v2_projection_threads
                 (thread_id, title, archived_at, deleted_at, payload_json)
                 VALUES (?1, ?2, ?3, NULL, ?4)",
                rusqlite::params![id, title, archived, payload.to_string()],
            )
            .unwrap();
        };
        insert(
            "8a4a1848-6fd0-46c4-b738-1179bd002b58",
            "AAC Status Lead",
            None,
            json!({
                "pinnedAt": "2026-11-28T01:00:00.000Z",
                "pinOrderKey": "a0",
                "createdAt": "2026-11-26T00:00:00.000Z"
            }),
        );
        insert(
            "unpinned-thread-1",
            "Not pinned",
            None,
            json!({"pinnedAt": null, "createdAt": "2026-11-28T00:00:00.000Z"}),
        );
        insert(
            "archived-pin-1",
            "Archived",
            Some("2026-11-28T02:00:00.000Z"),
            json!({"pinnedAt": "2026-11-28T01:00:00.000Z", "pinOrderKey": "a1"}),
        );
        insert(
            "auto-child-1",
            "Delegated worker",
            None,
            json!({
                "pinnedAt": "2026-11-28T01:00:05.000Z",
                "createdAt": "2026-11-28T01:00:00.000Z",
                "lineage": {"parentThreadId": "8a4a1848-6fd0-46c4-b738-1179bd002b58"}
            }),
        );
    }

    #[tokio::test]
    async fn remote_pins_uses_t3_pins_agent_first_and_falls_back_to_ssh_sqlite3() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("statev2.sqlite");
        fixture_t3_db(&db);
        let agent_rows = aac_status::pins::read_remote_rows(&db).unwrap();
        assert_eq!(agent_rows.len(), 1);

        let agent_seen = Arc::new(Mutex::new(Vec::<(&'static str, String)>::new()));
        let ssh_called = Arc::new(AtomicBool::new(false));
        let agent_seen_c = Arc::clone(&agent_seen);
        let ssh_called_c = Arc::clone(&ssh_called);
        let agent_rows_c = agent_rows.clone();
        let read = remote_pins_with(
            "vm",
            HostOs::Linux,
            "ubuntu-vm",
            move |platform, alias| {
                agent_seen_c.lock().unwrap().push((platform, alias));
                async move { Some(Json::Array(agent_rows_c)) }
            },
            move |_host, _alias| {
                ssh_called_c.store(true, Ordering::SeqCst);
                async { Err("did_not_answer".to_owned()) }
            },
        )
        .await
        .expect("t3-pins agent answer should parse as remote pins");
        assert_eq!(
            *agent_seen.lock().unwrap(),
            vec![("ubuntu", "ubuntu-vm".to_owned())]
        );
        assert!(
            !ssh_called.load(Ordering::SeqCst),
            "ssh sqlite3 fallback must not run when t3-pins succeeded"
        );
        assert_eq!(read.pinned.len(), 1);
        assert_eq!(read.pinned[0].id, "8a4a1848-6fd0-46c4-b738-1179bd002b58");
        assert_eq!(read.pinned[0].title, "AAC Status Lead");

        let unicode_row = json!([{
            "thread_id": "8a4a1848-6fd0-46c4-b738-1179bd002b58",
            "title": "AAC — Status Lead",
            "pinnedAt": "2026-11-28T01:00:00.000Z",
            "pinnedType": "text",
            "pinOrderKey": "a0",
            "orderType": "text",
            "rootType": "object",
            "lineageType": null,
            "parentType": null,
            "createdAt": "2026-11-26T00:00:00.000Z",
            "createdType": "text"
        }])
        .to_string();
        let ssh_fallback = remote_pins_with(
            "vm",
            HostOs::Linux,
            "ubuntu-vm",
            |_platform, _alias| async { None },
            |host, alias| {
                assert_eq!(host, HostOs::Linux);
                assert_eq!(alias, "ubuntu-vm");
                let body = unicode_row.clone();
                async move { Ok(body) }
            },
        )
        .await
        .expect("ssh sqlite3 fallback parses Unicode title");
        assert_eq!(ssh_fallback.pinned[0].title, "AAC — Status Lead");

        let bad = remote_pins_with(
            "vm",
            HostOs::Linux,
            "ubuntu-vm",
            |_platform, _alias| async { Some(json!([{"unexpected": 1}])) },
            |_host, _alias| async { Ok("[]".to_owned()) },
        )
        .await
        .unwrap_err();
        assert_eq!(bad, "shape");

        let cmd = remote_pins_command(HostOs::Linux);
        assert!(cmd.contains("-readonly"), "{cmd}");
        assert!(cmd.contains("?mode=ro"), "{cmd}");
        assert!(
            cmd.contains("$HOME/Android/Sdk/platform-tools/sqlite3"),
            "Linux fallback must find Android SDK sqlite3 even without bashrc PATH: {cmd}"
        );
    }

    #[tokio::test]
    async fn read_pins_queries_vm_over_ssh_when_dashboard_computer_is_none_and_locally_on_vm() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("statev2.sqlite");
        fixture_t3_db(&db);
        let vm_rows = aac_status::pins::read_remote_rows(&db).unwrap();
        let vm_json = serde_json::to_string(&vm_rows).unwrap();
        let rows = computers_rows();

        let none_local = local_machine_at(crate::dashboard_host::resolve(Some("none"), "linux"));
        assert_eq!(none_local, "");
        let local_calls = Arc::new(AtomicU64::new(0));
        let remote_seen = Arc::new(Mutex::new(Vec::<(String, HostOs, String)>::new()));
        let lc = Arc::clone(&local_calls);
        let rs = Arc::clone(&remote_seen);
        let vm_json_c = vm_json.clone();
        let pins = read_pins_streaming(
            &rows,
            &none_local,
            unanswered_pins(),
            move |machine, host, alias, is_local| -> PinReadFuture {
                if is_local {
                    lc.fetch_add(1, Ordering::SeqCst);
                    return Box::pin(async { Err("missing".to_owned()) });
                }
                rs.lock().unwrap().push((
                    machine.clone(),
                    host.expect("remote host"),
                    alias.expect("remote alias"),
                ));
                let json = if machine == "vm" {
                    vm_json_c.clone()
                } else {
                    "[]".to_owned()
                };
                Box::pin(async move {
                    aac_status::pins::parse_remote_pins(&machine, &json)
                        .map_err(|_| "shape".to_owned())
                })
            },
            |_, _| {},
        )
        .await;
        assert_eq!(local_calls.load(Ordering::SeqCst), 0);
        {
            let seen = remote_seen.lock().unwrap();
            assert_eq!(seen.len(), rows.len());
            assert!(seen.contains(&("vm".to_owned(), HostOs::Linux, "ubuntu-vm".to_owned())));
        }
        assert!(pins.owned().every_computer, "{pins:?}");
        assert!(pins.problems().is_empty(), "{:?}", pins.problems());
        let merged = pins.merged();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].machine, "vm");
        assert_eq!(merged[0].id, "8a4a1848-6fd0-46c4-b738-1179bd002b58");

        let vm_local = local_machine_at(crate::dashboard_host::resolve(None, "linux"));
        assert_eq!(vm_local, "vm");
        let local_calls2 = Arc::new(AtomicU64::new(0));
        let remote_seen2 = Arc::new(Mutex::new(Vec::<String>::new()));
        let lc2 = Arc::clone(&local_calls2);
        let rs2 = Arc::clone(&remote_seen2);
        let db_c = db.clone();
        let local_pins_res = read_pins_streaming(
            &rows,
            &vm_local,
            unanswered_pins(),
            move |machine, _host, _alias, is_local| -> PinReadFuture {
                if is_local {
                    lc2.fetch_add(1, Ordering::SeqCst);
                    let db = db_c.clone();
                    Box::pin(async move {
                        aac_status::pins::read_pinned_threads(&db).map_err(|e| e.code.to_owned())
                    })
                } else {
                    rs2.lock().unwrap().push(machine);
                    Box::pin(async {
                        Ok(aac_status::pins::PinsRead {
                            pinned: Vec::new(),
                            not_shown: 0,
                        })
                    })
                }
            },
            |_, _| {},
        )
        .await;
        assert_eq!(local_calls2.load(Ordering::SeqCst), 1);
        assert!(!remote_seen2.lock().unwrap().contains(&"vm".to_owned()));
        let merged = local_pins_res.merged();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].machine, "vm");
    }

    fn samples_only(samples: BTreeMap<String, Collected<Sample>>) -> MachineReadings {
        MachineReadings {
            samples,
            graphics: BTreeMap::new(),
            fleet: BTreeMap::new(),
            fleet_problems: Vec::new(),
        }
    }

    fn graphics_reading(answer: &str, read_at: i64) -> GraphicsReading {
        GraphicsReading {
            cards: aac_status::produce::graphics::parse_cards(answer).unwrap(),
            read_at,
        }
    }

    #[test]
    fn machines_files_show_every_graphics_card_with_its_age_and_never_invent_a_number() {
        let now = 1_796_700_000_000_i64;
        let readings = MachineReadings {
            samples: BTreeMap::new(),
            fleet: BTreeMap::new(),
            fleet_problems: Vec::new(),
            graphics: BTreeMap::from([
                (
                    "windows".to_owned(),
                    graphics_reading(
                        "NVIDIA GeForce RTX 3090, 0, 24576, 22229, 34\nCaf\u{e9} Card, [N/A], [N/A], [N/A], [N/A]\n",
                        now - 30_000,
                    ),
                ),
                (
                    "vm".to_owned(),
                    graphics_reading("Quadro P1000, 3, 4096, 3412, 44\n", now - 600_000),
                ),
                ("nas1".to_owned(), graphics_reading("", now - 30_000)),
            ]),
        };
        let (json_text, markdown) = machines_files(&readings, now);
        let doc: Json = serde_json::from_str(&json_text).unwrap();
        let rows = doc["machines"].as_array().unwrap();
        let gpus = |id: &str| {
            rows.iter()
                .find(|row| row["id"] == id)
                .unwrap()
                .get("gpus")
                .unwrap()
                .clone()
        };
        assert_eq!(
            gpus("windows"),
            json!([
                {
                    "name": "NVIDIA GeForce RTX 3090",
                    "busyPercent": 0,
                    "memoryFreeBytes": 23_308_795_904_u64,
                    "memoryTotalBytes": 25_769_803_776_u64,
                    "temperatureC": 34,
                    "readAt": iso_at(now - 30_000),
                    "stale": false,
                },
                {
                    "name": "Caf? Card",
                    "busyPercent": null,
                    "memoryFreeBytes": null,
                    "memoryTotalBytes": null,
                    "temperatureC": null,
                    "readAt": iso_at(now - 30_000),
                    "stale": false,
                },
            ])
        );
        assert_eq!(gpus("vm")[0]["stale"], true);
        assert_eq!(gpus("vm")[0]["readAt"], iso_at(now - 600_000));
        assert_eq!(gpus("nas1"), json!([]));
        assert_eq!(gpus("mac"), Json::Null);
        assert!(markdown.contains("GPU NVIDIA GeForce RTX 3090 0% busy, 21.7 GiB free of 24.0 GiB, 34 C; GPU Caf? Card busy not reported; not read yet"), "{markdown}");
        assert!(
            markdown.contains(
                "GPU Quadro P1000 3% busy, 3.3 GiB free of 4.0 GiB, 44 C (STALE: read 10m ago)"
            ),
            "{markdown}"
        );
        assert!(json_text.is_ascii() && markdown.is_ascii());
    }

    #[test]
    fn machines_files_show_every_machine_with_its_levels_and_age() {
        let now = 1_796_700_000_000_i64;
        let mut machines = BTreeMap::new();
        machines.insert(
            "vm".to_owned(),
            Collected::succeeded(
                Sample {
                    cores: Some(8),
                    load1: Some(1.5),
                    busy_pct: Some(23),
                    mem_available_bytes: Some(8.0 * GIB),
                    mem_total_bytes: Some(32.0 * GIB),
                    disk: Some(machines_produce::Disk {
                        mount: "/".to_owned(),
                        free_bytes: 100.0 * GIB,
                        total_bytes: 400.0 * GIB,
                    }),
                    ..Sample::default()
                },
                now - 40_000,
            ),
        );
        machines.insert(
            "mac".to_owned(),
            Collected::<Sample>::empty().failed(
                "The machine did not answer.",
                now - 600_000,
                false,
            ),
        );
        let (json_text, markdown) = machines_files(&samples_only(machines), now);
        let doc: Json = serde_json::from_str(&json_text).unwrap();
        let rows = doc["machines"].as_array().unwrap();
        assert_eq!(rows.len(), aac_status::computers::machine_ids().len());
        let vm = rows.iter().find(|row| row["id"] == "vm").unwrap();
        assert_eq!(vm["stale"], false);
        assert_eq!(vm["cpu"]["busyPercent"], 23);
        assert_eq!(vm["memory"]["usedPercent"], 75);
        assert_eq!(vm["disk"]["usedPercent"], 75);
        let mac = rows.iter().find(|row| row["id"] == "mac").unwrap();
        assert_eq!(mac["stale"], true);
        assert_eq!(mac["problems"][0], "The machine did not answer.");
        assert_eq!(doc["readEverySeconds"], 60);
        assert!(markdown.contains("CPU 23% busy of 8 cores, load 1.50; memory 8.0 GiB free of 32.0 GiB (75% used); disk 100.0 GiB free of 400.0 GiB (75% used); read 40s ago"), "{markdown}");
        assert!(
            markdown.contains("(mac): not read yet. Problems: The machine did not answer."),
            "{markdown}"
        );
        assert!(markdown.is_ascii());
    }

    #[test]
    fn machines_files_keep_each_reading_age_and_publish_no_path_and_only_ascii() {
        let now = 1_796_700_000_000_i64;
        let mut machines = BTreeMap::new();
        machines.insert(
            "nas1".to_owned(),
            Collected::succeeded(
                Sample {
                    cores: Some(4),
                    busy_pct: Some(5),
                    cpu_read_at: Some(now - 20_000),
                    mem_available_bytes: Some(2.0 * GIB),
                    mem_total_bytes: Some(8.0 * GIB),
                    memory_read_at: Some(now - 20_000),
                    disk: Some(machines_produce::Disk {
                        mount: "/".to_owned(),
                        free_bytes: 100.0 * GIB,
                        total_bytes: 400.0 * GIB,
                    }),
                    disk_read_at: Some(now - 600_000),
                    ..Sample::default()
                },
                now - 20_000,
            ),
        );
        machines.insert(
            "vm".to_owned(),
            Collected::succeeded(
                Sample {
                    mem_available_bytes: Some(0.0),
                    mem_total_bytes: Some(0.0),
                    disk: Some(machines_produce::Disk {
                        mount: "/home/review-fixture-user".to_owned(),
                        free_bytes: 0.0,
                        total_bytes: 0.0,
                    }),
                    ..Sample::default()
                },
                now - 20_000,
            ),
        );
        machines.insert(
            "windows".to_owned(),
            Collected::succeeded(
                Sample {
                    disk: Some(machines_produce::Disk {
                        mount: "C:\\Users\\review-fixture-user".to_owned(),
                        free_bytes: 1.0 * GIB,
                        total_bytes: 2.0 * GIB,
                    }),
                    ..Sample::default()
                },
                now - 20_000,
            ),
        );
        machines.insert(
            "1070ti".to_owned(),
            Collected::succeeded(
                Sample {
                    disk: Some(machines_produce::Disk {
                        mount: "/srv/aac-profiles/review-fixture-user".to_owned(),
                        free_bytes: 1.0 * GIB,
                        total_bytes: 2.0 * GIB,
                    }),
                    ..Sample::default()
                },
                now - 20_000,
            ),
        );
        machines.insert(
            "odroid".to_owned(),
            Collected::succeeded(
                Sample {
                    disk: Some(machines_produce::Disk {
                        mount: "/srv/aac-profiles/review-fixture-user".to_owned(),
                        free_bytes: 1.0 * GIB,
                        total_bytes: 2.0 * GIB,
                    }),
                    ..Sample::default()
                },
                now - 20_000,
            ),
        );
        machines.insert(
            "mac".to_owned(),
            Collected::succeeded(
                Sample {
                    disk: Some(machines_produce::Disk {
                        mount: "/Volumes/caf\u{e9}".to_owned(),
                        free_bytes: 1.0 * GIB,
                        total_bytes: 2.0 * GIB,
                    }),
                    ..Sample::default()
                },
                now - 20_000,
            ),
        );
        let (json_text, markdown) = machines_files(&samples_only(machines), now);
        assert!(json_text.is_ascii(), "{json_text}");
        assert!(markdown.is_ascii(), "{markdown}");
        assert!(!json_text.contains("review-fixture-user"), "{json_text}");
        assert!(!markdown.contains("review-fixture-user"), "{markdown}");
        let doc: Json = serde_json::from_str(&json_text).unwrap();
        let rows = doc["machines"].as_array().unwrap();
        let row = |id: &str| rows.iter().find(|row| row["id"] == id).unwrap().clone();
        let nas1 = row("nas1");
        assert_eq!(nas1["stale"], false);
        assert_eq!(nas1["cpu"]["stale"], false);
        assert_eq!(nas1["memory"]["stale"], false);
        assert_eq!(nas1["disk"]["stale"], true);
        assert_eq!(nas1["disk"]["readAt"], iso_at(now - 600_000));
        assert_eq!(nas1["memory"]["readAt"], iso_at(now - 20_000));
        assert!(
            markdown.contains("disk 100.0 GiB free of 400.0 GiB (75% used) (STALE: kept from a reading 10m ago); read 20s ago"),
            "{markdown}"
        );
        assert!(
            markdown.contains("memory 2.0 GiB free of 8.0 GiB (75% used); disk"),
            "{markdown}"
        );
        let vm = row("vm");
        assert!(vm["disk"].get("mount").is_none(), "{json_text}");
        assert_eq!(vm["disk"]["usedPercent"], Json::Null);
        assert_eq!(vm["memory"]["usedPercent"], Json::Null);
        assert!(
            markdown.contains("memory 0.0 GiB free of 0.0 GiB (?% used); disk 0.0 GiB free of 0.0 GiB (?% used); read 20s ago"),
            "{markdown}"
        );
        for text in [&json_text, &markdown] {
            for path in ["/srv", "/home", "/Volumes", "Users", "mount"] {
                assert!(
                    !text.contains(path),
                    "{path} reached the shared files: {text}"
                );
            }
        }
        assert!(
            markdown.contains("(windows): CPU busy not measured yet; disk 1.0 GiB free of 2.0 GiB (50% used); read 20s ago"),
            "{markdown}"
        );
    }

    #[test]
    fn kept_cpu_memory_and_disk_keep_their_first_read_time_through_partial_reads_and_a_failure() {
        let now = 1_796_700_000_000_i64;
        let first = now - 600_000;
        let before = Collected::succeeded(
            Sample {
                cores: Some(8),
                busy_pct: Some(42),
                mem_available_bytes: Some(8.0 * GIB),
                mem_total_bytes: Some(32.0 * GIB),
                disk: Some(machines_produce::Disk {
                    mount: "/".to_owned(),
                    free_bytes: 100.0 * GIB,
                    total_bytes: 400.0 * GIB,
                }),
                ..Sample::default()
            },
            first,
        );
        let partial = || {
            Ok(Sample {
                cores: Some(8),
                cpu_error: Some("The CPU counters could not be read.".to_owned()),
                memory_error: Some("The memory could not be read.".to_owned()),
                disk_error: Some("The system disk could not be read.".to_owned()),
                ..Sample::default()
            })
        };
        let once = apply_machine(before, partial(), now - 20_000);
        let twice = apply_machine(once, partial(), now - 10_000);
        let failed = apply_machine(
            twice.clone(),
            Err("The machine did not answer.".to_owned()),
            now,
        );
        for held in [&twice, &failed] {
            let data = held.data.as_ref().unwrap();
            assert_eq!(data.busy_pct, Some(42));
            assert_eq!(data.cpu_read_at, Some(first), "kept CPU lost its read time");
            assert_eq!(
                data.memory_read_at,
                Some(first),
                "kept memory lost its read time"
            );
            assert_eq!(
                data.disk_read_at,
                Some(first),
                "kept disk lost its read time"
            );
        }
        let mut machines = BTreeMap::new();
        machines.insert("nas1".to_owned(), failed);
        let (json_text, markdown) = machines_files(&samples_only(machines), now);
        let doc: Json = serde_json::from_str(&json_text).unwrap();
        let nas1 = doc["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "nas1")
            .unwrap()
            .clone();
        for metric in ["cpu", "memory", "disk"] {
            assert_eq!(nas1[metric]["stale"], true, "{metric}: {json_text}");
            assert_eq!(
                nas1[metric]["readAt"],
                iso_at(first),
                "{metric}: {json_text}"
            );
        }
        assert_eq!(
            markdown
                .matches("(STALE: kept from a reading 10m ago)")
                .count(),
            3,
            "{markdown}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_collect_queued_behind_a_fresh_one_does_not_read_again() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        produce.skip_background_pins.store(true, Ordering::Release);
        let due = now_ms();
        produce.jobs_now_override.store(due, Ordering::SeqCst);
        produce.collect().await;
        produce.collect().await;
        assert_eq!(
            produce.background_collects.load(Ordering::SeqCst),
            1,
            "a second collect started although the first had just read the machines"
        );
        produce
            .jobs_now_override
            .store(due + COLLECT_EVERY_MS - 1, Ordering::SeqCst);
        produce.collect().await;
        assert_eq!(
            produce.background_collects.load(Ordering::SeqCst),
            1,
            "a collect started before a minute had passed since the last read"
        );
        produce
            .jobs_now_override
            .store(due + COLLECT_EVERY_MS, Ordering::SeqCst);
        produce.collect().await;
        assert_eq!(produce.background_collects.load(Ordering::SeqCst), 2);
        let scheduled = due + 2 * COLLECT_EVERY_MS;
        let started = scheduled + COLLECT_EVERY_MS;
        produce.jobs_now_override.store(started, Ordering::SeqCst);
        produce.collect().await;
        assert_eq!(produce.background_collects.load(Ordering::SeqCst), 3);
        produce
            .jobs_now_override
            .store(scheduled + 2 * COLLECT_EVERY_MS - 1, Ordering::SeqCst);
        produce.collect().await;
        assert_eq!(
            produce.background_collects.load(Ordering::SeqCst),
            3,
            "the minute was counted from when the read was due, not from when it started"
        );
        produce
            .jobs_now_override
            .store(started + COLLECT_EVERY_MS, Ordering::SeqCst);
        produce.collect().await;
        assert_eq!(produce.background_collects.load(Ordering::SeqCst), 4);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn jobs_read_the_machines_every_minute_without_a_status_view() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();
        let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
        let share = scratch.path().join("share");
        std::fs::create_dir_all(&share).unwrap();
        let settings = json!({"version": 1, "directory": share.to_string_lossy()});
        std::fs::write(
            produce.ccs_dir.join("agent-usage-snapshot.json"),
            serde_json::to_vec_pretty(&settings).unwrap(),
        )
        .unwrap();
        produce.skip_background_pins.store(true, Ordering::Release);
        produce.jobs_tick_ms.store(20, Ordering::SeqCst);
        *produce
            .machine_probe_override
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(|_, _, _, _, _| {
            Box::pin(async {
                Ok::<Sample, String>(Sample {
                    cores: Some(2),
                    busy_pct: Some(10),
                    mem_available_bytes: Some(2.0 * GIB),
                    mem_total_bytes: Some(4.0 * GIB),
                    disk: Some(machines_produce::Disk {
                        mount: "/".to_owned(),
                        free_bytes: 10.0 * GIB,
                        total_bytes: 20.0 * GIB,
                    }),
                    ..Sample::default()
                })
            })
        }));
        let write_count = Arc::new(AtomicU64::new(0));
        let hook_count = Arc::clone(&write_count);
        *produce
            .machine_share_write_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(move || {
            hook_count.fetch_add(1, Ordering::SeqCst);
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let jobs = tokio::spawn(Produce::jobs(Arc::clone(&produce), Arc::clone(&stop)));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while write_count.load(Ordering::SeqCst) == 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the jobs loop never published the machines while nobody viewed Status"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            share.join("machines.json").is_file(),
            "the first machine publication did not write machines.json"
        );
        let first: serde_json::Value = serde_json::from_slice(
            &std::fs::read(share.join("machines.json"))
                .expect("the first machines.json was not readable"),
        )
        .expect("the first machines.json was not JSON");
        let first_generated = first["generatedAt"]
            .as_str()
            .expect("the first machines.json had no generatedAt")
            .to_owned();
        let first_stamp = produce.last_machines_collect.load(Ordering::Relaxed);
        let second_now = first_stamp + COLLECT_EVERY_MS;
        produce
            .jobs_now_override
            .store(second_now, Ordering::SeqCst);
        while write_count.load(Ordering::SeqCst) < 2 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the jobs loop did not publish the machines again a minute later without a Status view"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            write_count.load(Ordering::SeqCst),
            2,
            "the real jobs scheduler did not publish exactly the two due machine passes"
        );
        let second: serde_json::Value = serde_json::from_slice(
            &std::fs::read(share.join("machines.json"))
                .expect("the second machines.json was not readable"),
        )
        .expect("the second machines.json was not JSON");
        let second_generated = second["generatedAt"]
            .as_str()
            .expect("the second machines.json had no generatedAt");
        assert_ne!(
            second_generated, first_generated,
            "the second machines.json kept the first publication's generatedAt"
        );
        assert_eq!(
            second_generated,
            iso_at(clamp_i64(second_now)),
            "the second machines.json was not generated at the second pass time"
        );
        stop.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(30), jobs)
            .await
            .expect("the jobs loop did not stop within 30 seconds")
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn jobs_collects_pins_at_boot_without_status_page_demand() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(&ccs).unwrap();
        std::fs::create_dir_all(&reports).unwrap();

        let feeds = Feeds::new();
        let produce = Produce::new(feeds.clone(), AnswersOwned::new(ccs.clone(), reports), ccs);
        *produce.pins_reader_override.lock().unwrap() = Some(Arc::new(|| {
            let mut pins = PinLists::not_answered(["vm"]);
            let read = aac_status::pins::PinsRead {
                pinned: vec![aac_status::pins::PinnedThread {
                    id: "8a4a1848-6fd0-46c4-b738-1179bd002b58".to_owned(),
                    title: "AAC Status Lead".to_owned(),
                    pinned_at: json!("2026-11-28T01:00:00.000Z"),
                    pin_order_key: json!("a0"),
                }],
                not_shown: 0,
            };
            pins.answer("vm", Ok(read), 1_795_000_000_000);
            pins
        }));

        produce.jobs_tick_ms.store(3_600_000, Ordering::SeqCst);
        let stop = Arc::new(AtomicBool::new(false));
        let jobs = tokio::spawn(Produce::jobs(Arc::clone(&produce), Arc::clone(&stop)));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while feeds.latest(OWNED_PINS).is_err() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        stop.store(true, Ordering::Release);
        jobs.abort();

        let owned = feeds.latest(OWNED_PINS).expect(
            "Produce::jobs must publish owned-pins at boot even without /api/status demand",
        );
        let rows: Json = serde_json::from_str(owned.data_text().unwrap()).unwrap();
        assert_eq!(
            rows,
            json!({
                "answered": ["vm"],
                "everyComputer": true,
                "pins": [{"id": "8a4a1848-6fd0-46c4-b738-1179bd002b58", "title": "AAC Status Lead"}]
            })
        );

        while produce.collecting_pins.load(Ordering::Acquire)
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let first_gen = owned.id.clone();
        produce.collect_pins().await;
        assert_eq!(feeds.latest(OWNED_PINS).unwrap().id, first_gen);
    }

    #[tokio::test]
    async fn read_simlock_queries_vm_over_ssh_when_dashboard_computer_is_none_and_locally_on_vm() {
        let rows = computers_rows();
        let gateway_reply = json!({
            "daemon": {"health": "running", "mode": "gateway"},
            "capacity": {
                "ios": {"running": 0, "reserved": 0, "maxRunning": 6},
                "android": {"running": 0, "reserved": 0, "maxRunning": 5},
                "global": {"running": 0, "reserved": 0, "maxRunning": 7}
            },
            "workers": [
                {
                    "id": "w-vm",
                    "label": "vm",
                    "connection": "connected",
                    "capacity": {
                        "ios": {"running": 0, "reserved": 0, "maxRunning": 1},
                        "android": {"running": 0, "reserved": 0, "maxRunning": 1},
                        "global": {"running": 0, "reserved": 0, "maxRunning": 1}
                    }
                },
                {
                    "id": "w-1070ti",
                    "label": "1070ti",
                    "connection": "connected",
                    "capacity": {
                        "ios": {"running": 0, "reserved": 0, "maxRunning": 2},
                        "android": {"running": 0, "reserved": 0, "maxRunning": 2},
                        "global": {"running": 0, "reserved": 0, "maxRunning": 2}
                    }
                }
            ],
            "devices": [],
            "leases": []
        });

        let none_local = local_machine_at(crate::dashboard_host::resolve(Some("none"), "linux"));
        assert_eq!(none_local, "");
        let local_calls = Arc::new(AtomicU64::new(0));
        let remote_seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let lc = Arc::clone(&local_calls);
        let rs = Arc::clone(&remote_seen);
        let reply_c = gateway_reply.clone();
        let reading = read_simlock_with(
            &none_local,
            &rows,
            move || {
                lc.fetch_add(1, Ordering::SeqCst);
                async { Err(("missing ~/.simlock/gateway/config.json".to_owned(), false)) }
            },
            move |machine, alias| {
                rs.lock().unwrap().push((machine, alias));
                async move { Ok(reply_c) }
            },
        )
        .await
        .expect("container must read Simlock gateway over SSH from ubuntu-vm");
        assert_eq!(local_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            *remote_seen.lock().unwrap(),
            vec![("vm".to_owned(), "ubuntu-vm".to_owned())]
        );
        assert!(!reading.worker_only);
        assert_eq!(reading.workers, Some(vec!["vm", "1070ti"]));
        assert!(reading.status.problems.is_empty());

        let vm_local = local_machine_at(crate::dashboard_host::resolve(None, "linux"));
        assert_eq!(vm_local, "vm");
        let local_calls2 = Arc::new(AtomicU64::new(0));
        let remote_calls2 = Arc::new(AtomicU64::new(0));
        let lc2 = Arc::clone(&local_calls2);
        let rc2 = Arc::clone(&remote_calls2);
        let reading2 = read_simlock_with(
            &vm_local,
            &rows,
            move || {
                lc2.fetch_add(1, Ordering::SeqCst);
                async move { Ok((gateway_reply, false)) }
            },
            move |_machine, _alias| {
                rc2.fetch_add(1, Ordering::SeqCst);
                async { Err(("should not use ssh on local vm".to_owned(), false)) }
            },
        )
        .await
        .expect("local VM must read Simlock locally");
        assert_eq!(local_calls2.load(Ordering::SeqCst), 1);
        assert_eq!(remote_calls2.load(Ordering::SeqCst), 0);
        assert_eq!(reading2.workers, Some(vec!["vm", "1070ti"]));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod start_fixture;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod status_first_load_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod status_pin_stream_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod status_machine_stream_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod status_browser_stream_tests;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod status_hint_tests;
