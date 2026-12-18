use crate::collector::{Collector, Tokens};
use crate::prior::PriorState;
use crate::private_file::{
    Reader, TEMP_SUFFIX, Writer, locked_dir, private_dir, read_capped, unsealed, write_replacing,
};
use crate::read::fast_hash::key_hash;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

const ENTRY_MAGIC: &[u8; 8] = b"AACRECE1";
const REREAD_MAGIC: &[u8; 8] = b"AACRECR1";
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_REREAD_BYTES: u64 = 4 * 1024 * 1024;
const ENTRY_SUFFIX: &str = ".rec";
const KEPT_SUFFIX: &str = ".kep";
const REREAD_NAME: &str = "reread.bin";
pub const FOLDER: &str = "analytics-records-v1";
const KINDS: [&str; 8] = [
    "antigravity",
    "claude",
    "codex",
    "cursor",
    "devin",
    "muse",
    "omp",
    "vibe",
];
const TOMBSTONE_KINDS: [&str; 5] = ["claude", "codex", "muse", "omp", "vibe"];
const TOMBSTONE_HEAD: &str = "aac-gone-v1:";
const BACKFILL_BYTES: u64 = 512 * 1024 * 1024;

pub fn kind_folder(kind: &str) -> String {
    format!("{kind}.r{}", crate::read::reader_revision(kind))
}

pub(crate) fn is_tombstone(print: &crate::prior::PriorPrint) -> bool {
    print.head_string().is_some_and(|head| head.starts_with(TOMBSTONE_HEAD))
}

pub(crate) fn is_fresh_tombstone(print: &crate::util::Print) -> bool {
    print.head.starts_with(TOMBSTONE_HEAD)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Whole,
    Extend,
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
}

#[derive(Clone)]
struct Rec {
    ids: Box<[u64]>,
    at: i64,
    model: u32,
    provider: u32,
    session: u32,
    tokens: Tokens,
    cost: f64,
    clock: Clock,
    kept: bool,
}

#[derive(Default)]
struct Names {
    list: Vec<String>,
    index: HashMap<String, u32>,
}

impl Names {
    fn id(&mut self, text: Option<&str>) -> u32 {
        let Some(text) = text else {
            return 0;
        };
        if let Some(id) = self.index.get(text) {
            return *id;
        }
        self.list.push(text.to_string());
        let id = self.list.len() as u32;
        self.index.insert(text.to_string(), id);
        id
    }

    fn text(&self, id: u32) -> Option<&str> {
        id.checked_sub(1)
            .and_then(|i| self.list.get(i as usize))
            .map(String::as_str)
    }
}

#[derive(Default)]
struct Records {
    names: Names,
    recs: Vec<Rec>,
    seen: Vec<u64>,
}

impl Records {
    fn note(&mut self, usage: &Record<'_>) {
        let mut ids: Vec<u64> = usage.ids.iter().map(|id| key_hash(id)).collect();
        ids.sort_unstable();
        ids.dedup();
        let rec = Rec {
            ids: ids.into_boxed_slice(),
            at: usage.at,
            model: self.names.id(Some(usage.model)),
            provider: self.names.id(usage.provider),
            session: self.names.id(usage.session),
            tokens: usage.tokens,
            cost: usage.cost,
            clock: usage.clock,
            kept: false,
        };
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

    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.recs
            .iter()
            .flat_map(|rec| rec.ids.iter().copied())
            .chain(self.seen.iter().copied())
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
            out.u8(u8::from(rec.clock == Clock::Estimated) | (u8::from(rec.kept) << 1));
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
            let name = input.str()?.to_string();
            if records.names.index.contains_key(&name) {
                return None;
            }
            records.names.list.push(name.clone());
            records.names.index.insert(name, records.names.list.len() as u32);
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
            if model == 0 || flags > 3 {
                return None;
            }
            recs.push(Rec {
                ids: ids.into_boxed_slice(),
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
                kept: flags & 2 == 2,
            });
        }
        records.recs = recs;
        (input.at == end).then_some(records)
    }
}

struct Staged {
    kind: String,
    filekey: String,
    entry: Option<(Vec<u8>, bool)>,
}

pub struct Evidence {
    dir: PathBuf,
    home: String,
    _lock: File,
    read: HashMap<String, BTreeMap<String, Records>>,
    modes: HashMap<String, BTreeMap<String, Mode>>,
    rereading: HashSet<(String, String)>,
    staged: Vec<Staged>,
    reread_next: BTreeSet<(String, String)>,
    held: HashMap<String, HashSet<String>>,
    kind_ids: HashMap<String, HashSet<u64>>,
    backfill: HashSet<(String, String)>,
    uncovered: HashSet<(String, String)>,
}

fn valid_filekey(filekey: &str) -> bool {
    filekey.len() == 64 && filekey.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_kind(kind: &str) -> bool {
    crate::protocol::KINDS.contains(&kind)
}

impl Evidence {
    pub fn open(
        index: &Path,
        home: &Path,
        kinds: &[String],
        prior: &mut PriorState,
        min_date_ms: i64,
    ) -> Option<Evidence> {
        if !kinds.iter().any(|kind| KINDS.contains(&kind.as_str())) {
            return None;
        }
        let dir = index.with_file_name(FOLDER);
        let lock = locked_dir(&dir)?;
        let home = crate::util::path_text(home);
        let rereading = Self::take_rereads(&dir, &home);
        for (kind, filekey) in &rereading {
            if let Some(prints) = prior.kinds.get_mut(kind) {
                prints.forget(filekey);
            }
        }
        let mut evidence = Evidence {
            dir,
            home,
            _lock: lock,
            read: HashMap::new(),
            modes: HashMap::new(),
            rereading,
            staged: Vec::new(),
            reread_next: BTreeSet::new(),
            held: HashMap::new(),
            kind_ids: HashMap::new(),
            backfill: HashSet::new(),
            uncovered: HashSet::new(),
        };
        evidence.backfill = evidence.plan_backfill(kinds, prior, min_date_ms);
        Some(evidence)
    }

    fn plan_backfill(&self, kinds: &[String], prior: &PriorState, min_date_ms: i64) -> HashSet<(String, String)> {
        let mut out = HashSet::new();
        for kind in kinds.iter().filter(|kind| TOMBSTONE_KINDS.contains(&kind.as_str())) {
            let Some(prints) = prior.kinds.get(kind) else {
                continue;
            };
            let stored: HashSet<String> = self.stored(kind).into_iter().map(|(key, _)| key).collect();
            let mut wanted: Vec<(i64, u64, String)> = prints
                .iter()
                .filter(|(_, print)| !is_tombstone(print))
                .filter_map(|(hash, print)| {
                    let newest = print.newest_usage_ms().filter(|newest| *newest >= min_date_ms)?;
                    let key = hash.to_hex_string();
                    (!stored.contains(&key)).then(|| (newest, print.size().unwrap_or(0), key))
                })
                .collect();
            wanted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
            let mut spent = 0u64;
            for (_, size, key) in wanted {
                if spent > 0 && spent.saturating_add(size) > BACKFILL_BYTES {
                    break;
                }
                spent = spent.saturating_add(size);
                out.insert((kind.clone(), key));
            }
        }
        out
    }

    pub(crate) fn backfills(&self, kind: &str, filekey: &str) -> bool {
        self.backfill.contains(&(kind.to_string(), filekey.to_string()))
    }

    fn kind_dir(&self, kind: &str) -> PathBuf {
        self.dir.join(kind_folder(kind))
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

    fn entry_path(&self, kind: &str, filekey: &str, kept: bool) -> Option<PathBuf> {
        let suffix = if kept { KEPT_SUFFIX } else { ENTRY_SUFFIX };
        (valid_kind(kind) && valid_filekey(filekey)).then(|| self.kind_dir(kind).join(format!("{filekey}{suffix}")))
    }

    fn load(&self, kind: &str, filekey: &str) -> Option<Records> {
        let revision = crate::read::reader_revision(kind);
        [false, true].into_iter().find_map(|kept| {
            let bytes = read_capped(&self.entry_path(kind, filekey, kept)?, MAX_ENTRY_BYTES)?;
            Records::decode(&bytes, &self.home, kind, filekey, revision)
        })
    }

    pub(crate) fn note(&mut self, usage: &Record<'_>, min_date_ms: i64) {
        if usage.ids.is_empty() || usage.at < min_date_ms {
            return;
        }
        self.read
            .entry(usage.kind.to_string())
            .or_default()
            .entry(usage.filekey.to_string())
            .or_default()
            .note(usage);
    }

    pub(crate) fn saw(&mut self, kind: &str, filekey: &str, ids: &[&str]) {
        if ids.is_empty() {
            return;
        }
        self.read
            .entry(kind.to_string())
            .or_default()
            .entry(filekey.to_string())
            .or_default()
            .saw(ids);
    }

    pub(crate) fn forget_files(&mut self, filekeys: &HashSet<String>) {
        for files in self.read.values_mut() {
            files.retain(|filekey, _| !filekeys.contains(filekey));
        }
        for files in self.modes.values_mut() {
            files.retain(|filekey, _| !filekeys.contains(filekey));
        }
    }

    pub(crate) fn read_whole(&mut self, kind: &str, filekey: &str) {
        self.modes
            .entry(kind.to_string())
            .or_default()
            .insert(filekey.to_string(), Mode::Whole);
    }

    pub(crate) fn read_extend(&mut self, kind: &str, filekey: &str) {
        self.modes
            .entry(kind.to_string())
            .or_default()
            .entry(filekey.to_string())
            .or_insert(Mode::Extend);
    }

    pub(crate) fn holds(&self, collector: &Collector, kind: &str, filekey: &str) -> bool {
        self.held(collector, kind, filekey) && self.load(kind, filekey).is_some()
    }

    fn held(&self, collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector.prior_print(kind, filekey).is_some()
            || self.rereading.contains(&(kind.to_string(), filekey.to_string()))
    }

    fn stored(&self, kind: &str) -> Vec<(String, bool)> {
        let Ok(names) = fs::read_dir(self.kind_dir(kind)) else {
            return Vec::new();
        };
        names
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let (key, kept) = match (name.strip_suffix(ENTRY_SUFFIX), name.strip_suffix(KEPT_SUFFIX)) {
                    (Some(key), _) => (key, false),
                    (_, Some(key)) => (key, true),
                    _ => return None,
                };
                valid_filekey(key).then(|| (key.to_string(), kept))
            })
            .collect()
    }

    pub fn decide(collector: &mut Collector, kind: &str, cut: bool) {
        let Some(mut evidence) = collector.evidence.take() else {
            return;
        };
        let mut read = evidence.read.remove(kind).unwrap_or_default();
        let modes = evidence.modes.remove(kind).unwrap_or_default();
        if KINDS.contains(&kind) {
            let held = evidence.held_files(collector, kind);
            evidence.held.insert(kind.to_string(), held);
            let read_ids: HashSet<u64> = read.values().flat_map(Records::ids).collect();
            let resumable = TOMBSTONE_KINDS.contains(&kind);
            if !cut || resumable {
                evidence.settle(collector, kind, &mut read, modes, &read_ids, cut);
            }
            if resumable {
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
        read_ids: &HashSet<u64>,
        cut: bool,
    ) {
        let delivered: BTreeMap<String, Mode> = modes
            .into_iter()
            .filter(|(filekey, _)| {
                collector
                    .fresh
                    .get(kind)
                    .is_some_and(|prints| prints.contains_key(filekey))
            })
            .collect();
        if read_ids.is_empty() && delivered.is_empty() {
            return;
        }
        let stored = self.stored(kind);
        let undelivered: Vec<&String> = stored
            .iter()
            .filter(|(filekey, _)| !delivered.contains_key(filekey) && self.held(collector, kind, filekey))
            .map(|(filekey, _)| filekey)
            .collect();
        let mut holders: Vec<String> = Vec::new();
        for (filekey, kept) in stored.iter().filter(|_| !cut) {
            if !*kept || !undelivered.contains(&filekey) || Self::is_grave(collector, kind, filekey) {
                continue;
            }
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
        for (filekey, mode) in &delivered {
            let mut fresh = read.remove(filekey).unwrap_or_default();
            let old = self
                .held(collector, kind, filekey)
                .then(|| self.load(kind, filekey))
                .flatten();
            if cut || *mode == Mode::Extend {
                match old {
                    Some(old) => {
                        let present: HashSet<u64> = fresh.ids().collect();
                        for rec in &old.recs {
                            if rec.at >= min_date_ms && !rec.ids.iter().any(|id| present.contains(id)) {
                                let carried = fresh.adopt(&old.names, rec, rec.kept);
                                fresh.recs.push(carried);
                            }
                        }
                    }
                    None if *mode == Mode::Whole => {}
                    None => {
                        self.uncovered.insert((kind.to_string(), filekey.clone()));
                        self.staged.push(Staged {
                            kind: kind.to_string(),
                            filekey: filekey.clone(),
                            entry: None,
                        });
                        continue;
                    }
                }
            } else if let Some(old) = old {
                let present: HashSet<u64> = fresh.ids().collect();
                let whole_files = TOMBSTONE_KINDS.contains(&kind);
                for rec in &old.recs {
                    let found = |ids: &HashSet<u64>| rec.ids.iter().any(|id| ids.contains(id));
                    if rec.at < min_date_ms || found(&present) || found(read_ids) || (whole_files && !rec.kept) {
                        continue;
                    }
                    let others = elsewhere.get_or_insert_with(|| {
                        undelivered
                            .iter()
                            .filter_map(|filekey| self.load(kind, filekey))
                            .flat_map(|records| records.ids().collect::<Vec<_>>())
                            .collect()
                    });
                    if found(others) {
                        continue;
                    }
                    let Some(hour) = crate::util::hour_label(rec.at, now_ms) else {
                        continue;
                    };
                    let usage = Record {
                        kind,
                        filekey,
                        ids: &[],
                        at: rec.at,
                        hour: &hour,
                        model: old.names.text(rec.model).unwrap_or_default(),
                        provider: old.names.text(rec.provider),
                        session: old.names.text(rec.session),
                        tokens: rec.tokens,
                        cost: rec.cost,
                        clock: rec.clock,
                    };
                    if collector.usage_rows(&usage) {
                        let kept = fresh.adopt(&old.names, rec, true);
                        fresh.recs.push(kept);
                    }
                }
            }
            let bytes = (!fresh.recs.is_empty())
                .then(|| fresh.encode(&self.home, kind, filekey, crate::read::reader_revision(kind)));
            let kept = fresh.recs.iter().any(|rec| rec.kept);
            self.staged.push(Staged {
                kind: kind.to_string(),
                filekey: filekey.clone(),
                entry: bytes.map(|bytes| (bytes, kept)),
            });
        }
    }

    fn commit(mut self, delivered: &HashMap<String, HashSet<String>>, held: &HashMap<String, HashSet<String>>) {
        for Staged { kind, filekey, entry } in std::mem::take(&mut self.staged) {
            if !delivered.get(&kind).is_some_and(|keys| keys.contains(&filekey)) {
                continue;
            }
            let folder = self.kind_dir(&kind);
            let current = match entry {
                Some((bytes, kept)) => {
                    let written = private_dir(&folder).is_some()
                        && self
                            .entry_path(&kind, &filekey, kept)
                            .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
                            .is_some_and(|name| write_replacing(&folder, &name, &bytes).is_ok());
                    if !written {
                        continue;
                    }
                    Some(kept)
                }
                None => None,
            };
            for kept in [false, true] {
                if current != Some(kept)
                    && let Some(path) = self.entry_path(&kind, &filekey, kept)
                {
                    let _ = fs::remove_file(path);
                }
            }
        }
        remove_temp_files(&self.dir);
        self.remove_stale_folders();
        for (kind, keys) in held {
            remove_temp_files(&self.kind_dir(kind));
            let delivered = delivered.get(kind);
            for (filekey, kept) in self.stored(kind) {
                if !keys.contains(&filekey)
                    && !delivered.is_some_and(|keys| keys.contains(&filekey))
                    && let Some(path) = self.entry_path(kind, &filekey, kept)
                {
                    let _ = fs::remove_file(path);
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
            let _ = write_replacing(&self.dir, REREAD_NAME, &out.sealed());
        }
    }

    fn held_files(&self, collector: &Collector, kind: &str) -> HashSet<String> {
        self.stored(kind)
            .into_iter()
            .map(|(filekey, _)| filekey)
            .filter(|filekey| {
                self.held(collector, kind, filekey)
                    || collector
                        .fresh
                        .get(kind)
                        .is_some_and(|prints| prints.contains_key(filekey))
            })
            .collect()
    }

    pub fn tombstones(collector: &mut Collector, kind: &str, complete: bool) -> bool {
        if !TOMBSTONE_KINDS.contains(&kind) {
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
        let read_ids = self.kind_ids.remove(kind).unwrap_or_default();
        let min_date_ms = collector.min_date_ms;
        let listed: HashSet<&String> = collector
            .fresh
            .get(kind)
            .map(|prints| prints.keys().collect())
            .unwrap_or_default();
        let settled: HashSet<String> = collector
            .settled
            .get(kind)
            .map(|entries| entries.keys().map(|key| key.to_hex_string()).collect())
            .unwrap_or_default();
        let stored: HashSet<String> = self.stored(kind).into_iter().map(|(key, _)| key).collect();
        let staged: HashSet<String> = self
            .staged
            .iter()
            .filter(|staged| staged.kind == kind)
            .map(|staged| staged.filekey.clone())
            .collect();
        let mut graves: Vec<Grave> = Vec::new();
        let mut gone: Vec<String> = Vec::new();
        let mut uncovered = false;
        for (hash, print) in collector.prior_kind(kind).into_iter().flat_map(|prior| prior.iter()) {
            let key = hash.to_hex_string();
            let grave = is_tombstone(print);
            let in_window = print.newest_usage_ms().is_some_and(|newest| newest >= min_date_ms);
            if listed.contains(&key) || settled.contains(&key) {
                let known = stored.contains(&key) || staged.contains(&key);
                if in_window && !grave && (!known || self.uncovered.contains(&(kind.to_string(), key))) {
                    uncovered = true;
                }
                continue;
            }
            if grave {
                let resume = print.read_through().and_then(|from| {
                    serde_json::from_value::<crate::protocol::AggregateCursor>(print.read_state_json())
                        .ok()
                        .filter(|cursor| cursor.aggregate_page)
                        .map(|cursor| (from, cursor.after))
                });
                graves.push(Grave {
                    key,
                    head: print.head_string(),
                    resume,
                });
            } else if in_window {
                gone.push(key);
            }
        }
        drop(listed);
        let mut whole = true;
        let mut released: Vec<String> = Vec::new();
        for Grave { key, head, resume } in graves {
            let Some(old) = self.load(kind, &key) else {
                released.push(key);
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
        if complete && uncovered && !gone.is_empty() {
            whole = false;
        }
        if complete && !uncovered && !gone.is_empty() {
            'gone: {
                let gone_keys: HashSet<&String> = gone.iter().collect();
                let mut elsewhere: HashSet<u64> = HashSet::new();
                for key in stored.iter().filter(|key| {
                    !gone_keys.contains(key)
                        && !staged.contains(*key)
                        && (self.held(collector, kind, key)
                            || collector
                                .fresh
                                .get(kind)
                                .is_some_and(|prints| prints.contains_key(*key)))
                }) {
                    match self.load(kind, key) {
                        Some(records) => elsewhere.extend(records.ids()),
                        None => {
                            for kept in [false, true] {
                                if let Some(path) = self.entry_path(kind, key, kept) {
                                    let _ = fs::remove_file(path);
                                }
                            }
                            whole = false;
                            break 'gone;
                        }
                    }
                }
                for key in &gone {
                    let Some(old) = self.load(kind, key) else {
                        released.push(key.clone());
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
                    if kept.is_empty() {
                        released.push(key.clone());
                        continue;
                    }
                    elsewhere.extend(kept.iter().flat_map(|rec| rec.ids.iter().copied()));
                    whole &= self.raise(collector, kind, key, &old, &kept, None);
                }
            }
        }
        if let Some(held) = self.held.get_mut(kind) {
            for key in &released {
                held.remove(key);
            }
        }
        whole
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
                let usage = Record {
                    kind,
                    filekey,
                    ids: &[],
                    at: rec.at,
                    hour: &hour,
                    model: old.names.text(rec.model).unwrap_or_default(),
                    provider: old.names.text(rec.provider),
                    session: old.names.text(rec.session),
                    tokens: rec.tokens,
                    cost: rec.cost,
                    clock: rec.clock,
                };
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
            self.staged.push(Staged {
                kind: kind.to_string(),
                filekey: filekey.to_string(),
                entry: bytes.map(|bytes| (bytes, true)),
            });
        }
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

    fn remove_stale_folders(&self) {
        let current: HashSet<String> = KINDS.iter().map(|kind| kind_folder(kind)).collect();
        let Ok(names) = fs::read_dir(&self.dir) else {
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

fn grave_digest(old: &Records, kept: &[&Rec]) -> String {
    let mut lines: Vec<String> = kept
        .iter()
        .map(|rec| {
            format!(
                "{:?}|{}|{}|{}|{}|{:?}|{}|{}",
                rec.ids,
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
    held: HashMap<String, HashSet<String>>,
}

#[derive(serde::Deserialize)]
struct DeliveredAnswer<'a> {
    #[serde(borrow, default)]
    kinds: HashMap<Cow<'a, str>, DeliveredKind<'a>>,
}

#[derive(serde::Deserialize)]
struct DeliveredKind<'a> {
    #[serde(borrow, default)]
    fingerprints: HashMap<Cow<'a, str>, serde::de::IgnoredAny>,
    #[serde(default, rename = "messagePageOnly")]
    message_page_only: bool,
}

impl Plan {
    pub fn of(collector: &mut Collector) -> Option<Plan> {
        collector.evidence.take().map(|mut evidence| Plan {
            held: std::mem::take(&mut evidence.held),
            evidence,
        })
    }

    pub fn commit(self, answer: &[u8]) {
        let delivered: HashMap<String, HashSet<String>> = serde_json::from_slice::<DeliveredAnswer<'_>>(answer)
            .map(|answer| {
                answer
                    .kinds
                    .into_iter()
                    .filter(|(_, kind)| !kind.message_page_only)
                    .map(|(name, kind)| {
                        let keys = kind.fingerprints.into_keys().map(Cow::into_owned).collect();
                        (name.into_owned(), keys)
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.evidence.commit(&delivered, &self.held);
    }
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
