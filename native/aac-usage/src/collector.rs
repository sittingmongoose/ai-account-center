use crate::prior::{CompactHash, CompactShaIndex, KeptPlace, PriorKindMap, PriorPrint, PriorState, decode_sha256_hex};
use crate::util::{self, Print, ReadProgress};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MAX_FILES: usize = 20_000;
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ROWS: usize = 50_000;
pub const MAX_SROWS: usize = 50_000;
pub const MAX_CLAUDE_KEYS: usize = 100_000;
pub const MAX_MESSAGES: usize = 20_000;

pub type Tokens = [u64; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanLimit {
    Entries,
    Folders,
    Files,
    Time,
    Bytes,
}

impl ScanLimit {
    pub const ALL: [Self; 5] = [Self::Entries, Self::Folders, Self::Files, Self::Time, Self::Bytes];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Entries => "entries",
            Self::Folders => "folders",
            Self::Files => "files",
            Self::Time => "minutes",
            Self::Bytes => "bytes",
        }
    }

    #[must_use]
    pub fn of_name(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|limit| limit.name() == word)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanCut {
    pub limit: ScanLimit,
    pub of: u64,
    pub reached: u64,
    pub used_seconds: Option<u64>,
}

impl serde::Serialize for ScanCut {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("ScanCut", 4)?;
        out.serialize_field("limit", self.limit.name())?;
        out.serialize_field("of", &self.of)?;
        out.serialize_field("reached", &self.reached)?;
        if let Some(seconds) = self.used_seconds {
            out.serialize_field("usedSeconds", &seconds)?;
        }
        out.end()
    }
}

#[derive(Default)]
pub struct FileCap {
    to_read: usize,
    walked: usize,
}

impl FileCap {
    pub fn over(collector: &mut Collector, kind: &str, paths: &[PathBuf]) -> Self {
        let mut cap = Self::default();
        for path in paths {
            cap.admit(collector, kind, path);
        }
        cap
    }

    pub fn admit(&mut self, collector: &mut Collector, kind: &str, path: &Path) -> bool {
        self.walked += 1;
        self.to_read += usize::from(collector.settled_key(kind, path).is_none());
        if self.to_read > MAX_FILES {
            collector.note_cut(kind, ScanLimit::Files, MAX_FILES as u64, self.to_read as u64);
            return false;
        }
        if self.walked > crate::fsx::WALK_MAX_ENTRIES {
            collector.note_cut(
                kind,
                ScanLimit::Entries,
                crate::fsx::WALK_MAX_ENTRIES as u64,
                self.walked as u64,
            );
            return false;
        }
        true
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: String,
    pub filekey: String,
    pub model: String,
    pub provider: Option<String>,
    pub hour: String,
    pub session: Option<String>,
    pub tokens: Tokens,
    pub cost: f64,
    pub events: u64,
    pub stamped: bool,
}

#[derive(Clone, Debug)]
pub struct SessionRow {
    pub kind: String,
    pub filekey: String,
    pub session: String,
    pub model: String,
    pub provider: Option<String>,
    pub first: i64,
    pub last: i64,
    pub tokens: Tokens,
    pub cost: f64,
    pub events: u64,
    pub stamped: bool,
}

enum IndexSlot {
    One(usize),
    Many(Vec<usize>),
}

impl IndexSlot {
    fn find(&self, mut matches: impl FnMut(usize) -> bool) -> Option<usize> {
        match self {
            Self::One(idx) => matches(*idx).then_some(*idx),
            Self::Many(list) => list.iter().copied().find(|&idx| matches(idx)),
        }
    }

    fn push(&mut self, idx: usize) {
        match self {
            Self::One(first) => *self = Self::Many(vec![*first, idx]),
            Self::Many(list) => list.push(idx),
        }
    }
}

fn index_insert(map: &mut HashMap<u64, IndexSlot>, hash: u64, idx: usize) {
    match map.get_mut(&hash) {
        Some(slot) => slot.push(idx),
        None => {
            map.insert(hash, IndexSlot::One(idx));
        }
    }
}

struct RowKeyRef<'a> {
    kind: &'a str,
    filekey: &'a str,
    model: &'a str,
    provider: &'a str,
    hour: &'a str,
    session: Option<&'a str>,
    class: u8,
}

impl RowKeyRef<'_> {
    fn hash_u64(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.kind.hash(&mut hasher);
        self.filekey.hash(&mut hasher);
        self.model.hash(&mut hasher);
        self.provider.hash(&mut hasher);
        self.hour.hash(&mut hasher);
        self.session.hash(&mut hasher);
        self.class.hash(&mut hasher);
        hasher.finish()
    }

    fn matches(&self, row: &Row) -> bool {
        row.kind == self.kind
            && row.filekey == self.filekey
            && row.model == self.model
            && row.provider.as_deref().unwrap_or("") == self.provider
            && row.hour == self.hour
            && row.session.as_deref() == self.session
            && cost_class(row.cost, row.stamped) == self.class
    }
}

struct SessionRowKeyRef<'a> {
    kind: &'a str,
    filekey: &'a str,
    session: &'a str,
    model: &'a str,
    provider: &'a str,
    class: u8,
}

impl SessionRowKeyRef<'_> {
    fn hash_u64(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.kind.hash(&mut hasher);
        self.filekey.hash(&mut hasher);
        self.session.hash(&mut hasher);
        self.model.hash(&mut hasher);
        self.provider.hash(&mut hasher);
        self.class.hash(&mut hasher);
        hasher.finish()
    }

    fn matches(&self, row: &SessionRow) -> bool {
        row.kind == self.kind
            && row.filekey == self.filekey
            && row.session == self.session
            && row.model == self.model
            && row.provider.as_deref().unwrap_or("") == self.provider
            && cost_class(row.cost, row.stamped) == self.class
    }
}

struct RowDelta {
    tokens: Tokens,
    cost: f64,
    events: u64,
    stamped: bool,
    limit: usize,
}

struct SessionRowDelta {
    span: (i64, i64),
    tokens: Tokens,
    cost: f64,
    events: u64,
    stamped: bool,
}

pub(crate) fn cost_class(cost: f64, stamped: bool) -> u8 {
    if stamped { 2 } else { u8::from(cost > 0.0) }
}

#[derive(Clone, Debug, Default)]
pub struct SessionEvidence {
    pub hash: String,
    pub cwd: Option<String>,
    pub t3: Option<(String, String)>,
    pub(crate) counted_wire: bool,
}

impl SessionEvidence {
    fn wire_bytes(&self, key: &str) -> usize {
        let base = if self.cwd.is_some() { 119 } else { 26 };
        base + key.len() + self.hash.len()
    }
}

#[derive(Default)]
struct OutputBudget {
    cap: Option<usize>,
    row_bytes: usize,
    srow_bytes: usize,
    fresh_print_bytes: usize,
    session_bytes: usize,
}

impl OutputBudget {
    fn row_wire(row: &Row) -> usize {
        67 + row.kind.len()
            + row.filekey.len()
            + row.model.len()
            + row.hour.len()
            + row.provider.as_ref().map_or(0, |p| 7 + p.len())
            + row.session.as_ref().map_or(0, |s| 7 + s.len())
            + if row.stamped { 22 } else { 0 }
    }

    fn srow_wire(row: &SessionRow) -> usize {
        79 + row.kind.len()
            + row.filekey.len()
            + row.session.len()
            + row.model.len()
            + row.provider.as_ref().map_or(0, |p| 7 + p.len())
            + if row.stamped { 22 } else { 0 }
    }

    fn print_wire(key: &str, print: &Print) -> usize {
        50 + key.len()
            + print.head.len()
            + print.tail.len()
            + print.path_key.as_ref().map_or(0, |v| 13 + v.len())
            + print.file_identity.as_ref().map_or(0, |v| 18 + v.len())
    }

    fn exceeded(&self, kind: &str) -> bool {
        let Some(cap) = self.cap else {
            return false;
        };
        if kind == crate::read::grok::KIND {
            return false;
        }
        self.row_bytes
            .saturating_add(self.srow_bytes)
            .saturating_add(self.fresh_print_bytes)
            .saturating_add(self.session_bytes)
            > cap
    }

    fn add_row(&mut self, row: &Row) {
        self.row_bytes = self.row_bytes.saturating_add(Self::row_wire(row));
    }

    fn add_srow(&mut self, row: &SessionRow, sessions: &mut BTreeMap<String, SessionEvidence>) {
        self.srow_bytes = self.srow_bytes.saturating_add(Self::srow_wire(row));
        if let Some(evidence) = sessions.get_mut(&row.session)
            && !evidence.counted_wire
        {
            evidence.counted_wire = true;
            self.session_bytes = self.session_bytes.saturating_add(evidence.wire_bytes(&row.session));
        }
    }

    fn note_session_cwd(&mut self, evidence: &SessionEvidence) {
        if evidence.counted_wire {
            self.session_bytes = self.session_bytes.saturating_add(93);
        }
    }

    fn add_fresh_print(&mut self, add: usize) {
        self.fresh_print_bytes = self.fresh_print_bytes.saturating_add(add);
    }

    fn sub_fresh_print(&mut self, sub: usize) {
        self.fresh_print_bytes = self.fresh_print_bytes.saturating_sub(sub);
    }

    fn reset_rows(&mut self, sessions: &mut BTreeMap<String, SessionEvidence>) {
        self.row_bytes = 0;
        self.srow_bytes = 0;
        self.session_bytes = 0;
        for evidence in sessions.values_mut() {
            evidence.counted_wire = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DevinCursor {
    Pending(Option<u64>),
    Forward(u64, String),
    OverlapReplay(u64, String),
    NullNode(String),
    OverflowReplay(u64, String),
}

#[derive(Clone, Debug)]
pub struct Message {
    pub kind: String,
    pub filekey: String,
    pub key: String,
    pub at: i64,
    pub session: Option<String>,
    pub model: String,
    pub provider: Option<String>,
    pub tokens: Tokens,
    pub cost: f64,
    pub offset: Option<u64>,
    pub(crate) devin_cursor: Option<DevinCursor>,
    pub(crate) zcode_rowid: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplaceReason {
    Content,
    Empty,
    Moved,
}

pub struct RolloutHeader {
    pub path: PathBuf,
    pub path_key: String,
    pub identity: (u64, u64),
    pub session: String,
    pub(crate) settled_change_stamp: Option<i128>,
}

pub struct Collector {
    pub min_date_ms: i64,
    deadline: Instant,
    pub budget: f64,
    pub walk_entries: usize,
    pub walk_folders: usize,
    pub now_ms: i64,
    pub prior: PriorState,
    pub fresh: BTreeMap<String, BTreeMap<String, Print>>,
    pub pending: BTreeMap<String, BTreeMap<String, Print>>,
    rows: HashMap<u64, IndexSlot>,
    pub row_list: Vec<Row>,
    srows: HashMap<u64, IndexSlot>,
    pub srow_list: Vec<SessionRow>,
    pub truncated: bool,
    pub row_cap: bool,
    pub discovery_truncated: bool,
    pub cuts: BTreeMap<String, ScanCut>,
    pub wal_unread: bool,
    pub files_seen: usize,
    pub capture: Option<HashSet<String>>,
    pub skip: Option<HashSet<String>>,
    pub agy_unreadable: usize,
    pub agy_ledger: Option<crate::read::antigravity::AgyLedgerPlan>,
    pub(crate) agy_cache_dir: Option<std::path::PathBuf>,
    pub(crate) homes_index: Option<PathBuf>,
    pub(crate) signature: Option<crate::discover::SignatureHomes>,
    pub(crate) root_accounts: HashMap<(String, PathBuf), String>,
    pub(crate) evidence: Option<crate::evidence::Evidence>,
    pub devin_cut_plan: Option<crate::read::devin::DevinCutPlan>,
    pub codex_compressed_unread: HashSet<String>,
    pub usage_partial: HashSet<String>,
    pub optional_search_limited: HashSet<String>,
    pub read_failures: HashMap<String, BTreeSet<String>>,
    replaced: HashMap<String, BTreeMap<String, ReplaceReason>>,
    pub(crate) grok_moves: Vec<crate::read::grok::OwnershipMove>,
    pub(crate) grok_atomic_rows: bool,
    pub(crate) grok_uncertain_inventory: bool,
    pub root_origins: HashMap<String, Vec<(PathBuf, String)>>,
    pub root_counts: HashMap<(String, PathBuf), (usize, i64)>,
    pub sessions: BTreeMap<String, SessionEvidence>,
    pub capture_cwd: bool,
    pub messages_wanted: bool,
    pub(crate) messages_before_ms: Option<i64>,
    pub messages: Vec<Message>,
    pub messages_cut: bool,
    pub msg_cursor: HashMap<(String, String), u64>,
    pub resume: HashMap<(String, String), (u64, Value)>,
    pub(crate) committed_resume: HashMap<(String, String), (u64, Value)>,
    pub unreadable_logs: Vec<(PathBuf, u64)>,
    pub no_session_logs: Vec<(PathBuf, u64)>,
    pub lines_left: Option<u64>,
    output: OutputBudget,
    pub(crate) grave_resumes: HashMap<(String, String), (u64, crate::protocol::AggregateKey)>,
    pub unreadable_records: HashMap<String, usize>,
    pub kind_wal_unread: HashSet<String>,
    withheld_kinds: HashSet<String>,
    pub run_stores: usize,
    pub cursor_incremental: bool,
    pub cursor_tombstones: bool,
    pub cursor_snapshot: Option<&'static str>,
    pub root_failures: HashMap<(String, PathBuf), (&'static str, &'static str)>,
    pub unreadable_folders: HashMap<String, BTreeSet<String>>,
    pub verified_clocks: BTreeMap<(String, String), i64>,
    pub estimated_clocks: HashSet<String>,
    pub estimated_files: BTreeSet<(String, String)>,
    pub unread_usage: BTreeSet<(String, String)>,
    pub search_limits: HashMap<String, (usize, Option<usize>)>,
    pub unanswered_mounts: usize,
    pub absent_roots: HashSet<(String, PathBuf)>,
    pub store_incremental: bool,
    pub optional_roots: HashMap<String, Vec<(PathBuf, PathBuf)>>,
    settled_paths: HashMap<String, SettledPathIndex>,
    known_paths: HashMap<String, SettledPathIndex>,
    settled_slot: u64,
    recover_messages: bool,
    message_recoveries: HashMap<String, usize>,
    pub(crate) message_recovery_deferred: HashSet<String>,
    usage_skip_rechecks: HashSet<String>,
    codex_plans: HashMap<String, CodexPlan>,
    pub settled: BTreeMap<String, BTreeMap<CompactHash, u64>>,
    settled_hits: HashMap<String, HashMap<PathBuf, CompactHash>>,
    ledger: HashMap<String, LedgerView>,
    seals: crate::seal::Seals,
    pub(crate) decoded: Option<crate::read::decoded::Cache>,
}

struct LedgerView {
    missing: crate::ledger::Buckets,
    known: SettledPathIndex,
    checked: Box<[u64; crate::ledger::BUCKETS]>,
}

#[derive(Clone, Copy, Default)]
struct CodexPlan {
    held_same: bool,
    message_floor: Option<u64>,
    read_from: Option<u64>,
}

#[derive(Default)]
struct SettledPathIndex {
    sha: CompactShaIndex,
    other: HashMap<Box<str>, u32>,
}

impl SettledPathIndex {
    fn is_empty(&self) -> bool {
        self.sha.is_empty() && self.other.is_empty()
    }
    fn get_str(&self, key: &str, prints: &PriorKindMap) -> Option<u32> {
        match decode_sha256_hex(key) {
            Some(bytes) => self.sha.get(&bytes, |idx| prints.path_key_sha_at(idx)),
            None => self.other.get(key).copied(),
        }
    }
    fn remove_str(&mut self, key: &str, prints: &PriorKindMap) {
        match decode_sha256_hex(key) {
            Some(bytes) => {
                self.sha.remove(&bytes, |idx| prints.path_key_sha_at(idx));
            }
            None => {
                self.other.remove(key);
            }
        }
    }
}

pub const SETTLED_CHECK_MS: u64 = 10 * 60 * 1000;
pub(crate) const FIRST_MESSAGE_HISTORY_SLOT: u64 = 1_796_196_600_000 / SETTLED_CHECK_MS;
const MAX_MESSAGE_RECOVERY_FILES_PER_KIND: usize = 128;

pub fn settled_print(print: &Value, cutoff: i64) -> bool {
    PriorPrint::from_value(print).is_some_and(|print| print.is_settled(cutoff))
}

pub fn copy_grouped(kind: &str) -> bool {
    matches!(kind, "codex" | "claude" | "muse")
}

pub fn resumable(kind: &str) -> bool {
    kind == "codex"
}

fn indexes_known_paths(kind: &str) -> bool {
    kind == "codex"
}

fn saved_codex_print_without_change_stamp(value: &Value) -> Option<Print> {
    let map = value.as_object()?;
    let string = |name: &str| map.get(name).and_then(Value::as_str).map(str::to_owned);
    let boolean = |name: &str| map.get(name).and_then(Value::as_bool);
    let mut print = Print::plain(
        map.get("size")?.as_u64()?,
        map.get("mtimeMs")?.as_i64()?,
        string("head").unwrap_or_default(),
        string("tail").unwrap_or_default(),
    );
    print.usage_clock = map.contains_key("newestUsageMs");
    print.newest_usage_ms = map.get("newestUsageMs").and_then(Value::as_i64);
    print.claude_name = string("claudeName");
    print.claude_mirror = boolean("claudeMirror");
    print.claude_group = string("claudeGroup");
    print.usage_skipped = boolean("usageSkipped");
    print.omp_oversized_checked = boolean("ompOversizedChecked") == Some(true);
    print.codex_oversized_checked = boolean("codexOversizedChecked") == Some(true);
    print.wal_size = map.get("walSize").and_then(Value::as_u64);
    print.wal_mtime_ms = map.get("walMtimeMs").and_then(Value::as_i64);
    print.msg_through = map.get("msgThrough").and_then(Value::as_u64);
    if let Some(head) = map.get("msgHead") {
        if let Some(text) = head.as_str() {
            print.msg_head = Some(text.to_owned());
        } else {
            print.codex_message_prefix = serde_json::from_value(head.clone()).ok();
        }
    }
    print.msg_ids = map.get("msgIds").cloned();
    print.msg_copies = boolean("msgCopies");
    print.msg_future_after = map.get("msgFutureAfter").and_then(Value::as_i64);
    print.grok_recheck = map.get("grokRecheck") == Some(&Value::Bool(true));
    print.grok_messages_left = map.get("grokMessagesLeft") == Some(&Value::Bool(true));
    print.zcode_msg_rowid = map.get("zcodeMsgRowid").and_then(Value::as_i64);
    print.unreadable_records = map.get("unreadableRecords").and_then(Value::as_u64);
    print.oldest_unreadable_ms = map.get("oldestUnreadableMs").and_then(Value::as_i64);
    print.sqlite_min_date_ms = map.get("sqliteMinDateMs").and_then(Value::as_i64);
    print.wal_unread = boolean("walUnread");
    print.path_key = string("pathKey");
    print.file_identity = string("fileIdentity");
    print.settled_checked_slot = map.get("settledCheckedSlot").and_then(Value::as_u64);
    print.append_state = map.get("appendState").cloned();
    print.optional_root = boolean("optionalRoot");
    print.session_rebound = boolean("sessionRebound") == Some(true);
    print.unread_usage = boolean("unreadUsage");
    print.estimated_clock = boolean("estimatedClock");
    let progress = ReadProgress {
        through: map.get("readThrough").and_then(Value::as_u64),
        from: map.get("readFrom").and_then(Value::as_u64),
        state: map.get("readState").cloned(),
        name: string("readName"),
        decoded: map.get("decodedSize").and_then(Value::as_u64),
    };
    if progress != ReadProgress::default() {
        print.progress = Some(progress);
    }
    Some(print)
}

fn path_index(prints: &PriorKindMap, keep: impl Fn(&PriorPrint) -> bool) -> SettledPathIndex {
    let mut by_path = SettledPathIndex {
        sha: CompactShaIndex::with_capacity(prints.len()),
        other: HashMap::new(),
    };
    for (idx, print) in prints.iter_indexed_prints() {
        if !keep(print) {
            continue;
        }
        match print.path_key_hash() {
            Some(CompactHash::Sha256(bytes)) => {
                by_path.sha.insert(&bytes, idx, |slot| prints.path_key_sha_at(slot));
            }
            Some(CompactHash::Other(text)) => {
                by_path.other.insert(text, idx);
            }
            None => {}
        }
    }
    by_path
}

fn place_still_fits(path: &Path, prior: &PriorPrint, through: u64) -> bool {
    let kept = prior.kept_place();
    let Some(proof) = prior.msg_head().or(kept.map(|kept| &kept.place)) else {
        return false;
    };
    let size = kept.map_or(prior.size(), |kept| Some(kept.size));
    let same_ends = size
        .filter(|size| through <= *size && proof.as_sha256().is_some())
        .and_then(|size| crate::read::end_hashes(&mut crate::fsx::open_regular(path).ok()?, size))
        .is_some_and(|(head, tail)| {
            prior.head_eq(&head) && kept.map_or_else(|| prior.tail_eq(&tail), |kept| kept.tail.eq_str(&tail))
        });
    same_ends || util::place_digest(path, through).is_some_and(|digest| proof.eq_str(&digest))
}

impl Collector {
    pub fn new(min_date_ms: i64, budget_seconds: f64, prior: Map<String, Value>) -> Collector {
        Self::with_prior(min_date_ms, budget_seconds, PriorState::from_map(&prior))
    }

    pub fn with_prior(min_date_ms: i64, budget_seconds: f64, prior: PriorState) -> Collector {
        Self::with_message_prior(min_date_ms, budget_seconds, prior, false)
    }

    pub(crate) fn with_message_prior(
        min_date_ms: i64,
        budget_seconds: f64,
        mut prior: PriorState,
        messages: bool,
    ) -> Collector {
        prior.keep_current_readers();
        let store_incremental = prior.store_incremental;
        let cursor_incremental = prior.cursor_incremental;
        let cursor_tombstones = prior.cursor_tombstones;
        let mut settled_paths: HashMap<String, SettledPathIndex> = HashMap::new();
        let recover_messages = messages && prior.settled_slot.is_none_or(|slot| slot >= FIRST_MESSAGE_HISTORY_SLOT);
        for (kind, cutoff) in &prior.settled_before {
            let Some(prints) = prior.kinds.get(kind) else {
                continue;
            };
            let by_path = path_index(prints, |print| print.is_settled(*cutoff));
            if !by_path.is_empty() {
                settled_paths.insert(kind.clone(), by_path);
            }
        }
        let known_paths: HashMap<String, SettledPathIndex> = prior
            .kinds
            .iter()
            .filter(|(kind, _)| indexes_known_paths(kind))
            .map(|(kind, prints)| (kind.clone(), path_index(prints, PriorPrint::has_path_key)))
            .filter(|(_, by_path)| !by_path.is_empty())
            .collect();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let settled_slot = prior.settled_slot.unwrap_or(now_ms as u64 / SETTLED_CHECK_MS);
        Collector {
            min_date_ms,
            deadline: crate::clock::now() + std::time::Duration::from_secs_f64(budget_seconds.max(0.0)),
            budget: budget_seconds,
            walk_entries: crate::fsx::WALK_MAX_ENTRIES,
            walk_folders: crate::fsx::WALK_MAX_DIRS,
            now_ms,
            prior,
            fresh: BTreeMap::new(),
            pending: BTreeMap::new(),
            rows: HashMap::new(),
            row_list: Vec::new(),
            srows: HashMap::new(),
            srow_list: Vec::new(),
            truncated: false,
            row_cap: false,
            cuts: BTreeMap::new(),
            discovery_truncated: false,
            wal_unread: false,
            files_seen: 0,
            capture: None,
            skip: None,
            agy_unreadable: 0,
            agy_ledger: None,
            agy_cache_dir: None,
            homes_index: None,
            signature: None,
            root_accounts: HashMap::new(),
            evidence: None,
            devin_cut_plan: None,
            codex_compressed_unread: HashSet::new(),
            usage_partial: HashSet::new(),
            optional_search_limited: HashSet::new(),
            optional_roots: HashMap::new(),
            read_failures: HashMap::new(),
            replaced: HashMap::new(),
            grok_moves: Vec::new(),
            grok_atomic_rows: false,
            grok_uncertain_inventory: false,
            root_origins: HashMap::new(),
            root_counts: HashMap::new(),
            sessions: BTreeMap::new(),
            capture_cwd: true,
            messages_wanted: false,
            messages_before_ms: None,
            messages: Vec::new(),
            messages_cut: false,
            msg_cursor: HashMap::new(),
            resume: HashMap::new(),
            committed_resume: HashMap::new(),
            unreadable_logs: Vec::new(),
            no_session_logs: Vec::new(),
            lines_left: None,
            output: OutputBudget::default(),
            grave_resumes: HashMap::new(),
            unreadable_records: HashMap::new(),
            kind_wal_unread: HashSet::new(),
            withheld_kinds: HashSet::new(),
            run_stores: 0,
            cursor_incremental,
            cursor_tombstones,
            cursor_snapshot: None,
            root_failures: HashMap::new(),
            unreadable_folders: HashMap::new(),
            search_limits: HashMap::new(),
            verified_clocks: BTreeMap::new(),
            estimated_clocks: HashSet::new(),
            estimated_files: BTreeSet::new(),
            unread_usage: BTreeSet::new(),
            unanswered_mounts: 0,
            absent_roots: HashSet::new(),
            store_incremental,
            settled_paths,
            known_paths,
            settled_slot,
            recover_messages,
            message_recoveries: HashMap::new(),
            message_recovery_deferred: HashSet::new(),
            usage_skip_rechecks: HashSet::new(),
            codex_plans: HashMap::new(),
            settled: BTreeMap::new(),
            settled_hits: HashMap::new(),
            ledger: HashMap::new(),
            seals: crate::seal::Seals::none(),
            decoded: None,
        }
    }

    pub fn expired(&self) -> bool {
        self.lines_left == Some(0) || crate::clock::now() >= self.deadline
    }

    pub fn note_cut(&mut self, kind: &str, limit: ScanLimit, of: u64, reached: u64) {
        if self.cuts.contains_key(kind) {
            return;
        }
        self.cuts.insert(
            kind.to_owned(),
            ScanCut {
                limit,
                of,
                reached,
                used_seconds: None,
            },
        );
    }

    pub fn note_cut_out_of_time(&mut self, kind: &str) {
        self.note_cut(
            kind,
            ScanLimit::Time,
            (self.budget / 60.0).ceil().max(1.0) as u64,
            self.minutes_used(),
        );
        let seconds = self.seconds_used();
        if let Some(cut) = self.cuts.get_mut(kind) {
            cut.used_seconds = Some(seconds);
        }
    }

    fn minutes_used(&self) -> u64 {
        self.seconds_used() / 60
    }

    fn seconds_used(&self) -> u64 {
        let left = self
            .deadline
            .saturating_duration_since(crate::clock::now())
            .as_secs_f64();
        (self.budget - left).max(0.0).round() as u64
    }

    pub(crate) fn set_output_cap(&mut self, cap: Option<usize>) {
        self.output.cap = cap;
    }

    pub fn output_full(&self, kind: &str) -> bool {
        self.output.exceeded(kind)
    }

    fn counts_toward_output(&self, kind: &str, filekey: &str) -> bool {
        !self
            .prior_print(kind, filekey)
            .is_some_and(PriorPrint::has_read_through_key)
    }

    fn fresh_print_weight(&self, kind: &str, key: &str, print: &Print) -> usize {
        if self.messages_before_ms.is_some() {
            return 0;
        }
        let prior = self.prior_print(kind, key);
        if prior.is_none() || self.evidence_backfill(kind, key) || !util::same_prior_print(prior, print) {
            OutputBudget::print_wire(key, print)
        } else {
            0
        }
    }

    fn print_of(&self, kind: &str, key: &str) -> Option<&Print> {
        self.pending
            .get(kind)
            .and_then(|prints| prints.get(key))
            .or_else(|| self.fresh.get(kind).and_then(|prints| prints.get(key)))
    }

    fn print_of_mut(&mut self, kind: &str, key: &str) -> Option<&mut Print> {
        if let Some(print) = self.pending.get_mut(kind).and_then(|prints| prints.get_mut(key)) {
            return Some(print);
        }
        self.fresh.get_mut(kind).and_then(|prints| prints.get_mut(key))
    }

    pub(crate) fn is_evidence_only(&self, kind: &str, key: &str) -> bool {
        self.print_of(kind, key).is_some_and(|print| print.evidence_only)
    }

    pub(crate) fn settle_group_backfill(&mut self, kind: &str, keys: &[String]) {
        let any_needs_rows = keys
            .iter()
            .any(|key| self.print_of(kind, key).is_some_and(|print| !print.evidence_only));
        if any_needs_rows {
            for key in keys {
                if let Some(print) = self.print_of_mut(kind, key) {
                    print.evidence_only = false;
                }
            }
        }
    }

    pub(crate) fn require_rows(&mut self, kind: &str, key: &str) {
        if let Some(print) = self.print_of_mut(kind, key) {
            print.evidence_only = false;
        }
    }

    pub(crate) fn wants_plain_messages(&self, kind: &str, key: &str) -> bool {
        self.messages_wanted && !self.is_evidence_only(kind, key)
    }

    pub(crate) fn mark_replaced(&mut self, kind: &str, key: &str, reason: ReplaceReason) {
        if self.is_evidence_only(kind, key) {
            return;
        }
        self.replaced
            .entry(kind.to_string())
            .or_default()
            .insert(key.to_string(), reason);
    }

    pub(crate) fn mark_claude_group_replaced(
        &mut self,
        owner: &str,
        members: &BTreeSet<String>,
        retired_prior: &[String],
        had_usage: bool,
    ) {
        if self.is_evidence_only("claude", owner) {
            return;
        }
        let owner_has_progress = self
            .print_of("claude", owner)
            .is_some_and(|print| print.progress.is_some());
        let owner_reason = if had_usage || owner_has_progress {
            ReplaceReason::Content
        } else {
            ReplaceReason::Empty
        };
        self.mark_replaced("claude", owner, owner_reason);
        for key in members {
            if key != owner {
                self.mark_replaced("claude", key, ReplaceReason::Moved);
            }
        }
        for key in retired_prior {
            if !members.contains(key) {
                self.mark_replaced("claude", key, ReplaceReason::Moved);
            }
        }
    }

    pub(crate) fn record_grok_ownership_move(&mut self, fresh: Vec<String>, retired: Vec<String>) {
        for key in &retired {
            self.mark_replaced(crate::read::grok::KIND, key, ReplaceReason::Moved);
        }
        self.grok_moves
            .push(crate::read::grok::OwnershipMove { fresh, retired });
    }

    pub(crate) fn is_replaced(&self, kind: &str, key: &str) -> bool {
        self.replaced.get(kind).is_some_and(|entries| entries.contains_key(key))
    }

    #[cfg(test)]
    pub(crate) fn force_replaced_for_test(&mut self, kind: &str, key: &str, reason: ReplaceReason) {
        self.replaced
            .entry(kind.to_string())
            .or_default()
            .insert(key.to_string(), reason);
    }

    pub(crate) fn replaced_files_for(&self, kind: &str) -> Vec<String> {
        self.replaced
            .get(kind)
            .map(|entries| entries.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn finalize_replaced_files(&mut self, kind: &str) {
        let Some(entries) = self.replaced.get(kind) else {
            return;
        };
        if entries.is_empty() {
            return;
        }
        let mut files_with_rows: HashSet<&str> = HashSet::new();
        for row in &self.row_list {
            if row.kind == kind {
                files_with_rows.insert(row.filekey.as_str());
            }
        }
        for row in &self.srow_list {
            if row.kind == kind {
                files_with_rows.insert(row.filekey.as_str());
            }
        }
        let fresh = self.fresh.get(kind);
        let mut bad: Vec<String> = Vec::new();
        for (key, reason) in entries {
            let print = fresh.and_then(|prints| prints.get(key));
            let valid = match reason {
                ReplaceReason::Content => print.is_some_and(|p| {
                    !p.evidence_only && (files_with_rows.contains(key.as_str()) || p.progress.is_some())
                }),
                ReplaceReason::Empty => print.is_some_and(|p| {
                    !p.evidence_only
                        && !files_with_rows.contains(key.as_str())
                        && !p.saw_in_window_evidence
                        && !self.verified_clocks.contains_key(&(kind.to_string(), key.clone()))
                        && !self.estimated_files.contains(&(kind.to_string(), key.clone()))
                }),
                ReplaceReason::Moved => print.is_none_or(|p| !p.evidence_only),
            };
            if !valid {
                bad.push(key.clone());
            }
        }
        if bad.is_empty() {
            return;
        }
        let bad_set: HashSet<String> = bad.iter().cloned().collect();
        if let Some(entries) = self.replaced.get_mut(kind) {
            for key in &bad {
                entries.remove(key);
            }
        }
        if kind == crate::read::grok::KIND {
            for unit in &mut self.grok_moves {
                unit.retired.retain(|key| !bad_set.contains(key));
                unit.fresh.retain(|key| !bad_set.contains(key));
            }
            self.grok_moves
                .retain(|unit| !unit.fresh.is_empty() || !unit.retired.is_empty());
        }
        for key in &bad {
            if let Some(old) = self.fresh.get_mut(kind).and_then(|prints| prints.remove(key)) {
                let sub = self.fresh_print_weight(kind, key, &old);
                self.output.sub_fresh_print(sub);
            }
        }
        self.drop_file_rows(&bad_set);
        for key in bad {
            self.read_failure(kind, key);
        }
    }

    pub(crate) fn save_append_state(
        &mut self,
        kind: &str,
        key: &str,
        from: u64,
        build: impl FnOnce(&Print) -> Option<Value>,
    ) {
        if !self.store_incremental || self.is_evidence_only(kind, key) {
            return;
        }
        self.set_pending(kind, key, |print| {
            if let Some(state) = build(print) {
                print.append_state = Some(state);
            }
            if from > 0 {
                print.progress = Some(util::ReadProgress {
                    from: Some(from),
                    ..Default::default()
                });
            }
        });
    }

    fn insert_fresh(&mut self, kind: &str, key: String, print: Print) {
        let add = self.fresh_print_weight(kind, &key, &print);
        let prev = self
            .fresh
            .entry(kind.to_string())
            .or_default()
            .insert(key.clone(), print);
        if let Some(old) = prev {
            let sub = self.fresh_print_weight(kind, &key, &old);
            self.output.sub_fresh_print(sub);
        }
        self.output.add_fresh_print(add);
    }

    pub fn count_line(&mut self) {
        if let Some(left) = self.lines_left.as_mut() {
            *left = left.saturating_sub(1);
        }
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(crate) fn decoded_archive(
        &mut self,
        source: &mut std::fs::File,
        path: &Path,
        key: &str,
        capture_prefix_at: Option<u64>,
    ) -> Option<crate::read::decoded::Copy> {
        let (copy, _spent) = self
            .decoded
            .as_mut()?
            .open(source, path, key, self.deadline, capture_prefix_at);
        copy
    }

    pub fn prior_print(&self, kind: &str, key: &str) -> Option<&PriorPrint> {
        self.prior.get(kind, key)
    }

    pub fn prior_print_hash(&self, kind: &str, key: &CompactHash) -> Option<&PriorPrint> {
        self.prior.get_hash(kind, key)
    }

    pub fn prior_kind(&self, kind: &str) -> Option<&PriorKindMap> {
        self.prior.kinds.get(kind)
    }

    pub fn take_prior_kind(&mut self, kind: &str) -> Option<PriorKindMap> {
        self.prior.kinds.remove(kind)
    }

    fn needs_codex_prefix_replay(&self, kind: &str, path: &Path, print: &PriorPrint) -> bool {
        self.store_incremental && print.needs_append_prefix() && crate::read::codex::is_plain(kind, path)
    }

    fn codex_stamp_agrees(prior: &PriorPrint, current: &Print, plain: bool) -> bool {
        !plain
            || prior.has_read_through_key()
            || prior
                .change_stamp()
                .is_none_or(|stamp| current.change_stamp == Some(stamp))
    }

    fn holds_same_file(prior: &PriorPrint, current: &Print) -> bool {
        util::same_prior_print(Some(prior), current)
            && (!prior.has_file_identity()
                || current
                    .file_identity
                    .as_deref()
                    .is_some_and(|identity| prior.file_identity_eq_str(identity)))
    }

    pub(crate) fn codex_replaces_prior(&self, key: &str) -> bool {
        self.store_incremental && self.codex_plans.get(key).is_some_and(|plan| plan.held_same)
    }

    pub(crate) fn codex_message_floor(&self, key: &str) -> Option<u64> {
        self.codex_plans.get(key).and_then(|plan| plan.message_floor)
    }

    pub(crate) fn note_codex_read_from(&mut self, key: &str, from: u64) {
        if let Some(plan) = self.codex_plans.get_mut(key) {
            plan.read_from = Some(from);
        }
    }

    pub(crate) fn keep_prior_message_cursor(&mut self, key: &str) {
        let Some(prior) = self.prior.get("codex", key) else {
            return;
        };
        let through = prior.msg_through();
        let head = prior.msg_head().map(CompactHash::to_hex_string);
        let prefix = prior.codex_message_prefix().cloned();
        self.set_pending("codex", key, |print| {
            print.msg_through = through;
            print.msg_head = head;
            print.codex_message_prefix = prefix;
        });
    }

    pub(crate) fn use_ledger(
        &mut self,
        kind: &str,
        missing: crate::ledger::Buckets,
        checked: Box<[u64; crate::ledger::BUCKETS]>,
    ) {
        let known = match self.prior.kinds.get(kind) {
            Some(prints) if !missing.is_empty() => path_index(prints, |print| {
                print
                    .path_key_hash()
                    .is_some_and(|path_key| missing.contains(crate::ledger::hash_bucket(&path_key)))
            }),
            _ => SettledPathIndex {
                sha: CompactShaIndex::with_capacity(0),
                other: HashMap::new(),
            },
        };
        self.ledger.insert(
            kind.to_owned(),
            LedgerView {
                missing,
                known,
                checked,
            },
        );
    }

    pub(crate) fn ledger_missing_buckets(&self, kind: &str) -> bool {
        self.ledger.get(kind).is_some_and(|view| !view.missing.is_empty())
    }

    pub fn defers(&self, kind: &str, path: &Path) -> bool {
        let Some(view) = self.ledger.get(kind).filter(|view| !view.missing.is_empty()) else {
            return false;
        };
        let lookup = util::filekey(kind, path);
        if !view.missing.contains(crate::ledger::entry_bucket(&lookup, None)) {
            return false;
        }
        self.prior
            .kinds
            .get(kind)
            .is_none_or(|prints| view.known.get_str(&lookup, prints).is_none())
    }

    fn ledger_checked(&self, kind: &str, key: &CompactHash, print: &PriorPrint) -> bool {
        self.ledger.get(kind).is_some_and(|view| {
            view.checked[crate::ledger::print_bucket(key, print)] == self.settled_slot
                && print.pre_message_settled_slot().is_none()
        })
    }

    fn settled_work(&self, kind: &str, path: &Path, key: &CompactHash, print: &PriorPrint) -> SettledWork {
        SettledWork {
            message_recovery: self.recover_messages && print.needs_message_recovery(self.min_date_ms),
            backfill: self.evidence_backfill_hash(kind, key, print),
            codex_prefix_replay: self.needs_codex_prefix_replay(kind, path, print),
        }
    }

    pub fn skip_settled(&mut self, kind: &str, root: &Path, path: &Path) -> bool {
        if self.settled_paths.is_empty() {
            return false;
        }
        let lookup = util::filekey(kind, path);
        let Some(prints) = self.prior.kinds.get(kind) else {
            return false;
        };
        let Some(idx) = self.settled_paths.get(kind).and_then(|m| m.get_str(&lookup, prints)) else {
            return false;
        };
        let Some((key, print)) = prints.get_index(idx) else {
            return false;
        };
        let work = self.settled_work(kind, path, &key, print);
        let unchanged = (!work.message_recovery
            && (print.settled_checked_slot() == Some(self.settled_slot) || self.ledger_checked(kind, &key, print)))
            || settled_metadata_matches(path, print);
        let scheduled = if work.message_recovery && unchanged {
            let count = self.message_recoveries.entry(kind.to_owned()).or_default();
            if *count < MAX_MESSAGE_RECOVERY_FILES_PER_KIND {
                *count += 1;
                true
            } else {
                self.message_recovery_deferred.insert(kind.to_owned());
                false
            }
        } else {
            false
        };
        if !unchanged || scheduled || work.must_read() {
            if let Some(map) = self.settled_paths.get_mut(kind) {
                map.remove_str(&lookup, prints);
            }
            return false;
        }
        let mtime = print.mtime_ms().unwrap_or(0);
        self.confirm_settled(kind, root, path, key, mtime);
        true
    }

    fn confirm_settled(&mut self, kind: &str, root: &Path, path: &Path, key: CompactHash, mtime: i64) {
        if copy_grouped(kind) {
            self.settled_hits
                .entry(kind.to_owned())
                .or_default()
                .insert(path.to_owned(), key.clone());
        }
        let slot = self
            .prior
            .get_hash(kind, &key)
            .and_then(PriorPrint::pre_message_settled_slot)
            .filter(|_| self.settled_slot >= FIRST_MESSAGE_HISTORY_SLOT)
            .unwrap_or(self.settled_slot);
        self.settled.entry(kind.to_owned()).or_default().insert(key, slot);
        let count = self.root_counts.entry((kind.to_owned(), root.to_owned())).or_default();
        count.0 += 1;
        count.1 = count.1.max(mtime);
    }

    fn settled_print_entry(&self, kind: &str, path: &Path) -> Option<(CompactHash, i64)> {
        let lookup = util::filekey(kind, path);
        let prints = self.prior.kinds.get(kind)?;
        let idx = self.settled_paths.get(kind)?.get_str(&lookup, prints)?;
        let (key, print) = prints.get_index(idx)?;
        if self.settled_work(kind, path, &key, print).any() {
            return None;
        }
        Some((key, print.mtime_ms().unwrap_or(0)))
    }

    fn sealed_files_unchanged(&self, kind: &str, folder: &Path, entry: &crate::seal::Entry) -> bool {
        let Some(prints) = self.prior.kinds.get(kind) else {
            return false;
        };
        let Some(index) = self.settled_paths.get(kind) else {
            return false;
        };
        entry.files().all(|name| {
            let path = folder.join(name);
            let lookup = util::filekey(kind, &path);
            let Some(idx) = index.get_str(&lookup, prints) else {
                return false;
            };
            let Some((_, print)) = prints.get_index(idx) else {
                return false;
            };
            settled_metadata_matches(&path, print)
        })
    }

    pub fn sealed_folder(
        &mut self,
        kind: &str,
        root: &Path,
        folder: &Path,
        stamp: crate::seal::Stamp,
    ) -> Option<Vec<PathBuf>> {
        if !self.seals.enabled() {
            return None;
        }
        let slot = self.settled_slot;
        let verified = match self.seals.entry(kind, folder) {
            None => return None,
            Some(entry) if entry.stamp() != stamp => false,
            Some(entry) if entry.slot() == slot => true,
            Some(entry) => self.sealed_files_unchanged(kind, folder, entry),
        };
        if !verified {
            self.seals.forget(kind, folder);
            return None;
        }
        let mut planned: Vec<(PathBuf, CompactHash, i64)> = Vec::new();
        let mut complete = true;
        {
            let entry = self.seals.entry(kind, folder)?;
            for name in entry.files() {
                let path = folder.join(name);
                match self.settled_print_entry(kind, &path) {
                    Some((key, mtime)) => planned.push((path, key, mtime)),
                    None => {
                        complete = false;
                        break;
                    }
                }
            }
        }
        if !complete {
            self.seals.forget(kind, folder);
            return None;
        }
        let mut paths = Vec::new();
        for (path, key, mtime) in planned {
            self.confirm_settled(kind, root, &path, key, mtime);
            if copy_grouped(kind) {
                paths.push(path);
            }
        }
        if slot != self.settled_slot {
            self.seals.set_slot(kind, folder, self.settled_slot);
        }
        Some(paths)
    }

    pub fn open_seals(&mut self, path: &Path) {
        self.seals = crate::seal::Seals::load(path);
    }

    pub fn save_seals(&mut self) {
        self.seals.save();
    }

    pub fn seal_folder(&mut self, kind: &str, folder: &Path, stamp: crate::seal::Stamp, files: &[Box<str>]) {
        let slot = self.settled_slot;
        self.seals.note(kind, folder, stamp, slot, files);
    }

    pub fn unseal_folder(&mut self, kind: &str, folder: &Path) {
        self.seals.forget(kind, folder);
    }

    pub fn settled_slot(&self) -> u64 {
        self.settled_slot
    }

    pub fn settled_key(&self, kind: &str, path: &Path) -> Option<&CompactHash> {
        self.settled_hits.get(kind)?.get(path)
    }

    pub fn unchanged_prior_key(&self, kind: &str, path: &Path) -> Option<(CompactHash, i128)> {
        let lookup = util::filekey(kind, path);
        let prints = self.prior.kinds.get(kind)?;
        let idx = self.known_paths.get(kind)?.get_str(&lookup, prints)?;
        let (key, print) = prints.get_index(idx)?;
        let waits_for_messages = self.messages_wanted && (print.msg_through().is_none() || print.msg_head().is_none());
        let needs_read = print.has_read_through_key()
            || self.needs_codex_prefix_replay(kind, path, print)
            || !print.has_newest_usage_key()
            || waits_for_messages
            || self.recover_messages && print.needs_message_recovery(self.min_date_ms);
        if needs_read || print.path_key_hash().as_ref() == Some(&key) {
            return None;
        }
        let saved_stamp = print.change_stamp()?;
        let metadata = crate::fsx::metadata(path).ok()?;
        let unchanged = metadata.is_file()
            && print.size() == Some(metadata.len())
            && print.mtime_ms() == Some(util::mtime_ms(&metadata))
            && crate::fsx::identity_and_change_stamp(path, &metadata).is_some_and(|((device, inode), stamp)| {
                stamp == saved_stamp && (!print.has_file_identity() || print.file_identity_eq_pair(device, inode))
            });
        unchanged.then(|| (key, util::mtime_ns(&metadata)))
    }

    pub fn settled_print_of(&self, kind: &str, path: &Path) -> Option<&PriorPrint> {
        let key = self.settled_key(kind, path)?;
        self.settled.get(kind)?.get(key)?;
        self.prior.get_hash(kind, key)
    }

    pub fn known_identity(&self, kind: &str, path: &Path) -> Option<(u64, u64)> {
        if let Some(identity) = self
            .settled_print_of(kind, path)
            .and_then(PriorPrint::file_identity_pair)
        {
            return Some(identity);
        }
        crate::fsx::identity(path)
    }

    pub fn unsettle(&mut self, kind: &str, path: &Path) {
        let Some(key) = self.settled_hits.get_mut(kind).and_then(|m| m.remove(path)) else {
            return;
        };
        if let Some(prints) = self.settled.get_mut(kind) {
            prints.remove(&key);
        }
        if let (Some(paths), Some(prints)) = (self.settled_paths.get_mut(kind), self.prior.kinds.get(kind)) {
            paths.remove_str(&util::filekey(kind, path), prints);
        }
    }

    pub fn note_root(&mut self, kind: &str, path: &Path, origin: &str) {
        self.root_origins
            .entry(kind.to_string())
            .or_default()
            .push((path.to_path_buf(), origin.to_string()));
    }

    pub fn signature_homes(&mut self, home: &Path) -> crate::discover::SignatureHomes {
        if self.signature.is_none() {
            let index = self.homes_index.clone();
            let known = crate::discover::known_homes(index.as_deref());
            let found = crate::discover::signature_homes_checked(home, &known, self.deadline());
            if found.limit.is_none() && !found.optional_limited {
                crate::discover::remember_homes(index.as_deref(), &found);
            }
            self.signature = Some(found);
        }
        self.signature.clone().unwrap_or_default()
    }

    pub(crate) fn root_account(&mut self, kind: &str, path: &Path, account: String) {
        self.root_accounts
            .insert((kind.to_string(), path.to_path_buf()), account);
    }

    pub fn count_root(&mut self, kind: &str, directory: &Path, paths: &[PathBuf]) {
        let mut count = 0usize;
        let mut newest = 0i64;
        for path in paths {
            if self.settled_key(kind, path).is_some() {
                continue;
            }
            count += 1;
            if let Ok(meta) = std::fs::metadata(path) {
                newest = newest.max(util::mtime_ms(&meta));
            }
            if let Ok(meta) = std::fs::metadata(format!("{}-wal", util::path_text(path))) {
                newest = newest.max(util::mtime_ms(&meta));
            }
        }
        let entry = self
            .root_counts
            .entry((kind.to_string(), directory.to_path_buf()))
            .or_insert((0, 0));
        entry.0 += count;
        entry.1 = entry.1.max(newest);
    }

    pub fn read_failure(&mut self, kind: &str, key: String) {
        if let Some(pending) = self.pending.get_mut(kind) {
            pending.remove(&key);
        }
        self.usage_skip_rechecks.remove(&key);
        self.read_failures.entry(kind.to_string()).or_default().insert(key);
        self.usage_partial.insert(kind.to_string());
    }

    pub fn unreadable_folder(&mut self, kind: &str, directory: &Path) {
        if crate::fsx::avoided(directory) || !crate::fsx::metadata(directory).is_ok_and(|meta| meta.is_dir()) {
            self.read_failure(kind, util::filekey(kind, directory));
            return;
        }
        self.unreadable_folders
            .entry(kind.to_string())
            .or_default()
            .insert(util::filekey(kind, directory));
        self.usage_partial.insert(kind.to_string());
    }

    pub fn root_failure(&mut self, kind: &str, path: &Path, state: &'static str, cause: &'static str) {
        self.root_failures
            .insert((kind.to_string(), path.to_path_buf()), (state, cause));
        self.usage_partial.insert(kind.to_string());
    }

    pub fn optional_search_cut(&mut self, kind: &str) {
        self.optional_search_limited.insert(kind.to_string());
    }

    pub fn search_limit(&mut self, kind: &str, read: usize, found: Option<usize>) {
        let entry = self.search_limits.entry(kind.to_string()).or_insert((read, found));
        entry.0 = entry.0.max(read);
        entry.1 = match (entry.1, found) {
            (Some(a), Some(b)) => Some(a.max(b)),
            _ => None,
        };
        self.discovery_truncated = true;
        self.usage_partial.insert(kind.to_string());
    }

    pub fn note_file(&mut self, kind: &str, path: &Path, deps: Option<&str>) -> Option<String> {
        self.note_file_as(kind, path, util::filekey(kind, path), deps)
    }

    pub fn note_file_as(&mut self, kind: &str, path: &Path, key: String, deps: Option<&str>) -> Option<String> {
        self.note_file_using(kind, path, key, deps, || util::fingerprint(path))
    }

    pub(crate) fn note_grok_file(&mut self, path: &Path, key: String, print: Print) -> Option<String> {
        self.note_file_using(crate::read::grok::KIND, path, key, None, || Some(print))
    }

    fn note_file_using(
        &mut self,
        kind: &str,
        path: &Path,
        key: String,
        deps: Option<&str>,
        fingerprint: impl FnOnce() -> Option<Print>,
    ) -> Option<String> {
        self.files_seen += 1;
        if self.files_seen > MAX_FILES {
            self.truncated = true;
            self.note_cut(kind, ScanLimit::Files, MAX_FILES as u64, self.files_seen as u64);
            return None;
        }
        let change_stamp = (kind == "codex")
            .then(|| crate::read::codex::settled_change_stamp(path))
            .flatten();
        let Some(mut current) = fingerprint() else {
            self.read_failure(kind, key);
            return None;
        };
        let plain_codex = crate::read::codex::is_plain(kind, path);
        if self.store_incremental && matches!(kind, "claude" | "codex" | "muse" | "omp" | "vibe") {
            current.path_key = Some(util::filekey(kind, path));
            current.change_stamp = change_stamp;
        }
        if current.path_key.is_some() || plain_codex {
            current.file_identity = crate::fsx::identity(path).map(|(device, inode)| format!("{device:x}:{inode:x}"));
        }
        if self.optional_roots.get(kind).is_some_and(|roots| {
            roots
                .iter()
                .any(|(root, real)| path.starts_with(root) || path.starts_with(real))
        }) {
            current.optional_root = Some(true);
        }
        if kind == "claude" {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            current.claude_name = Some(util::sha256_hex(name.as_bytes()));
            current.claude_mirror = Some(crate::read::claude::is_mirror(path));
        }
        if let Some(deps) = deps {
            current.tail = util::sha256_hex(format!("{}\n{}", current.tail, deps).as_bytes());
            current.tail_names_copies = true;
        }
        let prior = self.prior_print(kind, &key);
        let held_same = prior.is_some_and(|p| Self::holds_same_file(p, &current));
        let same = held_same && prior.is_some_and(|p| !p.session_rebound());
        let replay_prefix = prior.is_some_and(|print| self.needs_codex_prefix_replay(kind, path, print));
        let codex_unchanged = self.store_incremental
            && kind == "codex"
            && same
            && prior.is_some_and(|p| Self::codex_stamp_agrees(p, &current, plain_codex));
        let reread_codex = self.store_incremental
            && kind == "codex"
            && same
            && (!codex_unchanged || prior.is_some_and(|prior| prior.usage_skip_predates_classifier(kind)));
        let messages_unchanged = codex_unchanged
            && (!plain_codex
                || prior
                    .and_then(PriorPrint::change_stamp)
                    .is_some_and(|stamp| current.change_stamp == Some(stamp)));
        let message_floor = (messages_unchanged && self.messages_wanted)
            .then(|| prior.and_then(PriorPrint::msg_through))
            .flatten();
        if same && !replay_prefix && !reread_codex {
            current.append_state = self
                .prior
                .kinds
                .get(kind)
                .and_then(|m| prior.and_then(|p| m.append_state_json(p)));
        }
        let clock_known = prior.is_some_and(PriorPrint::has_newest_usage_key);
        let recheck_omp_skipped =
            kind == "omp" && same && prior.is_some_and(|p| p.usage_skip_predates_classifier(kind));
        let committed_resume = if same && resumable(kind) && !reread_codex {
            prior.and_then(|prior| {
                let through = prior.read_through()?;
                let state = prior.read_state_json();
                (state.get("aggregatePage") != Some(&Value::Bool(true))).then_some((through, state))
            })
        } else {
            None
        };
        let resume = if let Some((through, state)) = &committed_resume {
            if self.messages_wanted && prior.and_then(PriorPrint::msg_through).unwrap_or(0) < *through {
                None
            } else {
                Some((*through, state.clone()))
            }
        } else if recheck_omp_skipped {
            prior.and_then(|prior| {
                let through = prior.read_through()?;
                let state = prior.read_state_json();
                (state.get("ompLegacyRepair") == Some(&Value::Bool(true)) && through <= current.size)
                    .then_some((through, state))
            })
        } else {
            None
        };
        let settled_before_messages = prior.filter(|_| same).and_then(PriorPrint::pre_message_settled_slot);
        let aggregate_resume = prior.is_some_and(PriorPrint::has_read_through_key);
        let needs_checkpoint = current.path_key.is_some() && prior.is_some_and(|p| !p.has_path_key());
        let resuming = resume.is_some();
        let compressed = util::path_text(path).ends_with(".zst");
        if plain_codex {
            if same
                && !resuming
                && !replay_prefix
                && !reread_codex
                && let Some(prior) = prior
                && (!self.messages_wanted || prior.msg_head().is_some())
                && let Ok(mut file) = crate::fsx::open_regular(path)
            {
                crate::read::codex::restore_message_cursor(&mut file, prior, &mut current, true, self.deadline, None);
            }
        } else if kind == "grok" {
            if same && let Some(prior) = prior {
                current.msg_through = prior.msg_through();
                current.msg_head = prior.msg_head().map(|head| head.to_hex_string());
                current.grok_recheck = prior.grok_recheck();
                current.grok_messages_left = prior.grok_messages_left();
            }
        } else if let Some(prior) = prior
            && let Some(through) = prior.msg_through()
        {
            let holds = match (prior.msg_head(), prior.kept_place()) {
                (None, None) => same,
                (Some(proof), _) | (None, Some(KeptPlace { place: proof, .. })) if compressed => {
                    same && proof.eq_str(&current.head)
                }
                (Some(proof), _) if same => through <= current.size && proof.as_sha256().is_some(),
                _ => place_still_fits(path, prior, through),
            };
            if holds {
                current.msg_through = Some(through);
                if same || self.messages_wanted {
                    current.msg_head = prior.msg_head().map(CompactHash::to_hex_string);
                }
            }
        }
        if let Some(point) = committed_resume {
            self.committed_resume.insert((kind.to_string(), key.clone()), point);
        }
        if let Some(point) = resume {
            self.resume.insert((kind.to_string(), key.clone()), point);
        }
        if kind == "codex" {
            self.codex_plans.insert(
                key.clone(),
                CodexPlan {
                    held_same,
                    message_floor,
                    read_from: None,
                },
            );
        }
        let unsent = self.messages_wanted
            && settled_before_messages.is_none()
            && (current.msg_through.is_none() || current.msg_head.is_none());
        if recheck_omp_skipped {
            self.usage_skip_rechecks.insert(key.clone());
        }
        let recheck_grok = current.grok_recheck || (current.grok_messages_left && self.messages_wanted);
        let backfill = self.evidence_backfill(kind, &key);
        let unchanged = same
            && clock_known
            && !unsent
            && !resuming
            && !needs_checkpoint
            && !aggregate_resume
            && !recheck_omp_skipped
            && !replay_prefix
            && !reread_codex
            && !recheck_grok;
        current.evidence_only = unchanged && backfill;
        if current.evidence_only {
            current.settled_checked_slot = settled_before_messages;
        }
        self.pending
            .entry(kind.to_string())
            .or_default()
            .insert(key.clone(), current);
        if unchanged && !backfill { None } else { Some(key) }
    }

    pub(crate) fn restore_plain_codex_messages(
        &mut self,
        key: &str,
        file: &mut std::fs::File,
        verified: Option<&crate::read::fast_hash::DualXxh64>,
    ) -> Option<crate::read::fast_hash::DualXxh64> {
        let prior = self.prior.get("codex", key)?;
        let current = self.pending.get_mut("codex").and_then(|prints| prints.get_mut(key))?;
        crate::read::codex::restore_message_cursor(file, prior, current, false, self.deadline, verified)
    }

    pub(crate) fn save_plain_codex_messages(
        &mut self,
        key: &str,
        through: u64,
        prefix: util::CodexMessagePrefix,
        complete: bool,
        floor: Option<u64>,
    ) {
        if self.is_evidence_only("codex", key) {
            return;
        }
        self.msg_cursor.remove(&("codex".to_owned(), key.to_owned()));
        match floor {
            Some(floor) if prefix.end < floor => self.keep_prior_message_cursor(key),
            _ => self.set_pending("codex", key, |print| {
                print.set_codex_message_cursor(through.max(floor.unwrap_or(0)), prefix, complete);
            }),
        }
    }

    pub fn resume_point(&self, kind: &str, key: &str) -> (u64, Value) {
        self.resume
            .get(&(kind.to_string(), key.to_string()))
            .cloned()
            .unwrap_or((0, Value::Null))
    }

    pub fn cut_file(&mut self, kind: &str, key: &str, from: u64, through: u64, state: Value, path: &Path) -> bool {
        if self.is_evidence_only(kind, key) {
            if let Some(prints) = self.pending.get_mut(kind) {
                prints.remove(key);
            }
            if let Some(evidence) = self.evidence.as_mut() {
                evidence.forget_files(&HashSet::from([key.to_string()]));
            }
            return false;
        }
        if through <= from {
            return false;
        }
        if kind == "codex" {
            self.note_codex_read_from(key, from);
        }
        let Some(mut print) = self.pending.get_mut(kind).and_then(|m| m.remove(key)) else {
            return false;
        };
        self.carry_prior_flags(kind, key, &mut print, self.usage_skip_rechecks.contains(key));
        if print.usage_skipped == Some(true) || print.unread_usage == Some(true) {
            self.usage_partial.insert(kind.to_string());
        }
        if self.messages_wanted && !crate::read::codex::is_plain(kind, path) {
            if self.messages_cut {
                if let Some(last) = self.msg_cursor.remove(&(kind.to_owned(), key.to_owned())) {
                    print.msg_through = Some(last.saturating_add(1));
                    print.msg_head = None;
                }
            } else {
                self.msg_cursor.remove(&(kind.to_owned(), key.to_owned()));
                print.msg_through = Some(through.max(self.codex_message_floor(key).unwrap_or(0)));
                print.msg_head = None;
            }
        }
        print.progress = Some(ReadProgress {
            through: Some(through),
            from: (from > 0).then_some(from),
            state: Some(state),
            name: Some(util::display_name(path)),
            decoded: decoded_size(path),
        });
        self.insert_fresh(kind, key.to_string(), print);
        true
    }

    pub fn finish_resumed(&mut self, kind: &str, key: &str, from: u64) {
        if from == 0 {
            return;
        }
        if let Some(print) = self.fresh.get_mut(kind).and_then(|m| m.get_mut(key)) {
            print.progress = Some(ReadProgress {
                from: Some(from),
                ..ReadProgress::default()
            });
        }
    }

    pub fn sent_through(&mut self, kind: &str, key: &str, path: &Path, through: Option<u64>) {
        if !self.messages_wanted || self.is_evidence_only(kind, key) {
            return;
        }
        let Some((size, tail_names_copies)) = self
            .pending
            .get(kind)
            .and_then(|m| m.get(key))
            .map(|p| (p.size, p.tail_names_copies))
        else {
            return;
        };
        if self.messages_cut {
            let Some(offset) = self.msg_cursor.remove(&(kind.to_string(), key.to_string())) else {
                self.set_pending(kind, key, |print| {
                    if print.msg_through.is_none() {
                        print.msg_through = Some(0);
                    }
                    print.msg_head = None;
                });
                return;
            };
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(offset.saturating_add(1));
                print.msg_head = None;
            });
            return;
        }
        self.msg_cursor.remove(&(kind.to_string(), key.to_string()));
        let end = through.unwrap_or(size);
        let head = if util::path_text(path).ends_with(".zst") {
            util::head_digest(path, size)
        } else if tail_names_copies || end > size {
            util::place_digest(path, end)
        } else {
            util::head_digest(path, end)
        };
        self.set_pending(kind, key, |print| {
            print.msg_through = Some(end);
            print.msg_head = head;
        });
    }

    pub fn is_omp_skipped_recheck(&self, key: &str) -> bool {
        self.usage_skip_rechecks.contains(key)
    }

    pub fn cut_omp_legacy_repair(
        &mut self,
        key: &str,
        from: u64,
        through: u64,
        found_skipped: bool,
        recovered_offsets: &[u64],
        path: &Path,
    ) {
        self.drop_file_rows(&HashSet::from([key.to_string()]));
        self.usage_skip_rechecks.remove(key);
        self.unread_usage.remove(&("omp".to_string(), key.to_string()));
        self.usage_partial.insert("omp".to_string());
        if through <= from {
            return;
        }
        let Some(mut print) = self.pending.get_mut("omp").and_then(|m| m.remove(key)) else {
            return;
        };
        self.carry_prior_flags("omp", key, &mut print, true);
        print.usage_skipped = Some(true);
        print.omp_oversized_checked = false;
        print.progress = Some(ReadProgress {
            through: Some(through),
            from: (from > 0).then_some(from),
            state: Some(serde_json::json!({
                "ompLegacyRepair": true,
                "usageSkipped": found_skipped,
                "recoveredOffsets": recovered_offsets,
            })),
            name: Some(util::display_name(path)),
            decoded: None,
        });
        self.insert_fresh("omp", key.to_string(), print);
    }

    pub fn confirm_file(&mut self, kind: &str, key: &str) {
        let Some(pending) = self.pending.get_mut(kind).and_then(|m| m.remove(key)) else {
            return;
        };
        self.keep_confirmed(kind, key, pending);
    }

    fn carry_prior_flags(&self, kind: &str, key: &str, print: &mut Print, rechecked_skip: bool) {
        let Some(prior) = self.prior_print(kind, key) else {
            return;
        };
        let carries = if kind == "codex" {
            self.codex_plans.get(key).is_none_or(|plan| plan.read_from != Some(0))
        } else {
            let verified_append = print
                .progress
                .as_ref()
                .is_some_and(|progress| progress.from.is_some_and(|from| from > 0) && progress.through.is_none());
            util::same_prior_print(Some(prior), print) || verified_append
        };
        if !carries {
            return;
        }
        if !rechecked_skip && prior.usage_skipped() {
            print.usage_skipped = Some(true);
        }
        if !rechecked_skip && prior.omp_oversized_checked() {
            print.omp_oversized_checked = true;
        }
        if !rechecked_skip && prior.codex_oversized_checked() {
            print.codex_oversized_checked = true;
        }
        if prior.unread_usage() {
            print.unread_usage = Some(true);
        }
        if prior.estimated_clock() {
            print.estimated_clock = Some(true);
        }
    }

    fn keep_confirmed(&mut self, kind: &str, key: &str, mut pending: Print) {
        let rechecked_skip = self.usage_skip_rechecks.remove(key);
        self.carry_prior_flags(kind, key, &mut pending, rechecked_skip);
        if self.estimated_files.iter().any(|(k, f)| k == kind && f == key) {
            pending.estimated_clock = Some(true);
        }
        if pending.usage_skipped == Some(true) || pending.unread_usage == Some(true) {
            self.usage_partial.insert(kind.to_string());
        }
        self.insert_fresh(kind, key.to_string(), pending);
    }

    pub fn set_pending<F: FnOnce(&mut Print)>(&mut self, kind: &str, key: &str, change: F) {
        if let Some(print) = self.pending.get_mut(kind).and_then(|m| m.get_mut(key)) {
            change(print);
        }
    }

    pub fn reopen_file(&mut self, kind: &str, key: &str) {
        if let Some(old) = self.fresh.get_mut(kind).and_then(|prints| prints.remove(key)) {
            let sub = self.fresh_print_weight(kind, key, &old);
            self.output.sub_fresh_print(sub);
        }
        if let Some(prints) = self.pending.get_mut(kind) {
            prints.remove(key);
        }
        self.resume.remove(&(kind.to_string(), key.to_string()));
        self.committed_resume.remove(&(kind.to_string(), key.to_string()));
    }

    pub fn preserve_codex_prior_without_change_stamp(&mut self, key: &str) -> bool {
        let Some(prints) = self.prior.kinds.get("codex") else {
            return false;
        };
        let Some(prior) = prints.get_str(key) else {
            return false;
        };
        if prior.has_read_through_key() || !prior.read_state_json().is_null() {
            return false;
        }
        let mut value = prints.print_to_json(prior);
        let Some(object) = value.as_object_mut() else {
            return false;
        };
        if object.shift_remove("changeStamp").is_none() {
            return false;
        }
        let Some(print) = saved_codex_print_without_change_stamp(&value) else {
            return false;
        };
        self.reopen_file("codex", key);
        self.fresh
            .entry("codex".to_string())
            .or_default()
            .insert(key.to_string(), print);
        true
    }

    pub fn rebind_witnesses<'a>(&self, observed: &'a [RolloutHeader]) -> Vec<&'a RolloutHeader> {
        let Some(prints) = self.prior.kinds.get("codex").filter(|_| !observed.is_empty()) else {
            return Vec::new();
        };
        let mut by_seen: HashMap<(CompactHash, (u64, u64)), Vec<usize>> = HashMap::new();
        for (index, seen) in observed.iter().enumerate() {
            by_seen
                .entry((CompactHash::from_text(&seen.path_key), seen.identity))
                .or_default()
                .push(index);
        }
        let mut moved = vec![false; observed.len()];
        let mut remaining = observed.len();
        for (hash, prior) in prints.iter() {
            if remaining == 0 {
                break;
            }
            if let (Some(path_key), Some(identity)) = (prior.path_key_hash(), prior.file_identity_pair())
                && let Some(indices) = by_seen.get(&(path_key, identity))
            {
                for &index in indices {
                    if !moved[index] && !hash.eq_str(&observed[index].session) {
                        moved[index] = true;
                        remaining -= 1;
                    }
                }
            }
        }
        observed
            .iter()
            .enumerate()
            .filter_map(|(index, seen)| moved[index].then_some(seen))
            .collect()
    }

    pub fn keep_rebound_codex_sessions(&mut self, observed: &[RolloutHeader]) {
        let Some(prints) = self.prior.kinds.get("codex") else {
            return;
        };
        let fresh = self.fresh.get("codex");
        let settled = self.settled.get("codex");
        let window_start = self.min_date_ms.div_euclid(3_600_000) * 3_600_000;
        let fresh_hashes: HashSet<CompactHash> = fresh
            .into_iter()
            .flat_map(|confirmed| confirmed.keys().map(|key| CompactHash::from_text(key)))
            .collect();
        let mut holders: HashMap<(CompactHash, (u64, u64)), Vec<CompactHash>> = HashMap::new();
        for seen in observed {
            holders
                .entry((CompactHash::from_text(&seen.path_key), seen.identity))
                .or_default()
                .push(CompactHash::from_text(&seen.session));
        }
        for (key, print) in fresh.into_iter().flatten() {
            let identity = print.file_identity.as_deref().and_then(|text| {
                let (device, inode) = text.split_once(':')?;
                Some((
                    u64::from_str_radix(device, 16).ok()?,
                    u64::from_str_radix(inode, 16).ok()?,
                ))
            });
            if let (Some(path_key), Some(identity)) = (&print.path_key, identity) {
                holders
                    .entry((CompactHash::from_text(path_key), identity))
                    .or_default()
                    .push(CompactHash::from_text(key));
            }
        }
        for (hash, _) in settled.into_iter().flatten() {
            let Some(confirmed) = prints.get_hash(hash) else {
                continue;
            };
            if let (Some(path_key), Some(identity)) = (confirmed.path_key_hash(), confirmed.file_identity_pair()) {
                holders.entry((path_key, identity)).or_default().push(hash.clone());
            }
        }
        let mut marked: Vec<(String, Print)> = Vec::new();
        for (hash, prior) in prints.iter() {
            if settled.is_some_and(|confirmed| confirmed.contains_key(&hash))
                || !prior.newest_usage_ms().is_some_and(|at| at >= window_start)
                || fresh_hashes.contains(&hash)
            {
                continue;
            }
            let rewritten_in_place = || {
                let held = (prior.path_key_hash()?, prior.file_identity_pair()?);
                Some(holders.get(&held)?.iter().any(|session| session != &hash))
            };
            if !prior.session_rebound() && rewritten_in_place() != Some(true) {
                continue;
            }
            let Some(mut print) = saved_codex_print_without_change_stamp(&prints.print_to_json(prior)) else {
                continue;
            };
            print.path_key = None;
            print.append_state = None;
            print.progress = None;
            print.optional_root = None;
            print.session_rebound = true;
            marked.push((hash.to_hex_string(), print));
        }
        if !marked.is_empty() {
            self.fresh.entry("codex".to_string()).or_default().extend(marked);
        }
    }

    pub fn is_pending(&self, kind: &str, key: &str) -> bool {
        self.pending.get(kind).is_some_and(|m| m.contains_key(key))
    }

    pub fn keep_record(&mut self, key: Option<String>) -> bool {
        if let Some(capture) = self.capture.as_mut() {
            if let Some(key) = key {
                capture.insert(key);
            }
            return false;
        }
        match (&self.skip, key) {
            (Some(skip), Some(key)) => !skip.contains(&key),
            _ => true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        kind: &str,
        filekey: &str,
        model: &str,
        provider: Option<&str>,
        hour: &str,
        tokens: Tokens,
        cost: f64,
    ) {
        self.add_classed(kind, filekey, model, provider, hour, tokens, cost, 1, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_stamped(
        &mut self,
        kind: &str,
        filekey: &str,
        model: &str,
        hour: &str,
        tokens: Tokens,
        cost: f64,
        events: u64,
    ) -> bool {
        self.add_classed(kind, filekey, model, None, hour, tokens, cost, events, true)
    }

    fn add_row_with_hash(&mut self, hash: u64, key: RowKeyRef<'_>, delta: RowDelta) -> bool {
        let index = match self
            .rows
            .get(&hash)
            .and_then(|slot| slot.find(|idx| key.matches(&self.row_list[idx])))
        {
            Some(index) => index,
            None => {
                if self.row_list.len() >= delta.limit {
                    self.truncated = true;
                    self.row_cap = true;
                    return false;
                }
                let row = Row {
                    kind: key.kind.to_string(),
                    filekey: key.filekey.to_string(),
                    model: key.model.to_string(),
                    provider: (!key.provider.is_empty()).then(|| key.provider.to_string()),
                    hour: key.hour.to_string(),
                    session: key.session.map(str::to_string),
                    tokens: [0; 4],
                    cost: 0.0,
                    events: 0,
                    stamped: delta.stamped,
                };
                if self.counts_toward_output(key.kind, key.filekey) {
                    self.output.add_row(&row);
                }
                self.row_list.push(row);
                let idx = self.row_list.len() - 1;
                index_insert(&mut self.rows, hash, idx);
                idx
            }
        };
        let row = &mut self.row_list[index];
        for (slot, value) in row.tokens.iter_mut().zip(delta.tokens) {
            *slot += value;
        }
        row.cost += delta.cost;
        row.events += delta.events;
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_classed(
        &mut self,
        kind: &str,
        filekey: &str,
        model: &str,
        provider: Option<&str>,
        hour: &str,
        tokens: Tokens,
        cost: f64,
        events: u64,
        stamped: bool,
    ) -> bool {
        let key = RowKeyRef {
            kind,
            filekey,
            model,
            provider: provider.unwrap_or(""),
            hour,
            session: None,
            class: cost_class(cost, stamped),
        };
        let limit = if self.grok_atomic_rows {
            crate::read::grok::MAX_ATOMIC_ROWS
        } else {
            MAX_ROWS
        };
        self.add_row_with_hash(
            key.hash_u64(),
            key,
            RowDelta {
                tokens,
                cost,
                events,
                stamped,
                limit,
            },
        )
    }

    pub(crate) fn usage(&mut self, usage: &crate::evidence::Record<'_>) -> bool {
        if !self.usage_rows(usage) {
            return false;
        }
        self.note_record(usage);
        true
    }

    pub(crate) fn note_record(&mut self, usage: &crate::evidence::Record<'_>) {
        if usage.at >= self.min_date_ms
            && let Some(print) = self.print_of_mut(usage.kind, usage.filekey)
        {
            print.saw_in_window_evidence = true;
        }
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.note(usage, self.min_date_ms);
        }
    }

    pub(crate) fn keep_in_place(&mut self, filekey: &str) {
        if let Some(entries) = self.replaced.get_mut(crate::read::grok::KIND) {
            entries.remove(filekey);
        }
        for unit in &mut self.grok_moves {
            if let Some(at) = unit.retired.iter().position(|key| key == filekey) {
                unit.retired.remove(at);
                unit.fresh.push(filekey.to_string());
            }
        }
    }

    pub(crate) fn record_sessions(&mut self, kind: &str, filekey: &str, sessions: HashSet<String>) {
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.sessions(kind, filekey, sessions);
        }
    }

    pub(crate) fn record_evidence_held(&self, kind: &str, filekey: &str) -> bool {
        self.evidence
            .as_ref()
            .is_some_and(|evidence| evidence.holds(self, kind, filekey))
    }

    pub(crate) fn saw_records(&mut self, kind: &str, filekey: &str, ids: &[&str]) {
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.saw(kind, filekey, ids);
        }
    }

    pub(crate) fn rows_fit(&self, extra: usize) -> bool {
        let limit = |plain: usize| {
            if self.grok_atomic_rows {
                crate::read::grok::MAX_ATOMIC_ROWS
            } else {
                plain
            }
        };
        self.row_list.len().saturating_add(extra) <= limit(MAX_ROWS)
            && self.srow_list.len().saturating_add(extra) <= limit(MAX_SROWS)
    }

    pub(crate) fn usage_rows(&mut self, usage: &crate::evidence::Record<'_>) -> bool {
        if self.is_evidence_only(usage.kind, usage.filekey) {
            return true;
        }
        let events = usage.events;
        self.add_classed(
            usage.kind,
            usage.filekey,
            usage.model,
            usage.provider,
            usage.hour,
            usage.tokens,
            usage.cost,
            events,
            usage.stamped,
        ) && self.sadd_range_clock(
            usage.kind,
            usage.filekey,
            usage.session,
            usage.model,
            usage.provider,
            (usage.at, usage.at),
            usage.tokens,
            usage.cost,
            events,
            usage.clock == crate::evidence::Clock::Verified,
            usage.stamped,
        )
    }

    pub(crate) fn read_whole(&mut self, kind: &str, filekey: &str) {
        if let Some(print) = self.print_of_mut(kind, filekey) {
            print.read_evidence = true;
        }
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.read_whole(kind, filekey);
        }
    }

    pub(crate) fn read_exact(&mut self, kind: &str, filekey: &str) {
        if let Some(print) = self.print_of_mut(kind, filekey) {
            print.read_evidence = true;
        }
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.read_exact(kind, filekey);
        }
    }

    pub(crate) fn read_extend(&mut self, kind: &str, filekey: &str) {
        if let Some(print) = self.print_of_mut(kind, filekey) {
            print.read_evidence = true;
        }
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.read_extend(kind, filekey);
        }
    }

    fn evidence_backfill_hash(&self, kind: &str, key: &CompactHash, print: &PriorPrint) -> bool {
        self.evidence
            .as_ref()
            .is_some_and(|evidence| evidence.backfilling() && evidence.backfills_hash(kind, key, print))
    }

    pub(crate) fn evidence_backfill(&self, kind: &str, filekey: &str) -> bool {
        let Some(evidence) = self.evidence.as_ref() else {
            return false;
        };
        if !evidence.backfilling() {
            return false;
        }
        self.prior_print(kind, filekey)
            .is_some_and(|print| evidence.backfills(kind, filekey, print))
    }

    pub(crate) fn withheld(&self, kind: &str) -> bool {
        self.withheld_kinds.contains(kind)
    }

    pub(crate) fn withhold_kind(&mut self, kind: &str) {
        self.withheld_kinds.insert(kind.to_string());
        if kind == "cursor" {
            self.cursor_snapshot = None;
        }
        if let Some(removed) = self.fresh.remove(kind) {
            for (key, print) in removed {
                let sub = self.fresh_print_weight(kind, &key, &print);
                self.output.sub_fresh_print(sub);
            }
        }
        self.usage_partial.insert(kind.to_string());
        self.keep_confirmed_kind(kind);
        self.verified_clocks.retain(|(held, _), _| held != kind);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_many(
        &mut self,
        kind: &str,
        filekey: &str,
        model: &str,
        provider: Option<&str>,
        hour: &str,
        session: &str,
        tokens: Tokens,
        events: u64,
    ) -> bool {
        let key = RowKeyRef {
            kind,
            filekey,
            model,
            provider: provider.unwrap_or(""),
            hour,
            session: Some(session),
            class: 0,
        };
        self.add_row_with_hash(
            key.hash_u64(),
            key,
            RowDelta {
                tokens,
                cost: 0.0,
                events,
                stamped: false,
                limit: MAX_ROWS,
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sadd(
        &mut self,
        kind: &str,
        filekey: &str,
        session: Option<&str>,
        model: &str,
        provider: Option<&str>,
        epoch_ms: i64,
        tokens: Tokens,
        cost: f64,
    ) {
        self.sadd_range(
            kind,
            filekey,
            session,
            model,
            provider,
            (epoch_ms, epoch_ms),
            tokens,
            cost,
            1,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sadd_estimated(
        &mut self,
        kind: &str,
        filekey: &str,
        session: Option<&str>,
        model: &str,
        provider: Option<&str>,
        epoch_ms: i64,
        tokens: Tokens,
        cost: f64,
    ) {
        self.sadd_range_clock(
            kind,
            filekey,
            session,
            model,
            provider,
            (epoch_ms, epoch_ms),
            tokens,
            cost,
            1,
            false,
            false,
        );
    }

    pub fn note_unread_usage(&mut self, kind: &str, filekey: &str) {
        self.unread_usage.insert((kind.to_string(), filekey.to_string()));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sadd_range(
        &mut self,
        kind: &str,
        filekey: &str,
        session: Option<&str>,
        model: &str,
        provider: Option<&str>,
        span: (i64, i64),
        tokens: Tokens,
        cost: f64,
        events: u64,
    ) -> bool {
        self.sadd_range_clock(
            kind, filekey, session, model, provider, span, tokens, cost, events, true, false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sadd_stamped(
        &mut self,
        kind: &str,
        filekey: &str,
        session: Option<&str>,
        model: &str,
        epoch_ms: i64,
        tokens: Tokens,
        cost: f64,
        events: u64,
    ) -> bool {
        self.sadd_range_clock(
            kind,
            filekey,
            session,
            model,
            None,
            (epoch_ms, epoch_ms),
            tokens,
            cost,
            events,
            true,
            true,
        )
    }

    fn add_srow_with_hash(&mut self, hash: u64, key: SessionRowKeyRef<'_>, delta: SessionRowDelta) -> bool {
        let index = match self
            .srows
            .get(&hash)
            .and_then(|slot| slot.find(|idx| key.matches(&self.srow_list[idx])))
        {
            Some(index) => index,
            None => {
                if self.srow_list.len()
                    >= if self.grok_atomic_rows {
                        crate::read::grok::MAX_ATOMIC_ROWS
                    } else {
                        MAX_SROWS
                    }
                {
                    self.truncated = true;
                    return false;
                }
                let row = SessionRow {
                    kind: key.kind.to_string(),
                    filekey: key.filekey.to_string(),
                    session: key.session.to_string(),
                    model: key.model.to_string(),
                    provider: (!key.provider.is_empty()).then(|| key.provider.to_string()),
                    first: delta.span.0,
                    last: delta.span.1,
                    tokens: [0; 4],
                    cost: 0.0,
                    events: 0,
                    stamped: delta.stamped,
                };
                if self.counts_toward_output(key.kind, key.filekey) {
                    self.output.add_srow(&row, &mut self.sessions);
                }
                self.srow_list.push(row);
                let idx = self.srow_list.len() - 1;
                index_insert(&mut self.srows, hash, idx);
                idx
            }
        };
        let row = &mut self.srow_list[index];
        row.first = row.first.min(delta.span.0);
        row.last = row.last.max(delta.span.1);
        for (slot, value) in row.tokens.iter_mut().zip(delta.tokens) {
            *slot += value;
        }
        row.cost += delta.cost;
        row.events += delta.events;
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn sadd_range_clock(
        &mut self,
        kind: &str,
        filekey: &str,
        session: Option<&str>,
        model: &str,
        provider: Option<&str>,
        span: (i64, i64),
        tokens: Tokens,
        cost: f64,
        events: u64,
        verified: bool,
        stamped: bool,
    ) -> bool {
        let Some(session) = session.filter(|s| !s.is_empty()) else {
            return true;
        };
        if verified {
            let entry = self
                .verified_clocks
                .entry((kind.to_string(), filekey.to_string()))
                .or_insert(span.1);
            *entry = (*entry).max(span.1);
        } else {
            self.estimated_clocks.insert(kind.to_string());
            self.estimated_files.insert((kind.to_string(), filekey.to_string()));
        }
        let key = SessionRowKeyRef {
            kind,
            filekey,
            session,
            model,
            provider: provider.unwrap_or(""),
            class: cost_class(cost, stamped),
        };
        self.add_srow_with_hash(
            key.hash_u64(),
            key,
            SessionRowDelta {
                span,
                tokens,
                cost,
                events,
                stamped,
            },
        )
    }

    pub fn drop_file_rows(&mut self, keys: &HashSet<String>) {
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.forget_files(keys);
        }
        self.verified_clocks.retain(|(_, filekey), _| !keys.contains(filekey));
        self.estimated_files.retain(|(_, filekey)| !keys.contains(filekey));
        let rows: Vec<Row> = self.row_list.drain(..).filter(|r| !keys.contains(&r.filekey)).collect();
        let srows: Vec<SessionRow> = self
            .srow_list
            .drain(..)
            .filter(|r| !keys.contains(&r.filekey))
            .collect();
        self.rows.clear();
        self.srows.clear();
        self.output.reset_rows(&mut self.sessions);
        for row in rows {
            if self.counts_toward_output(&row.kind, &row.filekey) {
                self.output.add_row(&row);
            }
            let hash = RowKeyRef {
                kind: &row.kind,
                filekey: &row.filekey,
                model: &row.model,
                provider: row.provider.as_deref().unwrap_or(""),
                hour: &row.hour,
                session: row.session.as_deref(),
                class: cost_class(row.cost, row.stamped),
            }
            .hash_u64();
            self.row_list.push(row);
            index_insert(&mut self.rows, hash, self.row_list.len() - 1);
        }
        for row in srows {
            if self.counts_toward_output(&row.kind, &row.filekey) {
                self.output.add_srow(&row, &mut self.sessions);
            }
            let hash = SessionRowKeyRef {
                kind: &row.kind,
                filekey: &row.filekey,
                session: &row.session,
                model: &row.model,
                provider: row.provider.as_deref().unwrap_or(""),
                class: cost_class(row.cost, row.stamped),
            }
            .hash_u64();
            self.srow_list.push(row);
            index_insert(&mut self.srows, hash, self.srow_list.len() - 1);
        }
        self.messages.retain(|m| !keys.contains(&m.filekey));
    }

    pub fn keep_confirmed_kind(&mut self, kind: &str) {
        let confirmed = self.fresh.get(kind);
        let unconfirmed: HashSet<String> = self
            .row_list
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| r.filekey.clone())
            .chain(
                self.srow_list
                    .iter()
                    .filter(|r| r.kind == kind)
                    .map(|r| r.filekey.clone()),
            )
            .filter(|key| !confirmed.is_some_and(|prints| prints.contains_key(key)))
            .collect();
        if !unconfirmed.is_empty() {
            self.drop_file_rows(&unconfirmed);
        }
    }

    pub fn drop_kind(&mut self, kind: &str) {
        if let Some(evidence) = self.evidence.as_mut() {
            evidence.drop_kind(kind);
        }
        self.prior.kinds.remove(kind);
        self.settled.remove(kind);
        self.fresh.remove(kind);
        self.pending.remove(kind);
        self.settled_paths.remove(kind);
        self.known_paths.remove(kind);
        self.settled_hits.remove(kind);
        self.optional_roots.remove(kind);
        self.root_origins.remove(kind);
        self.root_counts.retain(|(k, _), _| k != kind);
        self.root_failures.retain(|(k, _), _| k != kind);
        self.absent_roots.retain(|(k, _)| k != kind);
        self.read_failures.remove(kind);
        self.unreadable_folders.remove(kind);
        self.unreadable_records.remove(kind);
        self.search_limits.remove(kind);
        self.verified_clocks.retain(|(k, _), _| k != kind);
        self.estimated_files.retain(|(k, _)| k != kind);
        self.unread_usage.retain(|(k, _)| k != kind);
        self.resume.retain(|(k, _), _| k != kind);
        self.committed_resume.retain(|(k, _), _| k != kind);
        self.rows.clear();
        self.rows.shrink_to_fit();
        self.srows.clear();
        self.srows.shrink_to_fit();
        self.replaced.remove(kind);
        if kind == "omp" {
            self.usage_skip_rechecks.clear();
        }
        if kind == "codex" {
            self.codex_plans.clear();
            self.codex_compressed_unread.clear();
            self.unreadable_logs.clear();
            self.no_session_logs.clear();
        }
    }

    pub fn note_session(&mut self, kind: &str, filekey: Option<&str>, raw_id: &str, cwd: Option<String>) {
        if filekey.is_some_and(|key| self.is_evidence_only(kind, key)) {
            return;
        }
        let (Some(key), Some(hash)) = (
            util::session_key(kind, Some(raw_id)),
            util::session_hash(kind, Some(raw_id)),
        ) else {
            return;
        };
        let entry = self.sessions.entry(key).or_insert_with(|| SessionEvidence {
            hash,
            cwd: None,
            t3: None,
            counted_wire: false,
        });
        if self.capture_cwd && entry.cwd.is_none() && cwd.is_some() {
            self.output.note_session_cwd(entry);
            entry.cwd = cwd;
        }
    }

    fn probe_wait(&self) -> std::time::Duration {
        std::time::Duration::from_secs(2).min(
            self.deadline()
                .saturating_duration_since(crate::clock::now())
                .max(std::time::Duration::from_millis(100)),
        )
    }

    pub fn reachable_dirs(&mut self, kind: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
        let wait = self.probe_wait();
        self.reachable(kind, crate::fsx::probe_dirs(dirs, wait))
    }

    pub fn gate_dirs(&mut self, kind: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
        let wait = self.probe_wait();
        let probes = crate::fsx::probe_dirs(dirs, wait);
        self.gate(kind, probes)
    }

    pub fn gate_files(&mut self, kind: &str, files: &[PathBuf]) -> Vec<PathBuf> {
        let wait = self.probe_wait();
        let probes = crate::fsx::probe_files(files, wait);
        self.gate(kind, probes)
    }

    fn gate(&mut self, kind: &str, probes: Vec<(PathBuf, crate::fsx::Probe)>) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for (path, probe) in probes {
            match probe {
                crate::fsx::Probe::Readable(_) => found.push(path),
                crate::fsx::Probe::Absent => {
                    self.absent_roots.insert((kind.to_string(), path.clone()));
                }
                crate::fsx::Probe::Failed { state, cause } => self.root_failure(kind, &path, state, cause),
            }
        }
        found
    }

    fn reachable(&mut self, kind: &str, probes: Vec<(PathBuf, crate::fsx::Probe)>) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for (path, probe) in probes {
            match probe {
                crate::fsx::Probe::Readable(real) => found.push(real),
                crate::fsx::Probe::Absent => {
                    self.absent_roots.insert((kind.to_string(), path.clone()));
                }
                crate::fsx::Probe::Failed { state, cause } => self.root_failure(kind, &path, state, cause),
            }
        }
        found
    }

    pub fn note_t3(&mut self, kind: &str, raw_id: &str, thread: &str, instance: &str) {
        let Some(key) = util::session_key(kind, Some(raw_id)) else {
            return;
        };
        if let Some(entry) = self.sessions.get_mut(&key) {
            entry.t3 = Some((thread.to_string(), instance.to_string()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn message(
        &mut self,
        kind: &str,
        filekey: &str,
        key: String,
        at: i64,
        session: Option<&str>,
        model: &str,
        provider: Option<&str>,
        tokens: Tokens,
        cost: f64,
        offset: Option<u64>,
    ) -> bool {
        if self.is_evidence_only(kind, filekey)
            || !self.messages_wanted
            || self.capture.is_some()
            || self
                .messages_before_ms
                .is_some_and(|end| at < self.min_date_ms || at >= end)
        {
            return false;
        }
        if self.messages.len() >= MAX_MESSAGES {
            self.messages_cut = true;
            return false;
        }
        self.messages.push(Message {
            kind: kind.to_string(),
            filekey: filekey.to_string(),
            key,
            at,
            session: session.map(str::to_string),
            model: model.to_string(),
            provider: provider.map(str::to_string),
            tokens,
            cost,
            offset,
            devin_cursor: None,
            zcode_rowid: None,
        });
        if let Some(offset) = offset {
            self.msg_cursor.insert((kind.to_string(), filekey.to_string()), offset);
        }
        true
    }

    pub const STORE_RESUME_LOOKBACK_SECS: i64 = 30 * 60;
    pub const STORE_RESUME_LOOKBACK_MS: i64 = Self::STORE_RESUME_LOOKBACK_SECS * 1000;

    pub fn store_message_mark(&self, kind: &str, key: &str) -> Option<(u64, bool)> {
        self.prior_print(kind, key)
            .and_then(|prior| prior.msg_through().map(|through| (through, prior.msg_head().is_some())))
    }

    pub fn store_messages_unsent(&self, kind: &str, key: &str) -> bool {
        self.messages_wanted
            && self.prior_print(kind, key).is_some_and(|prior| {
                prior.msg_through().is_none() || !prior.msg_head().is_some_and(|head| head.eq_str("store"))
            })
    }

    pub fn note_store_message_mark(&mut self, kind: &str, key: &str, mark: u64, complete: bool) {
        if self.messages_wanted && self.capture.is_none() {
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(mark);
                print.msg_head = complete.then(|| "store".to_string());
            });
        } else if !self.messages_wanted {
            self.carry_store_messages_dirty(kind, key);
        }
    }

    pub fn carry_store_messages_dirty(&mut self, kind: &str, key: &str) {
        if self.window_widened(kind, key) {
            return;
        }
        let kept = self.prior_print(kind, key).and_then(|prior| {
            let head = prior.msg_head().map(|_| "dirty".to_string());
            let rowid = if kind == "zcode" && head.is_none() {
                prior.zcode_msg_rowid()
            } else {
                None
            };
            prior.msg_through().map(|through| (through, head, rowid))
        });
        if let Some((through, head, rowid)) = kept {
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(through);
                print.msg_head = head;
                if kind == "zcode" {
                    print.zcode_msg_rowid = rowid;
                }
            });
        }
    }

    pub fn window_widened(&self, kind: &str, key: &str) -> bool {
        self.prior_print(kind, key)
            .and_then(PriorPrint::sqlite_min_date_ms)
            .is_some_and(|previous| previous > self.min_date_ms)
    }

    pub fn carry_store_messages_sent(&mut self, kind: &str, key: &str) {
        let kept = self.prior_print(kind, key).and_then(|prior| {
            let head = prior.msg_head().map(|head| head.to_hex_string());
            let rowid = if kind == "zcode" && head.is_none() {
                prior.zcode_msg_rowid()
            } else {
                None
            };
            prior.msg_through().map(|through| (through, head, rowid))
        });
        if let Some((through, head, rowid)) = kept {
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(through);
                print.msg_head = head;
                if kind == "zcode" {
                    print.zcode_msg_rowid = rowid;
                }
            });
        }
    }
}

#[derive(Clone, Copy)]
struct SettledWork {
    message_recovery: bool,
    backfill: bool,
    codex_prefix_replay: bool,
}

impl SettledWork {
    fn any(self) -> bool {
        self.message_recovery || self.backfill || self.codex_prefix_replay
    }

    fn must_read(self) -> bool {
        self.backfill || self.codex_prefix_replay
    }
}

fn settled_metadata_matches(path: &Path, print: &PriorPrint) -> bool {
    let Ok(metadata) = crate::fsx::metadata(path) else {
        return false;
    };
    metadata.is_file()
        && print.size() == Some(metadata.len())
        && print.mtime_ms() == Some(util::mtime_ms(&metadata))
        && crate::fsx::metadata_identity(path, &metadata)
            .is_some_and(|(device, inode)| print.file_identity_eq_pair(device, inode))
}

pub fn decoded_size(path: &Path) -> Option<u64> {
    if !util::path_text(path).ends_with(".zst") {
        return std::fs::metadata(path).ok().map(|m| m.len());
    }
    let mut header = [0u8; 18];
    let mut file = std::fs::File::open(path).ok()?;
    let mut read = 0;
    while read < header.len() {
        match std::io::Read::read(&mut file, &mut header[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return None,
        }
    }
    zstd::zstd_safe::get_frame_content_size(&header[..read]).ok().flatten()
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    #[test]
    fn a_search_that_ends_at_its_file_limit_names_the_limit_and_how_far_it_got() {
        let mut collector = Collector::new(0, 60.0, Map::new());
        let mut cap = FileCap::default();
        let mut admitted = 0;
        for index in 0..=MAX_FILES {
            let path = PathBuf::from(format!("/fixture/{index}.jsonl"));
            if !cap.admit(&mut collector, "omp", &path) {
                break;
            }
            admitted += 1;
        }
        assert_eq!(admitted, MAX_FILES);
        assert_eq!(
            collector.cuts["omp"],
            ScanCut {
                limit: ScanLimit::Files,
                of: MAX_FILES as u64,
                reached: MAX_FILES as u64 + 1,
                used_seconds: None,
            }
        );
    }

    #[test]
    fn a_hundred_thousand_paths_are_admitted_at_the_file_limit_the_answer_names() {
        let mut collector = Collector::new(0, 60.0, Map::new());
        let paths: Vec<PathBuf> = (0..100_000)
            .map(|index| PathBuf::from(format!("/fixture/{index}.jsonl")))
            .collect();
        let started = std::time::Instant::now();
        let _cap = FileCap::over(&mut collector, "omp", &paths);
        println!(
            "100,000 paths: {:?} ({} per path)",
            started.elapsed(),
            started.elapsed().as_nanos() / paths.len() as u128
        );
        assert!(collector.cuts["omp"].reached > MAX_FILES as u64);
        assert_eq!(collector.cuts["omp"].limit, ScanLimit::Files);
    }

    #[test]
    fn a_search_that_ends_at_its_time_limit_names_the_limit_and_how_far_it_got() {
        let _clock = crate::clock::VirtualClock::install();
        let mut collector = Collector::new(0, 3_600.0, Map::new());
        crate::clock::advance(std::time::Duration::from_secs(1_800));
        collector.note_cut_out_of_time("omp");
        assert_eq!(
            collector.cuts["omp"],
            ScanCut {
                limit: ScanLimit::Time,
                of: 60,
                reached: 30,
                used_seconds: Some(1_800),
            }
        );
    }

    #[test]
    fn the_time_limit_says_the_seconds_that_were_used() {
        let _clock = crate::clock::VirtualClock::install();
        let mut collector = Collector::new(0, 60.0, Map::new());
        crate::clock::advance(std::time::Duration::from_secs(12));
        collector.note_cut_out_of_time("omp");
        assert_eq!(collector.cuts["omp"].used_seconds, Some(12));
        let text = serde_json::to_string(&collector.cuts).expect("the cut is serialised");
        assert!(text.contains("\"usedSeconds\":12"), "{text}");
        assert!(text.contains("\"limit\":\"minutes\""), "{text}");
    }

    #[test]
    fn every_limit_names_itself_through_the_same_word() {
        let mut spelled = Vec::new();
        for limit in ScanLimit::ALL {
            spelled.push(limit.name());
            assert_eq!(ScanLimit::of_name(limit.name()), Some(limit));
        }
        assert_eq!(spelled, vec!["entries", "folders", "files", "minutes", "bytes"]);
    }

    #[test]
    fn the_first_limit_that_ends_a_search_is_the_one_the_answer_names() {
        let mut collector = Collector::new(0, 60.0, Map::new());
        collector.note_cut("omp", ScanLimit::Folders, 10_000, 10_000);
        collector.note_cut("omp", ScanLimit::Entries, 100_000, 100_000);
        assert_eq!(
            collector.cuts["omp"],
            ScanCut {
                limit: ScanLimit::Folders,
                of: 10_000,
                reached: 10_000,
                used_seconds: None,
            }
        );
        assert!(!collector.cuts.contains_key("grok"));
    }
}

#[cfg(test)]
mod row_index_tests {
    use super::*;

    #[test]
    fn row_and_srow_hash_collisions_never_merge_distinct_keys() {
        let mut collector = Collector::new(0, 30.0, Map::new());
        let row_hash = 0xdead_beef_u64;
        assert!(collector.add_row_with_hash(
            row_hash,
            RowKeyRef {
                kind: "omp",
                filekey: "file-a",
                model: "m1",
                provider: "p1",
                hour: "2026-12-22 05:00",
                session: None,
                class: 0,
            },
            RowDelta {
                tokens: [10, 1, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
                limit: MAX_ROWS,
            },
        ));
        assert!(collector.add_row_with_hash(
            row_hash,
            RowKeyRef {
                kind: "omp",
                filekey: "file-b",
                model: "m1",
                provider: "p1",
                hour: "2026-12-22 05:00",
                session: None,
                class: 0,
            },
            RowDelta {
                tokens: [20, 2, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
                limit: MAX_ROWS,
            },
        ));
        assert!(collector.add_row_with_hash(
            row_hash,
            RowKeyRef {
                kind: "omp",
                filekey: "file-a",
                model: "m1",
                provider: "p1",
                hour: "2026-12-22 05:00",
                session: None,
                class: 0,
            },
            RowDelta {
                tokens: [5, 1, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
                limit: MAX_ROWS,
            },
        ));
        assert!(collector.add_row_with_hash(
            row_hash,
            RowKeyRef {
                kind: "omp",
                filekey: "file-a",
                model: "m1",
                provider: "p1",
                hour: "2026-12-22 05:00",
                session: None,
                class: 1,
            },
            RowDelta {
                tokens: [30, 3, 0, 0],
                cost: 0.5,
                events: 1,
                stamped: false,
                limit: MAX_ROWS,
            },
        ));
        assert_eq!(collector.row_list.len(), 3);
        assert_eq!(collector.row_list[0].filekey, "file-a");
        assert_eq!(collector.row_list[0].tokens, [15, 2, 0, 0]);
        assert_eq!(collector.row_list[0].events, 2);
        assert_eq!(collector.row_list[1].filekey, "file-b");
        assert_eq!(collector.row_list[1].tokens, [20, 2, 0, 0]);
        assert_eq!(collector.row_list[2].filekey, "file-a");
        assert_eq!(collector.row_list[2].tokens, [30, 3, 0, 0]);

        let srow_hash = 0xcafe_babe_u64;
        assert!(collector.add_srow_with_hash(
            srow_hash,
            SessionRowKeyRef {
                kind: "omp",
                filekey: "file-a",
                session: "s1",
                model: "m1",
                provider: "p1",
                class: 0,
            },
            SessionRowDelta {
                span: (1000, 1000),
                tokens: [10, 1, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            },
        ));
        assert!(collector.add_srow_with_hash(
            srow_hash,
            SessionRowKeyRef {
                kind: "omp",
                filekey: "file-b",
                session: "s1",
                model: "m1",
                provider: "p1",
                class: 0,
            },
            SessionRowDelta {
                span: (2000, 2000),
                tokens: [25, 2, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            },
        ));
        assert!(collector.add_srow_with_hash(
            srow_hash,
            SessionRowKeyRef {
                kind: "omp",
                filekey: "file-a",
                session: "s1",
                model: "m1",
                provider: "p1",
                class: 0,
            },
            SessionRowDelta {
                span: (1500, 1500),
                tokens: [7, 1, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            },
        ));
        assert_eq!(collector.srow_list.len(), 2);
        assert_eq!(collector.srow_list[0].filekey, "file-a");
        assert_eq!(collector.srow_list[0].tokens, [17, 2, 0, 0]);
        assert_eq!(
            (collector.srow_list[0].first, collector.srow_list[0].last),
            (1000, 1500)
        );
        assert_eq!(collector.srow_list[1].filekey, "file-b");
        assert_eq!(collector.srow_list[1].tokens, [25, 2, 0, 0]);

        collector.drop_file_rows(&HashSet::from(["file-a".to_string()]));
        assert_eq!(collector.row_list.len(), 1);
        assert_eq!(collector.row_list[0].filekey, "file-b");
        assert_eq!(collector.srow_list.len(), 1);
        assert_eq!(collector.srow_list[0].filekey, "file-b");
        collector.add("omp", "file-b", "m1", Some("p1"), "2026-12-22 05:00", [4, 0, 0, 0], 0.0);
        assert_eq!(collector.row_list.len(), 1);
        assert_eq!(collector.row_list[0].tokens, [24, 2, 0, 0]);
    }
}
