use crate::collector::{Collector, Tokens};
use crate::fsx::private_files::{
    DirLock, HeldLock, TEMP_SUFFIX, locked_dir, private_dir, publish, read_capped, write_replacing, write_temp,
};
use crate::prior::{CompactHash, PriorKindMap, PriorPrint, PriorState};
use crate::read::fast_hash::key_hash;
use crate::sealed_bin::{Reader, Writer, unsealed};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const ENTRY_MAGIC: &[u8; 8] = b"AACRECE1";
const REREAD_MAGIC: &[u8; 8] = b"AACRECR1";
const SPILL_MAGIC: &[u8; 8] = b"AACRECF1";
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_REREAD_BYTES: u64 = 4 * 1024 * 1024;
const ENTRY_SUFFIX: &str = ".rec";
const KEPT_SUFFIX: &str = ".kep";
const REREAD_NAME: &str = "reread.bin";
const FRESH_SUFFIX: &str = ".fresh";
pub const FOLDER: &str = "analytics-records-v1";
const KINDS: [&str; 9] = [
    "antigravity",
    "claude",
    "codex",
    "cursor",
    "devin",
    "grok",
    "muse",
    "omp",
    "vibe",
];
const SESSION_KINDS: [&str; 6] = ["claude", "codex", "grok", "muse", "omp", "vibe"];
const TOMBSTONE_KINDS: [&str; 8] = ["claude", "codex", "cursor", "devin", "grok", "muse", "omp", "vibe"];
pub const TOMBSTONE_HEAD: &str = "aac-gone-v1:";
const BACKFILL_BYTES: u64 = 512 * 1024 * 1024;
const SPILL_RECORD_BUDGET: usize = 16_384;
const STAGE_MEM_BUDGET: usize = 2 * 1024 * 1024;
const EXISTING_REC: u8 = 1;
const EXISTING_KEPT: u8 = 2;
const EXISTING_BOTH: u8 = EXISTING_REC | EXISTING_KEPT;

pub fn kind_folder(kind: &str) -> String {
    format!("{kind}.r{}", crate::read::reader_revision(kind))
}

pub(crate) fn is_tombstone(print: &PriorPrint) -> bool {
    print.head_string().is_some_and(|head| head.starts_with(TOMBSTONE_HEAD))
}

pub(crate) fn is_fresh_tombstone(print: &crate::util::Print) -> bool {
    print.head.starts_with(TOMBSTONE_HEAD)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Whole,
    Extend,
    Exact,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reconcile {
    KeepFresh,
    CarryOld { fail_if_missing: bool },
    RecoverMissing,
}

impl Reconcile {
    fn of(mode: Mode, partial_read: bool) -> Self {
        match (mode, partial_read) {
            (Mode::Extend, _) => Self::CarryOld { fail_if_missing: true },
            (_, true) => Self::CarryOld { fail_if_missing: false },
            (Mode::Whole, false) => Self::RecoverMissing,
            (Mode::Exact, false) => Self::KeepFresh,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Verified,
    Estimated,
}

pub struct Record<'a> {
    pub kind: &'a str,
    pub filekey: &'a str,
    pub ids: &'a [&'a str],
    pub at: i64,
    pub hour: &'a str,
    pub model: &'a str,
    pub provider: Option<&'a str>,
    pub session: Option<&'a str>,
    pub tokens: Tokens,
    pub cost: f64,
    pub clock: Clock,
    pub stamped: bool,
    pub events: u64,
}

#[derive(Clone)]
enum Ids {
    One(u64),
    Many(Box<[u64]>),
}

impl From<Vec<u64>> for Ids {
    fn from(ids: Vec<u64>) -> Ids {
        match ids.as_slice() {
            [id] => Ids::One(*id),
            _ => Ids::Many(ids.into_boxed_slice()),
        }
    }
}

impl std::ops::Deref for Ids {
    type Target = [u64];

    fn deref(&self) -> &[u64] {
        match self {
            Ids::One(id) => std::slice::from_ref(id),
            Ids::Many(ids) => ids,
        }
    }
}

#[derive(Clone)]
struct Rec {
    ids: Ids,
    at: i64,
    model: u32,
    provider: u32,
    session: u32,
    tokens: Tokens,
    cost: f64,
    clock: Clock,
    stamped: bool,
    eventless: bool,
    kept: bool,
}

impl Rec {
    fn as_record<'a>(&self, kind: &'a str, filekey: &'a str, names: &'a Names, hour: &'a str) -> Record<'a> {
        Record {
            kind,
            filekey,
            ids: &[],
            at: self.at,
            hour,
            model: names.text(self.model).unwrap_or_default(),
            provider: names.text(self.provider),
            session: names.text(self.session),
            tokens: self.tokens,
            cost: self.cost,
            clock: self.clock,
            stamped: self.stamped,
            events: u64::from(!self.eventless),
        }
    }
}

const NAMES_SCANNED: usize = 16;

#[derive(Default)]
struct Names {
    list: Vec<Box<str>>,
    index: Option<HashMap<Box<str>, u32>>,
}

impl Names {
    fn find(&self, text: &str) -> Option<u32> {
        match &self.index {
            Some(index) => index.get(text).copied(),
            None => self
                .list
                .iter()
                .position(|name| &**name == text)
                .map(|at| at as u32 + 1),
        }
    }

    fn add(&mut self, text: &str) -> u32 {
        self.list.push(text.into());
        let id = self.list.len() as u32;
        match self.index.as_mut() {
            Some(index) => {
                index.insert(text.into(), id);
            }
            None if self.list.len() > NAMES_SCANNED => {
                self.index = Some(
                    self.list
                        .iter()
                        .enumerate()
                        .map(|(at, name)| (name.clone(), at as u32 + 1))
                        .collect(),
                );
            }
            None => {}
        }
        id
    }

    fn id(&mut self, text: Option<&str>) -> u32 {
        let Some(text) = text else {
            return 0;
        };
        self.find(text).unwrap_or_else(|| self.add(text))
    }

    fn text(&self, id: u32) -> Option<&str> {
        id.checked_sub(1)
            .and_then(|i| self.list.get(i as usize))
            .map(|name| &**name)
    }
}

#[derive(Default)]
struct IdSet(Vec<u64>);

impl IdSet {
    fn of(mut ids: Vec<u64>) -> IdSet {
        ids.sort_unstable();
        ids.dedup();
        ids.shrink_to_fit();
        IdSet(ids)
    }

    fn contains(&self, id: &u64) -> bool {
        self.0.binary_search(id).is_ok()
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Default)]
struct Records {
    names: Names,
    recs: Vec<Rec>,
    seen: Vec<u64>,
    sessions: Option<HashSet<String>>,
    spilled: bool,
}

impl Records {
    fn note(&mut self, usage: &Record<'_>) {
        let mut ids: Vec<u64> = usage.ids.iter().map(|id| key_hash(id)).collect();
        ids.sort_unstable();
        ids.dedup();
        let rec = Rec {
            ids: Ids::from(ids),
            at: usage.at,
            model: self.names.id(Some(usage.model)),
            provider: self.names.id(usage.provider),
            session: self.names.id(usage.session),
            tokens: usage.tokens,
            cost: usage.cost,
            clock: usage.clock,
            stamped: usage.stamped,
            eventless: usage.events == 0,
            kept: false,
        };
        if self.recs.capacity() == 0 {
            self.recs.reserve_exact(1);
        }
        self.recs.push(rec);
    }

    fn adopt(&mut self, from: &Names, rec: &Rec, kept: bool) -> Rec {
        Rec {
            model: self.names.id(from.text(rec.model)),
            provider: self.names.id(from.text(rec.provider)),
            session: self.names.id(from.text(rec.session)),
            kept,
            ..rec.clone()
        }
    }

    fn saw(&mut self, ids: &[&str]) {
        self.seen.extend(ids.iter().map(|id| key_hash(id)));
    }

    fn has_session(&self, session: Option<&str>) -> bool {
        self.sessions
            .as_ref()
            .is_none_or(|sessions| session.is_none_or(|session| sessions.contains(session)))
    }

    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.recs
            .iter()
            .flat_map(|rec| rec.ids.iter().copied())
            .chain(self.seen.iter().copied())
    }

    fn mem_items(&self) -> usize {
        self.recs.len() + self.seen.len()
    }

    fn spill_path(dir: &Path, filekey: &str) -> PathBuf {
        dir.join(format!("{filekey}{FRESH_SUFFIX}{TEMP_SUFFIX}"))
    }

    #[cfg(test)]
    fn spill(&mut self, dir: &Path, home: &str, kind: &str, filekey: &str) {
        let ready = private_dir(dir).is_some();
        self.spill_with_dir(dir, home, kind, filekey, ready);
    }

    fn spill_with_dir(&mut self, dir: &Path, home: &str, kind: &str, filekey: &str, dir_ready: bool) {
        if self.recs.is_empty() || !self.restore(dir, home, kind, filekey) {
            self.recs.shrink_to_fit();
            self.seen.shrink_to_fit();
            return;
        }
        let bytes = self.spill_bytes(home, kind, filekey);
        let written = dir_ready && write_temp(dir, &format!("{filekey}{FRESH_SUFFIX}"), &bytes).is_ok();
        drop(bytes);
        if !written {
            self.recs.shrink_to_fit();
            self.seen.shrink_to_fit();
            return;
        }
        *self = Records {
            spilled: true,
            ..Records::default()
        };
    }

    fn spill_bytes(&self, home: &str, kind: &str, filekey: &str) -> Vec<u8> {
        let entry = self.encode(home, kind, filekey, crate::read::reader_revision(kind));
        let mut out = Writer(SPILL_MAGIC.to_vec());
        out.u32(self.seen.len() as u32);
        for id in &self.seen {
            out.u64(*id);
        }
        match &self.sessions {
            None => out.u8(0),
            Some(sessions) => {
                out.u8(1);
                out.u32(sessions.len() as u32);
                for session in sessions {
                    out.str(session);
                }
            }
        }
        out.0.extend_from_slice(&entry);
        drop(entry);
        out.sealed()
    }

    fn unspill(dir: &Path, home: &str, kind: &str, filekey: &str) -> Option<Records> {
        let bytes = read_capped(&Self::spill_path(dir, filekey), MAX_ENTRY_BYTES)?;
        let end = unsealed(&bytes, SPILL_MAGIC)?;
        let mut input = Reader {
            data: &bytes[..end],
            at: SPILL_MAGIC.len(),
        };
        let count = input.count(8)?;
        let mut seen = Vec::with_capacity(count);
        for _ in 0..count {
            seen.push(input.u64()?);
        }
        let sessions = match input.u8()? {
            0 => None,
            1 => {
                let count = input.count(4)?;
                let mut sessions = HashSet::with_capacity(count);
                for _ in 0..count {
                    sessions.insert(input.str()?.to_string());
                }
                Some(sessions)
            }
            _ => return None,
        };
        let mut records = Records::decode(
            &bytes[input.at..end],
            home,
            kind,
            filekey,
            crate::read::reader_revision(kind),
        )?;
        records.seen = seen;
        records.sessions = sessions;
        Some(records)
    }

    fn read_ids(&self, dir: &Path, home: &str, kind: &str, filekey: &str) -> Option<Vec<u64>> {
        if !self.spilled {
            return Some(self.ids().collect());
        }
        let stored = Self::unspill(dir, home, kind, filekey)?;
        Some(stored.ids().chain(self.ids()).collect())
    }

    fn restore(&mut self, dir: &Path, home: &str, kind: &str, filekey: &str) -> bool {
        if !self.spilled {
            return true;
        }
        let stored = Self::unspill(dir, home, kind, filekey);
        let _ = fs::remove_file(Self::spill_path(dir, filekey));
        let Some(mut stored) = stored else {
            return false;
        };
        for rec in std::mem::take(&mut self.recs) {
            let later = stored.adopt(&self.names, &rec, rec.kept);
            stored.recs.push(later);
        }
        stored.seen.append(&mut self.seen);
        if self.sessions.is_some() {
            stored.sessions = self.sessions.take();
        }
        *self = stored;
        true
    }

    fn encode(&self, home: &str, kind: &str, filekey: &str, revision: u16) -> Vec<u8> {
        let mut out = Writer(ENTRY_MAGIC.to_vec());
        out.str(home);
        out.str(kind);
        out.str(filekey);
        out.u32(u32::from(revision));
        out.u32(self.names.list.len() as u32);
        for name in &self.names.list {
            out.str(name);
        }
        out.u32(self.recs.len() as u32);
        for rec in &self.recs {
            out.varint(rec.ids.len() as u64);
            for id in rec.ids.iter() {
                out.u64(*id);
            }
            out.u64(rec.at as u64);
            out.varint(u64::from(rec.model));
            out.varint(u64::from(rec.provider));
            out.varint(u64::from(rec.session));
            for token in rec.tokens {
                out.varint(token);
            }
            out.f64(rec.cost);
            out.u8(
                u8::from(rec.clock == Clock::Estimated)
                    | (u8::from(rec.kept) << 1)
                    | (u8::from(rec.stamped) << 2)
                    | (u8::from(rec.eventless) << 3),
            );
        }
        out.sealed()
    }

    fn decode(bytes: &[u8], home: &str, kind: &str, filekey: &str, revision: u16) -> Option<Records> {
        let end = unsealed(bytes, ENTRY_MAGIC)?;
        let mut input = Reader {
            data: &bytes[..end],
            at: ENTRY_MAGIC.len(),
        };
        if input.str()? != home || input.str()? != kind || input.str()? != filekey {
            return None;
        }
        if input.u32()? != u32::from(revision) {
            return None;
        }
        let mut records = Records::default();
        for _ in 0..input.count(4)? {
            let name = input.str()?;
            if records.names.find(name).is_some() {
                return None;
            }
            records.names.add(name);
        }
        let known = |id: u64| -> Option<u32> {
            let id = u32::try_from(id).ok()?;
            (id as usize <= records.names.list.len()).then_some(id)
        };
        let count = input.count(22)?;
        let mut recs = Vec::with_capacity(count);
        for _ in 0..count {
            let n = usize::try_from(input.varint()?).ok()?;
            if n == 0 || n.checked_mul(8)? > end - input.at {
                return None;
            }
            let mut ids = Vec::with_capacity(n);
            for _ in 0..n {
                ids.push(input.u64()?);
            }
            let at = input.u64()? as i64;
            let model = known(input.varint()?)?;
            let provider = known(input.varint()?)?;
            let session = known(input.varint()?)?;
            let tokens = [input.varint()?, input.varint()?, input.varint()?, input.varint()?];
            let cost = input.f64()?;
            let flags = input.u8()?;
            if model == 0 || flags > 15 {
                return None;
            }
            recs.push(Rec {
                ids: Ids::from(ids),
                at,
                model,
                provider,
                session,
                tokens,
                cost,
                clock: if flags & 1 == 1 {
                    Clock::Estimated
                } else {
                    Clock::Verified
                },
                stamped: flags & 4 == 4,
                eventless: flags & 8 == 8,
                kept: flags & 2 == 2,
            });
        }
        records.recs = recs;
        (input.at == end).then_some(records)
    }
}

struct DirCache {
    root: PathBuf,
    ensured: HashSet<String>,
    wrote_temp: HashSet<String>,
}

impl DirCache {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            ensured: HashSet::new(),
            wrote_temp: HashSet::new(),
        }
    }

    fn kind_dir(&self, kind: &str) -> PathBuf {
        self.root.join(kind_folder(kind))
    }

    fn entry_name(kind: &str, filekey: &str, kept: bool) -> Option<String> {
        let suffix = if kept { KEPT_SUFFIX } else { ENTRY_SUFFIX };
        (valid_kind(kind) && valid_filekey(filekey)).then(|| format!("{filekey}{suffix}"))
    }

    fn entry_path(&self, kind: &str, filekey: &str, kept: bool) -> Option<PathBuf> {
        Self::entry_name(kind, filekey, kept).map(|name| self.kind_dir(kind).join(name))
    }

    fn ensure_kind_dir(&mut self, kind: &str) -> Option<PathBuf> {
        let folder = self.kind_dir(kind);
        if self.ensured.contains(kind) {
            return Some(folder);
        }
        private_dir(&folder)?;
        self.ensured.insert(kind.to_string());
        Some(folder)
    }

    fn note_temp(&mut self, kind: &str) {
        self.wrote_temp.insert(kind.to_string());
    }

    fn remove_entries(&self, kind: &str, filekey: &str, skip_kept: Option<bool>, mask: u8) {
        if mask == 0 {
            return;
        }
        for kept in [false, true] {
            let bit = if kept { EXISTING_KEPT } else { EXISTING_REC };
            if skip_kept != Some(kept)
                && mask & bit != 0
                && let Some(path) = self.entry_path(kind, filekey, kept)
            {
                let _ = fs::remove_file(path);
            }
        }
    }

    fn cleanup_temps(&self) {
        remove_temp_files(&self.root);
        for kind in &self.wrote_temp {
            remove_temp_files(&self.kind_dir(kind));
        }
    }

    fn remove_stale_folders(&self) {
        let current: HashSet<String> = KINDS.iter().map(|kind| kind_folder(kind)).collect();
        let Ok(names) = fs::read_dir(&self.root) else {
            return;
        };
        for name in names.flatten() {
            let text = name.file_name().to_string_lossy().into_owned();
            let ours = KINDS
                .iter()
                .any(|kind| text == *kind || text.strip_prefix(kind).is_some_and(|rest| rest.starts_with(".r")));
            if ours && !current.contains(&text) && name.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = fs::remove_dir_all(name.path());
            }
        }
    }
}

#[derive(Default)]
struct FreshBuffer {
    files: HashMap<String, BTreeMap<String, Records>>,
    modes: HashMap<String, BTreeMap<String, Mode>>,
    in_memory_records: usize,
}

impl FreshBuffer {
    fn note(&mut self, usage: &Record<'_>, min_date_ms: i64) {
        if usage.ids.is_empty() || usage.at < min_date_ms {
            return;
        }
        self.files
            .entry(usage.kind.to_string())
            .or_default()
            .entry(usage.filekey.to_string())
            .or_default()
            .note(usage);
        self.in_memory_records = self.in_memory_records.saturating_add(1);
    }

    fn saw(&mut self, kind: &str, filekey: &str, ids: &[&str]) {
        if ids.is_empty() {
            return;
        }
        self.files
            .entry(kind.to_string())
            .or_default()
            .entry(filekey.to_string())
            .or_default()
            .saw(ids);
        self.in_memory_records = self.in_memory_records.saturating_add(ids.len());
    }

    fn sessions(&mut self, kind: &str, filekey: &str, sessions: HashSet<String>) {
        self.files
            .entry(kind.to_string())
            .or_default()
            .entry(filekey.to_string())
            .or_default()
            .sessions = Some(sessions);
    }

    fn forget_files(&mut self, dirs: &DirCache, filekeys: &HashSet<String>) {
        let mut forgotten = 0usize;
        for (kind, files) in &mut self.files {
            let dir = dirs.kind_dir(kind);
            files.retain(|filekey, records| {
                let drop = filekeys.contains(filekey);
                if drop {
                    forgotten = forgotten.saturating_add(records.mem_items());
                    if records.spilled {
                        let _ = fs::remove_file(Records::spill_path(&dir, filekey));
                    }
                }
                !drop
            });
        }
        self.in_memory_records = self.in_memory_records.saturating_sub(forgotten);
        for modes in self.modes.values_mut() {
            modes.retain(|filekey, _| !filekeys.contains(filekey));
        }
    }

    fn finish_read(&mut self, dirs: &mut DirCache, home: &str, kind: &str, filekey: &str, mode: Mode) {
        let modes = self.modes.entry(kind.to_string()).or_default();
        match mode {
            Mode::Extend => {
                modes.entry(filekey.to_string()).or_insert(Mode::Extend);
            }
            Mode::Whole | Mode::Exact => {
                modes.insert(filekey.to_string(), mode);
            }
        }
        let should_spill = self.in_memory_records > SPILL_RECORD_BUDGET
            || self
                .files
                .get(kind)
                .and_then(|files| files.get(filekey))
                .is_some_and(|records| records.spilled);
        if !should_spill {
            if let Some(records) = self.files.get_mut(kind).and_then(|files| files.get_mut(filekey)) {
                records.recs.shrink_to_fit();
                records.seen.shrink_to_fit();
            }
            return;
        }
        let dir_ready = dirs.ensure_kind_dir(kind).is_some();
        let dir = dirs.kind_dir(kind);
        dirs.note_temp(kind);
        if let Some(records) = self.files.get_mut(kind).and_then(|files| files.get_mut(filekey)) {
            let before = records.mem_items();
            records.spill_with_dir(&dir, home, kind, filekey, dir_ready);
            if records.spilled {
                self.in_memory_records = self.in_memory_records.saturating_sub(before);
            }
        }
    }

    fn take_kind(&mut self, kind: &str) -> (BTreeMap<String, Records>, BTreeMap<String, Mode>) {
        let files = self.files.remove(kind).unwrap_or_default();
        let removed: usize = files.values().map(Records::mem_items).sum();
        self.in_memory_records = self.in_memory_records.saturating_sub(removed);
        let modes = self.modes.remove(kind).unwrap_or_default();
        (files, modes)
    }
}

enum Stash {
    Memory(Vec<u8>),
    Disk(PathBuf),
}

struct Staged {
    kind: String,
    filekey: String,
    entry: Option<(Stash, bool)>,
    existing: u8,
}

#[derive(Default)]
struct StageQueue {
    entries: Vec<Staged>,
    mem_bytes: usize,
}

impl StageQueue {
    fn push(&mut self, dirs: &mut DirCache, kind: &str, filekey: &str, entry: Option<(Vec<u8>, bool)>, existing: u8) {
        let entry = entry.map(|(bytes, kept)| {
            if self.mem_bytes.saturating_add(bytes.len()) <= STAGE_MEM_BUDGET {
                self.mem_bytes = self.mem_bytes.saturating_add(bytes.len());
                return (Stash::Memory(bytes), kept);
            }
            let temp = DirCache::entry_name(kind, filekey, kept).and_then(|name| {
                let folder = dirs.ensure_kind_dir(kind)?;
                dirs.note_temp(kind);
                write_temp(&folder, &name, &bytes).ok()
            });
            match temp {
                Some(temp) => (Stash::Disk(temp), kept),
                None => (Stash::Memory(bytes), kept),
            }
        });
        self.entries.push(Staged {
            kind: kind.to_string(),
            filekey: filekey.to_string(),
            entry,
            existing,
        });
    }

    fn filekeys_for(&self, kind: &str) -> HashSet<String> {
        self.entries
            .iter()
            .filter(|staged| staged.kind == kind)
            .map(|staged| staged.filekey.clone())
            .collect()
    }

    fn recorded_map_for(&self, kind: &str) -> HashMap<&str, bool> {
        self.entries
            .iter()
            .filter(|staged| staged.kind == kind)
            .map(|staged| (staged.filekey.as_str(), staged.entry.is_some()))
            .collect()
    }

    fn take(&mut self) -> Vec<Staged> {
        self.mem_bytes = 0;
        std::mem::take(&mut self.entries)
    }
}

pub enum Closed {
    Busy,
    Unavailable,
}

pub struct Evidence {
    dirs: DirCache,
    home: String,
    _lock: HeldLock,
    fresh: FreshBuffer,
    staged: StageQueue,
    rereading: HashMap<(String, String), Option<bool>>,
    reread_next: BTreeSet<(String, String)>,
    unheld: HashMap<String, HashSet<String>>,
    kind_ids: HashMap<String, IdSet>,
    backfill: HashMap<String, BackfillPlan>,
    uncovered: HashSet<(String, String)>,
}

fn prefix_bucket(text: &str, index: usize) -> usize {
    text.as_bytes().get(index).map_or(0, |&b| usize::from(b) + 1)
}

enum BackfillBound {
    All,
    Through(i64, CompactHash),
    Before(i64, usize, usize),
}

struct BackfillPlan {
    stored: HashSet<u64>,
    min_date_ms: i64,
    bound: BackfillBound,
}

impl BackfillPlan {
    fn prefix_cutoff(
        prints: &PriorKindMap,
        stored: &HashSet<u64>,
        newest: i64,
        depth: usize,
        prev_b0: Option<usize>,
        spent: &mut u64,
        budget: u64,
    ) -> usize {
        let mut sizes = [0u64; 257];
        for (hash, print) in prints.iter() {
            if is_tombstone(print) || print.newest_usage_ms() != Some(newest) {
                continue;
            }
            let bucket = hash.with_str(|key| {
                if stored.contains(&key_hash(key)) {
                    return None;
                }
                if prev_b0.is_some_and(|want| prefix_bucket(key, 0) != want) {
                    return None;
                }
                Some(prefix_bucket(key, depth))
            });
            if let Some(b) = bucket {
                sizes[b] = sizes[b].saturating_add(print.size().unwrap_or(0));
            }
        }
        for (bucket, &bucket_size) in sizes.iter().enumerate() {
            if spent.saturating_add(bucket_size) <= budget {
                *spent = spent.saturating_add(bucket_size);
            } else {
                return bucket;
            }
        }
        256
    }

    fn build(prints: &PriorKindMap, stored: HashSet<u64>, min_date_ms: i64, budget: u64) -> Option<Self> {
        let mut by_newest: BTreeMap<i64, u64> = BTreeMap::new();
        let mut count = 0usize;
        let mut total = 0u64;
        for (hash, print) in prints.iter() {
            if is_tombstone(print) {
                continue;
            }
            let Some(newest) = print.newest_usage_ms().filter(|newest| *newest >= min_date_ms) else {
                continue;
            };
            if hash.with_str(|key| stored.contains(&key_hash(key))) {
                continue;
            }
            let size = print.size().unwrap_or(0);
            count += 1;
            total = total.saturating_add(size);
            let slot = by_newest.entry(newest).or_default();
            *slot = slot.saturating_add(size);
        }
        if count == 0 {
            return None;
        }
        if total <= budget {
            return Some(BackfillPlan {
                stored,
                min_date_ms,
                bound: BackfillBound::All,
            });
        }
        let mut spent = 0u64;
        let mut boundary_newest = None;
        for (&newest, &bucket_size) in by_newest.iter().rev() {
            if spent.saturating_add(bucket_size) <= budget {
                spent = spent.saturating_add(bucket_size);
            } else {
                boundary_newest = Some(newest);
                break;
            }
        }
        let Some(boundary_newest) = boundary_newest else {
            return Some(BackfillPlan {
                stored,
                min_date_ms,
                bound: BackfillBound::All,
            });
        };
        let boundary_b0 = Self::prefix_cutoff(prints, &stored, boundary_newest, 0, None, &mut spent, budget);
        let boundary_b1 = Self::prefix_cutoff(
            prints,
            &stored,
            boundary_newest,
            1,
            Some(boundary_b0),
            &mut spent,
            budget,
        );
        let mut items: Vec<(u64, CompactHash)> = prints
            .iter()
            .filter(|(_, print)| !is_tombstone(print) && print.newest_usage_ms() == Some(boundary_newest))
            .filter_map(|(hash, print)| {
                let keep = hash.with_str(|key| {
                    !stored.contains(&key_hash(key))
                        && prefix_bucket(key, 0) == boundary_b0
                        && prefix_bucket(key, 1) == boundary_b1
                });
                keep.then(|| (print.size().unwrap_or(0), hash))
            })
            .collect();
        items.sort_by(|a, b| a.1.cmp(&b.1));
        let mut last = None;
        for (size, hash) in items {
            if spent > 0 && spent.saturating_add(size) > budget {
                break;
            }
            spent = spent.saturating_add(size);
            last = Some(hash);
        }
        let bound = match last {
            Some(hash) => BackfillBound::Through(boundary_newest, hash),
            None => BackfillBound::Before(boundary_newest, boundary_b0, boundary_b1),
        };
        Some(BackfillPlan {
            stored,
            min_date_ms,
            bound,
        })
    }

    fn contains(&self, key: &str, print: &PriorPrint) -> bool {
        if is_tombstone(print) {
            return false;
        }
        let Some(newest) = print.newest_usage_ms().filter(|newest| *newest >= self.min_date_ms) else {
            return false;
        };
        if self.stored.contains(&key_hash(key)) {
            return false;
        }
        match &self.bound {
            BackfillBound::All => true,
            BackfillBound::Through(cutoff_newest, cutoff_hash) => {
                newest > *cutoff_newest
                    || (newest == *cutoff_newest && cutoff_hash.with_str(|cutoff| key <= cutoff))
            }
            BackfillBound::Before(cutoff_newest, cutoff_b0, cutoff_b1) => {
                newest > *cutoff_newest
                    || (newest == *cutoff_newest
                        && (prefix_bucket(key, 0), prefix_bucket(key, 1)) < (*cutoff_b0, *cutoff_b1))
            }
        }
    }
}

fn valid_filekey(filekey: &str) -> bool {
    filekey.len() == 64 && filekey.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_kind(kind: &str) -> bool {
    crate::protocol::KINDS.contains(&kind)
}

fn parse_entry_name(name: &str) -> Option<(&str, bool)> {
    let (key, kept) = match (name.strip_suffix(ENTRY_SUFFIX), name.strip_suffix(KEPT_SUFFIX)) {
        (Some(key), _) => (key, false),
        (_, Some(key)) => (key, true),
        _ => return None,
    };
    valid_filekey(key).then_some((key, kept))
}

impl Evidence {
    pub fn open(
        index: &Path,
        home: &Path,
        kinds: &[String],
        prior: &mut PriorState,
        min_date_ms: i64,
    ) -> Result<Evidence, Closed> {
        if !kinds.iter().any(|kind| KINDS.contains(&kind.as_str())) {
            return Err(Closed::Unavailable);
        }
        let dir = index.with_file_name(FOLDER);
        let lock = match locked_dir(&dir) {
            DirLock::Held(lock) => lock,
            DirLock::Busy => return Err(Closed::Busy),
            DirLock::Unavailable => return Err(Closed::Unavailable),
        };
        let home = crate::util::path_text(home);
        let mut opened_stored: HashMap<String, HashSet<u64>> = HashMap::new();
        for kind in KINDS {
            let want_stored = SESSION_KINDS.contains(&kind)
                && kinds.iter().any(|wanted| wanted == kind)
                && prior.kinds.contains_key(kind);
            let stored = clean_and_collect_stored(&dir.join(kind_folder(kind)), want_stored);
            if want_stored {
                opened_stored.insert(kind.to_string(), stored);
            }
        }
        let mut rereading = HashMap::new();
        let mut reread_next = BTreeSet::new();
        for (kind, filekey) in Self::take_rereads(&dir, &home) {
            if kinds.iter().any(|wanted| wanted == &kind) {
                let prior_state = prior.kinds.get_mut(&kind).and_then(|prints| {
                    let state = prints
                        .get_str(&filekey)
                        .filter(|print| {
                            !is_tombstone(print) && print.newest_usage_ms().is_some_and(|newest| newest >= min_date_ms)
                        })
                        .map(|print| print.recorded());
                    prints.forget(&filekey);
                    state
                });
                rereading.insert((kind, filekey), prior_state);
            } else {
                reread_next.insert((kind, filekey));
            }
        }
        let mut evidence = Evidence {
            dirs: DirCache::new(dir),
            home,
            _lock: lock,
            fresh: FreshBuffer::default(),
            staged: StageQueue::default(),
            rereading,
            reread_next,
            unheld: HashMap::new(),
            kind_ids: HashMap::new(),
            backfill: HashMap::new(),
            uncovered: HashSet::new(),
        };
        evidence.backfill = evidence.plan_backfill(kinds, prior, min_date_ms, &mut opened_stored);
        Ok(evidence)
    }

    pub fn waits_for_index(kind: &str) -> bool {
        KINDS.contains(&kind)
    }

    fn plan_backfill(
        &self,
        kinds: &[String],
        prior: &PriorState,
        min_date_ms: i64,
        opened_stored: &mut HashMap<String, HashSet<u64>>,
    ) -> HashMap<String, BackfillPlan> {
        let mut out = HashMap::new();
        for kind in kinds.iter().filter(|kind| SESSION_KINDS.contains(&kind.as_str())) {
            let Some(prints) = prior.kinds.get(kind) else {
                continue;
            };
            let stored = opened_stored.remove(kind).unwrap_or_else(|| self.stored_set(kind));
            if let Some(plan) = BackfillPlan::build(prints, stored, min_date_ms, BACKFILL_BYTES) {
                out.insert(kind.clone(), plan);
            }
        }
        out
    }

    pub(crate) fn backfills(&self, kind: &str, filekey: &str, print: &PriorPrint) -> bool {
        self.backfill
            .get(kind)
            .is_some_and(|plan| plan.contains(filekey, print))
    }

    pub(crate) fn backfills_hash(&self, kind: &str, hash: &CompactHash, print: &PriorPrint) -> bool {
        self.backfill
            .get(kind)
            .is_some_and(|plan| hash.with_str(|key| plan.contains(key, print)))
    }

    pub(crate) fn backfilling(&self) -> bool {
        !self.backfill.is_empty()
    }

    fn take_rereads(dir: &Path, home: &str) -> HashSet<(String, String)> {
        let path = dir.join(REREAD_NAME);
        let decoded = read_capped(&path, MAX_REREAD_BYTES).and_then(|bytes| {
            let end = unsealed(&bytes, REREAD_MAGIC)?;
            let mut input = Reader {
                data: &bytes[..end],
                at: REREAD_MAGIC.len(),
            };
            if input.str()? != home {
                return None;
            }
            let mut out = HashSet::new();
            for _ in 0..input.count(8)? {
                let kind = input.str()?.to_string();
                let filekey = input.str()?.to_string();
                if valid_kind(&kind) && valid_filekey(&filekey) {
                    out.insert((kind, filekey));
                }
            }
            (input.at == end).then_some(out)
        });
        let _ = fs::remove_file(&path);
        decoded.unwrap_or_default()
    }

    fn load(&self, kind: &str, filekey: &str) -> Option<Records> {
        let revision = crate::read::reader_revision(kind);
        [false, true].into_iter().find_map(|kept| {
            let bytes = read_capped(&self.dirs.entry_path(kind, filekey, kept)?, MAX_ENTRY_BYTES)?;
            Records::decode(&bytes, &self.home, kind, filekey, revision)
        })
    }

    pub(crate) fn note(&mut self, usage: &Record<'_>, min_date_ms: i64) {
        self.fresh.note(usage, min_date_ms);
    }

    pub(crate) fn saw(&mut self, kind: &str, filekey: &str, ids: &[&str]) {
        self.fresh.saw(kind, filekey, ids);
    }

    pub(crate) fn sessions(&mut self, kind: &str, filekey: &str, sessions: HashSet<String>) {
        self.fresh.sessions(kind, filekey, sessions);
    }

    pub(crate) fn forget_files(&mut self, filekeys: &HashSet<String>) {
        self.fresh.forget_files(&self.dirs, filekeys);
    }

    pub(crate) fn read_whole(&mut self, kind: &str, filekey: &str) {
        self.fresh.finish_read(&mut self.dirs, &self.home, kind, filekey, Mode::Whole);
    }

    pub(crate) fn read_exact(&mut self, kind: &str, filekey: &str) {
        self.fresh.finish_read(&mut self.dirs, &self.home, kind, filekey, Mode::Exact);
    }

    pub(crate) fn read_extend(&mut self, kind: &str, filekey: &str) {
        self.fresh.finish_read(&mut self.dirs, &self.home, kind, filekey, Mode::Extend);
    }

    pub(crate) fn holds(&self, collector: &Collector, kind: &str, filekey: &str) -> bool {
        self.held(collector, kind, filekey) && self.load(kind, filekey).is_some()
    }

    fn held(&self, collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector.prior_print(kind, filekey).is_some()
            || !self.rereading.is_empty() && self.rereading.contains_key(&(kind.to_string(), filekey.to_string()))
    }

    fn each_stored(&self, kind: &str, mut visit: impl FnMut(&str, bool)) {
        let Ok(names) = fs::read_dir(self.dirs.kind_dir(kind)) else {
            return;
        };
        for entry in names.flatten() {
            let name = entry.file_name();
            if let Some((key, kept)) = parse_entry_name(&name.to_string_lossy()) {
                visit(key, kept);
            }
        }
    }

    fn stored_set(&self, kind: &str) -> HashSet<u64> {
        let mut stored = HashSet::new();
        self.each_stored(kind, |key, _| {
            stored.insert(key_hash(key));
        });
        stored
    }

    fn scan_other_ids(&self, kind: &str, include: impl Fn(&str) -> bool) -> (HashSet<u64>, Vec<String>) {
        let mut ids = HashSet::new();
        let mut damaged = Vec::new();
        self.each_stored(kind, |key, _| {
            if include(key) {
                match self.load(kind, key) {
                    Some(records) => ids.extend(records.ids()),
                    None => damaged.push(key.to_string()),
                }
            }
        });
        (ids, damaged)
    }

    fn listed(collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector
            .fresh
            .get(kind)
            .is_some_and(|prints| prints.contains_key(filekey))
    }

    pub fn decide(collector: &mut Collector, kind: &str, cut: bool) {
        let Some(mut evidence) = collector.evidence.take() else {
            return;
        };
        let (mut read, modes) = evidence.fresh.take_kind(kind);
        if KINDS.contains(&kind) {
            let unheld = if cut {
                HashSet::new()
            } else {
                evidence.unheld_files(collector, kind)
            };
            evidence.unheld.insert(kind.to_string(), unheld);
            let dir = evidence.dirs.kind_dir(kind);
            let mut ids = Vec::new();
            let mut lost: Vec<String> = Vec::new();
            for (filekey, records) in &read {
                match records.read_ids(&dir, &evidence.home, kind, filekey) {
                    Some(found) => ids.extend(found),
                    None => lost.push(filekey.clone()),
                }
            }
            let read_ids = IdSet::of(ids);
            if !lost.is_empty() {
                for filekey in lost {
                    evidence.reread_next.insert((kind.to_string(), filekey));
                }
                collector.withhold_kind(kind);
            } else {
                evidence.settle(collector, kind, &mut read, modes, &read_ids, cut);
            }
            if cut || collector.usage_partial.contains(kind) {
                let mut deferred = false;
                for (k, filekey) in evidence.rereading.keys() {
                    if k == kind && !Self::listed(collector, kind, filekey) {
                        evidence.reread_next.insert((kind.to_string(), filekey.clone()));
                        deferred = true;
                    }
                }
                if deferred {
                    collector.usage_partial.insert(kind.to_string());
                }
            }
            if Self::buries(collector, kind) {
                evidence.kind_ids.insert(kind.to_string(), read_ids);
            }
        }
        collector.evidence = Some(evidence);
    }

    fn is_grave(collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector.prior_print(kind, filekey).is_some_and(is_tombstone)
    }

    fn settle(
        &mut self,
        collector: &mut Collector,
        kind: &str,
        read: &mut BTreeMap<String, Records>,
        modes: BTreeMap<String, Mode>,
        read_ids: &IdSet,
        cut: bool,
    ) {
        let delivered: BTreeMap<String, Mode> = modes
            .into_iter()
            .filter(|(filekey, _)| Self::listed(collector, kind, filekey))
            .collect();
        if read_ids.is_empty() && delivered.is_empty() {
            return;
        }
        let undelivered = |evidence: &Evidence, collector: &Collector, filekey: &str| {
            !delivered.contains_key(filekey) && evidence.held(collector, kind, filekey)
        };
        let mut kept_undelivered: Vec<String> = Vec::new();
        let mut existing_mask: HashMap<u64, u8> = HashMap::new();
        self.each_stored(kind, |filekey, kept| {
            *existing_mask.entry(key_hash(filekey)).or_default() |= if kept { EXISTING_KEPT } else { EXISTING_REC };
            if kept && undelivered(self, collector, filekey) && !Self::is_grave(collector, kind, filekey) {
                kept_undelivered.push(filekey.to_string());
            }
        });
        let mut holders: Vec<String> = Vec::new();
        for filekey in &kept_undelivered {
            match self.load(kind, filekey) {
                Some(records) => {
                    if records
                        .recs
                        .iter()
                        .any(|rec| rec.kept && rec.ids.iter().any(|id| read_ids.contains(id)))
                    {
                        holders.push(filekey.clone());
                    }
                }
                None => {
                    self.reread_next.insert((kind.to_string(), filekey.clone()));
                }
            }
        }
        if !holders.is_empty() {
            for holder in holders {
                self.reread_next.insert((kind.to_string(), holder));
            }
            collector.withhold_kind(kind);
            return;
        }
        let mut elsewhere: Option<HashSet<u64>> = None;
        let min_date_ms = collector.min_date_ms;
        let now_ms = collector.now_ms;
        let dir = self.dirs.kind_dir(kind);
        for (filekey, mode) in &delivered {
            let mut fresh = read.remove(filekey).unwrap_or_default();
            if !fresh.restore(&dir, &self.home, kind, filekey) {
                self.reread_next.insert((kind.to_string(), filekey.clone()));
                continue;
            }
            let existing = existing_mask.get(&key_hash(filekey)).copied().unwrap_or(0);
            let old = (existing != 0 && self.held(collector, kind, filekey))
                .then(|| self.load(kind, filekey))
                .flatten();
            let partial_read = cut
                && crate::collector::resumable(kind)
                && collector
                    .fresh
                    .get(kind)
                    .and_then(|prints| prints.get(filekey))
                    .is_some_and(|print| print.progress.as_ref().is_some_and(|p| p.through.is_some()));
            match Reconcile::of(*mode, partial_read) {
                Reconcile::KeepFresh => {}
                Reconcile::CarryOld { fail_if_missing } => match old {
                    Some(old) => {
                        let present: HashSet<u64> = fresh.ids().collect();
                        for rec in &old.recs {
                            if rec.at >= min_date_ms && !rec.ids.iter().any(|id| present.contains(id)) {
                                let carried = fresh.adopt(&old.names, rec, rec.kept);
                                fresh.recs.push(carried);
                            }
                        }
                    }
                    None if fail_if_missing => {
                        self.uncovered.insert((kind.to_string(), filekey.clone()));
                        self.staged.push(&mut self.dirs, kind, filekey, None, existing);
                        continue;
                    }
                    None => {}
                },
                Reconcile::RecoverMissing => {
                    if let Some(old) = old {
                        let present: HashSet<u64> = fresh.ids().collect();
                        let whole_files = SESSION_KINDS.contains(&kind);
                        let mut held_for_reread = false;
                        for rec in &old.recs {
                            let found = |ids: &HashSet<u64>| rec.ids.iter().any(|id| ids.contains(id));
                            let in_place = whole_files && !rec.kept && fresh.has_session(old.names.text(rec.session));
                            let read_here = rec.ids.iter().any(|id| read_ids.contains(id));
                            if rec.at < min_date_ms || found(&present) || read_here || in_place {
                                continue;
                            }
                            let others = elsewhere
                                .get_or_insert_with(|| self.scan_other_ids(kind, |k| undelivered(self, collector, k)).0);
                            if found(others) {
                                continue;
                            }
                            let Some(hour) = crate::util::hour_label(rec.at, now_ms) else {
                                continue;
                            };
                            let usage = rec.as_record(kind, filekey, &old.names, &hour);
                            if collector.usage_rows(&usage) {
                                let kept = fresh.adopt(&old.names, rec, true);
                                fresh.recs.push(kept);
                                if cut {
                                    held_for_reread = true;
                                }
                            } else if cut {
                                let carried = fresh.adopt(&old.names, rec, rec.kept);
                                fresh.recs.push(carried);
                                held_for_reread = true;
                            }
                        }
                        if held_for_reread {
                            self.reread_next.insert((kind.to_string(), filekey.clone()));
                            collector.usage_partial.insert(kind.to_string());
                        }
                    }
                }
            }
            let bytes = (!fresh.recs.is_empty())
                .then(|| fresh.encode(&self.home, kind, filekey, crate::read::reader_revision(kind)));
            let kept = fresh.recs.iter().any(|rec| rec.kept);
            drop(fresh);
            self.staged
                .push(&mut self.dirs, kind, filekey, bytes.map(|bytes| (bytes, kept)), existing);
        }
    }

    fn commit(mut self, delivered: impl Fn(&str, &str) -> bool, unheld: &HashMap<String, HashSet<String>>) {
        for Staged {
            kind,
            filekey,
            entry,
            existing,
        } in self.staged.take()
        {
            if !delivered(&kind, &filekey) {
                if self.rereading.contains_key(&(kind.clone(), filekey.clone())) {
                    self.reread_next.insert((kind, filekey));
                }
                continue;
            }
            let current = match entry {
                Some((stash, kept)) => {
                    let written = DirCache::entry_name(&kind, &filekey, kept).is_some_and(|name| match stash {
                        Stash::Disk(temp) => publish(&temp, &self.dirs.kind_dir(&kind).join(name)).is_ok(),
                        Stash::Memory(bytes) => self.dirs.ensure_kind_dir(&kind).is_some_and(|folder| {
                            if write_replacing(&folder, &name, &bytes).is_ok() {
                                true
                            } else {
                                self.dirs.note_temp(&kind);
                                false
                            }
                        }),
                    });
                    if !written {
                        continue;
                    }
                    Some(kept)
                }
                None => None,
            };
            self.dirs.remove_entries(&kind, &filekey, current, existing);
        }
        self.dirs.cleanup_temps();
        self.dirs.remove_stale_folders();
        for (kind, keys) in unheld {
            for filekey in keys {
                if !delivered(kind, filekey) {
                    self.dirs.remove_entries(kind, filekey, None, EXISTING_BOTH);
                }
            }
        }
        if !self.reread_next.is_empty() {
            let mut out = Writer(REREAD_MAGIC.to_vec());
            out.str(&self.home);
            out.u32(self.reread_next.len() as u32);
            for (kind, filekey) in &self.reread_next {
                out.str(kind);
                out.str(filekey);
            }
            let _ = write_replacing(&self.dirs.root, REREAD_NAME, &out.sealed());
        }
    }

    fn unheld_files(&self, collector: &Collector, kind: &str) -> HashSet<String> {
        let mut unheld = HashSet::new();
        if collector.ledger_missing_buckets(kind) {
            return unheld;
        }
        self.each_stored(kind, |filekey, _| {
            if !self.held(collector, kind, filekey) && !Self::listed(collector, kind, filekey) {
                unheld.insert(filekey.to_string());
            }
        });
        unheld
    }

    fn buries(collector: &Collector, kind: &str) -> bool {
        TOMBSTONE_KINDS.contains(&kind) && (kind != "cursor" || collector.cursor_tombstones)
    }

    pub fn tombstones(collector: &mut Collector, kind: &str, complete: bool) -> bool {
        if !Self::buries(collector, kind) {
            return true;
        }
        let Some(mut evidence) = collector.evidence.take() else {
            return true;
        };
        let whole = evidence.bury(collector, kind, complete);
        collector.evidence = Some(evidence);
        whole
    }

    fn bury(&mut self, collector: &mut Collector, kind: &str, complete: bool) -> bool {
        self.backfill.remove(kind);
        let read_ids = self.kind_ids.remove(kind).unwrap_or_default();
        let mut stored: Option<HashSet<u64>> = None;
        let min_date_ms = collector.min_date_ms;
        let in_settled = |collector: &Collector, hash: &CompactHash| {
            collector
                .settled
                .get(kind)
                .is_some_and(|entries| entries.contains_key(hash))
        };
        let in_window = |print: &PriorPrint| print.newest_usage_ms().is_some_and(|newest| newest >= min_date_ms);
        let grok_replaced = |collector: &Collector, key: &str| {
            kind == crate::read::grok::KIND && collector.grok_replaced_files.contains(key)
        };
        let mut graves: Vec<Grave> = Vec::new();
        let mut gone: Vec<String> = Vec::new();
        let mut withheld: HashSet<String> = HashSet::new();
        let note_gone = |evidence: &Evidence,
                         collector: &Collector,
                         stored: &mut Option<HashSet<u64>>,
                         gone: &mut Vec<String>,
                         withheld: &mut HashSet<String>,
                         key: &str,
                         recorded: bool| {
            if (complete || grok_replaced(collector, key))
                && (recorded
                    || stored
                        .get_or_insert_with(|| evidence.stored_set(kind))
                        .contains(&key_hash(key)))
            {
                if recorded {
                    withheld.insert(key.to_owned());
                }
                gone.push(key.to_owned());
            }
        };
        for (hash, print) in collector.prior_kind(kind).into_iter().flat_map(|prior| prior.iter()) {
            if in_settled(collector, &hash) {
                continue;
            }
            hash.with_str(|key| {
                if Self::listed(collector, kind, key) {
                    return;
                }
                if is_tombstone(print) {
                    let resume = print.read_through().and_then(|from| {
                        serde_json::from_value::<crate::protocol::AggregateCursor>(print.read_state_json())
                            .ok()
                            .filter(|cursor| cursor.aggregate_page)
                            .map(|cursor| (from, cursor.after))
                    });
                    if in_window(print) {
                        withheld.insert(key.to_owned());
                    }
                    graves.push(Grave {
                        key: key.to_owned(),
                        head: print.head_string(),
                        resume,
                    });
                } else if in_window(print) {
                    note_gone(
                        self,
                        collector,
                        &mut stored,
                        &mut gone,
                        &mut withheld,
                        key,
                        print.recorded(),
                    );
                }
            });
        }
        for ((k, key), prior_state) in &self.rereading {
            if k == kind
                && let Some(recorded) = *prior_state
                && !Self::listed(collector, kind, key)
                && !in_settled(collector, &CompactHash::from_text(key))
            {
                note_gone(self, collector, &mut stored, &mut gone, &mut withheld, key, recorded);
            }
        }
        let staged = self.staged.filekeys_for(kind);
        let uncovered = !gone.is_empty() && {
            collector
                .prior_kind(kind)
                .into_iter()
                .flat_map(|prior| prior.iter())
                .any(|(hash, print)| {
                    if !in_window(print) || is_tombstone(print) {
                        return false;
                    }
                    let settled = in_settled(collector, &hash);
                    hash.with_str(|key| {
                        let is_present = settled || Self::listed(collector, kind, key);
                        if !is_present {
                            return false;
                        }
                        let known = staged.contains(key)
                            || stored
                                .get_or_insert_with(|| self.stored_set(kind))
                                .contains(&key_hash(key));
                        !known || self.uncovered.contains(&(kind.to_string(), key.to_owned()))
                    })
                })
        };
        let mut whole = true;
        let mut released: Vec<String> = Vec::new();
        for Grave { key, head, resume } in graves {
            let Some(old) = self.load(kind, &key) else {
                if withheld.contains(&key) {
                    whole = false;
                } else {
                    released.push(key);
                }
                continue;
            };
            let kept: Vec<&Rec> = old
                .recs
                .iter()
                .filter(|rec| rec.at >= min_date_ms && !rec.ids.iter().any(|id| read_ids.contains(id)))
                .collect();
            if kept.is_empty() && complete {
                released.push(key);
                continue;
            }
            if let Some(resume) = resume {
                if head.as_deref() == Some(grave_head(&old, &kept).as_str()) {
                    collector.grave_resumes.insert((kind.to_string(), key.clone()), resume);
                }
                whole &= self.raise(collector, kind, &key, &old, &kept, None);
            } else {
                whole &= self.raise(collector, kind, &key, &old, &kept, head.as_deref());
            }
        }
        if complete && uncovered {
            whole = false;
        }
        if !uncovered && !gone.is_empty() {
            let gone_keys: HashSet<&str> = gone.iter().map(String::as_str).collect();
            let (mut elsewhere, damaged) = self.scan_other_ids(kind, |key| {
                !gone_keys.contains(key)
                    && !staged.contains(key)
                    && (self.held(collector, kind, key) || Self::listed(collector, kind, key))
            });
            if damaged.is_empty() {
                for key in &gone {
                    let Some(old) = self.load(kind, key) else {
                        if withheld.contains(key) {
                            whole = false;
                        } else {
                            released.push(key.clone());
                        }
                        continue;
                    };
                    let kept: Vec<&Rec> = old
                        .recs
                        .iter()
                        .filter(|rec| {
                            rec.at >= min_date_ms
                                && !rec.ids.iter().any(|id| read_ids.contains(id) || elsewhere.contains(id))
                        })
                        .collect();
                    if kept.is_empty() || !collector.rows_fit(kept.len()) {
                        released.push(key.clone());
                        continue;
                    }
                    elsewhere.extend(kept.iter().flat_map(|rec| rec.ids.iter().copied()));
                    whole &= self.raise(collector, kind, key, &old, &kept, None);
                }
            } else {
                for key in damaged {
                    self.dirs.remove_entries(kind, &key, None, EXISTING_BOTH);
                }
                stored = None;
                whole = false;
            }
        }
        if let Some(unheld) = self.unheld.get_mut(kind) {
            unheld.extend(released);
        }
        self.mark_recorded(collector, kind, &mut stored);
        whole
    }

    fn mark_recorded(&self, collector: &mut Collector, kind: &str, stored: &mut Option<HashSet<u64>>) {
        let Some(fresh) = collector.fresh.get_mut(kind) else {
            return;
        };
        if fresh.is_empty() {
            return;
        }
        let staged = self.staged.recorded_map_for(kind);
        for (key, print) in fresh.iter_mut() {
            print.recorded = !is_fresh_tombstone(print)
                && staged.get(key.as_str()).copied().unwrap_or_else(|| {
                    stored
                        .get_or_insert_with(|| self.stored_set(kind))
                        .contains(&key_hash(key))
                });
        }
    }

    fn raise(
        &mut self,
        collector: &mut Collector,
        kind: &str,
        filekey: &str,
        old: &Records,
        kept: &[&Rec],
        prior_head: Option<&str>,
    ) -> bool {
        let head = grave_head(old, kept);
        let newest = kept.iter().map(|rec| rec.at).max();
        if prior_head != Some(head.as_str()) {
            let mut entry = Records::default();
            let mut whole = true;
            for rec in kept {
                let Some(hour) = crate::util::hour_label(rec.at, collector.now_ms) else {
                    continue;
                };
                let usage = rec.as_record(kind, filekey, &old.names, &hour);
                whole &= collector.usage_rows(&usage);
                let carried = entry.adopt(&old.names, rec, true);
                entry.recs.push(carried);
            }
            if !whole {
                collector.drop_file_rows(&HashSet::from([filekey.to_string()]));
                return false;
            }
            let bytes = (!entry.recs.is_empty())
                .then(|| entry.encode(&self.home, kind, filekey, crate::read::reader_revision(kind)));
            self.staged
                .push(&mut self.dirs, kind, filekey, bytes.map(|bytes| (bytes, true)), EXISTING_BOTH);
        }
        collector.keep_in_place(filekey);
        let mut print = crate::util::Print::plain(0, newest.unwrap_or(0), head.clone(), head);
        print.newest_usage_ms = newest;
        print.usage_clock = true;
        print.reader_revision = crate::read::reader_revision(kind);
        if kept.iter().any(|rec| rec.clock == Clock::Estimated) {
            print.estimated_clock = Some(true);
        }
        collector
            .fresh
            .entry(kind.to_string())
            .or_default()
            .insert(filekey.to_string(), print);
        true
    }
}

fn grave_digest(old: &Records, kept: &[&Rec]) -> String {
    let mut lines: Vec<String> = kept
        .iter()
        .map(|rec| {
            format!(
                "{:?}|{}|{}|{}|{}|{:?}|{}|{}",
                &rec.ids[..],
                rec.at,
                old.names.text(rec.model).unwrap_or_default(),
                old.names.text(rec.provider).unwrap_or_default(),
                old.names.text(rec.session).unwrap_or_default(),
                rec.tokens,
                rec.cost.to_bits(),
                u8::from(rec.clock == Clock::Estimated)
            )
        })
        .collect();
    lines.sort();
    crate::util::sha256_hex(lines.join("\n").as_bytes())[..32].to_string()
}

struct Grave {
    key: String,
    head: Option<String>,
    resume: Option<(u64, crate::protocol::AggregateKey)>,
}

fn grave_head(old: &Records, kept: &[&Rec]) -> String {
    format!("{TOMBSTONE_HEAD}{}", grave_digest(old, kept))
}

pub struct Plan {
    evidence: Evidence,
    unheld: HashMap<String, HashSet<String>>,
}

impl Plan {
    pub fn of(collector: &mut Collector) -> Option<Plan> {
        collector.evidence.take().map(|mut evidence| Plan {
            unheld: std::mem::take(&mut evidence.unheld),
            evidence,
        })
    }

    pub fn commit(self, delivered: impl Fn(&str, &str) -> bool) {
        self.evidence.commit(delivered, &self.unheld);
    }
}

fn clean_and_collect_stored(dir: &Path, collect: bool) -> HashSet<u64> {
    let mut stored = HashSet::new();
    let Ok(names) = fs::read_dir(dir) else {
        return stored;
    };
    for entry in names.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(TEMP_SUFFIX) {
            let _ = fs::remove_file(entry.path());
            continue;
        }
        if !collect {
            continue;
        }
        if let Some((key, _)) = parse_entry_name(&name) {
            stored.insert(key_hash(key));
        }
    }
    stored
}

fn remove_temp_files(dir: &Path) {
    let Ok(names) = fs::read_dir(dir) else {
        return;
    };
    for name in names.flatten() {
        if name.file_name().to_string_lossy().ends_with(TEMP_SUFFIX) {
            let _ = fs::remove_file(name.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grave_digest_lists_each_records_ids_as_before() {
        let mut old = Records::default();
        let model = old.names.add("m");
        let one = Rec {
            ids: Ids::from(vec![7]),
            at: 1,
            model,
            provider: 0,
            session: 0,
            tokens: [1, 2, 3, 4],
            cost: 0.5,
            clock: Clock::Verified,
            stamped: false,
            eventless: false,
            kept: false,
        };
        let two = Rec {
            ids: Ids::from(vec![8, 9]),
            ..one.clone()
        };
        let line = |ids: &str| format!("{ids}|1|m|||[1, 2, 3, 4]|{}|0", 0.5f64.to_bits());
        let lines = format!("{}\n{}", line("[7]"), line("[8, 9]"));
        let expected = crate::util::sha256_hex(lines.as_bytes())[..32].to_string();
        assert_eq!(grave_digest(&old, &[&two, &one]), expected);
    }

    #[test]
    fn a_spilled_file_gives_back_the_same_records_ids_and_sessions() {
        let dir = tempfile::tempdir().expect("scratch dir");
        let usage = |ids: &'static [&'static str], session: &'static str, at: i64| Record {
            kind: "omp",
            filekey: "f",
            ids,
            at,
            hour: "",
            model: "m",
            provider: Some("p"),
            session: Some(session),
            tokens: [1, 2, 3, 4],
            cost: 0.25,
            clock: Clock::Verified,
            stamped: true,
            events: 1,
        };
        let fill = |records: &mut Records| {
            records.note(&usage(&["a", "b"], "s1", 10));
            records.saw(&["c"]);
            records.sessions = Some(HashSet::from(["s1".to_string(), "s2".to_string()]));
        };
        let mut kept = Records::default();
        fill(&mut kept);
        let mut spilled = Records::default();
        fill(&mut spilled);
        spilled.spill(dir.path(), "h", "omp", "f");
        assert!(spilled.spilled && spilled.recs.is_empty() && spilled.seen.is_empty() && spilled.sessions.is_none());
        spilled.note(&usage(&["d"], "s2", 20));
        spilled.saw(&["e"]);
        kept.note(&usage(&["d"], "s2", 20));
        kept.saw(&["e"]);
        let sorted = |mut ids: Vec<u64>| {
            ids.sort_unstable();
            ids
        };
        assert_eq!(
            sorted(spilled.read_ids(dir.path(), "h", "omp", "f").expect("spill readable")),
            sorted(kept.ids().collect())
        );
        assert!(spilled.restore(dir.path(), "h", "omp", "f"));
        assert!(!Records::spill_path(dir.path(), "f").exists());
        assert_eq!(sorted(spilled.ids().collect()), sorted(kept.ids().collect()));
        assert_eq!(spilled.sessions, kept.sessions);
        assert_eq!(spilled.encode("h", "omp", "f", 1), kept.encode("h", "omp", "f", 1));
        let mut lost = Records::default();
        fill(&mut lost);
        lost.spill(dir.path(), "h", "omp", "g");
        fs::write(Records::spill_path(dir.path(), "g"), b"damaged").expect("damage the spill");
        assert_eq!(lost.read_ids(dir.path(), "h", "omp", "g"), None);
        assert!(!lost.restore(dir.path(), "h", "omp", "g"));
    }

    #[test]
    fn backfill_plan_matches_sorted_budget_selection_across_boundaries() {
        let mut raw = serde_json::Map::new();
        for i in 0..80u64 {
            let key = format!("{:02x}{:02x}{:060x}", (i / 10) % 4, i % 10, i);
            let newest = 1_000 + ((i % 3) as i64) * 100;
            let size = match i % 5 {
                0 => 0,
                1 => 50,
                _ => 100 + i,
            };
            raw.insert(
                key,
                serde_json::json!({
                    "newestUsageMs": newest,
                    "size": size,
                    "mtimeMs": newest,
                    "head": if i == 7 { format!("{TOMBSTONE_HEAD}abc") } else { "h".to_string() },
                    "tail": "t",
                }),
            );
        }
        raw.insert(
            "custom-key-alpha".to_string(),
            serde_json::json!({"newestUsageMs": 1_200, "size": 75, "mtimeMs": 1_200, "head": "h", "tail": "t"}),
        );
        raw.insert(
            "custom-key-zeta".to_string(),
            serde_json::json!({"newestUsageMs": 1_200, "size": 75, "mtimeMs": 1_200, "head": "h", "tail": "t"}),
        );
        let prior = PriorState::from_map(&serde_json::Map::from_iter([(
            "codex".to_string(),
            serde_json::Value::Object(raw),
        )]));
        let prints = prior.kinds.get("codex").expect("codex prints");
        let stored: HashSet<u64> = [
            key_hash(&format!("{:02x}{:02x}{:060x}", 0u64, 2u64, 2u64)),
            key_hash("custom-key-alpha"),
        ]
        .into_iter()
        .collect();
        for budget in [0u64, 1, 50, 75, 250, 1_500, 3_000, 100_000] {
            let mut wanted: Vec<(i64, u64, CompactHash)> = prints
                .iter()
                .filter(|(_, print)| !is_tombstone(print))
                .filter_map(|(hash, print)| {
                    let newest = print.newest_usage_ms().filter(|newest| *newest >= 1_100)?;
                    (!stored.contains(&key_hash(&hash.to_hex_string())))
                        .then(|| (newest, print.size().unwrap_or(0), hash))
                })
                .collect();
            wanted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
            let mut spent = 0u64;
            let mut expected = HashSet::new();
            for (_, size, hash) in wanted {
                if spent > 0 && spent.saturating_add(size) > budget {
                    break;
                }
                spent = spent.saturating_add(size);
                expected.insert(hash.to_hex_string());
            }
            let plan = BackfillPlan::build(prints, stored.clone(), 1_100, budget);
            let actual: HashSet<String> = prints
                .iter()
                .filter_map(|(hash, print)| {
                    let key = hash.to_hex_string();
                    plan.as_ref()
                        .is_some_and(|plan| plan.contains(&key, print))
                        .then_some(key)
                })
                .collect();
            assert_eq!(actual, expected, "budget {budget}");
        }
    }

    #[test]
    fn read_done_keeps_small_bursts_in_memory_and_spills_past_budget() {
        let dir = tempfile::tempdir().expect("evidence dir");
        let index = dir.path().join("scan-index.json");
        let home = dir.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let mut prior = PriorState::default();
        let kinds = vec!["codex".to_string()];
        let mut evidence = Evidence::open(&index, &home, &kinds, &mut prior, 0)
            .ok()
            .expect("open evidence");
        let small_key = format!("{:064x}", 1u64);
        evidence.note(
            &Record {
                kind: "codex",
                filekey: &small_key,
                ids: &["r-small"],
                at: 10,
                hour: "2026-12-17 10:00",
                model: "m",
                provider: Some("p"),
                session: Some("s-small"),
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: false,
                events: 1,
            },
            0,
        );
        evidence.read_whole("codex", &small_key);
        assert!(
            !Records::spill_path(&evidence.dirs.kind_dir("codex"), &small_key).exists(),
            "small burst below budget must not spill to disk"
        );
        assert!(
            !evidence.fresh.files["codex"][&small_key].spilled,
            "small burst stays in memory"
        );

        let large_key = format!("{:064x}", 2u64);
        for i in 0..=SPILL_RECORD_BUDGET {
            let id = format!("r-{i}");
            let ids = [id.as_str()];
            let rec = Record {
                kind: "codex",
                filekey: &large_key,
                ids: &ids,
                at: 20,
                hour: "2026-12-17 10:00",
                model: "m",
                provider: Some("p"),
                session: Some("s-large"),
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: false,
                events: 1,
            };
            evidence.note(&rec, 0);
        }
        evidence.read_whole("codex", &large_key);
        let spill_path = Records::spill_path(&evidence.dirs.kind_dir("codex"), &large_key);
        assert!(spill_path.exists(), "crossing SPILL_RECORD_BUDGET must spill to disk");
        assert!(evidence.fresh.files["codex"][&large_key].spilled);
        assert!(evidence.fresh.in_memory_records <= SPILL_RECORD_BUDGET);
        let dir_path = evidence.dirs.kind_dir("codex");
        let home_text = evidence.home.clone();
        let restored = evidence
            .fresh
            .files
            .get_mut("codex")
            .and_then(|files| files.get_mut(&large_key))
            .expect("large entry");
        assert!(restored.restore(&dir_path, &home_text, "codex", &large_key));
        assert_eq!(restored.recs.len(), SPILL_RECORD_BUDGET + 1);
        assert!(!spill_path.exists());
    }

    #[test]
    fn bury_stored_lookup_handles_late_absent_unrecorded_print_and_clean_neighbor() {
        let dir = tempfile::tempdir().expect("evidence dir");
        let index = dir.path().join("scan-index.json");
        let home = dir.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let home_text = crate::util::path_text(&home);
        let key_absent = format!("{:064x}", 0x11u64);
        let key_present = format!("{:064x}", 0x22u64);
        let at = 1_765_965_600_000i64;
        let kind_dir = index.with_file_name(FOLDER).join(kind_folder("omp"));
        fs::create_dir_all(&kind_dir).expect("kind dir");
        let write_entry = |filekey: &str, id: &'static str, tokens: u64| {
            let mut records = Records::default();
            records.note(&Record {
                kind: "omp",
                filekey,
                ids: &[id],
                at,
                hour: "2026-12-17 10:00",
                model: "m",
                provider: Some("p"),
                session: Some("s"),
                tokens: [tokens, 0, 0, 0],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: false,
                events: 1,
            });
            let bytes = records.encode(&home_text, "omp", filekey, crate::read::reader_revision("omp"));
            fs::write(kind_dir.join(format!("{filekey}{ENTRY_SUFFIX}")), bytes).expect("write rec");
        };
        write_entry(&key_absent, "rec-absent", 42);
        write_entry(&key_present, "rec-present", 10);

        let make_prior = |include_absent: bool| {
            let mut omp = serde_json::Map::new();
            omp.insert(
                key_present.clone(),
                serde_json::json!({"newestUsageMs": at, "size": 100, "mtimeMs": at, "head": "h", "tail": "t", "recorded": true}),
            );
            if include_absent {
                omp.insert(
                    key_absent.clone(),
                    serde_json::json!({"newestUsageMs": at, "size": 100, "mtimeMs": at, "head": "h", "tail": "t"}),
                );
            }
            PriorState::from_map(&serde_json::Map::from_iter([(
                "omp".to_string(),
                serde_json::Value::Object(omp),
            )]))
        };

        let mut prior = make_prior(true);
        let kinds = vec!["omp".to_string()];
        let mut ev = Evidence::open(&index, &home, &kinds, &mut prior, at - 3_600_000)
            .ok()
            .expect("open");
        let mut collector = Collector::with_message_prior(at - 3_600_000, 60.0, prior, false);
        collector.now_ms = at + 60_000;
        collector.fresh.entry("omp".to_string()).or_default().insert(
            key_present.clone(),
            crate::util::Print::plain(100, at, "h".to_string(), "t".to_string()),
        );
        assert!(ev.bury(&mut collector, "omp", true));
        let grave = collector.fresh["omp"]
            .get(&key_absent)
            .expect("absent unrecorded print with stored entry must raise grave");
        assert!(is_fresh_tombstone(grave));
        assert!(collector.fresh["omp"][&key_present].recorded);
        drop(ev);

        let mut prior_clean = make_prior(false);
        let kinds = vec!["omp".to_string()];
        let mut ev_clean = Evidence::open(&index, &home, &kinds, &mut prior_clean, at - 3_600_000)
            .ok()
            .expect("open clean");
        let mut collector_clean = Collector::with_message_prior(at - 3_600_000, 60.0, prior_clean, false);
        collector_clean.now_ms = at + 60_000;
        collector_clean.fresh.entry("omp".to_string()).or_default().insert(
            key_present.clone(),
            crate::util::Print::plain(100, at, "h".to_string(), "t".to_string()),
        );
        assert!(ev_clean.bury(&mut collector_clean, "omp", true));
        assert_eq!(collector_clean.fresh["omp"].len(), 1);
        assert!(!is_fresh_tombstone(&collector_clean.fresh["omp"][&key_present]));
        assert!(collector_clean.fresh["omp"][&key_present].recorded);
    }
}
