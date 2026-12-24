use crate::util::{WriteTime, WriteTimeProof};
use crate::{discover, fsx, util};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const KINDS: [&str; 4] = ["codex", "claude", "omp", "muse"];

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Listing {
    stamp: String,
    names: Vec<String>,
    #[serde(rename = "windows", default, skip_serializing_if = "Option::is_none")]
    snapshot: Option<ListingSnapshot>,
    #[serde(rename = "oc", default, skip_serializing_if = "Option::is_none")]
    omp_count: Option<u64>,
    #[serde(rename = "or", default, skip_serializing_if = "is_false")]
    omp_recheck: bool,
    #[serde(rename = "of", default, skip_serializing_if = "Option::is_none")]
    omp_future: Option<WriteTimeProof>,
    #[serde(rename = "oa", default, skip_serializing_if = "is_false")]
    omp_aux: bool,
    #[serde(rename = "op", default, skip_serializing_if = "Option::is_none")]
    omp_prefix: Option<Vec<String>>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct ListingSnapshot {
    digest: String,
    recheck: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    future: Option<WriteTimeProof>,
}

fn snapshot_needs_recheck(recheck: bool, future: Option<&WriteTimeProof>, stamp: &DirectoryStamp) -> bool {
    match stamp.write_time {
        WriteTime::Settled => recheck,
        WriteTime::Recent => true,
        WriteTime::Future => future.is_none_or(|proof| !proof.settled(stamp.observed)),
    }
}

fn snapshot_observe(recheck: &mut bool, future: &mut Option<WriteTimeProof>, stamp: &DirectoryStamp) {
    let prior = future.take();
    *future = (stamp.write_time == WriteTime::Future)
        .then(|| WriteTimeProof::observe(stamp.value.clone(), stamp.observed, prior));
    *recheck = snapshot_needs_recheck(*recheck, future.as_ref(), stamp) && stamp.write_time != WriteTime::Settled;
}

struct DirectoryStamp {
    value: String,
    observed: SystemTime,
    write_time: WriteTime,
}

impl ListingSnapshot {
    fn digest(names: &[String]) -> String {
        let mut hash = Sha256::new();
        for name in names {
            hash.update(name.as_bytes());
            hash.update([0]);
        }
        util::digest_hex(&hash.finalize())
    }

    fn needs_recheck(&self, stamp: &DirectoryStamp) -> bool {
        snapshot_needs_recheck(self.recheck, self.future.as_ref(), stamp)
    }

    fn observe(&mut self, stamp: &DirectoryStamp) {
        snapshot_observe(&mut self.recheck, &mut self.future, stamp);
    }
}

impl Listing {
    fn still_current(&mut self, home: &Path, path: &Path, stamp: &DirectoryStamp) -> bool {
        if self.stamp != stamp.value {
            return false;
        }
        let Some(saved) = &mut self.snapshot else {
            return false;
        };
        if saved.needs_recheck(stamp) {
            if !within_home(home, path) || (path != home && fsx::exists(&path.join(".git"))) {
                return false;
            }
            let Ok(names) = fsx::list_dir(path) else {
                return false;
            };
            if saved.digest != ListingSnapshot::digest(&names) {
                return false;
            }
            saved.observe(stamp);
        }
        true
    }
}
#[derive(Serialize, Deserialize)]
struct Frame {
    path: PathBuf,
    depth: usize,
    after: Option<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OmpFrame {
    pub path: PathBuf,
    pub depth: usize,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OmpState {
    #[serde(rename = "v")]
    pub format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub pending: VecDeque<OmpFrame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub found: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub failed: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

impl OmpState {
    pub(crate) fn fresh(base: PathBuf) -> Self {
        Self {
            format: 1,
            base: Some(base),
            ..Self::default()
        }
    }

    pub(crate) fn reset_fresh(&mut self, base: PathBuf) {
        *self = Self::fresh(base);
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CodexLogEntry {
    #[serde(rename = "d")]
    dev: u64,
    #[serde(rename = "i")]
    ino: u64,
    #[serde(rename = "s")]
    size: u64,
    #[serde(rename = "t")]
    changed: String,
    #[serde(rename = "n")]
    session: String,
    #[serde(rename = "k")]
    check: String,
}

fn codex_log_check(key: &Path, dev: u64, ino: u64, size: u64, changed: i128, session: &str) -> String {
    let text = format!("{}\0{dev}\0{ino}\0{size}\0{changed}\0{session}", util::path_text(key));
    util::sha256_hex(text.as_bytes())[..32].to_string()
}

fn valid_codex_session(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= util::SESSION_MAX_LEN && !text.chars().any(char::is_control)
}

impl CodexLogEntry {
    fn new(key: &Path, dev: u64, ino: u64, size: u64, changed: i128, session: String) -> Self {
        let check = codex_log_check(key, dev, ino, size, changed, &session);
        Self {
            dev,
            ino,
            size,
            changed: changed.to_string(),
            session,
            check,
        }
    }

    fn change_stamp(&self) -> Option<i128> {
        self.changed.parse().ok()
    }

    fn valid(&self, key: &Path) -> bool {
        let Some(changed) = self.change_stamp() else {
            return false;
        };
        valid_codex_session(&self.session)
            && self.check == codex_log_check(key, self.dev, self.ino, self.size, changed, &self.session)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct CodexLogBook {
    #[serde(rename = "v")]
    format: u32,
    #[serde(default)]
    logs: BTreeMap<PathBuf, CodexLogEntry>,
}

fn codex_book_format() -> u32 {
    1
}

fn deserialize_codex_logs<'de, D>(deserializer: D) -> Result<Option<CodexLogBook>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value
        .and_then(|value| serde_json::from_value::<CodexLogBook>(value).ok())
        .filter(|book| book.format == codex_book_format()))
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    version: u32,
    home: PathBuf,
    #[serde(default)]
    limited: bool,
    pending: Vec<Frame>,
    listings: BTreeMap<PathBuf, Listing>,
    used: BTreeSet<PathBuf>,
    found: BTreeMap<String, BTreeSet<PathBuf>>,
    failed: BTreeMap<String, BTreeSet<PathBuf>>,
    #[serde(default, rename = "omp", skip_serializing_if = "Option::is_none")]
    omp: Option<OmpState>,
    #[serde(
        default,
        rename = "codexLogs",
        deserialize_with = "deserialize_codex_logs",
        skip_serializing_if = "Option::is_none"
    )]
    codex_logs: Option<CodexLogBook>,
}
fn private_open(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    options.open(path)
}
fn observed_time() -> SystemTime {
    crate::clock::now_unix_ns()
        .and_then(|ns| u64::try_from(ns).ok())
        .and_then(|ns| SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(ns)))
        .unwrap_or_else(SystemTime::now)
}

fn stamp(path: &Path) -> std::io::Result<DirectoryStamp> {
    let observed = observed_time();
    let meta = fsx::metadata(path)?;
    #[cfg(unix)]
    let (value, write_time) = {
        use std::os::unix::fs::MetadataExt;
        let seconds = Duration::from_secs(meta.ctime().unsigned_abs());
        let epoch = SystemTime::UNIX_EPOCH;
        let changed = if meta.ctime() >= 0 {
            epoch.checked_add(seconds)
        } else {
            epoch.checked_sub(seconds)
        }
        .and_then(|time| time.checked_add(Duration::from_nanos(meta.ctime_nsec() as u64)));
        let value = format!(
            "{}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec(),
            util::mtime_ns(&meta)
        );
        (value, WriteTime::at_with_change_time(&meta, observed, changed))
    };
    #[cfg(not(unix))]
    let value = format!("{}:{:?}:{}", util::mtime_ns(&meta), meta.created(), meta.len());
    #[cfg(not(unix))]
    let write_time = WriteTime::at(&meta, observed);
    #[cfg(windows)]
    let (value, write_time) = if write_time == WriteTime::Future {
        match fsx::metadata_identity(path, &meta) {
            Some((device, inode)) => (format!("{value}:{device}:{inode}"), write_time),
            None => (value, WriteTime::Recent),
        }
    } else {
        (value, write_time)
    };
    Ok(DirectoryStamp {
        value,
        observed,
        write_time,
    })
}
fn excluded(name: &str) -> bool {
    name.starts_with('.') || fsx::skipped(name) || name == "PM-Experiments" || fsx::personal_or_cloud(name)
}
fn is_checkout(home: &Path, path: &Path) -> bool {
    let mut cursor = path;
    loop {
        if fsx::exists(&cursor.join(".git")) {
            return true;
        }
        if cursor == home {
            return false;
        }
        match cursor.parent() {
            Some(parent) if parent.starts_with(home) => cursor = parent,
            _ => return false,
        }
    }
}
fn within_home(home: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(home) else {
        return false;
    };
    let mut cursor = home.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return false;
        };
        cursor.push(name);
        if fsx::is_link(&cursor) || (cursor != path && fsx::exists(&cursor.join(".git"))) {
            return false;
        }
    }
    true
}
const HOME_FOLDER_DEPTH: usize = 1;

impl Index {
    fn failure(&mut self, path: &Path, depth: usize) {
        let kind = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|_| depth >= HOME_FOLDER_DEPTH)
            .and_then(|name| KINDS.iter().find(|kind| **kind == name));
        if let Some(kind) = kind {
            self.failed.entry((*kind).into()).or_default().insert(path.into());
        }
        if kind.is_none() || depth == HOME_FOLDER_DEPTH {
            self.limited = true;
        }
    }
    fn walk(&mut self, home: &Path, budget: Duration, cap: usize) {
        let deadline = crate::clock::now() + budget;
        if self.pending.is_empty() {
            self.found.clear();
            self.failed.clear();
            self.limited = false;
            self.used.clear();
            self.pending.push(Frame {
                path: home.into(),
                depth: 0,
                after: None,
            });
        }
        let changed: Vec<_> = self
            .used
            .iter()
            .take_while(|_| crate::clock::now() < deadline)
            .filter(|path| {
                self.listings
                    .get_mut(*path)
                    .is_some_and(|listing| !stamp(path).is_ok_and(|stamp| listing.still_current(home, path, &stamp)))
            })
            .cloned()
            .collect();
        for path in changed {
            self.listings.remove(&path);
            let depth = path.strip_prefix(home).map_or(0, |p| p.components().count());
            self.pending.retain(|frame| frame.path != path);
            self.pending.push(Frame {
                path,
                depth,
                after: None,
            });
        }
        let mut entries = 0;
        while entries < cap && crate::clock::now() < deadline {
            let Some(frame) = self.pending.pop() else { break };
            if !within_home(home, &frame.path) || (frame.depth > 0 && fsx::exists(&frame.path.join(".git"))) {
                continue;
            }
            let current = match stamp(&frame.path) {
                Ok(stamp) => stamp,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => {
                    self.failure(&frame.path, frame.depth);
                    continue;
                }
            };
            let cached = self.listings.get(&frame.path).filter(|l| l.stamp == current.value);
            let reusable = cached.filter(|listing| {
                cfg!(unix)
                    && listing
                        .snapshot
                        .as_ref()
                        .is_some_and(|snapshot| !snapshot.needs_recheck(&current))
            });
            let (names, snapshot, unchanged) = match reusable {
                Some(listing) => (listing.names.clone(), listing.snapshot.clone(), true),
                None => {
                    let names = match fsx::list_dir(&frame.path) {
                        Ok(names) => names,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(_) => {
                            self.failure(&frame.path, frame.depth);
                            continue;
                        }
                    };
                    let digest = ListingSnapshot::digest(&names);
                    let prior = cached
                        .and_then(|listing| listing.snapshot.as_ref())
                        .filter(|snapshot| snapshot.digest == digest);
                    let mut snapshot = prior.cloned().unwrap_or(ListingSnapshot {
                        digest,
                        recheck: false,
                        future: None,
                    });
                    snapshot.observe(&current);
                    (names, Some(snapshot), prior.is_some())
                }
            };
            let after = frame.after.as_ref().filter(|_| unchanged);
            self.used.insert(frame.path.clone());
            self.listings.insert(
                frame.path.clone(),
                Listing {
                    stamp: current.value,
                    names: names.clone(),
                    snapshot,
                    ..Listing::default()
                },
            );
            let mut iter = names
                .into_iter()
                .filter(|n| after.is_none_or(|after| n > after))
                .peekable();
            let mut ignored = BTreeSet::new();
            while let Some(name) = iter.next() {
                entries += 1;
                let path = frame.path.join(&name);
                if !excluded(&name) && !fsx::is_link(&path) {
                    match fsx::metadata(&path) {
                        Ok(meta) if meta.is_dir() => {
                            if frame.depth >= 1 && KINDS.contains(&name.as_str()) {
                                let (holds, failed) = discover::holds_logs(&name, &path);
                                if failed {
                                    self.failed.entry(name.clone()).or_default().insert(path.clone());
                                }
                                if holds {
                                    self.found.entry(name.clone()).or_default().insert(path);
                                }
                            } else if frame.depth + 1 < discover::EXPERIMENT_MAX_DEPTH {
                                self.pending.push(Frame {
                                    path,
                                    depth: frame.depth + 1,
                                    after: None,
                                });
                            }
                        }
                        Ok(_) => {
                            ignored.insert(name.clone());
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(_) => self.failure(&path, frame.depth + 1),
                    }
                }
                if excluded(&name) {
                    ignored.insert(name.clone());
                }
                if entries >= cap || crate::clock::now() >= deadline {
                    if iter.peek().is_some() {
                        self.pending.push(Frame {
                            path: frame.path.clone(),
                            depth: frame.depth,
                            after: Some(name),
                        });
                    }
                    break;
                }
            }
            if let Some(listing) = self.listings.get_mut(&frame.path) {
                listing.names.retain(|name| !ignored.contains(name));
            }
        }
        if self.pending.is_empty() {
            self.listings
                .retain(|path, _| self.used.contains(path) || !path.is_absolute());
        }
    }
    fn result(&mut self) -> discover::ExperimentRoots {
        let mut result = discover::ExperimentRoots {
            optional_limited: !self.pending.is_empty() || self.limited,
            found: Default::default(),
            failed: Default::default(),
            limits: Default::default(),
        };
        for kind in KINDS {
            if let Some(paths) = self.found.get_mut(kind) {
                paths.retain(|path| within_home(&self.home, path) && !is_checkout(&self.home, path));
            }
            if let Some(paths) = self.found.get(kind) {
                result.found.insert(
                    kind,
                    paths.iter().take(discover::EXPERIMENT_MAX_ROOTS).cloned().collect(),
                );
                if paths.len() > discover::EXPERIMENT_MAX_ROOTS {
                    result
                        .limits
                        .insert(kind, (discover::EXPERIMENT_MAX_ROOTS, Some(paths.len())));
                }
            }
            if let Some(paths) = self.failed.get(kind) {
                result.failed.insert(kind, paths.iter().cloned().collect());
            }
        }
        result
    }
}

fn ensure_cache(cache: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(cache).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(cache)
}

fn load_locked(cache: &Path, home: &Path) -> std::io::Result<(crate::fsx::private_files::HeldLock, Index)> {
    ensure_cache(cache)?;
    let lock = crate::fsx::private_files::lock_file(&cache.join("index.lock"))
        .held()
        .ok_or(std::io::ErrorKind::WouldBlock)?;
    let saved = cache.join("index.json");
    let mut bytes = Vec::new();
    private_open(&saved)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    let mut index: Index = if bytes.len() as u64 <= MAX_BYTES {
        serde_json::from_slice(&bytes).unwrap_or_default()
    } else {
        Index::default()
    };
    if index.version != 1 || index.home != home {
        index = Index {
            version: 1,
            home: home.into(),
            ..Index::default()
        };
    }
    Ok((lock, index))
}

fn write_index(cache: &Path, index: &mut Index) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(&*index)?;
    if bytes.len() as u64 > MAX_BYTES {
        let logs = index
            .codex_logs
            .as_mut()
            .map(|book| std::mem::take(&mut book.logs))
            .unwrap_or_default();
        if !logs.is_empty() {
            let mut size = serde_json::to_vec(&*index)?.len();
            let mut kept = BTreeMap::new();
            let mut first = true;
            for (key, entry) in logs {
                let key_len = serde_json::to_vec(&key)?.len();
                let entry_len = serde_json::to_vec(&entry)?.len();
                let added = key_len + 1 + entry_len + usize::from(!first);
                if size.saturating_add(added) > MAX_BYTES as usize {
                    break;
                }
                size += added;
                kept.insert(key, entry);
                first = false;
            }
            if let Some(book) = index.codex_logs.as_mut() {
                book.logs = kept;
            }
            bytes = serde_json::to_vec(&*index)?;
        }
    }
    if bytes.len() as u64 <= MAX_BYTES {
        let saved = cache.join("index.json");
        let temp = cache.join("index.next");
        let mut file = private_open(&temp)?;
        file.set_len(0)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(temp, saved)?;
        #[cfg(unix)]
        File::open(cache)?.sync_all()?;
    }
    Ok(())
}

pub(crate) fn walk(home: &Path, cache: &Path, budget: Duration, cap: usize) -> discover::ExperimentRoots {
    let attempt = || -> std::io::Result<discover::ExperimentRoots> {
        let (_lock, mut index) = load_locked(cache, home)?;
        index.walk(home, budget, cap);
        let result = index.result();
        write_index(cache, &mut index)?;
        Ok(result)
    };
    attempt().unwrap_or_else(|_| discover::experiment_roots(home, budget))
}

#[derive(Clone, Debug)]
pub(crate) struct FolderListing {
    pub names: Vec<String>,
    pub count: u64,
    pub prefix: Option<Vec<String>>,
}

pub(crate) enum FolderRead {
    Folder(FolderListing),
    Gone,
    Unreadable,
}

pub(crate) enum FolderStatus {
    Current,
    Changed,
    Gone,
    Unreadable,
}

pub(crate) struct CachedHeader {
    pub session: String,
    pub identity: (u64, u64),
    pub size: u64,
    pub changed: i128,
}

pub(crate) struct CodexLogs {
    home: PathBuf,
    cache: Option<PathBuf>,
    logs: BTreeMap<PathBuf, CodexLogEntry>,
    changed: BTreeMap<PathBuf, CodexLogEntry>,
}

impl CodexLogs {
    pub(crate) fn load(index: Option<&Path>, home: &Path) -> Self {
        let mut result = Self {
            home: home.to_path_buf(),
            cache: None,
            logs: BTreeMap::new(),
            changed: BTreeMap::new(),
        };
        let Some(cache) = index else {
            return result;
        };
        let Ok((_lock, mut loaded)) = load_locked(cache, home) else {
            return result;
        };
        result.cache = Some(cache.to_path_buf());
        if let Some(book) = loaded.codex_logs.take()
            && book.format == codex_book_format()
        {
            for (key, entry) in book.logs {
                if entry.valid(&key) {
                    result.logs.insert(key, entry);
                }
            }
        }
        result
    }

    fn key(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.home)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| path.to_path_buf())
    }

    pub(crate) fn lookup(&self, path: &Path) -> Option<CachedHeader> {
        let meta = fsx::metadata(path).ok()?;
        if !meta.is_file() || fsx::placeholder(&meta) {
            return None;
        }
        let ((device, inode), changed) = fsx::identity_and_change_stamp(path, &meta)?;
        let key = self.key(path);
        let entry = self.logs.get(&key)?;
        if entry.dev != device
            || entry.ino != inode
            || entry.size != meta.len()
            || entry.change_stamp() != Some(changed)
        {
            return None;
        }
        valid_codex_session(&entry.session).then(|| CachedHeader {
            session: entry.session.clone(),
            identity: (device, inode),
            size: meta.len(),
            changed,
        })
    }

    pub(crate) fn record(&mut self, path: &Path, identity: (u64, u64), size: u64, changed: i128, session: &str) {
        let key = self.key(path);
        let entry = CodexLogEntry::new(&key, identity.0, identity.1, size, changed, session.to_string());
        self.logs.insert(key.clone(), entry.clone());
        self.changed.insert(key, entry);
    }

    pub(crate) fn save(self) {
        if self.changed.is_empty() {
            return;
        }
        let Some(cache) = self.cache else {
            return;
        };
        let Ok((_lock, mut loaded)) = load_locked(&cache, &self.home) else {
            return;
        };
        let book = loaded.codex_logs.get_or_insert_with(|| CodexLogBook {
            format: codex_book_format(),
            logs: BTreeMap::new(),
        });
        for (key, entry) in self.changed {
            book.logs.insert(key, entry);
        }
        let _ = write_index(&cache, &mut loaded);
    }
}

pub(crate) struct SavedFolders {
    home: PathBuf,
    cache: Option<PathBuf>,
    _lock: Option<crate::fsx::private_files::HeldLock>,
    index: Index,
    omp_before: Option<OmpState>,
    dirty: bool,
    visited: HashSet<PathBuf>,
}

fn list_omp_names(
    path: &Path,
    keep_file: &dyn Fn(&str) -> bool,
    prefix: bool,
) -> std::io::Result<(Vec<String>, u64, Option<Vec<String>>)> {
    let reader = fsx::read_dir(path)?;
    let mut raw_count = 0u64;
    let mut kept = Vec::new();
    let mut prefix_names = prefix.then(Vec::new);
    for entry in reader {
        match entry {
            Ok(entry) => {
                let name = entry.file_name().to_string_lossy().into_owned();
                raw_count = raw_count.saturating_add(1);
                if let Some(names) = &mut prefix_names
                    && names.len() < 200
                {
                    names.push(name.clone());
                }
                let include = match entry.file_type() {
                    Ok(file_type) => file_type.is_dir() || keep_file(&name),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                    Err(_) => true,
                };
                if include {
                    kept.push(name);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    Ok((kept, raw_count, prefix_names))
}

impl SavedFolders {
    pub(crate) fn open(home: &Path, index: Option<&Path>) -> Self {
        if let Some(cache) = index
            && let Ok((lock, loaded)) = load_locked(cache, home)
        {
            let omp_before = loaded.omp.clone();
            return Self {
                home: home.to_path_buf(),
                cache: Some(cache.to_path_buf()),
                _lock: Some(lock),
                index: loaded,
                omp_before,
                dirty: false,
                visited: HashSet::new(),
            };
        }
        Self {
            home: home.to_path_buf(),
            cache: None,
            _lock: None,
            index: Index {
                version: 1,
                home: home.to_path_buf(),
                ..Index::default()
            },
            omp_before: None,
            dirty: false,
            visited: HashSet::new(),
        }
    }

    pub(crate) fn take_omp(&mut self) -> Option<OmpState> {
        self.index.omp.take().filter(|state| state.format == 1)
    }

    pub(crate) fn put_omp(&mut self, state: OmpState) {
        self.index.omp = Some(state);
    }

    fn key(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.home)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| path.to_path_buf())
    }

    pub(crate) fn read_folder(&mut self, path: &Path, keep_file: &dyn Fn(&str) -> bool, aux: bool) -> FolderRead {
        let want_prefix = aux || path.file_name().is_some_and(|name| name == "sessions");
        let current = match stamp(path) {
            Ok(stamp) => stamp,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.forget_folder(path);
                return FolderRead::Gone;
            }
            Err(_) => {
                self.forget_folder(path);
                return FolderRead::Unreadable;
            }
        };
        let key = self.key(path);
        if let Some(listing) = self.index.listings.get(&key)
            && listing.omp_count.is_some()
            && listing.omp_aux == aux
            && listing.stamp == current.value
            && (!want_prefix || listing.omp_prefix.is_some())
            && !snapshot_needs_recheck(listing.omp_recheck, listing.omp_future.as_ref(), &current)
        {
            self.visited.insert(key);
            return FolderRead::Folder(FolderListing {
                names: listing.names.clone(),
                count: listing.omp_count.unwrap_or(0),
                prefix: listing.omp_prefix.clone(),
            });
        }
        let (names, count, prefix) = match list_omp_names(path, keep_file, want_prefix) {
            Ok(value) => value,
            Err(error) => {
                self.forget_folder(path);
                return if error.kind() == std::io::ErrorKind::NotFound {
                    FolderRead::Gone
                } else {
                    FolderRead::Unreadable
                };
            }
        };
        let prior = self.index.listings.get(&key).cloned();
        let same_stamp = prior.as_ref().is_some_and(|listing| {
            listing.stamp == current.value && listing.omp_count.is_some() && listing.omp_aux == aux
        });
        let mut recheck = prior.as_ref().is_some_and(|listing| same_stamp && listing.omp_recheck);
        let mut future = prior
            .as_ref()
            .filter(|_| same_stamp)
            .and_then(|listing| listing.omp_future.clone());
        snapshot_observe(&mut recheck, &mut future, &current);
        let listing = Listing {
            stamp: current.value,
            names: names.clone(),
            snapshot: None,
            omp_count: Some(count),
            omp_recheck: recheck,
            omp_future: future,
            omp_aux: aux,
            omp_prefix: prefix.clone(),
        };
        if prior.as_ref() != Some(&listing) {
            self.index.listings.insert(key.clone(), listing);
            self.dirty = true;
        }
        self.visited.insert(key);
        FolderRead::Folder(FolderListing { names, count, prefix })
    }

    pub(crate) fn folder_status(&mut self, path: &Path) -> FolderStatus {
        let current = match stamp(path) {
            Ok(stamp) => stamp,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return FolderStatus::Gone,
            Err(_) => return FolderStatus::Unreadable,
        };
        let key = self.key(path);
        match self.index.listings.get(&key) {
            Some(listing) if listing.omp_count.is_some() && listing.stamp == current.value => {
                if snapshot_needs_recheck(listing.omp_recheck, listing.omp_future.as_ref(), &current) {
                    FolderStatus::Changed
                } else {
                    FolderStatus::Current
                }
            }
            _ => FolderStatus::Changed,
        }
    }

    pub(crate) fn forget_folder(&mut self, path: &Path) {
        let key = self.key(path);
        if self.index.listings.remove(&key).is_some() {
            self.dirty = true;
        }
    }

    pub(crate) fn omp_entries(&self) -> Vec<(PathBuf, bool)> {
        self.index
            .listings
            .iter()
            .filter(|(key, _)| !key.is_absolute())
            .map(|(key, listing)| (self.home.join(key), listing.omp_aux))
            .collect()
    }

    pub(crate) fn prune_omp(&mut self) {
        let before = self.index.listings.len();
        self.index
            .listings
            .retain(|path, _| path.is_absolute() || self.visited.contains(path));
        if self.index.listings.len() != before {
            self.dirty = true;
        }
    }

    pub(crate) fn drop_omp_folders(&mut self) {
        let before = self.index.listings.len();
        self.index.listings.retain(|path, _| path.is_absolute());
        if self.index.listings.len() != before {
            self.dirty = true;
        }
    }

    pub(crate) fn save(self) {
        let Some(cache) = self.cache else {
            return;
        };
        if !self.dirty && self.index.omp == self.omp_before {
            return;
        }
        let mut index = self.index;
        let _ = write_index(&cache, &mut index);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_completed_listing_is_rechecked_when_the_unix_stamp_stays_equal() {
        a_same_stamp_child_is_discovered(20_000, false);
    }

    #[test]
    fn a_pending_listing_is_rechecked_when_the_unix_stamp_stays_equal() {
        a_same_stamp_child_is_discovered(1, true);
    }

    #[test]
    fn a_child_added_with_an_old_mtime_restored_is_discovered_in_the_same_unix_tick() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        fs::create_dir(path.join("zzz")).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3_600);
        let directory = File::open(path).unwrap();
        let times = fs::FileTimes::new().set_modified(old);
        directory.set_times(times).unwrap();
        let mut index = Index {
            home: path.into(),
            ..Index::default()
        };
        index.walk(path, Duration::from_secs(5), 20_000);

        let added = path.join("aaa/codex");
        fs::create_dir_all(&added).unwrap();
        fs::write(added.join("rollout-test.jsonl"), "{}\n").unwrap();
        directory.set_times(times).unwrap();
        index.listings.get_mut(path).unwrap().stamp = stamp(path).unwrap().value;

        index.walk(path, Duration::from_secs(5), 20_000);
        assert_eq!(index.result().found.get("codex"), Some(&vec![added]));
    }

    fn a_same_stamp_child_is_discovered(cap: usize, pending: bool) {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        fs::create_dir(path.join("zzz")).unwrap();
        let mut index = Index {
            home: path.into(),
            ..Index::default()
        };
        index.walk(path, Duration::from_secs(5), cap);
        assert_eq!(!index.pending.is_empty(), pending);

        let added = path.join("aaa/codex");
        fs::create_dir_all(&added).unwrap();
        fs::write(added.join("rollout-test.jsonl"), "{}\n").unwrap();
        index.listings.get_mut(path).unwrap().stamp = stamp(path).unwrap().value;

        index.walk(path, Duration::from_secs(5), 20_000);
        assert_eq!(index.result().found.get("codex"), Some(&vec![added]));
    }
}
