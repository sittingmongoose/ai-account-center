//! One scan's state: fingerprints read and confirmed, hourly rows, session rows, caps and the
//! deadline. The Python helper's `Collector`, field for field.

use crate::prior::{CompactHash, CompactShaIndex, PriorKindMap, PriorPrint, PriorState, decode_sha256_hex};
use crate::util::{self, Print, ReadProgress};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MAX_FILES: usize = 20_000;
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ROWS: usize = 50_000;
pub const MAX_SROWS: usize = 50_000;
pub const MAX_CLAUDE_KEYS: usize = 100_000;
pub const MAX_MESSAGES: usize = 20_000;

/// Four token kinds in the helper's order: input, output, cache read, cache write.
pub type Tokens = [u64; 4];

#[derive(Clone, Debug)]
pub struct Row {
    pub kind: String,
    pub filekey: String,
    pub model: String,
    pub provider: Option<String>,
    pub hour: String,
    pub tokens: Tokens,
    pub cost: f64,
    pub events: u64,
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
}

type RowKey = (String, String, String, String, String, bool);
type SessionRowKey = (String, String, String, String, String, bool);

/// Identity evidence of one session (DESIGN 11.1a): its full hash and, when the log states one, its cwd.
#[derive(Clone, Debug, Default)]
pub struct SessionEvidence {
    pub hash: String,
    pub cwd: Option<String>,
    /// T3 Code's thread and provider instance for this session, from T3's own record (Cursor).
    pub t3: Option<(String, String)>,
}

/// One usage event for `messages[]` (history contract 1.4a).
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
    /// The reader's inclusive resume position. Kept off the wire.
    pub offset: Option<u64>,
}

pub struct Collector {
    pub min_date_ms: i64,
    deadline: Instant,
    pub budget: f64,
    pub now_ms: i64,
    pub prior: PriorState,
    pub fresh: BTreeMap<String, BTreeMap<String, Print>>,
    pub pending: BTreeMap<String, BTreeMap<String, Print>>,
    rows: HashMap<RowKey, usize>,
    pub row_list: Vec<Row>,
    srows: HashMap<SessionRowKey, usize>,
    pub srow_list: Vec<SessionRow>,
    pub truncated: bool,
    pub row_cap: bool,
    pub discovery_truncated: bool,
    pub wal_unread: bool,
    pub files_seen: usize,
    /// While Some, Claude and Codex parsers only collect record keys into it (T3 copy references).
    pub capture: Option<HashSet<String>>,
    /// While Some, records whose key it holds are not counted.
    pub skip: Option<HashSet<String>>,
    pub agy_unreadable: usize,
    pub codex_compressed_unread: HashSet<String>,
    pub usage_partial: HashSet<String>,
    pub read_failures: HashMap<String, BTreeSet<String>>,
    pub replaced_files: BTreeSet<String>,
    /// Discovery: each kind's roots with their origin, and files found per real root.
    pub root_origins: HashMap<String, Vec<(PathBuf, String)>>,
    pub root_counts: HashMap<(String, PathBuf), (usize, i64)>,
    /// Identity evidence per published session key.
    pub sessions: BTreeMap<String, SessionEvidence>,
    pub capture_cwd: bool,
    /// Per-message records, when the request asked for them.
    pub messages_wanted: bool,
    pub(crate) messages_before_ms: Option<i64>,
    pub messages: Vec<Message>,
    pub messages_cut: bool,
    /// Per (kind, filekey), the line offset of the last message actually emitted this scan. A
    /// message cap that cuts the answer stores this instead of the whole file, so the next scan
    /// sends the messages after it rather than the same first ones again (Astra/Sol L1).
    pub msg_cursor: HashMap<(String, String), u64>,
    /// Files an earlier call left part-read, unchanged since: (kind, filekey) -> (decoded offset to
    /// resume at, the reader's carry-over state). DESIGN 16.1.
    pub resume: HashMap<(String, String), (u64, Value)>,
    /// Compressed logs the decoder could not read this call: path and size, for naming.
    pub unreadable_logs: Vec<(PathBuf, u64)>,
    /// Codex logs with no valid session header this call: path and size, for naming
    /// ("partly read: no session id", RECHECK-BIG-1 M1). Never counted.
    pub no_session_logs: Vec<(PathBuf, u64)>,
    /// Tests only: log lines left before the scan counts as past its deadline.
    pub lines_left: Option<u64>,
    /// Records (Cursor runs, Devin replies) whose numbers could not be read, per kind.
    pub unreadable_records: HashMap<String, usize>,
    /// Kinds opened immutable while a write-ahead log held data (its rows wait there).
    pub kind_wal_unread: HashSet<String>,
    /// Cursor SDK run stores found; with any, presence does not report Cursor apart.
    pub run_stores: usize,
    pub cursor_incremental: bool,
    pub cursor_snapshot: Option<&'static str>,
    /// Roots (log folders, databases) that are there but could not be read (DESIGN 16.4,
    /// FIX-ROUND-BIG 4 and 9): (kind, path) -> (root state, cause). Never stat'ed again.
    pub root_failures: HashMap<(String, PathBuf), (&'static str, &'static str)>,
    /// Folders inside a root that exist but could not be listed, per kind (digests of their paths).
    pub unreadable_folders: HashMap<String, BTreeSet<String>>,
    /// Newest usage event per (kind, filekey) dated by a logged event, never by a file time
    /// (Antigravity's untimed step falls back to the database mtime: that is an estimate).
    pub verified_clocks: BTreeMap<(String, String), i64>,
    /// Kinds whose newest number was dated by a file-time estimate at least once this scan.
    pub estimated_clocks: HashSet<String>,
    /// Files holding at least one number dated by a file-time estimate this scan: the disclosure
    /// travels on their prints and survives an unchanged rescan.
    pub estimated_files: BTreeSet<(String, String)>,
    /// Usage-shaped records a reader could not decode: (kind, filekey). Carried on the print.
    pub unread_usage: BTreeSet<(String, String)>,
    /// A discovery bound that left roots unlooked-at, per kind: (what was read, how many were
    /// found, None when the search stopped before it could count them all). FIX-ROUND-BIG 6.
    pub search_limits: HashMap<String, (usize, Option<usize>)>,
    /// Network or FUSE mounts that did not answer their probe this scan.
    pub unanswered_mounts: usize,
    /// Roots their probe found absent: never touched again this scan (the report included).
    pub absent_roots: HashSet<(String, PathBuf)>,
    pub store_incremental: bool,
    /// Per kind, the folders only the optional experiment walk found this scan (each with its
    /// real path): files read under them are marked `optionalRoot` on their print.
    pub optional_roots: HashMap<String, Vec<(PathBuf, PathBuf)>>,
    settled_paths: HashMap<String, SettledPathIndex>,
    settled_slot: u64,
    /// Keys of settled files this scan confirmed without reading them, per kind, mapped to their
    /// checked slot. The underlying `PriorPrint` stays in `self.prior` without cloning (R4).
    pub settled: BTreeMap<String, BTreeMap<CompactHash, u64>>,
    /// Settled paths of copy-grouped kinds (Codex, Claude, Muse) the walk found: their copy groups
    /// are ranked with them before they stay settled (FINAL-NEON M1). kind -> (path -> print key).
    settled_hits: HashMap<String, HashMap<PathBuf, CompactHash>>,
    /// Folders whose whole listing was settled logs the last time they were listed, so the walk can
    /// stat one folder where it listed a folder and stat'ed every entry.
    seals: crate::seal::Seals,
    pub(crate) decoded: Option<crate::read::decoded::Cache>,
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

/// The owner and all readers use one ten-minute cadence.
pub const SETTLED_CHECK_MS: u64 = 10 * 60 * 1000;

pub fn settled_print(print: &Value, cutoff: i64) -> bool {
    print["pathKey"].is_string()
        && print["mtimeMs"].as_i64().is_some_and(|mtime| mtime < cutoff)
        && print["newestUsageMs"].as_i64().is_some_and(|usage| usage < cutoff)
        && print.get("readThrough").is_none()
        && print["usageSkipped"] != true
        // Undecodable usage-shaped records are re-checked every scan (FINAL-NEON H1).
        && print["unreadUsage"] != true
        // A half-paged file (msgThrough without msgHead) must finish sending its messages first.
        && !(print["msgThrough"].as_u64().is_some() && !print["msgHead"].is_string())
}

/// Kinds whose files are grouped as copies of one conversation or session before an owner is
/// read. A settled file of these kinds still takes part in that ranking.
pub fn copy_grouped(kind: &str) -> bool {
    matches!(kind, "codex" | "claude" | "muse")
}

/// Kinds whose reads resume where the deadline cut them (DESIGN 16.1): Codex, whose largest logs
/// are single-frame zstd streams of several GB.
pub fn resumable(kind: &str) -> bool {
    kind == "codex"
}

impl Collector {
    pub fn new(min_date_ms: i64, budget_seconds: f64, prior: Map<String, Value>) -> Collector {
        Self::with_prior(min_date_ms, budget_seconds, PriorState::from_map(&prior))
    }

    pub fn with_prior(min_date_ms: i64, budget_seconds: f64, prior: PriorState) -> Collector {
        let store_incremental = prior.store_incremental;
        let cursor_incremental = prior.cursor_incremental;
        let mut settled_paths: HashMap<String, SettledPathIndex> = HashMap::new();
        for (kind, cutoff) in &prior.settled_before {
            let Some(prints) = prior.kinds.get(kind) else {
                continue;
            };
            let mut by_path = SettledPathIndex {
                sha: CompactShaIndex::with_capacity(prints.len()),
                other: HashMap::new(),
            };
            for (idx, print) in prints.iter_indexed_prints() {
                if print.is_settled(*cutoff)
                    && let Some(path_key) = print.path_key_hash()
                {
                    match path_key {
                        CompactHash::Sha256(bytes) => {
                            by_path.sha.insert(&bytes, idx, |slot| prints.path_key_sha_at(slot));
                        }
                        CompactHash::Other(text) => {
                            by_path.other.insert(text, idx);
                        }
                    }
                }
            }
            if !by_path.is_empty() {
                settled_paths.insert(kind.clone(), by_path);
            }
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let settled_slot = prior.settled_slot.unwrap_or(now_ms as u64 / SETTLED_CHECK_MS);
        Collector {
            min_date_ms,
            deadline: Instant::now() + std::time::Duration::from_secs_f64(budget_seconds.max(0.0)),
            budget: budget_seconds,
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
            discovery_truncated: false,
            wal_unread: false,
            files_seen: 0,
            capture: None,
            skip: None,
            agy_unreadable: 0,
            codex_compressed_unread: HashSet::new(),
            usage_partial: HashSet::new(),
            optional_roots: HashMap::new(),
            read_failures: HashMap::new(),
            replaced_files: BTreeSet::new(),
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
            unreadable_logs: Vec::new(),
            no_session_logs: Vec::new(),
            lines_left: None,
            unreadable_records: HashMap::new(),
            kind_wal_unread: HashSet::new(),
            run_stores: 0,
            cursor_incremental,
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
            settled_slot,
            settled: BTreeMap::new(),
            settled_hits: HashMap::new(),
            seals: crate::seal::Seals::none(),
            decoded: None,
        }
    }

    pub fn expired(&self) -> bool {
        self.lines_left == Some(0) || Instant::now() >= self.deadline
    }

    /// Tests only: one more log line read (see `lines_left`).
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
        // Cache work is capped inside this deadline and charged to it: the scan always
        // stops at its requested deadline, so `spent` is never added back here.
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

    /// The owner already read this path through EOF and settled every measured hour.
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
        if print.settled_checked_slot() != Some(self.settled_slot) && !settled_metadata_matches(path, print) {
            if let Some(map) = self.settled_paths.get_mut(kind) {
                map.remove_str(&lookup, prints);
            }
            return false;
        }
        let mtime = print.mtime_ms().unwrap_or(0);
        self.confirm_settled(kind, root, path, key, mtime);
        true
    }

    /// A settled file this scan confirmed without reading it: its key leaves the write path with the
    /// slot it was confirmed in, and a copy-grouped kind ranks its copy group with it.
    fn confirm_settled(&mut self, kind: &str, root: &Path, path: &Path, key: CompactHash, mtime: i64) {
        if copy_grouped(kind) {
            self.settled_hits
                .entry(kind.to_owned())
                .or_default()
                .insert(path.to_owned(), key.clone());
        }
        self.settled
            .entry(kind.to_owned())
            .or_default()
            .insert(key, self.settled_slot);
        let count = self.root_counts.entry((kind.to_owned(), root.to_owned())).or_default();
        count.0 += 1;
        count.1 = count.1.max(mtime);
    }

    /// A path still settled for this store: its print's key and mtime, without touching the file.
    fn settled_print_entry(&self, kind: &str, path: &Path) -> Option<(CompactHash, i64)> {
        let lookup = util::filekey(kind, path);
        let prints = self.prior.kinds.get(kind)?;
        let idx = self.settled_paths.get(kind)?.get_str(&lookup, prints)?;
        let (key, print) = prints.get_index(idx)?;
        Some((key.clone(), print.mtime_ms().unwrap_or(0)))
    }

    /// Every file a seal names is still settled, and each still stands where its print says. Read
    /// once per confirmation slot: a log that grew since its hours settled is found here.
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

    /// A sealed folder, confirmed without a listing (`seal`): its whole listing was settled logs when
    /// it was sealed, its own stamp is the one taken then, and every file it names is still settled
    /// and unchanged. Returns the paths the walk's found list gains (a copy-grouped kind ranks its
    /// settled copies), or None when the folder must be listed as usual.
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
            // Some entry was added or removed, or the folder was replaced: list it again.
            Some(entry) if entry.stamp() != stamp => false,
            // Confirmed in this slot already: no file is stat'ed, as a settled file's own
            // confirmation stats none either.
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

    /// Take the durable seal index at `path` for this scan.
    pub fn open_seals(&mut self, path: &Path) {
        self.seals = crate::seal::Seals::load(path);
    }

    /// Write the seal index back when a seal changed this scan.
    pub fn save_seals(&mut self) {
        self.seals.save();
    }

    /// Every entry of this folder was a settled log and `stamp` came from the same listing: it is
    /// not listed again until that stamp changes or the confirmation slot moves.
    pub fn seal_folder(&mut self, kind: &str, folder: &Path, stamp: crate::seal::Stamp, files: &[Box<str>]) {
        let slot = self.settled_slot;
        self.seals.note(kind, folder, stamp, slot, files);
    }

    /// The folder was listed and is not sealed (or no longer is): its seal leaves the index.
    pub fn unseal_folder(&mut self, kind: &str, folder: &Path) {
        self.seals.forget(kind, folder);
    }

    /// The print key of a settled path this scan skipped, for copy-group ranking.
    pub fn settled_key(&self, kind: &str, path: &Path) -> Option<&CompactHash> {
        self.settled_hits.get(kind)?.get(path)
    }

    /// The settled print of a path this scan skipped.
    pub fn settled_print_of(&self, kind: &str, path: &Path) -> Option<&PriorPrint> {
        let key = self.settled_key(kind, path)?;
        self.settled.get(kind)?.get(key)?;
        self.prior.get_hash(kind, key)
    }

    /// A settled path's (device, inode) from its print, without touching the file; others by stat.
    pub fn known_identity(&self, kind: &str, path: &Path) -> Option<(u64, u64)> {
        if let Some(identity) = self
            .settled_print_of(kind, path)
            .and_then(PriorPrint::file_identity_pair)
        {
            return Some(identity);
        }
        crate::fsx::identity(path)
    }

    /// A settled path whose copy group must be read again (another copy outranks it, or its group
    /// holds an unsettled member): it leaves the settled set and is read like any other file.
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

    pub fn count_root(&mut self, kind: &str, directory: &Path, paths: &[PathBuf]) {
        // Settled paths were counted when the walk confirmed them.
        let paths: Vec<&PathBuf> = paths
            .iter()
            .filter(|path| self.settled_key(kind, path).is_none())
            .collect();
        let mut newest = 0i64;
        for path in &paths {
            if let Ok(meta) = std::fs::metadata(path) {
                newest = newest.max(util::mtime_ms(&meta));
            }
            // SQLite activity can live entirely in the WAL while the main file stays old.
            if let Ok(meta) = std::fs::metadata(format!("{}-wal", util::path_text(path))) {
                newest = newest.max(util::mtime_ms(&meta));
            }
        }
        let entry = self
            .root_counts
            .entry((kind.to_string(), directory.to_path_buf()))
            .or_insert((0, 0));
        entry.0 += paths.len();
        entry.1 = entry.1.max(newest);
    }

    /// A file that was found but could not be read: counted once, as failed, never also as found
    /// (FIX-ROUND-BIG 3).
    pub fn read_failure(&mut self, kind: &str, key: String) {
        if let Some(pending) = self.pending.get_mut(kind) {
            pending.remove(&key);
        }
        self.read_failures.entry(kind.to_string()).or_default().insert(key);
        self.usage_partial.insert(kind.to_string());
    }

    /// A folder inside a root that exists but cannot be listed: the kind is partial and says how
    /// many (FIX-ROUND-BIG 4). Its cached rows stay.
    pub fn unreadable_folder(&mut self, kind: &str, directory: &Path) {
        // Error paths can lose the entry's type (a failed stat, a raced file, a socket or a
        // SQLite sidecar). Count a folder only with evidence that it is one. Never re-probe
        // an avoided mount; unknown entries remain failures without a false folder claim.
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

    /// A root that is there but could not be read: named on the root, and the kind is partial.
    pub fn root_failure(&mut self, kind: &str, path: &Path, state: &'static str, cause: &'static str) {
        self.root_failures
            .insert((kind.to_string(), path.to_path_buf()), (state, cause));
        self.usage_partial.insert(kind.to_string());
    }

    /// A discovery bound cut this kind's search: `read` of `found` (None: more than could be
    /// counted). The kind is partial, so nothing it did not reach is dropped or taken over.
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

    /// The filekey when the file needs parsing (new or changed); None when unchanged, capped or
    /// unreadable. `deps` (a copy's references) is folded into the tail print.
    pub fn note_file(&mut self, kind: &str, path: &Path, deps: Option<&str>) -> Option<String> {
        self.note_file_as(kind, path, util::filekey(kind, path), deps)
    }

    /// `note_file` under a key that names the file's conversation or session rather than its path
    /// (FIX-ROUND-BIG 1): a copy anywhere, or the file moved, keeps the same rows.
    pub fn note_file_as(&mut self, kind: &str, path: &Path, key: String, deps: Option<&str>) -> Option<String> {
        self.files_seen += 1;
        if self.files_seen > MAX_FILES {
            self.truncated = true;
            return None;
        }
        let Some(mut current) = util::fingerprint(path) else {
            self.read_failure(kind, key);
            return None;
        };
        let plain_codex = crate::read::codex::is_plain(kind, path);
        if self.store_incremental && matches!(kind, "claude" | "codex" | "muse" | "omp" | "vibe") {
            current.path_key = Some(util::filekey(kind, path));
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
        }
        let prior = self.prior_print(kind, &key);
        let same = util::same_prior_print(prior, &current)
            && prior.is_none_or(|p| {
                !p.has_file_identity()
                    || current
                        .file_identity
                        .as_deref()
                        .is_some_and(|identity| p.file_identity_eq_str(identity))
            });
        if same {
            current.append_state = self
                .prior
                .kinds
                .get(kind)
                .and_then(|m| prior.and_then(|p| m.append_state_json(p)));
        }
        // Old fingerprints carry no usage clock. Read them once to establish one; keeping an
        // unchanged old print forever would keep both its usage and freshness unverified.
        let clock_known = prior.is_some_and(PriorPrint::has_newest_usage_key);
        // An unchanged file an earlier call left part-read is read on from where it stopped.
        let resume = if same && resumable(kind) {
            prior.and_then(|prior| {
                let through = prior.read_through()?;
                // A reply page can end before the aggregate read stopped. Re-read the rows
                // from the start so the unsent messages are visited too.
                if self.messages_wanted && prior.msg_through().unwrap_or(0) < through {
                    return None;
                }
                let state = prior.read_state_json();
                Some((through, state))
            })
        } else {
            None
        };
        let needs_checkpoint = current.path_key.is_some() && prior.is_some_and(|p| !p.has_path_key());
        let resuming = resume.is_some();
        let compressed = util::path_text(path).ends_with(".zst");
        // Messages already sent stay sent while the file only grew: its first sent bytes unchanged.
        // A compressed log's `msgThrough` is a decoded offset, so its head digest covers the
        // compressed file prefix and stands only while the compressed file itself is unchanged.
        if plain_codex {
            if same
                && !resuming
                && let Some(prior) = prior
                && (!self.messages_wanted || prior.msg_head().is_some())
                && let Ok(mut file) = crate::fsx::open_regular(path)
            {
                crate::read::codex::restore_message_cursor(&mut file, prior, &mut current, true, self.deadline);
            }
        } else if let Some(prior) = prior
            && let Some(through) = prior.msg_through()
        {
            if let Some(head) = prior.msg_head()
                && if compressed {
                    same && head.eq_str(&current.head)
                } else {
                    through <= current.size
                        && util::head_digest(path, through).is_some_and(|digest| head.eq_str(&digest))
                }
            {
                current.msg_through = Some(through);
                if same || self.messages_wanted {
                    current.msg_head = Some(head.to_hex_string());
                }
            } else if prior.msg_head().is_none() && same {
                // A message-capped send: its cursor is a decoded offset, which no raw head can
                // confirm. The unchanged fingerprint (size, mtime, tail) already proves the file
                // only grew, so the cursor is kept and the next scan reads on from it.
                current.msg_through = Some(through);
            }
        }
        if let Some(point) = resume {
            self.resume.insert((kind.to_string(), key.clone()), point);
        }
        // A file whose messages were not all sent yet (a cut answer, or prints from before messages
        // were asked for) is read again, even when it did not change. A capped send carries its
        // cursor with no head; a whole send carries both.
        let unsent = self.messages_wanted && (current.msg_through.is_none() || current.msg_head.is_none());
        self.pending
            .entry(kind.to_string())
            .or_default()
            .insert(key.clone(), current);
        if same && clock_known && !unsent && !resuming && !needs_checkpoint {
            None
        } else {
            Some(key)
        }
    }

    pub(crate) fn restore_plain_codex_messages(&mut self, key: &str, file: &mut std::fs::File) {
        let Some(prior) = self.prior.get("codex", key) else {
            return;
        };
        if let Some(current) = self.pending.get_mut("codex").and_then(|prints| prints.get_mut(key)) {
            crate::read::codex::restore_message_cursor(file, prior, current, false, self.deadline);
        }
    }

    pub(crate) fn save_plain_codex_messages(
        &mut self,
        key: &str,
        through: u64,
        prefix: util::CodexMessagePrefix,
        complete: bool,
    ) {
        self.msg_cursor.remove(&("codex".to_owned(), key.to_owned()));
        self.set_pending("codex", key, |print| {
            print.set_codex_message_cursor(through, prefix, complete);
        });
    }

    /// Where a resumed read of this file starts (0 for a whole read), and the state to restore.
    pub fn resume_point(&self, kind: &str, key: &str) -> (u64, Value) {
        self.resume
            .get(&(kind.to_string(), key.to_string()))
            .cloned()
            .unwrap_or((0, Value::Null))
    }

    /// The deadline cut a resumable read at `through` (after the last complete line), having
    /// started at `from`. With progress, the file's print records how far it got and its rows
    /// stay in the answer, so the next call reads on from there; without, the file stays unvisited
    /// and the server keeps what it had.
    pub fn cut_file(&mut self, kind: &str, key: &str, from: u64, through: u64, state: Value, path: &Path) {
        if through <= from {
            return;
        }
        let Some(mut print) = self.pending.get(kind).and_then(|m| m.get(key)).cloned() else {
            return;
        };
        if self.messages_wanted && !crate::read::codex::is_plain(kind, path) {
            if self.messages_cut {
                if let Some(last) = self.msg_cursor.remove(&(kind.to_owned(), key.to_owned())) {
                    print.msg_through = Some(last.saturating_add(1));
                    print.msg_head = None;
                }
            } else {
                self.msg_cursor.remove(&(kind.to_owned(), key.to_owned()));
                print.msg_through = Some(through);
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
        self.fresh
            .entry(kind.to_string())
            .or_default()
            .insert(key.to_string(), print);
    }

    /// A resumed read reached the end: its rows continue the earlier ones from `from`.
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

    /// After a whole read: this file's messages are sent through its end. `through` is the decoded
    /// end when the reader knows it (a compressed log's own byte size is not an offset into its
    /// messages, Wonder L5); otherwise the file's size, which is the same thing for a plain file.
    /// A message cap that cut the answer stores the last emitted line's offset and no head: the
    /// next scan reads on from there (Astra/Sol L1).
    pub fn sent_through(&mut self, kind: &str, key: &str, path: &Path, through: Option<u64>) {
        if !self.messages_wanted {
            return;
        }
        let Some(size) = self.pending.get(kind).and_then(|m| m.get(key)).map(|p| p.size) else {
            return;
        };
        if self.messages_cut {
            let Some(offset) = self.msg_cursor.remove(&(kind.to_string(), key.to_string())) else {
                // The cap was reached before this file emitted a message: keep it unsent with a
                // headless cursor (0 if it had none) so it cannot settle and look like a pre-66
                // print before its messages are sent.
                self.set_pending(kind, key, |print| {
                    if print.msg_through.is_none() {
                        print.msg_through = Some(0);
                    }
                    print.msg_head = None;
                });
                return;
            };
            // A capped send's cursor is a decoded offset, which no raw head can confirm; the
            // missing head is what tells the next scan to read on (Astra/Sol L1). One past the
            // last sent line's start: the parsers take a line at or after the cursor, so the line
            // that was sent is not sent again.
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(offset.saturating_add(1));
                print.msg_head = None;
            });
            return;
        }
        self.msg_cursor.remove(&(kind.to_string(), key.to_string()));
        let end = through.unwrap_or(size);
        let head_len = if util::path_text(path).ends_with(".zst") {
            size
        } else {
            end
        };
        let head = util::head_digest(path, head_len);
        self.set_pending(kind, key, |print| {
            print.msg_through = Some(end);
            print.msg_head = head;
        });
    }

    /// Mark a fully parsed file fresh; truncated files stay unconfirmed.
    pub fn confirm_file(&mut self, kind: &str, key: &str) {
        let Some(mut pending) = self.pending.get(kind).and_then(|m| m.get(key)).cloned() else {
            return;
        };
        if let Some(prior) = self.prior_print(kind, key)
            && util::same_prior_print(Some(prior), &pending)
        {
            if prior.usage_skipped() {
                pending.usage_skipped = Some(true);
            }
            if prior.unread_usage() {
                pending.unread_usage = Some(true);
            }
            if prior.estimated_clock() {
                pending.estimated_clock = Some(true);
            }
        }
        if self.estimated_files.iter().any(|(k, f)| k == kind && f == key) {
            pending.estimated_clock = Some(true);
        }
        if pending.usage_skipped == Some(true) || pending.unread_usage == Some(true) {
            self.usage_partial.insert(kind.to_string());
        }
        self.fresh
            .entry(kind.to_string())
            .or_default()
            .insert(key.to_string(), pending);
    }

    pub fn set_pending<F: FnOnce(&mut Print)>(&mut self, kind: &str, key: &str, change: F) {
        if let Some(print) = self.pending.get_mut(kind).and_then(|m| m.get_mut(key)) {
            change(print);
        }
    }

    pub fn is_pending(&self, kind: &str, key: &str) -> bool {
        self.pending.get(kind).is_some_and(|m| m.contains_key(key))
    }

    /// False when the record is captured as a key or is a known copy.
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
        let key = (
            kind.to_string(),
            filekey.to_string(),
            model.to_string(),
            provider.unwrap_or("").to_string(),
            hour.to_string(),
            cost > 0.0,
        );
        let index = match self.rows.get(&key) {
            Some(index) => *index,
            None => {
                if self.row_list.len() >= MAX_ROWS {
                    self.truncated = true;
                    self.row_cap = true;
                    return;
                }
                self.row_list.push(Row {
                    kind: kind.to_string(),
                    filekey: filekey.to_string(),
                    model: model.to_string(),
                    provider: provider.filter(|p| !p.is_empty()).map(str::to_string),
                    hour: hour.to_string(),
                    tokens: [0; 4],
                    cost: 0.0,
                    events: 0,
                });
                self.rows.insert(key, self.row_list.len() - 1);
                self.row_list.len() - 1
            }
        };
        let row = &mut self.row_list[index];
        for (slot, value) in row.tokens.iter_mut().zip(tokens) {
            *slot += value;
        }
        row.cost += cost;
        row.events += 1;
    }

    /// Add `events` usage events at once (zcode's grouped SQL rows).
    #[allow(clippy::too_many_arguments)]
    pub fn add_many(
        &mut self,
        kind: &str,
        filekey: &str,
        model: &str,
        provider: Option<&str>,
        hour: &str,
        tokens: Tokens,
        events: u64,
    ) -> bool {
        let key = (
            kind.to_string(),
            filekey.to_string(),
            model.to_string(),
            provider.unwrap_or("").to_string(),
            hour.to_string(),
            false,
        );
        let index = match self.rows.get(&key) {
            Some(index) => *index,
            None => {
                if self.row_list.len() >= MAX_ROWS {
                    self.truncated = true;
                    self.row_cap = true;
                    return false;
                }
                self.row_list.push(Row {
                    kind: kind.to_string(),
                    filekey: filekey.to_string(),
                    model: model.to_string(),
                    provider: provider.filter(|p| !p.is_empty()).map(str::to_string),
                    hour: hour.to_string(),
                    tokens: [0; 4],
                    cost: 0.0,
                    events: 0,
                });
                self.rows.insert(key, self.row_list.len() - 1);
                self.row_list.len() - 1
            }
        };
        let row = &mut self.row_list[index];
        for (slot, value) in row.tokens.iter_mut().zip(tokens) {
            *slot += value;
        }
        row.events += events;
        true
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

    /// `sadd` for a date the reader had to estimate from the file's time: the session row still
    /// carries the number, but the date never enters the measured freshness clock.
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
        );
    }

    /// A usage-shaped record the reader could not decode: its tokens are unmeasured until a later
    /// scan reads it. The evidence travels on the file's print.
    pub fn note_unread_usage(&mut self, kind: &str, filekey: &str) {
        self.unread_usage.insert((kind.to_string(), filekey.to_string()));
    }

    /// One session aggregate per session, model, route and logged-cost split. False when capped.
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
            kind, filekey, session, model, provider, span, tokens, cost, events, true,
        )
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
        let key = (
            kind.to_string(),
            filekey.to_string(),
            session.to_string(),
            model.to_string(),
            provider.unwrap_or("").to_string(),
            cost > 0.0,
        );
        let index = match self.srows.get(&key) {
            Some(index) => *index,
            None => {
                if self.srow_list.len() >= MAX_SROWS {
                    self.truncated = true;
                    return false;
                }
                self.srow_list.push(SessionRow {
                    kind: kind.to_string(),
                    filekey: filekey.to_string(),
                    session: session.to_string(),
                    model: model.to_string(),
                    provider: provider.filter(|p| !p.is_empty()).map(str::to_string),
                    first: span.0,
                    last: span.1,
                    tokens: [0; 4],
                    cost: 0.0,
                    events: 0,
                });
                self.srows.insert(key, self.srow_list.len() - 1);
                self.srow_list.len() - 1
            }
        };
        let row = &mut self.srow_list[index];
        row.first = row.first.min(span.0);
        row.last = row.last.max(span.1);
        for (slot, value) in row.tokens.iter_mut().zip(tokens) {
            *slot += value;
        }
        row.cost += cost;
        row.events += events;
        true
    }

    /// Drop every row and session row of one file (a failed or discarded read).
    pub fn drop_file_rows(&mut self, keys: &HashSet<String>) {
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
        for row in rows {
            let key = (
                row.kind.clone(),
                row.filekey.clone(),
                row.model.clone(),
                row.provider.clone().unwrap_or_default(),
                row.hour.clone(),
                row.cost > 0.0,
            );
            self.row_list.push(row);
            self.rows.insert(key, self.row_list.len() - 1);
        }
        for row in srows {
            let key = (
                row.kind.clone(),
                row.filekey.clone(),
                row.session.clone(),
                row.model.clone(),
                row.provider.clone().unwrap_or_default(),
                row.cost > 0.0,
            );
            self.srow_list.push(row);
            self.srows.insert(key, self.srow_list.len() - 1);
        }
        self.messages.retain(|m| !keys.contains(&m.filekey));
    }

    /// Keep only rows of confirmed files for `kind` (called before dropping `kind`'s state).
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

    /// Release all per-kind collector state once `kind`'s response section and discovery are finalized (R4).
    pub fn drop_kind(&mut self, kind: &str) {
        self.prior.kinds.remove(kind);
        self.settled.remove(kind);
        self.fresh.remove(kind);
        self.pending.remove(kind);
        self.settled_paths.remove(kind);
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
        self.rows.clear();
        self.rows.shrink_to_fit();
        self.srows.clear();
        self.srows.shrink_to_fit();
        if kind == "claude" {
            self.replaced_files.clear();
        }
        if kind == "codex" {
            self.codex_compressed_unread.clear();
            self.unreadable_logs.clear();
            self.no_session_logs.clear();
        }
    }

    /// Record a session's identity evidence (full hash, cwd with home as ~).
    pub fn note_session(&mut self, kind: &str, raw_id: &str, cwd: Option<String>) {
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
        });
        if self.capture_cwd && entry.cwd.is_none() {
            entry.cwd = cwd;
        }
    }

    fn probe_wait(&self) -> std::time::Duration {
        std::time::Duration::from_secs(2).min(
            self.deadline()
                .saturating_duration_since(Instant::now())
                .max(std::time::Duration::from_millis(100)),
        )
    }

    /// A kind's log folders with each probed first (DESIGN 16.4, FIX-ROUND-BIG 4 and 9): the real
    /// paths of those that answer; one that is there but cannot be listed, or does not answer
    /// within 2 s, is recorded on its root (and the kind is partial), never read.
    pub fn reachable_dirs(&mut self, kind: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
        let wait = self.probe_wait();
        self.reachable(kind, crate::fsx::probe_dirs(dirs, wait))
    }

    /// The given paths (not their real paths) whose probe answered: folders.
    pub fn gate_dirs(&mut self, kind: &str, dirs: &[PathBuf]) -> Vec<PathBuf> {
        let wait = self.probe_wait();
        let probes = crate::fsx::probe_dirs(dirs, wait);
        self.gate(kind, probes)
    }

    /// The given paths (not their real paths) whose probe answered: database files.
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

    /// T3 Code's thread for a session, from T3's own provider-thread record (`t3_native_ref`).
    pub fn note_t3(&mut self, kind: &str, raw_id: &str, thread: &str, instance: &str) {
        let Some(key) = util::session_key(kind, Some(raw_id)) else {
            return;
        };
        if let Some(entry) = self.sessions.get_mut(&key) {
            entry.t3 = Some((thread.to_string(), instance.to_string()));
        }
    }

    /// One usage event as a per-message record, past the file's `msgThrough` offset only.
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
        if !self.messages_wanted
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
        });
        // Only a message that was really sent moves the cursor: a message the cap dropped is
        // read again next scan (Astra/Sol L1).
        if let Some(offset) = offset {
            self.msg_cursor.insert((kind.to_string(), filekey.to_string()), offset);
        }
        true
    }

    /// Bounded lookback on a completed changed-store resume so overlapping turns, streaming
    /// replies, and late Antigravity step updates stamped slightly before the shared watermark
    /// still emit as messages (the Store deduplicates repeats by key).
    pub const STORE_RESUME_LOOKBACK_SECS: i64 = 30 * 60;
    pub const STORE_RESUME_LOOKBACK_MS: i64 = Self::STORE_RESUME_LOOKBACK_SECS * 1000;

    /// A whole-store reader's resume mark from its prior print: the ordering value (the last
    /// sent row's time, in the reader's own unit) its next send starts from, and whether a
    /// prior completed send stands (`"store"` or `"dirty"` — both use the bounded lookback
    /// window; a cap-cut send has no head and resumes exact/inclusive at the mark). None
    /// before the first send.
    pub fn store_message_mark(&self, kind: &str, key: &str) -> Option<(u64, bool)> {
        self.prior_print(kind, key)
            .and_then(|prior| prior.msg_through().map(|through| (through, prior.msg_head().is_some())))
    }

    /// Whether a whole-store reader's messages still owe a send: messages are asked for, an
    /// earlier read fingerprinted the store, and that print recorded no send, a cap-cut send
    /// (headless), or a changed `messages: false` read (`"dirty"`). Such a store is read again
    /// even when it did not change, and the send resumes from the mark.
    pub fn store_messages_unsent(&self, kind: &str, key: &str) -> bool {
        self.messages_wanted
            && self.prior_print(kind, key).is_some_and(|prior| {
                prior.msg_through().is_none() || !prior.msg_head().is_some_and(|head| head.eq_str("store"))
            })
    }

    /// Record a whole-store send's resume mark on its pending print. A complete send also
    /// records `"store"`; a cap-cut send keeps the mark alone, so the next scan reads the
    /// store again and continues exact/inclusive from the mark. On a changed `messages: false`
    /// read, keep the prior mark as `"dirty"` (or headless if cap-cut) so the next
    /// `messages: true` scan sends only the new/lookback rows instead of re-sending the whole
    /// window.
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

    /// Preserve an earlier whole-store send's mark across a changed `messages: false` read:
    /// a completed `"store"` head becomes `"dirty"` so the next `messages: true` scan visits
    /// the store with bounded lookback; a headless cap-cut mark stays headless.
    pub fn carry_store_messages_dirty(&mut self, kind: &str, key: &str) {
        let kept = self.prior_print(kind, key).and_then(|prior| {
            prior
                .msg_through()
                .map(|through| (through, prior.msg_head().map(|_| "dirty".to_string())))
        });
        if let Some((through, head)) = kept {
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(through);
                print.msg_head = head;
            });
        }
    }

    /// Keep an earlier send's mark on an unchanged store's new print, so confirming the store
    /// as it stands does not forget where its messages got to. Call only on the unchanged
    /// path: a changed store's new rows have sent nothing yet.
    pub fn carry_store_messages_sent(&mut self, kind: &str, key: &str) {
        let kept = self.prior_print(kind, key).and_then(|prior| {
            prior
                .msg_through()
                .map(|through| (through, prior.msg_head().map(|head| head.to_hex_string())))
        });
        if let Some((through, head)) = kept {
            self.set_pending(kind, key, |print| {
                print.msg_through = Some(through);
                print.msg_head = head;
            });
        }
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

/// A compressed log's decoded size when its first frame header states it (Codex's do); for a plain
/// file, its size.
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
