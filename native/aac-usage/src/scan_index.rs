use crate::discover;
use crate::fsx;
use crate::util;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const BOOK: &str = "book-v2.bin";
const BOOK_ASIDE: &str = "book-v2.bin.stale";
const BOOK_LOCK: &str = "book.lock";
const MAGIC: &[u8] = b"aac-usage-book-v2\n";
const SUM_BYTES: usize = 16;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const NONE: u32 = u32::MAX;
const KINDS: [&str; 4] = ["codex", "claude", "omp", "muse"];
const HOME_FOLDER_DEPTH: usize = 1;

pub(crate) const HOLDS: u8 = 1;
pub(crate) const FAILED: u8 = 2;
pub(crate) const SESSION: u8 = 4;
pub(crate) const SYNTHETIC: u8 = 8;
pub(crate) const MANIFEST: u8 = 16;
pub(crate) const UNSEEN_DIRS: u8 = 32;
const GIT: u8 = 64;
const DEAD: u8 = 128;

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Name(Box<[u8]>);

impl Name {
    pub(crate) fn from_os(value: &OsStr) -> Self {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let units: Vec<u8> = value.encode_wide().flat_map(u16::to_le_bytes).collect();
            Self(units.into_boxed_slice())
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::ffi::OsStrExt;
            Self(value.as_bytes().into())
        }
    }

    fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.into())
    }

    fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn is(&self, text: &str) -> bool {
        &*self.text() == text
    }

    fn empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn within(parent: &Path, name: &Name) -> PathBuf {
        parent.join(name.owned())
    }

    fn owned(&self) -> OsString {
        #[cfg(not(windows))]
        {
            self.os().to_os_string()
        }
        #[cfg(windows)]
        {
            self.os().into_owned()
        }
    }
}

#[cfg(not(windows))]
impl Name {
    fn os(&self) -> &OsStr {
        use std::os::unix::ffi::OsStrExt;
        OsStr::from_bytes(&self.0)
    }

    pub(crate) fn text(&self) -> Cow<'_, str> {
        self.os().to_string_lossy()
    }
}

#[cfg(windows)]
impl Name {
    fn os(&self) -> Cow<'_, OsStr> {
        use std::os::windows::ffi::OsStringExt;
        let (pairs, _) = self.0.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        Cow::Owned(std::ffi::OsString::from_wide(&units))
    }

    pub(crate) fn text(&self) -> Cow<'_, str> {
        Cow::Owned(self.os().into_owned().to_string_lossy().into_owned())
    }
}

#[derive(Clone)]
struct Folder {
    parent: u32,
    first: u32,
    next: u32,
    stamp: u64,
    entries: u32,
    flags: u8,
    kind: u8,
    name: Name,
}

impl Default for Folder {
    fn default() -> Self {
        Self::blank(NONE, 0, Name::default())
    }
}

impl Folder {
    fn kind_of(&self, depth: usize) -> u8 {
        if self.kind != 0 {
            return self.kind;
        }
        if depth < HOME_FOLDER_DEPTH {
            return 0;
        }
        changed_kind(&self.name)
            .and_then(|kind| KINDS.iter().position(|candidate| *candidate == kind))
            .map_or(0, |index| index as u8 + 1)
    }

    fn root() -> Self {
        Self::blank(NONE, 0, Name::default())
    }

    fn blank(parent: u32, kind: u8, name: Name) -> Self {
        Self {
            parent,
            first: NONE,
            next: NONE,
            stamp: 0,
            entries: 0,
            flags: 0,
            kind,
            name,
        }
    }
}

#[derive(Clone, PartialEq)]
struct LogEntry {
    device: u64,
    inode: u64,
    size: u64,
    changed: i128,
    session: String,
    mark: u32,
}

type LogKey = (u32, Name);

pub(crate) struct Trimmed {
    pub logs: u64,
    pub listings: bool,
}

impl Trimmed {
    fn none() -> Self {
        Self {
            logs: 0,
            listings: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Home,
    Omp,
}

pub(crate) enum Child {
    Skip,
    Descend,
    Probe(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Checkouts {
    Enter,
    Refuse,
}

pub(crate) struct Rules<'a> {
    pub child: &'a dyn Fn(&Name, usize) -> Child,
    pub file: &'a dyn Fn(&Name) -> u8,
    pub checkouts: Checkouts,
}

pub(crate) enum Fresh {
    Known,
    Listed,
    Gone,
    Unreadable,
}

pub(crate) struct CachedHeader {
    pub session: String,
    pub identity: (u64, u64),
    pub size: u64,
    pub changed: i128,
}

pub(crate) struct Book {
    cache: Option<PathBuf>,
    home: Name,
    _lock: Option<fsx::private_files::HeldLock>,
    folders: Vec<Folder>,
    free: Vec<u32>,
    home_root: u32,
    omp_root: u32,
    log_root: u32,
    logs: BTreeMap<LogKey, LogEntry>,
    pass: u32,
    limited: bool,
    loaded: Option<[u8; SUM_BYTES]>,
}

#[cfg(feature = "test-seams")]
pub mod seam {
    use std::cell::Cell;

    thread_local! {
        static CAP: Cell<u64> = const { Cell::new(0) };
        static NO_STAMPS: Cell<bool> = const { Cell::new(false) };
    }

    pub fn book_cap(bytes: u64) {
        CAP.with(|cap| cap.set(bytes));
    }

    pub fn no_folder_stamps(on: bool) {
        NO_STAMPS.with(|flag| flag.set(on));
    }

    pub(super) fn cap() -> u64 {
        CAP.with(|cap| match cap.get() {
            0 => super::MAX_BYTES,
            bytes => bytes,
        })
    }

    pub(super) fn without_stamps() -> bool {
        NO_STAMPS.with(Cell::get)
    }
}

#[cfg(feature = "test-seams")]
use seam::cap as book_cap;

#[cfg(feature = "test-seams")]
use seam::without_stamps as without_folder_stamps;

#[cfg(not(feature = "test-seams"))]
fn without_folder_stamps() -> bool {
    false
}

#[cfg(not(feature = "test-seams"))]
fn book_cap() -> u64 {
    MAX_BYTES
}

fn mix(hash: u64, value: u64) -> u64 {
    let mut next = hash ^ value.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    next ^= next >> 29;
    next = next.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    next ^= next >> 32;
    next
}

fn folder_stamp(path: &Path, links: fsx::Links) -> io::Result<u64> {
    let stamp = fsx::folder_change_stamp(path, links)?;
    if without_folder_stamps() {
        return Ok(0);
    }
    Ok(stamp.map_or(0, |(device, inode, changed)| {
        let mut hash = mix(0x9e37_79b9_7f4a_7c15u64, device);
        hash = mix(hash, inode);
        mix(hash, changed as u64)
    }))
}

fn links_at(depth: usize) -> fsx::Links {
    if depth == 0 {
        fsx::Links::Follow
    } else {
        fsx::Links::Refuse
    }
}

fn changed_kind(name: &Name) -> Option<&'static str> {
    let text = name.text();
    KINDS.iter().copied().find(|kind| *kind == &*text)
}

fn excluded(name: &Name) -> bool {
    let text = name.text();
    name.empty()
        || text.starts_with('.')
        || fsx::skipped(&text)
        || &*text == "PM-Experiments"
        || fsx::personal_or_cloud(&text)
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
        if fsx::is_link(&cursor) {
            return false;
        }
    }
    true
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

fn header_says_the_same_file(entry: &LogEntry, device: u64, inode: u64, size: u64, changed: i128) -> bool {
    entry.device == device && entry.inode == inode && entry.size == size && entry.changed == changed
}

fn usable_root(home: &Path, path: &Path) -> bool {
    within_home(home, path) && !is_checkout(home, path)
}

fn valid_session(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= util::SESSION_MAX_LEN && !text.chars().any(char::is_control)
}

fn put_u8(out: &mut Vec<u8>, value: u8) {
    out.push(value);
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_i128(out: &mut Vec<u8>, value: i128) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(out, bytes.len() as u32);
    out.extend_from_slice(bytes);
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.take(4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Option<u64> {
        let bytes = self.take(8)?;
        Some(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn i128(&mut self) -> Option<i128> {
        let bytes: [u8; 16] = self.take(16)?.try_into().ok()?;
        Some(i128::from_le_bytes(bytes))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let count = self.u32()? as usize;
        self.take(count)
    }

    fn name(&mut self) -> Option<Name> {
        Some(Name::from_bytes(self.bytes()?))
    }
}

impl Book {
    pub(crate) fn open(index: Option<&Path>, home: &Path) -> Self {
        let mut book = Self {
            cache: None,
            home: Name::from_os(home.as_os_str()),
            _lock: None,
            folders: Vec::new(),
            free: Vec::new(),
            home_root: NONE,
            omp_root: NONE,
            log_root: NONE,
            logs: BTreeMap::new(),
            pass: 1,
            limited: false,
            loaded: None,
        };
        let Some(cache) = index else {
            return book;
        };
        if fsx::private_files::private_dir(cache).is_none() {
            return book;
        }
        let Some(lock) = fsx::private_files::lock_file(&cache.join(BOOK_LOCK)).held() else {
            return book;
        };
        book._lock = Some(lock);
        let saved = cache.join(BOOK);
        if fs::symlink_metadata(&saved).is_err() {
            book.cache = Some(cache.to_path_buf());
            return book;
        }
        let readable = fsx::private_files::read_capped(&saved, book_cap())
            .is_some_and(|bytes| book.decode(&bytes, home).is_some());
        if !readable {
            let _ = fs::rename(&saved, cache.join(BOOK_ASIDE));
            book.reset();
        }
        book.cache = Some(cache.to_path_buf());
        book
    }

    fn reset(&mut self) {
        self.folders.clear();
        self.free.clear();
        self.home_root = NONE;
        self.omp_root = NONE;
        self.log_root = NONE;
        self.logs.clear();
        self.loaded = None;
    }

    fn decode(&mut self, bytes: &[u8], home: &Path) -> Option<()> {
        if bytes.len() <= MAGIC.len() + SUM_BYTES || !bytes.starts_with(MAGIC) {
            return None;
        }
        let body_end = bytes.len() - SUM_BYTES;
        let sum = util::sha256_hex(&bytes[..body_end]);
        if sum.as_bytes().get(..SUM_BYTES)? != &bytes[body_end..] {
            return None;
        }
        let mut reader = Reader {
            bytes: &bytes[MAGIC.len()..body_end],
            at: 0,
        };
        if reader.name()? != Name::from_os(home.as_os_str()) {
            return None;
        }
        let old_home = reader.u32()?;
        let old_omp = reader.u32()?;
        let old_logs = reader.u32()?;
        let count = reader.u32()? as usize;
        let mut slots: Vec<Folder> = Vec::with_capacity(count.min(1 << 19));
        let mut seen: HashMap<u32, u32> = HashMap::with_capacity(count.min(1 << 19));
        for slot in 0..count {
            let id = reader.u32()?;
            let parent = reader.u32()?;
            let first = reader.u32()?;
            let next = reader.u32()?;
            let stamp = reader.u64()?;
            let entries = reader.u32()?;
            let flags = reader.u8()?;
            let kind = reader.u8()?;
            let name = reader.name()?;
            if seen.insert(id, slot as u32).is_some() {
                return None;
            }
            slots.push(Folder {
                parent,
                first,
                next,
                stamp,
                entries,
                flags,
                kind,
                name,
            });
        }
        let remap = |value: u32| -> Option<u32> {
            if value == NONE {
                return Some(NONE);
            }
            seen.get(&value).copied()
        };
        for folder in &mut slots {
            folder.parent = remap(folder.parent)?;
            folder.first = remap(folder.first)?;
            folder.next = remap(folder.next)?;
        }
        let home_root = remap(old_home)?;
        let omp_root = remap(old_omp)?;
        let log_root = remap(old_logs)?;
        let logs = reader.u32()? as usize;
        let mut entries: BTreeMap<LogKey, LogEntry> = BTreeMap::new();
        for _ in 0..logs {
            let folder = remap(reader.u32()?)?;
            let changed = reader.i128()?;
            let device = reader.u64()?;
            let inode = reader.u64()?;
            let size = reader.u64()?;
            let session = reader.bytes()?;
            let name = reader.name()?;
            if folder == NONE {
                return None;
            }
            let session = std::str::from_utf8(session).ok()?;
            if !valid_session(session) {
                return None;
            }
            entries.insert(
                (folder, name),
                LogEntry {
                    device,
                    inode,
                    size,
                    changed,
                    session: session.to_string(),
                    mark: 0,
                },
            );
        }
        if reader.at != reader.bytes.len() {
            return None;
        }
        let mut digest = [0u8; SUM_BYTES];
        digest.copy_from_slice(&bytes[body_end..]);
        self.reset();
        self.folders = slots;
        self.home_root = home_root;
        self.omp_root = omp_root;
        self.log_root = log_root;
        self.logs = entries;
        self.loaded = Some(digest);
        Some(())
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4096);
        out.extend_from_slice(MAGIC);
        put_bytes(&mut out, self.home.bytes());
        put_u32(&mut out, self.home_root);
        put_u32(&mut out, self.omp_root);
        put_u32(&mut out, self.log_root);
        let live = self.folders.iter().filter(|folder| folder.flags & DEAD == 0).count();
        put_u32(&mut out, live as u32);
        for (id, folder) in self.folders.iter().enumerate() {
            if folder.flags & DEAD != 0 {
                continue;
            }
            put_u32(&mut out, id as u32);
            put_u32(&mut out, folder.parent);
            put_u32(&mut out, folder.first);
            put_u32(&mut out, folder.next);
            put_u64(&mut out, folder.stamp);
            put_u32(&mut out, folder.entries);
            put_u8(&mut out, folder.flags);
            put_u8(&mut out, folder.kind);
            put_bytes(&mut out, folder.name.bytes());
        }
        put_u32(&mut out, self.logs.len() as u32);
        for ((folder, name), entry) in &self.logs {
            put_u32(&mut out, *folder);
            put_i128(&mut out, entry.changed);
            put_u64(&mut out, entry.device);
            put_u64(&mut out, entry.inode);
            put_u64(&mut out, entry.size);
            put_bytes(&mut out, entry.session.as_bytes());
            put_bytes(&mut out, name.bytes());
        }
        let sum = util::sha256_hex(&out);
        out.extend_from_slice(&sum.as_bytes()[..SUM_BYTES]);
        out
    }

    pub(crate) fn save(&mut self) -> Trimmed {
        let Some(cache) = self.cache.clone() else {
            return Trimmed::none();
        };
        let mut trimmed = Trimmed::none();
        let mut bytes = self.encode();
        if bytes.len() as u64 > book_cap() {
            trimmed.logs = self.trim_logs();
            bytes = self.encode();
            if bytes.len() as u64 > book_cap() {
                self.drop_tree(Root::Omp);
                trimmed.listings = true;
                bytes = self.encode();
            }
        }
        if bytes.len() as u64 > book_cap() {
            trimmed.listings = true;
            return trimmed;
        }
        let mut digest = [0u8; SUM_BYTES];
        digest.copy_from_slice(&bytes[bytes.len() - SUM_BYTES..]);
        if self.loaded == Some(digest) {
            return trimmed;
        }
        let Ok((temp, mut file)) = fsx::private_files::open_temp(&cache, BOOK) else {
            return trimmed;
        };
        let mut written = file.write_all(&bytes);
        if written.is_ok() {
            written = file.sync_all();
        }
        drop(file);
        if written.is_ok() {
            written = fsx::private_files::publish(&temp, &cache.join(BOOK));
        }
        if written.is_err() {
            let _ = fs::remove_file(&temp);
            return trimmed;
        }
        self.loaded = Some(digest);
        trimmed
    }

    fn trim_logs(&mut self) -> u64 {
        if self.logs.is_empty() {
            return 0;
        }
        let mut order: Vec<(i128, LogKey)> = self
            .logs
            .iter()
            .map(|(key, entry)| (entry.changed, key.clone()))
            .collect();
        order.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        let saved = std::mem::take(&mut self.logs);
        let base = self.encode().len() as u64 + 8;
        self.logs = saved;
        let mut room = book_cap().saturating_sub(base);
        let mut keep: BTreeMap<LogKey, LogEntry> = BTreeMap::new();
        for (_, key) in order {
            let Some(entry) = self.logs.get(&key) else {
                continue;
            };
            let cost = 4 + 16 + 24 + 4 + entry.session.len() as u64 + 4 + key.1.bytes().len() as u64;
            if cost > room {
                break;
            }
            room -= cost;
            keep.insert(key, entry.clone());
        }
        let dropped = (self.logs.len() - keep.len()) as u64;
        self.logs = keep;
        dropped
    }

    fn alloc(&mut self, folder: Folder) -> u32 {
        if let Some(id) = self.free.pop() {
            self.folders[id as usize] = folder;
            id
        } else {
            self.folders.push(folder);
            (self.folders.len() - 1) as u32
        }
    }

    fn root_of(&mut self, which: Root) -> u32 {
        let slot = match which {
            Root::Home => self.home_root,
            Root::Omp => self.omp_root,
        };
        if slot != NONE {
            return slot;
        }
        let id = self.alloc(Folder::root());
        match which {
            Root::Home => self.home_root = id,
            Root::Omp => self.omp_root = id,
        }
        id
    }

    fn drop_tree(&mut self, which: Root) {
        let slot = match which {
            Root::Home => self.home_root,
            Root::Omp => self.omp_root,
        };
        if slot != NONE {
            self.drop_subtree(slot);
        }
        match which {
            Root::Home => self.home_root = NONE,
            Root::Omp => self.omp_root = NONE,
        }
    }

    fn unlink(&mut self, id: u32) {
        let parent = self.folders[id as usize].parent;
        if parent == NONE || parent as usize >= self.folders.len() {
            return;
        }
        let next = self.folders[id as usize].next;
        if self.folders[parent as usize].first == id {
            self.folders[parent as usize].first = next;
            return;
        }
        let mut current = self.folders[parent as usize].first;
        if current == NONE {
            return;
        }
        loop {
            if self.folders[current as usize].next == id {
                self.folders[current as usize].next = next;
                return;
            }
            current = self.folders[current as usize].next;
            if current == NONE {
                return;
            }
        }
    }

    fn drop_subtree(&mut self, id: u32) {
        if id == NONE || id as usize >= self.folders.len() || self.folders[id as usize].flags & DEAD != 0 {
            return;
        }
        self.unlink(id);
        let mut pending = vec![id];
        while let Some(current) = pending.pop() {
            if current == NONE || current as usize >= self.folders.len() {
                continue;
            }
            if self.folders[current as usize].flags & DEAD != 0 {
                continue;
            }
            let mut child = self.folders[current as usize].first;
            while child != NONE {
                pending.push(child);
                child = self.folders[child as usize].next;
            }
            if current == self.home_root {
                self.home_root = NONE;
            }
            if current == self.omp_root {
                self.omp_root = NONE;
            }
            if current == self.log_root {
                self.log_root = NONE;
            }
            self.folders[current as usize] = Folder {
                flags: DEAD,
                ..Folder::default()
            };
            self.free.push(current);
        }
    }

    pub(crate) fn drop_children(&mut self, id: u32) {
        let mut children = self.collect_children(id);
        self.folders[id as usize].first = NONE;
        for (_, child) in children.drain(..) {
            self.folders[child as usize].next = NONE;
            self.drop_subtree(child);
        }
        self.folders[id as usize].stamp = 0;
    }

    fn fail(&mut self, id: u32, depth: usize) {
        let named = changed_kind(&self.folders[id as usize].name).filter(|_| depth >= HOME_FOLDER_DEPTH);
        let folder = &mut self.folders[id as usize];
        folder.stamp = 0;
        folder.flags |= FAILED;
        if named.is_none() || depth == HOME_FOLDER_DEPTH {
            self.limited = true;
        }
    }

    fn collect_children(&self, id: u32) -> Vec<(Name, u32)> {
        let mut out = Vec::new();
        let mut child = self.folders[id as usize].first;
        while child != NONE {
            out.push((self.folders[child as usize].name.clone(), child));
            child = self.folders[child as usize].next;
        }
        out
    }

    pub(crate) fn children(&self, id: u32) -> Vec<(u32, Name)> {
        let mut out = Vec::new();
        let mut child = self.folders[id as usize].first;
        while child != NONE {
            out.push((child, self.folders[child as usize].name.clone()));
            child = self.folders[child as usize].next;
        }
        out
    }

    pub(crate) fn note(&self, id: u32) -> (u8, u32) {
        let folder = &self.folders[id as usize];
        (folder.flags, folder.entries)
    }

    pub(crate) fn name(&self, id: u32) -> &Name {
        &self.folders[id as usize].name
    }

    pub(crate) fn set_flag(&mut self, id: u32, flag: u8, on: bool) {
        let current = self.folders[id as usize].flags;
        let next = if on { current | flag } else { current & !flag };
        if next != current {
            self.folders[id as usize].flags = next;
        }
    }

    pub(crate) fn flag(&self, id: u32, flag: u8) -> bool {
        self.folders[id as usize].flags & flag != 0
    }

    pub(crate) fn drop_omp(&mut self) {
        self.drop_tree(Root::Omp);
    }

    pub(crate) fn omp_root(&mut self, base: &Path) -> u32 {
        let root = self.root_of(Root::Omp);
        if self.folders[root as usize].name.empty() {
            let name = base
                .file_name()
                .map_or_else(|| Name::from_os(base.as_os_str()), Name::from_os);
            self.folders[root as usize].name = name;
        }
        root
    }

    pub(crate) fn refresh(&mut self, id: u32, path: &Path, depth: usize, rules: &Rules<'_>) -> Fresh {
        let stamp = match folder_stamp(path, links_at(depth)) {
            Ok(stamp) => stamp,
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                self.drop_subtree(id);
                return Fresh::Gone;
            }
            Err(_) => {
                self.fail(id, depth);
                return Fresh::Unreadable;
            }
        };
        let stored = self.folders[id as usize].stamp;
        if stored != 0 && stored == stamp {
            return Fresh::Known;
        }
        let reader = match fsx::read_dir(path) {
            Ok(reader) => reader,
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                self.drop_subtree(id);
                return Fresh::Gone;
            }
            Err(_) => {
                self.fail(id, depth);
                return Fresh::Unreadable;
            }
        };
        let mut entries = 0u32;
        let mut flags = 0u8;
        let mut placed: Vec<(Name, Option<&'static str>)> = Vec::new();
        let mut unread: Vec<Name> = Vec::new();
        let mut unknown = false;
        for entry in reader {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    unknown = true;
                    continue;
                }
            };
            entries = entries.saturating_add(1);
            let name = Name::from_os(&entry.file_name());
            if fsx::avoided(&Name::within(path, &name)) {
                unread.push(name);
                continue;
            }
            let entry_kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                    continue;
                }
                Err(_) => {
                    unread.push(name);
                    continue;
                }
            };
            if name.is(".git") && (entry_kind.is_dir() || fsx::exists(&Name::within(path, &name))) {
                flags |= GIT;
            }
            if entry_kind.is_symlink() {
                continue;
            }
            if entry_kind.is_dir() {
                match (rules.child)(&name, depth) {
                    Child::Skip => flags |= UNSEEN_DIRS,
                    Child::Descend => placed.push((name, None)),
                    Child::Probe(kind) => placed.push((name, Some(kind))),
                }
                continue;
            }
            if entry_kind.is_file() {
                flags |= (rules.file)(&name);
            }
        }
        let refusal = depth > 0 && flags & GIT != 0 && rules.checkouts == Checkouts::Refuse;
        let failure = (unknown || !unread.is_empty()) && !refusal;
        if failure {
            flags |= FAILED;
        }
        let refused_checkout = refusal;
        let mut existing = self.collect_children(id);
        self.folders[id as usize].first = NONE;
        for (_, child) in existing.iter() {
            self.folders[*child as usize].next = NONE;
        }
        let mut listed: Vec<(Name, u32)> = if refused_checkout {
            Vec::new()
        } else {
            placed
                .into_iter()
                .map(|(name, probe)| {
                    let child = match existing.iter().position(|(candidate, _)| *candidate == name) {
                        Some(position) => existing.remove(position).1,
                        None => {
                            let kind = probe.map_or(0, |kind| {
                                KINDS
                                    .iter()
                                    .position(|candidate| *candidate == kind)
                                    .map_or(0, |index| index as u8 + 1)
                            });
                            self.alloc(Folder::blank(id, kind, name.clone()))
                        }
                    };
                    (name, child)
                })
                .collect()
        };
        for (name, child) in existing.iter() {
            if !refused_checkout && (unknown || unread.contains(name)) {
                listed.push((name.clone(), *child));
            }
        }
        listed.sort_by(|a, b| a.0.cmp(&b.0));
        let mut after = NONE;
        for (_, child) in listed.into_iter().rev() {
            self.folders[child as usize].next = after;
            after = child;
        }
        self.folders[id as usize].first = after;
        for (name, child) in existing {
            if !refused_checkout && (unknown || unread.contains(&name)) {
                continue;
            }
            self.drop_subtree(child);
        }
        let folder = &mut self.folders[id as usize];
        folder.stamp = stamp;
        folder.entries = if refused_checkout { 0 } else { entries };
        folder.flags = (folder.flags & !(FAILED | SESSION | SYNTHETIC | MANIFEST | UNSEEN_DIRS | GIT)) | flags;
        if failure {
            self.fail(id, depth);
        }
        Fresh::Listed
    }

    fn probe(&mut self, id: u32, path: &Path) {
        let kind = self.folders[id as usize].kind;
        if !(1..=KINDS.len() as u8).contains(&kind) {
            return;
        }
        let kind = KINDS[kind as usize - 1];
        if let Err(error) = folder_stamp(path, fsx::Links::Refuse) {
            if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) {
                self.drop_subtree(id);
                return;
            }
            self.fail(id, HOME_FOLDER_DEPTH + 1);
            return;
        }
        let (holds, failed) = discover::holds_logs(kind, path);
        self.set_flag(id, HOLDS, holds);
        self.set_flag(id, FAILED, failed);
    }

    fn for_each(&self, root: u32, root_path: &Path, visit: &mut dyn FnMut(u32, &Path, usize)) {
        if root == NONE || root as usize >= self.folders.len() {
            return;
        }
        let mut stack = vec![(root, root_path.to_path_buf(), 0usize)];
        while let Some((id, path, depth)) = stack.pop() {
            visit(id, &path, depth);
            if self.folders[id as usize].flags & HOLDS != 0 {
                continue;
            }
            for (child, name) in self.children(id).into_iter().rev() {
                stack.push((child, Name::within(&path, &name), depth + 1));
            }
        }
    }

    pub(crate) fn held_paths(&self, root: u32, root_path: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        self.for_each(root, root_path, &mut |id, path, _| {
            if self.folders[id as usize].flags & HOLDS != 0 {
                out.push(path.to_path_buf());
            }
        });
        out.sort();
        out
    }

    pub(crate) fn failed_paths(&self, root: u32, root_path: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        self.for_each(root, root_path, &mut |id, path, _| {
            if self.folders[id as usize].flags & FAILED != 0 {
                out.push(path.to_path_buf());
            }
        });
        out.sort();
        out
    }

    pub(crate) fn experiment_roots(&mut self, home: &Path, budget: Duration, cap: usize) -> discover::ExperimentRoots {
        if self.cache.is_none() {
            return discover::experiment_roots(home, budget);
        }
        let deadline = crate::clock::now() + budget;
        let root = self.root_of(Root::Home);
        self.limited = false;
        let mut seen = 0usize;
        let mut cut = false;
        let mut stack = vec![(root, home.to_path_buf(), 0usize)];
        while let Some((id, path, depth)) = stack.pop() {
            if seen >= cap || crate::clock::now() >= deadline {
                cut = true;
                break;
            }
            seen += self.visit(id, &path, depth, &mut stack);
        }
        self.result(root, home, cut)
    }

    fn visit(&mut self, id: u32, path: &Path, depth: usize, stack: &mut Vec<(u32, PathBuf, usize)>) -> usize {
        if self.folders[id as usize].kind != 0 {
            self.probe(id, path);
            return 0;
        }
        let rules = Rules {
            child: &experiment_child,
            file: &no_file_facts,
            checkouts: Checkouts::Refuse,
        };
        match self.refresh(id, path, depth, &rules) {
            Fresh::Known => {
                for (child, name) in self.children(id).into_iter().rev() {
                    stack.push((child, Name::within(path, &name), depth + 1));
                }
                0
            }
            Fresh::Listed => {
                for (child, name) in self.children(id).into_iter().rev() {
                    stack.push((child, Name::within(path, &name), depth + 1));
                }
                self.folders[id as usize].entries as usize + 1
            }
            Fresh::Gone | Fresh::Unreadable => 1,
        }
    }

    fn result(&self, root: u32, home: &Path, cut: bool) -> discover::ExperimentRoots {
        let mut result = discover::ExperimentRoots {
            optional_limited: cut || self.limited,
            found: Default::default(),
            failed: Default::default(),
            limits: Default::default(),
        };
        let mut kinds: Vec<(&'static str, Vec<PathBuf>, Vec<PathBuf>)> =
            KINDS.iter().map(|kind| (*kind, Vec::new(), Vec::new())).collect();
        self.for_each(root, home, &mut |id, path, depth| {
            let folder = &self.folders[id as usize];
            let kind = folder.kind_of(depth);
            if kind == 0 {
                return;
            }
            let slot = &mut kinds[kind as usize - 1];
            if folder.flags & HOLDS != 0 && usable_root(home, path) {
                slot.1.push(path.to_path_buf());
            }
            if folder.flags & FAILED != 0 {
                slot.2.push(path.to_path_buf());
            }
        });
        for (kind, mut found, mut unreadable) in kinds {
            found.sort();
            unreadable.sort();
            if found.len() > discover::EXPERIMENT_MAX_ROOTS {
                result
                    .limits
                    .insert(kind, (discover::EXPERIMENT_MAX_ROOTS, Some(found.len())));
            }
            found.truncate(discover::EXPERIMENT_MAX_ROOTS);
            if !found.is_empty() {
                result.found.insert(kind, found);
            }
            if !unreadable.is_empty() {
                result.failed.insert(kind, unreadable);
            }
        }
        result
    }

    fn child_named(&self, id: u32, name: &Name) -> u32 {
        let mut child = self.folders[id as usize].first;
        while child != NONE {
            if self.folders[child as usize].name == *name {
                return child;
            }
            child = self.folders[child as usize].next;
        }
        NONE
    }

    fn log_folder(&mut self, directory: &Path) -> u32 {
        if self.log_root == NONE {
            self.log_root = self.alloc(Folder::root());
        }
        let mut id = self.log_root;
        for component in directory.components() {
            let name = Name::from_os(component.as_os_str());
            let found = self.child_named(id, &name);
            id = if found != NONE {
                found
            } else {
                let child = self.alloc(Folder::blank(id, 0, name));
                let first = self.folders[id as usize].first;
                self.folders[child as usize].next = first;
                self.folders[id as usize].first = child;
                child
            };
        }
        id
    }

    fn key(&mut self, path: &Path) -> Option<LogKey> {
        let name = Name::from_os(path.file_name()?);
        let directory = path.parent()?;
        Some((self.log_folder(directory), name))
    }

    pub(crate) fn header(&mut self, path: &Path) -> Option<CachedHeader> {
        let meta = fsx::metadata(path).ok()?;
        if !meta.is_file() || fsx::placeholder(&meta) {
            return None;
        }
        let ((device, inode), changed) = fsx::identity_and_change_stamp(path, &meta)?;
        let key = self.key(path)?;
        let pass = self.pass;
        let entry = self.logs.get_mut(&key)?;
        entry.mark = pass;
        if !header_says_the_same_file(entry, device, inode, meta.len(), changed) {
            return None;
        }
        let session = entry.session.clone();
        if !valid_session(&session) {
            return None;
        }
        Some(CachedHeader {
            session,
            identity: (device, inode),
            size: meta.len(),
            changed,
        })
    }

    pub(crate) fn remember_header(
        &mut self,
        path: &Path,
        identity: (u64, u64),
        size: u64,
        changed: i128,
        session: &str,
    ) {
        if crate::read::codex::settled_change(changed).is_none() || !valid_session(session) {
            return;
        }
        let Some(key) = self.key(path) else {
            return;
        };
        let pass = self.pass;
        let next = LogEntry {
            device: identity.0,
            inode: identity.1,
            size,
            changed,
            session: session.to_string(),
            mark: pass,
        };
        self.logs.insert(key, next);
    }

    pub(crate) fn finish_logs(&mut self, complete: bool) {
        if !complete {
            return;
        }
        let pass = self.pass;
        self.logs.retain(|_, entry| entry.mark == pass);
        self.drop_empty_log_folders();
    }

    fn drop_empty_log_folders(&mut self) {
        if self.log_root == NONE || self.log_root as usize >= self.folders.len() {
            return;
        }
        let held: HashSet<u32> = self.logs.keys().map(|(folder, _)| *folder).collect();
        let mut order: Vec<u32> = Vec::new();
        let mut stack = vec![self.log_root];
        while let Some(id) = stack.pop() {
            if id == NONE || id as usize >= self.folders.len() || self.folders[id as usize].flags & DEAD != 0 {
                continue;
            }
            order.push(id);
            for (child, _) in self.children(id) {
                stack.push(child);
            }
        }
        for id in order.into_iter().rev() {
            if held.contains(&id) || self.folders[id as usize].first != NONE {
                continue;
            }
            self.drop_subtree(id);
        }
    }
}

fn no_file_facts(_: &Name) -> u8 {
    0
}

fn experiment_child(name: &Name, depth: usize) -> Child {
    if excluded(name) {
        return Child::Skip;
    }
    if depth >= HOME_FOLDER_DEPTH
        && let Some(kind) = changed_kind(name)
    {
        return Child::Probe(kind);
    }
    if depth + 1 < discover::EXPERIMENT_MAX_DEPTH {
        Child::Descend
    } else {
        Child::Skip
    }
}

pub(crate) fn walk(home: &Path, cache: &Path, budget: Duration, cap: usize) -> discover::ExperimentRoots {
    let mut book = Book::open(Some(cache), home);
    let result = book.experiment_roots(home, budget, cap);
    book.save();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_header_is_the_same_file_only_with_the_same_size_identity_and_change() {
        let entry = LogEntry {
            device: 7,
            inode: 11,
            size: 100,
            changed: 1_700_000_000_000,
            session: "019a-1".to_string(),
            mark: 1,
        };
        assert!(header_says_the_same_file(&entry, 7, 11, 100, 1_700_000_000_000));
        assert!(!header_says_the_same_file(&entry, 8, 11, 100, 1_700_000_000_000));
        assert!(!header_says_the_same_file(&entry, 7, 12, 100, 1_700_000_000_000));
        assert!(!header_says_the_same_file(&entry, 7, 11, 101, 1_700_000_000_000));
        assert!(!header_says_the_same_file(&entry, 7, 11, 100, 1_700_000_000_001));
    }

    #[test]
    fn a_root_is_usable_inside_the_home_but_not_a_checkout_and_not_through_a_link() {
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let plain = home.path().join("PM-Experiments/2026-12-01-run/codex");
        std::fs::create_dir_all(&plain).unwrap();
        let in_checkout = home.path().join("PM-Experiments/2026-12-02-run/codex");
        std::fs::create_dir_all(&in_checkout).unwrap();
        std::fs::create_dir_all(home.path().join("PM-Experiments/2026-12-02-run/.git")).unwrap();
        assert!(usable_root(home.path(), &plain));
        assert!(!usable_root(home.path(), &in_checkout));
        assert!(!usable_root(home.path(), elsewhere.path()));
        #[cfg(unix)]
        {
            let linked = home.path().join("PM-Experiments/2026-12-03-run");
            std::os::unix::fs::symlink(&plain, &linked).unwrap();
            assert!(!usable_root(home.path(), &linked));
        }
        std::fs::create_dir_all(home.path().join(".git")).unwrap();
        assert!(!usable_root(home.path(), &plain));
    }

    #[test]
    fn a_git_is_a_fact_of_the_folder_and_the_depth_decides_the_refusal() {
        let home = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".git")).unwrap();
        std::fs::create_dir_all(home.path().join("lab")).unwrap();
        std::fs::create_dir_all(home.path().join("work/.git")).unwrap();
        std::fs::create_dir_all(home.path().join("work/inner")).unwrap();
        let mut book = Book::open(Some(cache.path()), home.path());
        let rules = Rules {
            child: &experiment_child,
            file: &no_file_facts,
            checkouts: Checkouts::Refuse,
        };
        let root = book.root_of(Root::Home);
        assert!(matches!(book.refresh(root, home.path(), 0, &rules), Fresh::Listed));
        let mut children: Vec<String> = book
            .children(root)
            .into_iter()
            .map(|(_, name)| name.text().into_owned())
            .collect();
        children.sort();
        assert_eq!(children, vec!["lab".to_string(), "work".to_string()]);
        let work = book
            .children(root)
            .into_iter()
            .find(|(_, name)| name.is("work"))
            .map(|(id, _)| id)
            .unwrap();
        assert!(matches!(
            book.refresh(work, &home.path().join("work"), 1, &rules),
            Fresh::Listed
        ));
        assert!(book.children(work).is_empty());
    }

    #[test]
    fn a_freed_slot_is_no_longer_named_by_any_root() {
        let home = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let mut book = Book::open(Some(cache.path()), home.path());
        let home_root = book.root_of(Root::Home);
        let omp_root = book.root_of(Root::Omp);
        let log_root = book.alloc(Folder::root());
        book.log_root = log_root;
        book.drop_subtree(home_root);
        assert_eq!(book.home_root, NONE);
        book.drop_subtree(omp_root);
        assert_eq!(book.omp_root, NONE);
        book.drop_subtree(log_root);
        assert_eq!(book.log_root, NONE);
    }

    #[test]
    fn a_cut_pass_keeps_the_logs_it_never_marked() {
        let home = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let mut book = Book::open(Some(cache.path()), home.path());
        let name = Name::from_os(std::ffi::OsStr::new("rollout-a.jsonl"));
        book.logs.insert(
            (0, name),
            LogEntry {
                device: 1,
                inode: 2,
                size: 3,
                changed: 4,
                session: "019a-1".to_string(),
                mark: 0,
            },
        );
        book.finish_logs(false);
        assert_eq!(book.logs.len(), 1);
        book.finish_logs(true);
        assert_eq!(book.logs.len(), 0);
    }
}
