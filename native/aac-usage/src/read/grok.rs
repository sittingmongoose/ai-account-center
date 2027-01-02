use crate::collector::{self, Collector, MAX_MESSAGES, MAX_ROWS, MAX_SROWS, ScanLimit, Tokens};
use crate::discover::{self, Env};
use crate::evidence::{Clock, Record};
use crate::fsx;
use crate::prior::CompactHash;
use crate::protocol::{AggregateCursor, AggregateKey};
use crate::util::{self, ReadProgress};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

mod ownership;

pub(crate) use ownership::OwnershipMove;

pub const KIND: &str = "grok";
pub(crate) const MAX_ATOMIC_ROWS: usize = 200_000;
const MAX_USAGE_BYTES: u64 = 32 << 20;
const MAX_SIDE_BYTES: u64 = 64 << 10;
const TICKS_PER_USD: f64 = 1e10;
const FORK_MARK: &str = "grok-fork";
pub const LEGACY_HOURS_PROOF: &str = "grokLegacyHours";
pub const UNALLOCATED_MODEL: &str = "aac-unallocated-cost";
pub const MAX_PASS_FILES: usize = 20_000;
pub const MAX_PASS_BYTES: u64 = 1 << 30;
const TOTAL_FIELDS: [&str; 5] = [
    "inputTokens",
    "outputTokens",
    "cachedReadTokens",
    "cacheCreationTokens",
    "reasoningTokens",
];

#[derive(Default)]
pub struct LegacyHours(BTreeMap<(String, String, bool), [u64; 6]>);

impl LegacyHours {
    pub fn push(&mut self, hour: &str, model: &str, tokens: [u64; 4], events: u64, cost: f64, known: bool) {
        let cost = if known {
            (cost * TICKS_PER_USD).round() as u64
        } else {
            0
        };
        if tokens == [0; 4] && cost == 0 {
            return;
        }
        let [input, output, creation, read] = tokens;
        let total = self.0.entry((hour.into(), model.into(), known)).or_default();
        for (total, value) in total.iter_mut().zip([input, output, creation, read, events, cost]) {
            *total = total.saturating_add(value);
        }
    }

    pub fn digest(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"aac-grok-legacy-hours-v1");
        for ((hour, model, known), totals) in &self.0 {
            for text in [hour, model] {
                hash.update((text.len() as u64).to_le_bytes());
                hash.update(text);
            }
            hash.update([u8::from(*known)]);
            for total in totals {
                hash.update(total.to_le_bytes());
            }
        }
        CompactHash::Sha256(hash.finalize().into()).to_hex_string()
    }
}

struct Session {
    usage: PathBuf,
    dir: PathBuf,
    id: String,
    fork_of: Option<String>,
    mark_known: bool,
    listed: bool,
    revision: Option<FileRevision>,
    workspace_revision: Result<Option<FileRevision>, ()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileRevision {
    size: u64,
    modified_ns: u128,
    identity: (u64, u64),
    changed_ns: i128,
}

#[cfg(feature = "test-seams")]
mod fixture {
    use super::*;
    use std::cell::RefCell;

    #[derive(Clone, Default)]
    pub(super) struct Settings {
        pub(super) deadline_after_files: Option<usize>,
        pub(super) same_tick: Option<(PathBuf, SystemTime)>,
    }

    thread_local! {
        pub(super) static SETTINGS: RefCell<Settings> = const { RefCell::new(Settings { deadline_after_files: None, same_tick: None }) };
    }

    pub fn with_scan_fixture<R>(
        deadline_after_files: Option<usize>,
        same_tick: Option<&Path>,
        run: impl FnOnce() -> R,
    ) -> R {
        struct Restore(Option<Settings>);
        impl Drop for Restore {
            fn drop(&mut self) {
                if let Some(saved) = self.0.take() {
                    SETTINGS.with(|cell| cell.replace(saved));
                }
            }
        }

        let _restore = Restore(Some(SETTINGS.with(|cell| cell.borrow().clone())));
        SETTINGS.with(|cell| {
            cell.replace(Settings {
                deadline_after_files,
                same_tick: same_tick.map(|path| (path.to_path_buf(), SystemTime::now())),
            });
        });
        run()
    }
}

#[cfg(feature = "test-seams")]
pub use fixture::with_scan_fixture;

impl FileRevision {
    fn of(meta: &std::fs::Metadata, stamp: Option<((u64, u64), i128)>) -> Self {
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_nanos());
        let (identity, changed_ns) = stamp.unwrap_or_default();
        Self {
            size: meta.len(),
            modified_ns,
            identity,
            changed_ns,
        }
    }

    fn mtime_ms(self) -> i64 {
        i64::try_from(self.modified_ns / 1_000_000).unwrap_or(i64::MAX)
    }

    fn from_opened(file: &std::fs::File, metadata: &std::fs::Metadata) -> Self {
        let stamp = fsx::opened_identity(file, metadata).zip(fsx::opened_change_time_ns(file, metadata));
        Self::of(metadata, stamp)
    }

    fn visible_at(self, path: &Path) -> Self {
        #[cfg(feature = "test-seams")]
        if let Some(stamp) = fixture::SETTINGS.with(|cell| {
            let settings = cell.borrow();
            let (target, at) = settings.same_tick.as_ref()?;
            if target != path {
                return None;
            }
            at.duration_since(SystemTime::UNIX_EPOCH).ok()
        }) {
            let modified_ns = stamp.as_nanos();
            return Self {
                modified_ns,
                changed_ns: modified_ns as i128,
                ..self
            };
        }
        let _ = path;
        self
    }

    fn settled(self, observed: SystemTime) -> bool {
        if self.identity == (0, 0) || self.changed_ns <= 0 {
            return false;
        }
        let Some(written) = epoch_time(self.modified_ns) else {
            return false;
        };
        let Some(changed) = epoch_time(self.changed_ns.unsigned_abs()) else {
            return false;
        };
        util::WriteTime::at_stamps(written, observed, Some(changed)) == util::WriteTime::Settled
    }

    fn write(self, stamp: &mut String) {
        let Self {
            size,
            modified_ns,
            identity: (device, inode),
            changed_ns,
        } = self;
        let _ = write!(stamp, "	{size:x}	{modified_ns:x}	{device:x}	{inode:x}	{changed_ns:x}");
    }
}

fn epoch_time(nanos: u128) -> Option<SystemTime> {
    let seconds = u64::try_from(nanos / 1_000_000_000).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds, (nanos % 1_000_000_000) as u32))
}

fn usable_revision(
    metadata: &std::fs::Metadata,
    revision: impl FnOnce() -> FileRevision,
) -> io::Result<Option<FileRevision>> {
    if !metadata.is_file() {
        Ok(None)
    } else if fsx::placeholder(metadata) {
        Err(io::ErrorKind::WouldBlock.into())
    } else {
        Ok(Some(revision()))
    }
}

#[cfg(not(windows))]
fn file_revision(path: &Path) -> io::Result<Option<FileRevision>> {
    let metadata = fsx::metadata(path)?;
    usable_revision(&metadata, || {
        FileRevision::of(&metadata, fsx::identity_and_change_stamp(path, &metadata)).visible_at(path)
    })
}

#[cfg(windows)]
fn file_revision(path: &Path) -> io::Result<Option<FileRevision>> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_READ_ATTRIBUTES,
    };

    if fsx::avoided(path) {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL)
        .open(path)?;
    #[cfg(test)]
    if path.file_name().is_some_and(|name| name == "usage.json") {
        WINDOWS_USAGE_METADATA_HANDLES.with(|count| count.set(count.get() + 1));
    }
    let metadata = file.metadata()?;
    usable_revision(&metadata, || {
        FileRevision::from_opened(&file, &metadata).visible_at(path)
    })
}

#[cfg(all(test, windows))]
thread_local! {
    static WINDOWS_USAGE_METADATA_HANDLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WINDOWS_USAGE_CONTENT_HANDLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(PartialEq)]
struct Part {
    model: String,
    tokens: Tokens,
    cost: f64,
    stamped: bool,
}

#[derive(PartialEq)]
struct Turn {
    id: String,
    at: i64,
    parts: Vec<Part>,
}

struct Usage {
    parts: Vec<Part>,
    partial: bool,
    unmeasured: bool,
}

enum Parsed {
    Turns(Vec<Turn>, bool),
    NotUsage,
}

enum Loaded {
    Turns(Vec<Turn>, bool),
    Failed,
    Unread,
}

struct Pass {
    files: usize,
    bytes: u64,
    max_files: usize,
    max_bytes: u64,
    cut: bool,
    whole: bool,
    inventory_complete: bool,
    observed: SystemTime,
    #[cfg(feature = "test-seams")]
    fixture_deadline: Option<usize>,
}

impl Pass {
    fn new(max_files: usize, max_bytes: u64) -> Self {
        let observed = SystemTime::now();
        #[cfg(feature = "test-seams")]
        let (observed, fixture_deadline) = fixture::SETTINGS.with(|cell| {
            let settings = cell.borrow();
            (
                settings.same_tick.as_ref().map_or(observed, |(_, at)| *at),
                settings.deadline_after_files,
            )
        });
        Self {
            files: 0,
            bytes: 0,
            max_files,
            max_bytes,
            cut: false,
            whole: true,
            inventory_complete: true,
            observed,
            #[cfg(feature = "test-seams")]
            fixture_deadline,
        }
    }

    fn doubt(&mut self) {
        self.whole = false;
    }

    fn inventory_doubt(&mut self, collector: &mut Collector, path: &Path) {
        collector.unreadable_folder(KIND, path);
        self.inventory_complete = false;
        self.doubt();
    }

    fn file_limit(&self) -> usize {
        #[cfg(feature = "test-seams")]
        if let Some(deadline) = self.fixture_deadline {
            return self.max_files.min(deadline);
        }
        self.max_files
    }

    fn halt(&mut self, collector: &Collector) -> bool {
        #[cfg(feature = "test-seams")]
        if self.fixture_deadline.is_some_and(|deadline| self.files >= deadline) {
            self.cut = true;
            self.whole = false;
        }
        if collector.expired() || self.files >= self.max_files || self.bytes >= self.max_bytes {
            self.cut = true;
            self.whole = false;
        }
        self.cut
    }

    fn note_limit(&self, collector: &mut Collector) {
        if collector.expired() {
            collector.note_cut_out_of_time(KIND);
        } else if self.files >= self.max_files {
            collector.note_cut(KIND, ScanLimit::Files, self.max_files as u64, self.files as u64);
        } else if self.bytes >= self.max_bytes {
            collector.note_cut(KIND, ScanLimit::Bytes, self.max_bytes, self.bytes);
        }
    }
}

fn missing(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn filekey(path: &Path) -> String {
    CompactHash::Sha256(util::filekey_digest(KIND, path)).to_hex_string()
}

fn digest_hex(bytes: &[u8]) -> String {
    CompactHash::Sha256(Sha256::digest(bytes).into()).to_hex_string()
}

fn read_capped(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = fsx::open_regular(path)?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

pub fn grok_home(home: &Path, env: &Env) -> (PathBuf, &'static str) {
    match discover::env_dir(env, "GROK_HOME", home) {
        Some(path) => (path, "env"),
        None => (home.join(".grok"), "default"),
    }
}

fn session_folders(collector: &mut Collector, pass: &mut Pass, parent: &Path) -> Vec<PathBuf> {
    let entries = match fsx::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if missing(&error) => return Vec::new(),
        Err(_) => {
            pass.inventory_doubt(collector, parent);
            return Vec::new();
        }
    };
    let mut folders = Vec::new();
    for result in entries {
        let entry = match result {
            Ok(entry) => entry,
            Err(_) => {
                pass.inventory_doubt(collector, parent);
                break;
            }
        };
        let path = entry.path();
        let found = if fsx::avoided(&path) {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            entry.file_type()
        };
        match found {
            Ok(kind) if kind.is_dir() && !kind.is_symlink() => {
                if path.file_name().and_then(|name| name.to_str()).is_some() {
                    folders.push(path);
                } else {
                    pass.inventory_doubt(collector, &path);
                }
            }
            Ok(_) => {}
            Err(error) if missing(&error) => {}
            Err(_) => pass.inventory_doubt(collector, &path),
        }
    }
    folders
}

fn fork_mark(dir: &Path, id: &str) -> Result<Option<String>, ()> {
    let bytes = match read_capped(&dir.join(FORK_MARK), MAX_SIDE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(()),
        Err(error) if missing(&error) => return Ok(None),
        Err(_) => return Err(()),
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| ())?;
    let parent = text.trim();
    let usable = !parent.is_empty()
        && parent.len() <= 256
        && parent != id
        && !parent.contains(['/', '\\'])
        && !parent.contains(char::is_control)
        && !parent.starts_with('.');
    usable.then(|| Some(parent.to_owned())).ok_or(())
}

fn session_at(collector: &mut Collector, pass: &mut Pass, dir: PathBuf) -> Option<Session> {
    let usage = dir.join("usage.json");
    let revision = match file_revision(&usage) {
        Ok(Some(revision)) => Some(revision),
        Ok(None) => return None,
        Err(error) if missing(&error) => return None,
        Err(_) => None,
    };
    let listed = revision.is_some();
    if !listed {
        collector.read_failure(KIND, filekey(&usage));
        pass.doubt();
    }
    let id = dir.file_name()?.to_string_lossy().into_owned();
    let (fork_of, mark_known) = match fork_mark(&dir, &id) {
        Ok(parent) => (parent, true),
        Err(()) => {
            pass.doubt();
            (None, false)
        }
    };
    let workspace_revision = if collector.capture_cwd {
        match file_revision(&dir.join("meta.json")) {
            Ok(revision) => Ok(revision),
            Err(error) if missing(&error) => Ok(None),
            Err(_) => Err(()),
        }
    } else {
        Ok(None)
    };
    Some(Session {
        usage,
        dir,
        id,
        fork_of,
        mark_known,
        listed,
        revision,
        workspace_revision,
    })
}

fn host_sessions(collector: &mut Collector, pass: &mut Pass, root: &Path) -> Vec<Session> {
    let mut found = Vec::new();
    for dir in session_folders(collector, pass, root) {
        found.extend(session_at(collector, pass, dir));
    }
    found
}

fn shell_sessions(collector: &mut Collector, pass: &mut Pass, root: &Path) -> Vec<Session> {
    let mut found = Vec::new();
    for group in session_folders(collector, pass, root) {
        for dir in session_folders(collector, pass, &group) {
            found.extend(session_at(collector, pass, dir));
        }
    }
    found
}

fn tokens_of(usage: &Map<String, Value>) -> Option<(Tokens, bool)> {
    let field = |name: &str| match usage.get(name) {
        None | Some(Value::Null) => Some(0),
        value => util::non_negative(value).map(util::int_of),
    };
    let input = field("inputTokens")?;
    let output = field("outputTokens")?;
    let read = field("cachedReadTokens")?;
    let write = field("cacheCreationTokens")?;
    let reasoning = field("reasoningTokens")?;
    let total = match usage.get("totalTokens") {
        None | Some(Value::Null) => None,
        value => Some(util::int_of(util::non_negative(value)?)),
    };
    for (write_in_input, reasoning_in_output) in [(true, true), (false, true), (true, false), (false, false)] {
        if reasoning_in_output && reasoning > output {
            continue;
        }
        let Some(uncached) = input
            .checked_sub(read)
            .and_then(|rest| rest.checked_sub(if write_in_input { write } else { 0 }))
        else {
            continue;
        };
        let counted = output.saturating_add(if reasoning_in_output { 0 } else { reasoning });
        let tokens = [uncached, counted, read, write];
        let sum = tokens.iter().fold(0u64, |sum, count| sum.saturating_add(*count));
        if total.is_none_or(|total| total == sum) {
            return Some((tokens, true));
        }
    }
    Some((
        [input.saturating_sub(read).saturating_sub(write), output, read, write],
        false,
    ))
}

fn is_true(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key) == Some(&Value::Bool(true))
}

fn flagged(map: &Map<String, Value>) -> bool {
    is_true(map, "costIsPartial") || is_true(map, "usageIsIncomplete")
}

fn ticks(map: &Map<String, Value>) -> Option<f64> {
    map.get("costUsdTicks")?;
    util::non_negative(map.get("costUsdTicks"))
}

fn unallocated(ticks: f64) -> Part {
    Part {
        model: UNALLOCATED_MODEL.to_owned(),
        tokens: [0; 4],
        cost: ticks / TICKS_PER_USD,
        stamped: true,
    }
}

fn allotted(open: &mut [Part], rest: f64) -> Option<Part> {
    for part in open.iter_mut() {
        part.stamped = true;
    }
    match open {
        [only] => {
            only.cost = rest / TICKS_PER_USD;
            None
        }
        _ => (rest > 0.0).then(|| unallocated(rest)),
    }
}

fn count(map: &Map<String, Value>, field: &str) -> Option<Option<u64>> {
    match map.get(field) {
        None | Some(Value::Null) => Some(None),
        value => util::non_negative(value).map(|value| Some(util::int_of(value))),
    }
}

fn totals_disagree(turn: &Map<String, Value>, models: &Map<String, Value>) -> bool {
    let models: Vec<&Map<String, Value>> = models.values().filter_map(Value::as_object).collect();
    let sum = |field: &str, missing_is_zero: bool| -> Option<u64> {
        let mut sum = 0u64;
        for model in &models {
            match count(model, field)? {
                Some(value) => sum = sum.saturating_add(value),
                None if missing_is_zero => {}
                None => return None,
            }
        }
        Some(sum)
    };
    let differs = |field: &str, missing_is_zero: bool| match count(turn, field) {
        None => true,
        Some(None) => false,
        Some(Some(total)) => sum(field, missing_is_zero).is_some_and(|sum| sum != total),
    };
    TOTAL_FIELDS.iter().any(|field| differs(field, true)) || differs("totalTokens", false)
}

fn reports_tokens(turn: &Map<String, Value>) -> bool {
    TOTAL_FIELDS
        .iter()
        .chain(&["totalTokens"])
        .any(|field| !matches!(count(turn, field), Some(None | Some(0))))
}

fn charge_withheld(map: &Map<String, Value>, flagged: bool, tokens: &Tokens) -> bool {
    flagged && ticks(map).is_some_and(|ticks| ticks > 0.0) && tokens.iter().all(|count| *count == 0)
}

fn charged(turn: &Map<String, Value>) -> bool {
    let positive = |map: &Map<String, Value>| ticks(map).is_some_and(|ticks| ticks > 0.0);
    positive(turn)
        || turn
            .get("modelUsage")
            .and_then(Value::as_object)
            .is_some_and(|models| models.values().filter_map(Value::as_object).any(positive))
}

fn usage_of(turn: &Map<String, Value>) -> Option<Usage> {
    let turn_flagged = flagged(turn);
    let mut partial = is_true(turn, "usageIsIncomplete");
    let Some(models) = turn
        .get("modelUsage")
        .and_then(Value::as_object)
        .filter(|models| !models.is_empty())
    else {
        let (tokens, reconciled) = tokens_of(turn)?;
        let known = ticks(turn).filter(|_| !turn_flagged);
        if tokens.iter().all(|count| *count == 0) {
            return Some(Usage {
                parts: known
                    .filter(|ticks| *ticks > 0.0)
                    .map(unallocated)
                    .into_iter()
                    .collect(),
                partial: partial || !reconciled,
                unmeasured: partial || reports_tokens(turn) || charge_withheld(turn, turn_flagged, &tokens),
            });
        }
        let model = util::clean_model(turn.get("primaryModelId"))?;
        return Some(Usage {
            parts: vec![Part {
                model,
                tokens,
                cost: known.unwrap_or(0.0) / TICKS_PER_USD,
                stamped: known.is_some(),
            }],
            partial: partial || !reconciled,
            unmeasured: false,
        });
    };
    let mut any_flagged = turn_flagged;
    let mut incomplete = partial;
    let mut withheld = false;
    let mut stamped_total = 0.0;
    let mut parts = Vec::with_capacity(models.len());
    let mut open = Vec::new();
    for (name, usage) in models {
        let usage = usage.as_object()?;
        let model = util::clean_model(Some(&Value::String(name.clone())))?;
        let (tokens, reconciled) = tokens_of(usage)?;
        incomplete |= is_true(usage, "usageIsIncomplete");
        partial |= !reconciled || is_true(usage, "usageIsIncomplete");
        let model_flagged = flagged(usage);
        any_flagged |= model_flagged;
        withheld |= charge_withheld(usage, model_flagged || turn_flagged, &tokens);
        match ticks(usage) {
            Some(cost) if !model_flagged && !turn_flagged => {
                stamped_total += cost;
                parts.push(Part {
                    model,
                    tokens,
                    cost: cost / TICKS_PER_USD,
                    stamped: true,
                });
            }
            _ => open.push(Part {
                model,
                tokens,
                cost: 0.0,
                stamped: false,
            }),
        }
    }
    partial |= totals_disagree(turn, models);
    let measured = parts
        .iter()
        .chain(&open)
        .any(|part| part.tokens.iter().any(|count| *count > 0));
    withheld |= !measured && charge_withheld(turn, any_flagged, &[0; 4]);
    let rest = ticks(turn)
        .filter(|_| !any_flagged)
        .map(|total| total - stamped_total)
        .filter(|rest| *rest >= 0.0);
    let unallocated = rest.and_then(|rest| allotted(&mut open, rest));
    parts.extend(open);
    parts.extend(unallocated);
    Some(Usage {
        parts,
        partial,
        unmeasured: withheld
            || (!measured
                && (incomplete
                    || reports_tokens(turn)
                    || models.values().filter_map(Value::as_object).any(reports_tokens))),
    })
}

fn parse(bytes: &[u8]) -> Parsed {
    let Ok(Value::Object(file)) = serde_json::from_slice::<Value>(bytes) else {
        return Parsed::NotUsage;
    };
    let Some(rows) = file.get("turns").and_then(Value::as_array) else {
        return Parsed::NotUsage;
    };
    let mut unread = false;
    let mut turns: Vec<Turn> = Vec::with_capacity(rows.len());
    let mut placed: HashMap<String, usize> = HashMap::new();
    for row in rows {
        let Some(row) = row.as_object() else {
            unread = true;
            continue;
        };
        let id = row
            .get("turnId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256);
        let at = row.get("endedAt").and_then(Value::as_str).and_then(util::iso_ms);
        let usage = usage_of(row);
        if usage.as_ref().is_some_and(|usage| usage.unmeasured) {
            return Parsed::NotUsage;
        }
        let empty = !charged(row)
            && usage.as_ref().is_some_and(|usage| {
                usage
                    .parts
                    .iter()
                    .all(|part| part.tokens.iter().all(|count| *count == 0))
            });
        match (id, at, usage) {
            (Some(id), Some(at), Some(usage)) => {
                unread |= usage.partial && !empty;
                let turn = Turn {
                    id: id.to_owned(),
                    at,
                    parts: usage.parts,
                };
                match placed.get(id).copied() {
                    Some(index) if turns[index] == turn => {}
                    Some(index) => {
                        turns[index] = turn;
                        unread = true;
                    }
                    None => {
                        placed.insert(id.to_owned(), turns.len());
                        turns.push(turn);
                    }
                }
            }
            (Some(id), None, Some(_)) if empty && id.starts_with("unfinished:") => {}
            _ => unread = true,
        }
    }
    Parsed::Turns(turns, unread)
}

fn read_at_revision(path: &Path, revision: Option<FileRevision>, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut file = fsx::open_regular(path)?;
    #[cfg(all(test, windows))]
    if path.file_name().is_some_and(|name| name == "usage.json") {
        WINDOWS_USAGE_CONTENT_HANDLES.with(|count| count.set(count.get() + 1));
    }
    let still_current = |file: &std::fs::File| -> io::Result<()> {
        let metadata = file.metadata()?;
        if Some(FileRevision::from_opened(file, &metadata).visible_at(path)) == revision {
            Ok(())
        } else {
            Err(io::ErrorKind::WouldBlock.into())
        }
    };
    still_current(&file)?;
    let mut bytes = Vec::new();
    file.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    still_current(&file)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

fn load(
    pass: &mut Pass,
    session: &Session,
    stamp: Option<&mut Sha256>,
    raw_edges: Option<&mut Option<([u8; 32], [u8; 32])>>,
) -> Loaded {
    if !session.listed {
        return Loaded::Failed;
    }
    pass.files += 1;
    let allowance = pass.max_bytes.saturating_sub(pass.bytes);
    match read_at_revision(&session.usage, session.revision, MAX_USAGE_BYTES.min(allowance)) {
        Ok(Some(bytes)) => {
            pass.bytes = pass.bytes.saturating_add(bytes.len() as u64);
            if let Some(stamp) = stamp {
                hash_contents(stamp, &bytes);
            }
            if let Some(edges) = raw_edges {
                let head: [u8; 32] = Sha256::digest(&bytes[..bytes.len().min(256)]).into();
                let tail: [u8; 32] = if bytes.len() > 256 {
                    Sha256::digest(&bytes[bytes.len() - 256..]).into()
                } else {
                    head
                };
                *edges = Some((head, tail));
            }
            match parse(&bytes) {
                Parsed::Turns(turns, unread) => Loaded::Turns(turns, unread),
                Parsed::NotUsage => Loaded::Unread,
            }
        }
        Ok(None) if allowance < MAX_USAGE_BYTES => {
            pass.cut = true;
            pass.whole = false;
            Loaded::Unread
        }
        Ok(None) => {
            pass.bytes = pass.bytes.saturating_add(MAX_USAGE_BYTES);
            Loaded::Unread
        }
        Err(_) => Loaded::Failed,
    }
}

fn hash_contents(stamp: &mut Sha256, bytes: &[u8]) {
    stamp.update((bytes.len() as u64).to_le_bytes());
    stamp.update(bytes);
}

struct Root<'a> {
    hops: usize,
    folder: &'a Path,
    id: &'a str,
    gone: bool,
}

fn by_name(sessions: &[Session]) -> HashMap<(Option<&Path>, &str), usize> {
    sessions
        .iter()
        .enumerate()
        .map(|(index, session)| ((session.dir.parent(), session.id.as_str()), index))
        .collect()
}

fn root_of<'a>(
    sessions: &'a [Session],
    by_name: &HashMap<(Option<&Path>, &str), usize>,
    start: usize,
) -> Option<Root<'a>> {
    let mut index = start;
    let folder = sessions[start].dir.parent().unwrap_or_else(|| Path::new(""));
    let mut hops = 0usize;
    let mut visited = HashSet::new();
    loop {
        let session = &sessions[index];
        let Some(parent) = session.fork_of.as_deref() else {
            return Some(Root {
                hops,
                folder,
                id: &session.id,
                gone: false,
            });
        };
        if !visited.insert(index) {
            return None;
        }
        hops += 1;
        match by_name.get(&(session.dir.parent(), parent)) {
            Some(next) => index = *next,
            None => {
                return Some(Root {
                    hops,
                    folder,
                    id: parent,
                    gone: true,
                });
            }
        }
    }
}

fn unmark_fork_cycles(sessions: &mut [Session]) {
    let cyclic: Vec<usize> = {
        let by_name = by_name(sessions);
        (0..sessions.len())
            .filter(|index| {
                sessions[*index].mark_known
                    && sessions[*index].fork_of.is_some()
                    && root_of(sessions, &by_name, *index).is_none()
            })
            .collect()
    };
    for index in cyclic {
        sessions[index].mark_known = false;
    }
}

struct Group {
    usage: PathBuf,
    folder: PathBuf,
    orphan: bool,
    members: Vec<usize>,
}

struct Rooted {
    folder: PathBuf,
    orphan: bool,
    members: Vec<(usize, usize)>,
}

fn groups(sessions: &[Session]) -> Vec<Group> {
    let by_name = by_name(sessions);
    let mut found: BTreeMap<PathBuf, Rooted> = BTreeMap::new();
    for (index, session) in sessions.iter().enumerate() {
        if !session.mark_known {
            continue;
        }
        let Some(root) = root_of(sessions, &by_name, index) else {
            continue;
        };
        let usage = if root.hops == 0 {
            session.usage.clone()
        } else {
            root.folder.join(root.id).join("usage.json")
        };
        found
            .entry(usage)
            .or_insert_with(|| Rooted {
                folder: root.folder.to_path_buf(),
                orphan: root.gone,
                members: Vec::new(),
            })
            .members
            .push((root.hops, index));
    }
    found
        .into_iter()
        .map(|(usage, mut rooted)| {
            rooted
                .members
                .sort_unstable_by_key(|&(hops, index)| (hops, &sessions[index].id, &sessions[index].usage, index));
            Group {
                usage,
                folder: rooted.folder,
                orphan: rooted.orphan,
                members: rooted.members.into_iter().map(|(_, index)| index).collect(),
            }
        })
        .collect()
}

fn workspace_bytes(pass: &mut Pass, session: &Session) -> Result<Option<Vec<u8>>, ()> {
    let Some(revision) = session.workspace_revision? else {
        return Ok(None);
    };
    match read_at_revision(&session.dir.join("meta.json"), Some(revision), MAX_SIDE_BYTES) {
        Ok(Some(bytes)) => {
            pass.bytes = pass.bytes.saturating_add(bytes.len() as u64);
            Ok(Some(bytes))
        }
        Ok(None) => Ok(None),
        Err(_) => {
            pass.doubt();
            Err(())
        }
    }
}

fn workspace_of(bytes: &[u8]) -> Option<String> {
    let meta: Value = serde_json::from_slice(bytes).ok()?;
    util::clean_text(meta.get("workspacePaths")?.as_array()?.first(), 4096)
}

fn workspace(pass: &mut Pass, session: &Session) -> Option<String> {
    workspace_of(&workspace_bytes(pass, session).ok()??)
}

struct Member<'a> {
    session: &'a Session,
    turns: &'a [Turn],
    key: Option<String>,
    unread: bool,
    verified_workspace: Option<Option<&'a str>>,
}

struct Out<'a> {
    turn: &'a str,
    at: i64,
    hour: String,
    part: &'a Part,
    member: usize,
}

fn outputs<'a>(members: &[Member<'a>], owned: &HashSet<&str>, min_ms: i64, now_ms: i64) -> (Vec<Out<'a>>, bool) {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    let mut ahead = false;
    for (member, owner) in members.iter().enumerate() {
        for turn in owner.turns {
            if owned.contains(turn.id.as_str()) || !seen.insert(turn.id.as_str()) || turn.at < min_ms {
                continue;
            }
            let Some(hour) = util::hour_label(turn.at, now_ms) else {
                ahead |= turn.at > now_ms;
                continue;
            };
            for part in &turn.parts {
                let used = part.tokens.iter().any(|count| *count > 0);
                if used || part.stamped && part.cost > 0.0 {
                    out.push(Out {
                        turn: &turn.id,
                        at: turn.at,
                        hour: hour.clone(),
                        part,
                        member,
                    });
                }
            }
        }
    }
    (out, ahead)
}

fn used(out: &Out) -> bool {
    out.part.tokens.iter().any(|count| *count > 0)
}

fn unit(out: &Out) -> String {
    let unit = format!("aac-msg-v1:{KIND}:{}:{}", out.turn, out.part.model);
    util::sha256_hex(unit.as_bytes())[..16].to_string()
}

fn delivered(out: &Out, key: &str, members: &[Member]) -> String {
    format!(
        "{key}\t{}\t{}\t{:?}\t{}",
        out.at,
        members[out.member].key.as_deref().unwrap_or(""),
        out.part.tokens,
        out.part.cost.to_bits()
    )
}

fn prefix_digest(units: &[String]) -> String {
    util::sha256_hex(units.join("\n").as_bytes())
}

fn proved_by_revision(sessions: &[Session], members: &[usize], observed: SystemTime) -> bool {
    members.iter().all(|index| {
        let session = &sessions[*index];
        session.revision.is_some_and(|revision| revision.settled(observed))
            && session
                .workspace_revision
                .is_ok_and(|revision| revision.is_none_or(|revision| revision.settled(observed)))
    })
}

fn group_deps(collector: &Collector, sessions: &[Session], members: &[usize]) -> Option<String> {
    let mut text = String::from("grok-group-v4\n");
    for index in members {
        let session = &sessions[*index];
        text.push_str(&session.id);
        text.push('\t');
        text.push_str(session.fork_of.as_deref().unwrap_or(""));
        if let Some(revision) = session.revision {
            revision.write(&mut text);
        }
        if !session.listed {
            return None;
        }
        if collector.capture_cwd {
            match session.workspace_revision.ok()? {
                Some(revision) => revision.write(&mut text),
                None => text.push_str("\t-"),
            }
        }
        text.push('\n');
    }
    Some(digest_hex(text.as_bytes()))
}

fn rows_needed(out: &[Out], members: &[Member]) -> (usize, usize) {
    let class = |item: &Out| collector::cost_class(item.part.cost, item.part.stamped);
    let hourly: HashSet<(&str, &str, u8)> = out
        .iter()
        .map(|item| (item.part.model.as_str(), item.hour.as_str(), class(item)))
        .collect();
    let session: HashSet<(&str, &str, u8)> = out
        .iter()
        .filter_map(|item| {
            let key = members[item.member].key.as_deref()?;
            Some((key, item.part.model.as_str(), class(item)))
        })
        .collect();
    (hourly.len(), session.len())
}

struct Paged {
    key: AggregateKey,
    hour: Option<String>,
    session: Option<String>,
    model: String,
    span: (i64, i64),
    tokens: Tokens,
    cost: f64,
    events: u64,
    stamped: bool,
}

impl Paged {
    fn add(&mut self, item: &Out) {
        self.span = (self.span.0.min(item.at), self.span.1.max(item.at));
        for (slot, count) in self.tokens.iter_mut().zip(item.part.tokens) {
            *slot += count;
        }
        self.cost += item.part.cost;
        self.events += u64::from(used(item));
    }

    fn keyed(mut self) -> Self {
        let c = self.cost > 0.0;
        let m = self.model.clone();
        self.key = match (&self.hour, &self.session) {
            (Some(h), _) => AggregateKey::Row {
                h: h.clone(),
                p: String::new(),
                m,
                s: String::new(),
                c,
            },
            (None, s) => AggregateKey::Session {
                z: self.span.1,
                s: s.clone().unwrap_or_default(),
                m,
                p: String::new(),
                c,
            },
        };
        self
    }
}

fn paged_rows(out: &[Out], members: &[Member]) -> Vec<Paged> {
    let blank = |item: &Out, hour: Option<String>, session: Option<String>| Paged {
        key: AggregateKey::Row {
            h: String::new(),
            p: String::new(),
            m: String::new(),
            s: String::new(),
            c: false,
        },
        hour,
        session,
        model: item.part.model.clone(),
        span: (item.at, item.at),
        tokens: [0; 4],
        cost: 0.0,
        events: 0,
        stamped: item.part.stamped,
    };
    let mut hourly: BTreeMap<(&str, &str, u8), Paged> = BTreeMap::new();
    let mut sessions: BTreeMap<(&str, &str, u8), Paged> = BTreeMap::new();
    for item in out {
        let class = collector::cost_class(item.part.cost, item.part.stamped);
        hourly
            .entry((item.part.model.as_str(), item.hour.as_str(), class))
            .or_insert_with(|| blank(item, Some(item.hour.clone()), None))
            .add(item);
        if let Some(key) = members[item.member].key.as_deref() {
            sessions
                .entry((key, item.part.model.as_str(), class))
                .or_insert_with(|| blank(item, None, Some(key.to_owned())))
                .add(item);
        }
    }
    let mut rows: Vec<Paged> = hourly
        .into_values()
        .chain(sessions.into_values())
        .map(Paged::keyed)
        .collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    rows
}

fn page_of<'a>(rows: &'a [Paged], after: Option<&AggregateKey>, room: (usize, usize)) -> (&'a [Paged], bool) {
    let start = rows.partition_point(|row| after.is_some_and(|after| row.key <= *after));
    let (mut hourly, mut session) = room;
    let mut end = start;
    while end < rows.len() {
        let run = rows[end..].iter().take_while(|row| row.key == rows[end].key).count();
        let needed = rows[end..end + run].iter().filter(|row| row.hour.is_some()).count();
        if needed > hourly || run - needed > session {
            break;
        }
        hourly -= needed;
        session -= run - needed;
        end += run;
    }
    (&rows[start..end], end == rows.len())
}

fn send_page(collector: &mut Collector, filekey: &str, page: &[Paged]) -> bool {
    let mut kept = true;
    for row in page {
        kept &= match (&row.hour, &row.session) {
            (Some(hour), _) => collector.add_classed(
                KIND,
                filekey,
                &row.model,
                None,
                hour,
                row.tokens,
                row.cost,
                row.events,
                row.stamped,
            ),
            (None, session) if row.stamped => {
                let session = session.as_deref();
                collector.sadd_stamped(
                    KIND, filekey, session, &row.model, row.span.0, row.tokens, row.cost, row.events,
                ) && collector.sadd_stamped(KIND, filekey, session, &row.model, row.span.1, [0; 4], 0.0, 0)
            }
            (None, session) => collector.sadd_range(
                KIND,
                filekey,
                session.as_deref(),
                &row.model,
                None,
                row.span,
                row.tokens,
                row.cost,
                row.events,
            ),
        };
    }
    kept
}

fn send_messages(collector: &mut Collector, filekey: &str, members: &[Member], out: &[Out], same: bool) -> bool {
    let rechecked = collector
        .prior_print(KIND, filekey)
        .is_some_and(|prior| prior.grok_recheck() || prior.grok_messages_left());
    let prior = collector
        .prior_print(KIND, filekey)
        .and_then(|prior| Some((prior.msg_through()?, prior.msg_head().map(|head| head.to_hex_string()))));
    if !collector.messages_wanted {
        let Some((through, head)) = prior else {
            return true;
        };
        collector.set_pending(KIND, filekey, |print| {
            print.msg_through = Some(through);
            print.msg_head = head;
        });
        return same && !rechecked;
    }
    let units: Vec<(&Out, String, String)> = out
        .iter()
        .filter(|item| used(item))
        .map(|item| {
            let key = unit(item);
            let print = delivered(item, &key, members);
            (item, key, print)
        })
        .collect();
    let prints: Vec<String> = units.iter().map(|(_, _, print)| print.clone()).collect();
    let start = prior
        .and_then(|(through, head)| {
            let through = usize::try_from(through)
                .ok()
                .filter(|through| *through <= prints.len())?;
            match head {
                Some(head) => (prefix_digest(&prints[..through]) == head).then_some(through),
                None => same.then_some(through),
            }
        })
        .unwrap_or(0);
    let mut through = start;
    for (index, (item, key, _)) in units.iter().enumerate().skip(start) {
        if collector.messages.len() >= MAX_MESSAGES {
            collector.messages_cut = true;
            break;
        }
        collector.message(
            KIND,
            filekey,
            key.clone(),
            item.at,
            members[item.member].key.as_deref(),
            &item.part.model,
            None,
            item.part.tokens,
            item.part.cost,
            Some(index as u64),
        );
        through += 1;
    }
    let head = prefix_digest(&prints[..through]);
    collector.set_pending(KIND, filekey, |print| {
        print.msg_through = Some(through as u64);
        print.msg_head = Some(head);
    });
    through == prints.len()
}

fn record<'a>(filekey: &'a str, members: &'a [Member], item: &'a Out, ids: &'a [&'a str]) -> Record<'a> {
    Record {
        kind: KIND,
        filekey,
        ids,
        at: item.at,
        hour: &item.hour,
        model: &item.part.model,
        provider: None,
        session: members[item.member].key.as_deref(),
        tokens: item.part.tokens,
        cost: item.part.cost,
        clock: Clock::Verified,
        stamped: item.part.stamped,
        events: u64::from(used(item)),
    }
}

fn send_rows(collector: &mut Collector, filekey: &str, members: &[Member], out: &[Out]) -> bool {
    let mut kept = true;
    for item in out {
        let id = unit(item);
        kept &= collector.usage(&record(filekey, members, item, &[id.as_str()]));
    }
    kept
}

fn note_records(collector: &mut Collector, filekey: &str, members: &[Member], out: &[Out]) {
    for item in out {
        let id = unit(item);
        collector.note_record(&record(filekey, members, item, &[id.as_str()]));
    }
}

fn deliver(collector: &mut Collector, pass: &mut Pass, filekey: String, members: &[Member], owned: &HashSet<&str>) {
    let (out, ahead) = outputs(members, owned, collector.min_date_ms, collector.now_ms);
    let Some(print) = collector.pending.get(KIND).and_then(|prints| prints.get(&filekey)) else {
        pass.doubt();
        return;
    };
    let prior = collector.prior_print(KIND, &filekey);
    let same = util::same_prior_print(prior, print);
    let resume = prior
        .filter(|prior| crate::protocol::same_aggregate_file(prior, print))
        .and_then(|prior| {
            let from = prior.read_through()?;
            let cursor: AggregateCursor = serde_json::from_value(prior.read_state_json()).ok()?;
            cursor.aggregate_page.then_some((from, cursor.after))
        });
    let unchanged = !collector.grok_atomic_rows
        && same
        && prior.is_some_and(|prior| {
            prior.read_through().is_none() && prior.has_newest_usage_key() && !prior.grok_recheck()
        });
    if !unchanged {
        collector.require_rows(KIND, &filekey);
    }
    let limit = |normal| {
        if collector.grok_atomic_rows {
            MAX_ATOMIC_ROWS
        } else {
            normal
        }
    };
    let room = (
        limit(MAX_ROWS).saturating_sub(collector.row_list.len()),
        limit(MAX_SROWS).saturating_sub(collector.srow_list.len()),
    );
    let (hourly, session) = rows_needed(&out, members);
    let paged =
        !collector.grok_atomic_rows && !unchanged && (resume.is_some() || hourly > MAX_ROWS || session > MAX_SROWS);
    let rows = if paged { paged_rows(&out, members) } else { Vec::new() };
    let (page, finished) = page_of(&rows, resume.as_ref().map(|(_, after)| after), room);
    let fits = if paged {
        finished || !page.is_empty()
    } else {
        hourly <= room.0 && session <= room.1
    };
    if !unchanged && !fits {
        collector.reopen_file(KIND, &filekey);
        pass.doubt();
        return;
    }
    let unread = members.iter().any(|member| member.unread);
    if unread {
        collector.set_pending(KIND, &filekey, |print| print.unread_usage = Some(true));
        pass.doubt();
    }
    let settled = send_messages(collector, &filekey, members, &out, same);
    if collector.messages_wanted && !settled {
        pass.doubt();
    }
    collector.set_pending(KIND, &filekey, |print| {
        print.grok_recheck = unread || ahead;
        print.grok_messages_left = !settled;
    });
    if unchanged {
        note_records(collector, &filekey, members, &out);
        if collector.evidence_backfill(KIND, &filekey) {
            collector.read_exact(KIND, &filekey);
        }
    } else {
        let kept = if paged {
            note_records(collector, &filekey, members, &out);
            let kept = send_page(collector, &filekey, page);
            if kept {
                collector.read_exact(KIND, &filekey);
            }
            kept
        } else {
            collector.record_sessions(
                KIND,
                &filekey,
                members.iter().filter_map(|member| member.key.clone()).collect(),
            );
            let kept = send_rows(collector, &filekey, members, &out);
            if kept {
                collector.read_whole(KIND, &filekey);
            }
            kept
        };
        if !kept {
            collector.drop_file_rows(&HashSet::from([filekey.clone()]));
            collector.reopen_file(KIND, &filekey);
            pass.doubt();
            return;
        }
        for (index, member) in members.iter().enumerate() {
            if out.iter().any(|item| item.member == index && used(item)) {
                let cwd = if collector.capture_cwd {
                    member
                        .verified_workspace
                        .map_or_else(|| workspace(pass, member.session), |cwd| cwd.map(str::to_owned))
                } else {
                    None
                };
                collector.note_session(KIND, Some(&filekey), &member.session.id, cwd);
            }
        }
    }
    if paged {
        let from = resume.as_ref().map(|(from, _)| *from);
        let progress = match page.last() {
            Some(last) if !finished => {
                pass.doubt();
                Some(ReadProgress {
                    from,
                    through: Some(from.unwrap_or(0).saturating_add(page.len() as u64)),
                    state: serde_json::to_value(AggregateCursor {
                        aggregate_page: true,
                        after: last.key.clone(),
                        by_reader: true,
                    })
                    .ok(),
                    ..ReadProgress::default()
                })
            }
            _ => from.map(|from| ReadProgress {
                from: Some(from),
                ..ReadProgress::default()
            }),
        };
        collector.set_pending(KIND, &filekey, |print| print.progress = progress);
    }
    collector.confirm_file(KIND, &filekey);
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    collect_within(collector, home, env, Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES))
}

fn collect_within(collector: &mut Collector, home: &Path, env: &Env, mut pass: Pass) -> &'static str {
    let shared = std::mem::take(&mut collector.files_seen);
    let cut_before = collector.truncated;
    let state = ownership::read_all(collector, &mut pass, home, env);
    collector.files_seen = shared;
    if !pass.whole || collector.row_cap || collector.expired() || collector.truncated && !cut_before {
        collector.usage_partial.insert(KIND.to_owned());
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::MAX_FILES;
    use std::collections::BTreeMap;

    fn fixture_key(path: &Path) -> String {
        filekey(&std::fs::canonicalize(path).expect("canonical scanner fixture path"))
    }

    fn now() -> i64 {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        i64::try_from(since.as_millis()).unwrap()
    }

    fn session(home: &Path, id: &str, turns: &[(&str, i64, u64)]) -> PathBuf {
        let folder = home.join(".grok/agent-host/sessions").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let turns: Vec<Value> = turns
            .iter()
            .map(|(turn, at, input)| {
                serde_json::json!({"turnId": turn, "endedAt": util::iso_from_ms(*at), "primaryModelId": "grok-4.6",
                    "inputTokens": input, "outputTokens": 0, "totalTokens": input})
            })
            .collect();
        let usage = folder.join("usage.json");
        std::fs::write(&usage, serde_json::json!({"sessionId": id, "turns": turns}).to_string()).unwrap();
        usage
    }

    fn env(home: &Path) -> Env {
        Env::from([
            ("HOME".to_owned(), home.to_string_lossy().into_owned()),
            ("PATH".to_owned(), String::new()),
        ])
    }

    fn input(collector: &Collector) -> u64 {
        collector.row_list.iter().map(|row| row.tokens[0]).sum()
    }

    fn legacy_retirement_beside_unrelated_usage(cap: usize, files: usize, turns: usize) {
        use serde_json::json;
        use std::io::Write as _;

        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        let mut legacy = Map::new();
        let mut prior = |path: &Path, hours: Option<LegacyHours>| {
            let mut print = util::fingerprint(path).expect("older scanner fingerprint");
            print.usage_clock = true;
            print.newest_usage_ms = Some(at);
            let mut value = print.to_json();
            if let Some(hours) = hours {
                value[LEGACY_HOURS_PROOF] = json!(hours.digest());
            }
            legacy.insert(fixture_key(path), value);
        };
        let removed = session(home.path(), "a-removed-legacy", &[("retired", at, 100)]);
        prior(&removed, None);
        let removed_key = fixture_key(&removed);
        let active = session(home.path(), "z-active", &[("existing", at, 10)]);
        prior(&active, None);
        let active_key = fixture_key(&active);
        let times: Vec<_> = (0..120)
            .map(|hour| {
                let end = at - hour * 3_600_000;
                (util::iso_from_ms(end), util::hour_label(end, at).unwrap())
            })
            .collect();
        let suffix = "x".repeat(136);
        for file in 0..files {
            let name = format!("independent-{file:04}");
            let dir = home.path().join(".grok/agent-host/sessions").join(&name);
            std::fs::create_dir_all(&dir).unwrap();
            let usage = dir.join("usage.json");
            let mut sink = std::io::BufWriter::new(std::fs::File::create(&usage).unwrap());
            let mut hours = LegacyHours::default();
            write!(sink, r#"{{"sessionId":"{name}","turns":["#).unwrap();
            for turn in 0..turns {
                let comma = if turn == 0 { "" } else { "," };
                let (end, hour) = &times[turn % times.len()];
                let model = format!("grok-build-{file:04}-{turn:04}-{suffix}");
                hours.push(hour, &model, [66, 20, 17, 17], 1, 12_345.0 / TICKS_PER_USD, true);
                write!(
                    sink,
                    r#"{comma}{{"turnId":"{file}-{turn}","endedAt":"{end}","primaryModelId":"{model}","inputTokens":100,"outputTokens":20,"cachedReadTokens":17,"cacheCreationTokens":17,"totalTokens":120,"costUsdTicks":12345}}"#
                ).unwrap();
            }
            write!(sink, "]}}").unwrap();
            sink.flush().unwrap();
            drop(sink);
            prior(&usage, Some(hours));
        }
        std::fs::remove_dir_all(removed.parent().unwrap()).unwrap();
        session(home.path(), "z-active", &[("existing", at, 10), ("appended", at, 17)]);
        let request = crate::protocol::parse_request(
            &serde_json::to_vec(&json!({
                "kinds":["grok"], "minDateMs":0, "deadlineMs":60_000,
                "fingerprints":{"grok":legacy},
            }))
            .unwrap(),
        )
        .expect("upgrade request");
        let env = env(home.path());
        let reply = crate::protocol::scan_persistent_bounded_bytes(request.clone(), home.path(), &env, cap);
        assert!(reply.len() <= cap);
        let mut answer: Value = serde_json::from_slice(&reply).unwrap();
        if let Some(packed) = answer["grokAtomic"].as_str() {
            let bytes = crate::protocol::unpack_grok_atomic(packed).expect("valid packed reply");
            answer = serde_json::from_slice(&bytes).expect("packed reply object");
        }
        let read = &answer["kinds"]["grok"];
        let changed = read["fingerprints"].get(&active_key).is_some()
            && read["replacedFiles"]
                .as_array()
                .is_some_and(|files| files.contains(&json!(removed_key)));
        if !changed {
            let full = crate::protocol::scan_persistent_owned_bytes(request, home.path(), &env);
            let rows = answer["rows"].as_array().map_or(0, Vec::len);
            panic!(
                "cap {cap}, the uncapped reply used {} bytes, but {rows} capped rows landed without the deletion and active print",
                full.len()
            );
        }
        assert!(
            reply.len() <= 2_300,
            "the retirement picked up unrelated legacy file rows: {} bytes",
            reply.len()
        );
    }

    #[test]
    fn review_wonder_s1_a_deleted_legacy_key_does_not_freeze_the_small_cap() {
        legacy_retirement_beside_unrelated_usage(2_300, 4, 120);
    }

    #[test]
    fn review_wonder_s1_a_deleted_legacy_key_does_not_freeze_the_agent_cap() {
        legacy_retirement_beside_unrelated_usage(8_389_504, 40, 2_400);
    }

    #[test]
    fn review_fix1_the_pass_after_migrating_older_prints_only_reads_the_unavailable_file() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        session(home.path(), "s-readable", &[("original", at, 100)]);
        let unavailable = session(home.path(), "s-unavailable", &[("retained", at, 10)]);
        let scan = |prior| {
            let mut collector = Collector::new(0, 60.0, prior);
            let mut pass = Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES);
            pass.observed += util::WRITE_TIME_MARGIN * 2;
            ownership::read_all(&mut collector, &mut pass, home.path(), &env(home.path()));
            (collector, pass)
        };
        let (initial, _) = scan(Map::new());
        let mut prints = Map::new();
        for (key, print) in &initial.fresh[KIND] {
            let mut legacy = print.to_json();
            assert!(legacy.as_object_mut().unwrap().remove("grokTurns").is_some());
            legacy["newestUsageMs"] = Value::from(at);
            prints.insert(key.clone(), legacy);
        }
        assert_eq!(prints.len(), 2);
        std::fs::write(unavailable, "{").unwrap();
        session(home.path(), "s-readable", &[("original", at, 100), ("new", at, 50)]);
        let mut request = Map::from_iter([(KIND.to_owned(), Value::Object(prints))]);
        let (upgraded, initial_pass) = scan(request.clone());
        assert_eq!(initial_pass.files, 2);
        for (key, print) in upgraded.fresh.get(KIND).into_iter().flatten() {
            let mut saved = print.to_json();
            saved["newestUsageMs"] = Value::from(at);
            request
                .get_mut(KIND)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(key.clone(), saved);
        }
        let (quiet, quiet_pass) = scan(request);
        assert_eq!(
            (input(&upgraded), input(&quiet), quiet_pass.files),
            (150, 0, 1),
            "only the unreadable session needs a fresh usage read after migration"
        );
        assert!(!quiet_pass.whole);
    }

    #[test]
    fn review_fix1_a_legacy_fork_file_is_retired_only_with_its_verified_group() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        let parent = session(home.path(), "p-parent", &[("copied", at, 100)]);
        let child = session(home.path(), "c-child", &[("copied", at, 100), ("private", at, 20)]);
        let peer = session(home.path(), "z-peer", &[("unavailable", at, 10)]);
        std::fs::write(child.parent().unwrap().join(FORK_MARK), "p-parent").unwrap();
        let prints = Map::from_iter(
            [&parent, &child, &peer]
                .into_iter()
                .map(|path| (fixture_key(path), util::fingerprint(path).unwrap().to_json())),
        );
        std::fs::write(&peer, "{").unwrap();
        let prior = Map::from_iter([(KIND.to_owned(), Value::Object(prints))]);
        let mut collector = Collector::new(0, 60.0, prior);
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(
            input(&collector),
            120,
            "the covered group can replace its old per-file rows"
        );
        assert_eq!(collector.replaced_files_for(KIND).len(), 1);
        assert!(collector.is_replaced(KIND, &fixture_key(&child)));
        assert!(collector.usage_partial.contains(KIND));
        let moves = &collector.grok_moves;
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].fresh, [fixture_key(&parent)]);
        assert_eq!(moves[0].retired, [fixture_key(&child)]);
    }

    #[test]
    fn review_fix1_a_legacy_plain_failure_only_holds_the_readable_orphan() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        let donor = session(home.path(), "donor", &[("copy", at, 100)]);
        let dangling = session(home.path(), "dangling", &[("copy", at, 100), ("own", at, 7)]);
        let separate = session(home.path(), "separate", &[("unavailable", at, 10)]);
        std::fs::write(dangling.parent().unwrap().join(FORK_MARK), "gone-fork-root").unwrap();
        let mut prints = Map::from_iter(
            [&donor, &dangling, &separate]
                .into_iter()
                .map(|path| (fixture_key(path), util::fingerprint(path).unwrap().to_json())),
        );
        std::fs::write(&separate, "{").unwrap();
        session(home.path(), "donor", &[("copy", at, 100), ("append", at, 50)]);
        let prior = Map::from_iter([(KIND.to_owned(), Value::Object(prints.clone()))]);
        let mut collector = Collector::new(0, 60.0, prior);
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(
            input(&collector),
            150,
            "the readable legacy donor can migrate while the orphan waits"
        );
        assert!(collector.fresh[KIND].contains_key(&fixture_key(&donor)));
        assert!(!collector.is_replaced(KIND, &fixture_key(&dangling)));
        assert!(collector.usage_partial.contains(KIND));
        let donor_key = fixture_key(&donor);
        let mut donor = collector.fresh[KIND][&donor_key].to_json();
        donor["newestUsageMs"] = Value::from(at);
        prints.insert(donor_key, donor);
        session(home.path(), "separate", &[("unavailable", at, 10)]);
        let prior = Map::from_iter([(KIND.to_owned(), Value::Object(prints))]);
        let mut repaired = Collector::new(0, 60.0, prior);
        collect(&mut repaired, home.path(), &env(home.path()));
        assert_eq!(
            input(&repaired),
            17,
            "the orphan and repaired peer now land without replaying the donor"
        );
        assert!(repaired.is_replaced(KIND, &fixture_key(&dangling)));
        assert!(!repaired.usage_partial.contains(KIND));
    }

    #[test]
    fn review_neon_h3_settling_a_revision_rechecks_once_without_resending_rows() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        let usage = session(home.path(), "settles", &[("turn", at, 25)]);
        let key = fixture_key(&usage);
        let scan = |prior, observed| {
            let mut collector = Collector::new(0, 60.0, prior);
            let mut pass = Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES);
            pass.observed = observed;
            ownership::read_all(&mut collector, &mut pass, home.path(), &env(home.path()));
            (collector, pass.files)
        };
        let wire = |collector: &Collector| {
            let mut print = collector.fresh[KIND][&key].to_json();
            print["newestUsageMs"] = Value::from(at);
            Map::from_iter([(KIND.to_owned(), Value::Object(Map::from_iter([(key.clone(), print)])))])
        };
        let recent = SystemTime::now();
        let settled = recent + util::WRITE_TIME_MARGIN * 2;
        let (raw, initial_reads) = scan(Map::new(), recent);
        let (confirmed, confirming_reads) = scan(wire(&raw), settled);
        let (quiet, warm_reads) = scan(wire(&confirmed), settled);
        assert_eq!((initial_reads, confirming_reads, warm_reads), (1, 1, 0));
        assert_eq!((input(&raw), input(&confirmed), input(&quiet)), (25, 0, 0));
    }

    #[cfg(windows)]
    #[test]
    fn review_neon_h3_windows_warm_usage_uses_one_attribute_handle_per_file() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        for index in 0..3_000 {
            session(
                home.path(),
                &format!("session-{index}"),
                &[(&format!("turn-{index}"), at, 10)],
            );
        }
        let mut initial = Collector::new(0, 60.0, Map::new());
        let mut mature = Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES);
        mature.observed += util::WRITE_TIME_MARGIN * 2;
        collect_within(&mut initial, home.path(), &env(home.path()), mature);
        assert_eq!(initial.fresh[KIND].len(), 3_000);
        let prints = Map::from_iter(initial.fresh[KIND].iter().map(|(key, print)| {
            let mut value = print.to_json();
            value["newestUsageMs"] = Value::from(at);
            (key.clone(), value)
        }));
        let prior = Map::from_iter([(KIND.to_owned(), Value::Object(prints))]);
        let mut warm = Collector::new(0, 60.0, prior);
        let mut mature = Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES);
        mature.observed += util::WRITE_TIME_MARGIN * 2;
        WINDOWS_USAGE_METADATA_HANDLES.with(|count| count.set(0));
        WINDOWS_USAGE_CONTENT_HANDLES.with(|count| count.set(0));
        collect_within(&mut warm, home.path(), &env(home.path()), mature);
        let metadata = WINDOWS_USAGE_METADATA_HANDLES.with(std::cell::Cell::get);
        let content = WINDOWS_USAGE_CONTENT_HANDLES.with(std::cell::Cell::get);
        assert_eq!((metadata, content, input(&warm)), (3_000, 0, 0));
        println!("Windows warm usage.json handles: {metadata} metadata, {content} content");
    }

    #[cfg(unix)]
    #[test]
    fn unix_symlinks_session_listing_does_not_follow_directory_symlinks() {
        let home = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let outside = session(target.path(), "real", &[("outside", now(), 50)]);
        let listed = session(home.path(), "local", &[("local", now(), 20)]);
        std::os::unix::fs::symlink(
            outside.parent().unwrap(),
            listed.parent().unwrap().parent().unwrap().join("linked"),
        )
        .unwrap();
        let mut collector = Collector::new(0, 60.0, Map::new());
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(input(&collector), 20);
        assert!(!collector.usage_partial.contains(KIND));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn unix_non_utf8_folder_name_is_not_reported_as_complete_usage() {
        use std::os::unix::ffi::OsStrExt;

        let home = tempfile::tempdir().unwrap();
        let listed = session(home.path(), "local", &[("local", now(), 20)]);
        let folder = listed.parent().unwrap();
        let renamed = folder.parent().unwrap().join(std::ffi::OsStr::from_bytes(b"\xff"));
        let held = std::fs::rename(folder, &renamed).is_ok();
        let mut collector = Collector::new(0, 60.0, Map::new());
        collect(&mut collector, home.path(), &env(home.path()));
        if held {
            assert!(
                collector.usage_partial.contains(KIND),
                "a folder the scan cannot name is not complete usage"
            );
        } else {
            assert!(
                folder.is_dir() && !renamed.exists(),
                "the name was not made, so no folder was left out"
            );
            assert!(
                !collector.usage_partial.contains(KIND),
                "no folder was left out, so the answer is whole"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_folder_name_that_is_not_utf8_is_refused_and_the_scan_stays_complete() {
        use std::os::unix::ffi::OsStrExt;

        let home = tempfile::tempdir().unwrap();
        let listed = session(home.path(), "local", &[("local", now(), 20)]);
        let folder = listed.parent().unwrap();
        let renamed = folder.parent().unwrap().join(std::ffi::OsStr::from_bytes(b"\xff"));
        assert!(std::fs::rename(folder, renamed).is_err());
        let mut collector = Collector::new(0, 60.0, Map::new());
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(input(&collector), 20);
        assert!(!collector.usage_partial.contains(KIND));
    }

    #[cfg(unix)]
    #[test]
    fn unix_unreadable_folder_is_not_reported_as_complete_usage() {
        use std::os::unix::fs::PermissionsExt;

        let home = tempfile::tempdir().unwrap();
        session(home.path(), "local", &[("local", now(), 20)]);
        let shut = session(home.path(), "shut", &[("shut", now(), 40)]);
        let folder = shut.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut collector = Collector::new(0, 60.0, Map::new());
        collect(&mut collector, home.path(), &env(home.path()));
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(input(&collector), 20);
        assert!(collector.usage_partial.contains(KIND));
    }

    #[test]
    fn a_fork_member_that_is_not_listed_is_never_opened_for_its_group_print() {
        let home = tempfile::tempdir().unwrap();
        let at = now();
        let parent = session(home.path(), "p-1", &[("t-1", at, 5)]);
        let child = session(home.path(), "c-1", &[("t-1", at, 5), ("t-2", at, 7)]);
        let place = |usage: PathBuf, id: &str, fork_of: Option<&str>, listed: bool| Session {
            dir: usage.parent().unwrap().to_path_buf(),
            usage,
            id: id.to_owned(),
            fork_of: fork_of.map(str::to_owned),
            mark_known: true,
            listed,
            revision: None,
            workspace_revision: Ok(None),
        };
        let collector = Collector::new(0, 60.0, Map::new());
        let listed = [
            place(parent.clone(), "p-1", None, true),
            place(child.clone(), "c-1", Some("p-1"), true),
        ];
        assert!(group_deps(&collector, &listed, &[0, 1]).is_some());
        let unlisted = [
            place(parent, "p-1", None, true),
            place(child, "c-1", Some("p-1"), false),
        ];
        assert!(group_deps(&collector, &unlisted, &[0, 1]).is_none());
    }

    #[test]
    fn a_turn_ahead_of_a_skewed_clock_is_counted_by_a_later_pass_over_the_unchanged_file() {
        let home = tempfile::tempdir().unwrap();
        let now = now();
        session(home.path(), "s-skew", &[("t-1", now - 30 * 60_000, 75)]);
        let mut skewed = Collector::new(0, 60.0, Map::new());
        skewed.now_ms -= 2 * 3_600_000;
        collect(&mut skewed, home.path(), &env(home.path()));
        assert_eq!(input(&skewed), 0, "the turn is ahead of this clock");
        let (key, print) = skewed.fresh[KIND].iter().next().expect("the session is confirmed");
        let (key, print) = (key.clone(), print.to_json());
        let prior = serde_json::json!({ KIND: { key.clone(): print } });
        let mut later = Collector::new(0, 60.0, prior.as_object().unwrap().clone());
        collect(&mut later, home.path(), &env(home.path()));
        assert_eq!(input(&later), 75, "nothing was confirmed, so the next pass counts it");
        assert!(!later.usage_partial.contains(KIND));
    }

    #[test]
    fn another_tools_cut_neither_stops_nor_completes_grok_build() {
        let home = tempfile::tempdir().unwrap();
        session(home.path(), "s-1", &[("t-1", now() - 3_600_000, 100)]);
        let mut collector = Collector::new(0, 60.0, Map::new());
        collector.files_seen = MAX_FILES;
        collector.truncated = true;
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(input(&collector), 100, "Grok Build has its own budget");
        assert_eq!(collector.fresh[KIND].len(), 1, "the session is confirmed");
        assert!(
            !collector.usage_partial.contains(KIND),
            "a whole Grok Build read is complete"
        );
        assert_eq!(collector.files_seen, MAX_FILES, "the shared count is left as it was");
    }

    #[test]
    fn a_grok_build_cut_only_confirms_files_it_read_completely() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        session(home.path(), "s-1", &[("t-1", at, 100)]);
        session(home.path(), "s-2", &[("t-2", at, 50)]);
        for (files, bytes, tokens) in [(1, MAX_PASS_BYTES, 100), (MAX_PASS_FILES, 10, 0)] {
            let mut collector = Collector::new(0, 60.0, Map::new());
            collect_within(&mut collector, home.path(), &env(home.path()), Pass::new(files, bytes));
            assert!(
                collector.usage_partial.contains(KIND),
                "a cut Grok Build read is partial"
            );
            assert_eq!(
                input(&collector),
                tokens,
                "a cut never sends rows from a partly read file"
            );
            assert_eq!(
                collector.fresh.get(KIND).map_or(0, BTreeMap::len),
                usize::from(tokens != 0)
            );
        }
    }

    #[test]
    fn review_neon_h4_a_cut_cold_scan_commits_a_fully_read_independent_group() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        let first = session(home.path(), "a-first", &[("first", at, 100)]);
        session(home.path(), "b-other", &[("other", at, 50)]);
        for limits in [
            (1, MAX_PASS_BYTES),
            (MAX_PASS_FILES, std::fs::metadata(&first).unwrap().len()),
        ] {
            let mut collector = Collector::new(0, 60.0, Map::new());
            let mut cut = Pass::new(limits.0, limits.1);
            cut.observed += util::WRITE_TIME_MARGIN * 2;
            collect_within(&mut collector, home.path(), &env(home.path()), cut);
            assert!(collector.usage_partial.contains(KIND));
            assert_eq!(
                input(&collector),
                100,
                "the byte or file cut cannot discard a sound, covered unit: {limits:?}"
            );
            assert_eq!(collector.fresh[KIND].len(), 1);
            let mut print = collector.fresh[KIND][&fixture_key(&first)].to_json();
            print["newestUsageMs"] = Value::from(at);
            let prints = Map::from_iter([(fixture_key(&first), print)]);
            let prior = Map::from_iter([(KIND.to_owned(), Value::Object(prints))]);
            let mut resumed = Collector::new(0, 60.0, prior);
            let mut cut = Pass::new(limits.0, limits.1);
            cut.observed += util::WRITE_TIME_MARGIN * 2;
            collect_within(&mut resumed, home.path(), &env(home.path()), cut);
            assert_eq!(
                input(&resumed),
                50,
                "a later pass advances past the confirmed group: {limits:?}"
            );
            assert!(!resumed.usage_partial.contains(KIND));
        }
    }

    #[test]
    fn a_grok_pass_that_ends_at_its_file_limit_names_the_limit() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        for index in 0..3 {
            session(home.path(), &format!("s{index}"), &[("t", at, 10)]);
        }
        let mut collector = Collector::new(0, 60.0, Map::new());
        let mut cut = Pass::new(1, MAX_PASS_BYTES);
        cut.observed += util::WRITE_TIME_MARGIN * 2;
        collect_within(&mut collector, home.path(), &env(home.path()), cut);
        let named = collector.cuts[KIND];
        assert_eq!(named.limit, ScanLimit::Files, "{named:?}");
        assert_eq!(named.of, 1, "{named:?}");
        assert_eq!(named.reached, 1, "{named:?}");
    }

    #[test]
    fn a_grok_pass_that_ends_at_its_byte_limit_names_the_limit() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        let first = session(home.path(), "a", &[("t", at, 10)]);
        let size = std::fs::metadata(&first).unwrap().len();
        session(home.path(), "b", &[("t", at, 10)]);
        let mut collector = Collector::new(0, 60.0, Map::new());
        let mut cut = Pass::new(MAX_PASS_FILES, size);
        cut.observed += util::WRITE_TIME_MARGIN * 2;
        collect_within(&mut collector, home.path(), &env(home.path()), cut);
        let named = collector.cuts[KIND];
        assert_eq!(named.limit, ScanLimit::Bytes, "{named:?}");
        assert_eq!(named.of, size, "{named:?}");
    }

    fn raw_session(home: &Path, id: &str, turns: Vec<Value>) -> PathBuf {
        let folder = home.join(".grok/agent-host/sessions").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let usage = folder.join("usage.json");
        std::fs::write(&usage, serde_json::json!({"sessionId": id, "turns": turns}).to_string()).unwrap();
        usage
    }

    fn priced(turn: &str, at: i64, model: &str, input: u64, ticks: u64) -> Value {
        serde_json::json!({"turnId": turn, "endedAt": util::iso_from_ms(at), "primaryModelId": model,
            "inputTokens": input, "outputTokens": 0, "totalTokens": input, "costUsdTicks": ticks})
    }

    fn grok_rows(collector: &Collector) -> Vec<&crate::collector::Row> {
        collector.row_list.iter().filter(|row| row.kind == KIND).collect()
    }

    #[test]
    fn the_last_file_of_a_pass_is_held_to_what_is_left_of_the_byte_budget() {
        let home = tempfile::tempdir().unwrap();
        let usage = session(home.path(), "s-1", &[("t-1", now() - 3_600_000, 100)]);
        let size = std::fs::metadata(&usage).unwrap().len();
        let mut over = Collector::new(0, 60.0, Map::new());
        collect_within(
            &mut over,
            home.path(),
            &env(home.path()),
            Pass::new(MAX_PASS_FILES, size - 1),
        );
        assert!(
            over.usage_partial.contains(KIND),
            "a file past the budget is a cut pass"
        );
        assert_eq!(input(&over), 0, "nothing over the budget is committed");
        assert!(over.fresh.get(KIND).is_none_or(BTreeMap::is_empty));
        let mut exact = Collector::new(0, 60.0, Map::new());
        collect_within(
            &mut exact,
            home.path(),
            &env(home.path()),
            Pass::new(MAX_PASS_FILES, size),
        );
        assert_eq!(input(&exact), 100, "a file that fits exactly is read");
        assert!(!exact.usage_partial.contains(KIND), "an exact fit is complete");
        assert_eq!(exact.fresh[KIND].len(), 1);
    }

    #[test]
    fn a_full_session_row_table_leaves_the_session_for_a_pass_with_room() {
        let home = tempfile::tempdir().unwrap();
        session(home.path(), "s-1", &[("t-1", now() - 3_600_000, 100)]);
        let mut full = Collector::new(0, 60.0, Map::new());
        full.truncated = true;
        for index in 0..crate::collector::MAX_SROWS {
            full.srow_list.push(crate::collector::SessionRow {
                kind: "devin".to_owned(),
                filekey: format!("devin-{index}"),
                session: format!("session-{index}"),
                model: "m".to_owned(),
                provider: None,
                first: 0,
                last: 0,
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            });
        }
        collect(&mut full, home.path(), &env(home.path()));
        assert!(
            full.usage_partial.contains(KIND),
            "a breakdown that has no room is a partial read"
        );
        assert!(
            grok_rows(&full).is_empty(),
            "nothing is sent without its session breakdown"
        );
        let confirmed = full.fresh.get(KIND).cloned().unwrap_or_default();
        assert!(confirmed.is_empty(), "the file stays open for the next pass");
        let prior: Map<String, Value> = confirmed
            .into_iter()
            .map(|(key, print)| (key, print.to_json()))
            .collect();
        let prior = serde_json::json!({ KIND: prior });
        let mut room = Collector::new(0, 60.0, prior.as_object().unwrap().clone());
        collect(&mut room, home.path(), &env(home.path()));
        let session_input: u64 = room
            .srow_list
            .iter()
            .filter(|row| row.kind == KIND)
            .map(|row| row.tokens[0])
            .sum();
        assert_eq!(session_input, 100, "the next pass with room sends the breakdown");
        assert_eq!(input(&room), 100);
        assert!(!room.usage_partial.contains(KIND));
    }

    #[test]
    fn a_stamped_zero_and_a_stamped_charge_of_one_hour_take_the_one_row_the_collector_groups_them_in() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        raw_session(
            home.path(),
            "s-1",
            vec![
                priced("t-1", at, "grok-4.6", 1, 0),
                priced("t-2", at, "grok-4.6", 2, 100_000_000),
            ],
        );
        let mut collector = Collector::new(0, 60.0, Map::new());
        for index in 0..MAX_ROWS - 1 {
            collector.row_list.push(crate::collector::Row {
                kind: "devin".to_owned(),
                filekey: format!("devin-{index}"),
                model: "m".to_owned(),
                provider: None,
                hour: "2026-12-01 00:00".to_owned(),
                session: None,
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            });
        }
        collect(&mut collector, home.path(), &env(home.path()));
        let rows = grok_rows(&collector);
        assert_eq!(rows.len(), 1, "one stamped class, one row");
        assert_eq!(rows[0].tokens[0], 3);
        assert!(!collector.usage_partial.contains(KIND), "an exact fit is complete");
    }

    #[test]
    fn a_file_whose_real_rows_fit_the_limit_is_read_whole() {
        let home = tempfile::tempdir().unwrap();
        let start = now() - 3_600_000;
        let mut turns = Vec::new();
        for hour in 0..736i64 {
            for model in 0..34 {
                let at = start - hour * 3_600_000;
                let name = format!("grok-m{model:02}");
                turns.push(priced(&format!("t-{hour}-{model}-a"), at, &name, 1, 0));
                turns.push(priced(&format!("t-{hour}-{model}-b"), at, &name, 1, 100));
            }
        }
        let usage = raw_session(home.path(), "s-1", turns);
        assert!(std::fs::metadata(&usage).unwrap().len() < MAX_USAGE_BYTES);
        let mut collector = Collector::new(0, 60.0, Map::new());
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(grok_rows(&collector).len(), 25_024);
        assert_eq!(input(&collector), 50_048);
        assert!(!collector.usage_partial.contains(KIND));
    }

    #[test]
    fn a_page_never_splits_rows_that_share_a_cursor_key() {
        let row = |hour: &str, cost: f64, stamped: bool| Paged {
            key: AggregateKey::Row {
                h: hour.to_owned(),
                p: String::new(),
                m: "grok-4.6".to_owned(),
                s: String::new(),
                c: cost > 0.0,
            },
            hour: Some(hour.to_owned()),
            session: None,
            model: "grok-4.6".to_owned(),
            span: (0, 0),
            tokens: [1, 0, 0, 0],
            cost,
            events: 1,
            stamped,
        };
        let rows = [
            row("h1", 0.0, false),
            row("h2", 0.5, false),
            row("h2", 0.5, true),
            row("h3", 0.0, false),
        ];
        let (page, finished) = page_of(&rows, None, (2, 0));
        assert_eq!((page.len(), finished), (1, false));
        let (page, finished) = page_of(&rows, Some(&rows[0].key), (2, 0));
        assert_eq!((page.len(), finished), (2, false));
        let (page, finished) = page_of(&rows, Some(&rows[2].key), (2, 0));
        assert_eq!((page.len(), finished), (1, true));
        let (page, finished) = page_of(&rows, Some(&rows[3].key), (0, 0));
        assert_eq!((page.len(), finished), (0, true));
    }

    #[test]
    fn grok_gaps_settled_deadline_cuts_converge_across_all_three_classes() {
        let at = now() - 3_600_000;
        let settled_scan = |home: &Path, prior: Map<String, Value>, max_files: usize| {
            let mut collector = Collector::new(0, 60.0, prior);
            let mut pass = Pass::new(max_files, MAX_PASS_BYTES);
            pass.observed += util::WRITE_TIME_MARGIN * 2;
            collect_within(&mut collector, home, &env(home), pass);
            collector
        };
        let merge_prints = |prior: &mut Map<String, Value>, collector: &Collector| {
            let grok = prior
                .entry(KIND.to_owned())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .unwrap();
            for key in collector.replaced_files_for(KIND) {
                grok.remove(&key);
            }
            for (key, print) in collector.fresh.get(KIND).into_iter().flatten() {
                let mut value = print.to_json();
                value["newestUsageMs"] = Value::from(at);
                grok.insert(key.clone(), value);
            }
        };

        let home = tempfile::tempdir().unwrap();
        let orphan = session(home.path(), "a-orphan", &[("t-orphan", at, 20)]);
        std::fs::write(orphan.parent().unwrap().join(FORK_MARK), "gone-root").unwrap();
        session(home.path(), "z-donor", &[("t-donor", at, 100)]);
        let mut prior = Map::new();
        let p1 = settled_scan(home.path(), prior.clone(), 1);
        assert_eq!(input(&p1), 100);
        assert!(p1.usage_partial.contains(KIND));
        merge_prints(&mut prior, &p1);
        let p2 = settled_scan(home.path(), prior.clone(), 1);
        assert_eq!(input(&p2), 20);
        assert!(!p2.usage_partial.contains(KIND));
        merge_prints(&mut prior, &p2);
        let p3 = settled_scan(home.path(), prior, 1);
        assert_eq!(input(&p3), 0);
        assert!(!p3.usage_partial.contains(KIND));

        let home = tempfile::tempdir().unwrap();
        let deleted = session(home.path(), "a-deleted", &[("t-del", at, 100)]);
        let keep1 = session(home.path(), "b-keep", &[("t-k1", at, 150)]);
        let keep2 = session(home.path(), "c-keep", &[("t-k2", at, 80)]);
        let hour = util::hour_label(at, now()).unwrap();
        let mut legacy = Map::new();
        for (path, tokens) in [(&deleted, 100u64), (&keep1, 150), (&keep2, 80)] {
            let mut print = util::fingerprint(path).unwrap();
            print.usage_clock = true;
            print.newest_usage_ms = Some(at);
            let mut value = print.to_json();
            let mut hours = LegacyHours::default();
            hours.push(&hour, "grok-4.6", [tokens, 0, 0, 0], 1, 0.0, false);
            value[LEGACY_HOURS_PROOF] = Value::String(hours.digest());
            legacy.insert(fixture_key(path), value);
        }
        std::fs::remove_dir_all(deleted.parent().unwrap()).unwrap();
        let mut prior = Map::from_iter([(KIND.to_owned(), Value::Object(legacy))]);
        let mut complete = false;
        for _ in 0..5 {
            let collector = settled_scan(home.path(), prior.clone(), 1);
            merge_prints(&mut prior, &collector);
            if !collector.usage_partial.contains(KIND) {
                complete = true;
                break;
            }
        }
        assert!(
            complete,
            "settled deleted-opaque legacy home must converge under max_files=1"
        );
        assert_eq!(prior[KIND].as_object().unwrap().len(), 2);
        assert!(
            prior[KIND]
                .as_object()
                .unwrap()
                .values()
                .all(|print| print.get("grokTurns").is_some())
        );

        let home = tempfile::tempdir().unwrap();
        let parent = session(home.path(), "a-parent", &[("lf-shared", at, 40)]);
        let child = session(home.path(), "b-child", &[("lf-shared", at, 40), ("lf-own", at, 15)]);
        std::fs::write(child.parent().unwrap().join(FORK_MARK), "a-parent").unwrap();
        let orphan1 = session(home.path(), "c-orphan", &[("lo-1", at, 100)]);
        std::fs::write(orphan1.parent().unwrap().join(FORK_MARK), "gone-1").unwrap();
        let orphan2 = session(home.path(), "d-orphan", &[("lo-2", at, 25)]);
        std::fs::write(orphan2.parent().unwrap().join(FORK_MARK), "gone-2").unwrap();
        let mut legacy = Map::new();
        for (path, turns) in [
            (&parent, &[("lf-shared", 40u64)][..]),
            (&child, &[("lf-shared", 40), ("lf-own", 15)][..]),
            (&orphan1, &[("lo-1", 100)][..]),
            (&orphan2, &[("lo-2", 25)][..]),
        ] {
            let mut print = util::fingerprint(path).unwrap();
            print.usage_clock = true;
            print.newest_usage_ms = Some(at);
            let mut value = print.to_json();
            let mut hours = LegacyHours::default();
            for &(_, tokens) in turns {
                hours.push(&hour, "grok-4.6", [tokens, 0, 0, 0], 1, 0.0, false);
            }
            value[LEGACY_HOURS_PROOF] = Value::String(hours.digest());
            legacy.insert(fixture_key(path), value);
        }
        let mut prior = Map::from_iter([(KIND.to_owned(), Value::Object(legacy))]);
        let mut complete = false;
        for _ in 0..6 {
            let collector = settled_scan(home.path(), prior.clone(), 2);
            merge_prints(&mut prior, &collector);
            if !collector.usage_partial.contains(KIND) {
                complete = true;
                break;
            }
        }
        assert!(
            complete,
            "settled legacy live-fork and legacy orphans must converge under max_files=2"
        );
        assert_eq!(prior[KIND].as_object().unwrap().len(), 3);
        assert!(
            prior[KIND]
                .as_object()
                .unwrap()
                .values()
                .all(|print| print.get("grokTurns").is_some())
        );

        let home = tempfile::tempdir().unwrap();
        let o1 = session(home.path(), "r78-orphan-1", &[("r78-1", at, 100)]);
        let o2 = session(home.path(), "r78-orphan-2", &[("r78-2", at, 25)]);
        let mut raw_legacy = Map::new();
        for path in [&o1, &o2] {
            let mut print = util::fingerprint(path).unwrap();
            print.usage_clock = true;
            print.newest_usage_ms = Some(at);
            raw_legacy.insert(fixture_key(path), print.to_json());
        }
        std::fs::write(o1.parent().unwrap().join(FORK_MARK), "gone-r78-1").unwrap();
        std::fs::write(o2.parent().unwrap().join(FORK_MARK), "gone-r78-2").unwrap();
        let mut prior = Map::from_iter([(KIND.to_owned(), Value::Object(raw_legacy))]);
        let mut complete = false;
        for _ in 0..4 {
            let collector = settled_scan(home.path(), prior.clone(), 1);
            merge_prints(&mut prior, &collector);
            if !collector.usage_partial.contains(KIND) {
                complete = true;
                break;
            }
        }
        assert!(
            complete,
            "settled raw r78 legacy orphans without grokLegacyHours must converge under max_files=1"
        );
        assert_eq!(prior[KIND].as_object().unwrap().len(), 2);
        assert!(
            prior[KIND]
                .as_object()
                .unwrap()
                .values()
                .all(|print| print.get("grokTurns").is_some())
        );
    }

    #[test]
    fn grok_gaps_sol_h4_untouched_home_matches_ar40_rows_fingerprints_and_open_counts() {
        let at = now() - 3_600_000;
        let home = tempfile::tempdir().unwrap();
        let legacy_path = session(home.path(), "a-legacy", &[("t-leg", at, 100)]);
        let mut print = util::fingerprint(&legacy_path).unwrap();
        print.usage_clock = true;
        print.newest_usage_ms = Some(at);
        let mut legacy = Map::new();
        legacy.insert(fixture_key(&legacy_path), print.to_json());
        let new_path = session(home.path(), "b-new", &[("t-new", at, 20)]);
        let new_key = fixture_key(&new_path);
        let legacy_key = fixture_key(&legacy_path);
        let mut prior = Map::from_iter([(KIND.to_owned(), Value::Object(legacy))]);
        let scan = |prior: Map<String, Value>, max_files: usize| {
            let mut collector = Collector::new(0, 60.0, prior);
            let mut pass = Pass::new(max_files, MAX_PASS_BYTES);
            pass.observed += util::WRITE_TIME_MARGIN * 2;
            ownership::read_all(&mut collector, &mut pass, home.path(), &env(home.path()));
            (collector, pass)
        };
        let (p1, pass1) = scan(prior.clone(), 1);
        assert_eq!(input(&p1), 20);
        assert_eq!(pass1.files, 1);
        assert!(!pass1.whole);
        assert!(p1.fresh[KIND].contains_key(&new_key));
        assert!(!p1.fresh[KIND].contains_key(&legacy_key));
        for (key, print) in p1.fresh.get(KIND).into_iter().flatten() {
            let mut value = print.to_json();
            value["newestUsageMs"] = Value::from(at);
            prior[KIND].as_object_mut().unwrap().insert(key.clone(), value);
        }
        let (p2, pass2) = scan(prior.clone(), 1);
        assert_eq!(input(&p2), 100);
        assert_eq!(pass2.files, 1);
        assert!(pass2.whole);
        assert!(p2.fresh[KIND].contains_key(&legacy_key));
        for (key, print) in p2.fresh.get(KIND).into_iter().flatten() {
            let mut value = print.to_json();
            value["newestUsageMs"] = Value::from(at);
            prior[KIND].as_object_mut().unwrap().insert(key.clone(), value);
        }
        let (p3, pass3) = scan(prior, 1);
        assert_eq!(input(&p3), 0);
        assert_eq!(pass3.files, 0);
        assert!(pass3.whole);
    }

    #[test]
    fn grok_gaps_sol_h3_settled_exact_cut_does_not_discard_preserved_legacy() {
        let at = now() - 3_600_000;
        let home = tempfile::tempdir().unwrap();
        let deleted = session(home.path(), "a-deleted", &[("del-t", at, 100)]);
        let legacy = session(home.path(), "b-legacy", &[("leg-t", at, 150)]);
        let saved = session(home.path(), "c-saved", &[("shared-t", at, 80)]);
        let hour = util::hour_label(at, now()).unwrap();
        let settled_scan = |prior: Map<String, Value>, max_files: usize| {
            let mut collector = Collector::new(0, 60.0, prior);
            let mut pass = Pass::new(max_files, MAX_PASS_BYTES);
            pass.observed += util::WRITE_TIME_MARGIN * 2;
            collect_within(&mut collector, home.path(), &env(home.path()), pass);
            collector
        };
        let seed = settled_scan(Map::new(), MAX_PASS_FILES);
        let mut prints = Map::new();
        for (key, print) in &seed.fresh[KIND] {
            let mut value = print.to_json();
            value["newestUsageMs"] = Value::from(at);
            prints.insert(key.clone(), value);
        }
        let deleted_key = fixture_key(&deleted);
        let legacy_key = fixture_key(&legacy);
        let saved_key = fixture_key(&saved);
        for (key, tokens) in [(&deleted_key, 100u64), (&legacy_key, 150)] {
            let obj = prints[key].as_object_mut().unwrap();
            obj.remove("grokTurns");
            let mut hours = LegacyHours::default();
            hours.push(&hour, "grok-4.6", [tokens, 0, 0, 0], 1, 0.0, false);
            obj.insert(LEGACY_HOURS_PROOF.into(), Value::String(hours.digest()));
        }
        std::fs::remove_dir_all(deleted.parent().unwrap()).unwrap();
        let added = session(home.path(), "d-new", &[("shared-t", at, 80), ("own-t", at, 20)]);
        let mut prior = Map::from_iter([(KIND.to_owned(), Value::Object(prints))]);
        let p1 = settled_scan(prior.clone(), 2);
        assert!(
            p1.fresh.get(KIND).is_some_and(|fresh| fresh.contains_key(&legacy_key)),
            "b-legacy must migrate on pass 1 when c-saved cannot fit in max_files=2"
        );
        assert!(p1.usage_partial.contains(KIND));
        for key in p1.replaced_files_for(KIND) {
            prior[KIND].as_object_mut().unwrap().remove(&key);
        }
        for (key, print) in p1.fresh.get(KIND).into_iter().flatten() {
            let mut value = print.to_json();
            value["newestUsageMs"] = Value::from(at);
            prior[KIND].as_object_mut().unwrap().insert(key.clone(), value);
        }
        let p2 = settled_scan(prior.clone(), 2);
        assert!(!p2.usage_partial.contains(KIND));
        assert!(p2.is_replaced(KIND, &deleted_key));
        assert!(p2.fresh[KIND].contains_key(&fixture_key(&added)));
        assert!(prior[KIND].as_object().unwrap().contains_key(&saved_key));
    }
}
