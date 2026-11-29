//! A bounded, durable index of sealed folders.
//!
//! An old log folder whose every log is settled -- each measured hour already in the store, each
//! print confirmed -- can add no new hour while nothing about the folder changes. This index keeps
//! such a folder with the stamp of the folder itself (device, inode, modification time and size),
//! so the next scan needs one stat where a listing and a stat per entry stood, and reopens the
//! folder the moment the stamp differs or the ten-minute confirmation slot moves (an append to a
//! settled log is then noticed, exactly where a settled file's own confirmation notices it).
//!
//! Only folder keys (digests of the path), stamps and log file names are stored: no log contents,
//! no credentials, no reader cursors. The index is bounded in folders, names and bytes, and it is
//! written only when a seal changed.

use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Folders the index keeps at most.
const MAX_FOLDERS: usize = 20_000;
/// Log file names the index keeps at most, all folders together.
const MAX_NAMES: usize = 120_000;
/// Bytes of the index file: what is read back and the most ever written.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
const VERSION: u32 = 1;
/// The index beside the durable discovery index the installed scanner shares between pulls.
const FILE_NAME: &str = "analytics-sealed-folders-v1";

/// The index file that belongs to a discovery index path (`~/.ccs/analytics-scan-index-v1`).
pub fn store_path(index: &Path) -> PathBuf {
    index.with_file_name(FILE_NAME)
}

/// A folder's own stamp: device, inode, modification time (ns) and size, as one stat gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    dev: u64,
    ino: u64,
    mtime_ns: i64,
    size: u64,
}

impl Stamp {
    pub fn of(path: &Path, meta: &fs::Metadata) -> Stamp {
        let (dev, ino) = crate::fsx::metadata_identity(path, meta).unwrap_or((0, 0));
        Stamp {
            dev,
            ino,
            mtime_ns: util::mtime_ns(meta) as i64,
            size: meta.len(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Doc {
    version: u32,
    folders: BTreeMap<String, Entry>,
}

/// One sealed folder: when its files were last confirmed, its stamp then, and its settled logs.
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    slot: u64,
    dev: u64,
    ino: u64,
    #[serde(rename = "mtimeNs")]
    mtime_ns: i64,
    size: u64,
    /// Order of the last seal or confirmation, so the oldest folder leaves first at the bound.
    seq: u64,
    /// The folder's settled log file names, one per line (empty for an empty folder).
    files: String,
}

impl Entry {
    pub fn slot(&self) -> u64 {
        self.slot
    }
    pub fn stamp(&self) -> Stamp {
        Stamp {
            dev: self.dev,
            ino: self.ino,
            mtime_ns: self.mtime_ns,
            size: self.size,
        }
    }
    /// The settled log file names, in the order the listing gave them.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.split('\n').filter(|name| !name.is_empty())
    }
    fn name_count(&self) -> usize {
        self.files().count()
    }
}

/// The sealed folders one scan knows, loaded once and saved when a seal changed.
pub struct Seals {
    path: Option<PathBuf>,
    folders: BTreeMap<String, Entry>,
    names: usize,
    seq: u64,
    dirty: bool,
}

impl Seals {
    /// No durable index (a one-off scan, or a computer whose cache folder is unavailable): nothing
    /// is sealed and nothing is written.
    pub fn none() -> Seals {
        Seals {
            path: None,
            folders: BTreeMap::new(),
            names: 0,
            seq: 0,
            dirty: false,
        }
    }

    /// The seals `path` holds. A missing, oversized, corrupt or foreign-version file is an empty
    /// index: the scan then walks every folder, as it did before the index existed.
    pub fn load(path: &Path) -> Seals {
        let mut seals = Seals::none();
        seals.path = Some(path.to_path_buf());
        let Ok(meta) = fs::symlink_metadata(path) else {
            return seals;
        };
        if meta.file_type().is_symlink() || meta.len() > MAX_BYTES {
            return seals;
        }
        let Ok(bytes) = fs::read(path) else {
            return seals;
        };
        let Ok(doc) = serde_json::from_slice::<Doc>(&bytes) else {
            return seals;
        };
        if doc.version != VERSION {
            return seals;
        }
        for (key, entry) in doc.folders {
            seals.names += entry.name_count();
            seals.seq = seals.seq.max(entry.seq);
            seals.folders.insert(key, entry);
        }
        seals
    }

    /// Whether a durable index is in use at all.
    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }

    pub fn entry(&self, kind: &str, folder: &Path) -> Option<&Entry> {
        self.folders.get(&key(kind, folder))
    }

    /// A folder whose whole listing is settled logs, stamped now: it is not listed again until the
    /// stamp differs or the confirmation slot moves.
    pub fn note(&mut self, kind: &str, folder: &Path, stamp: Stamp, slot: u64, files: &[Box<str>]) {
        if self.path.is_none() {
            return;
        }
        let key = key(kind, folder);
        let added: usize = files.len();
        let replaced = self.folders.get(&key).map(Entry::name_count).unwrap_or(0);
        if self.names.saturating_sub(replaced) + added > MAX_NAMES {
            return;
        }
        if !self.folders.contains_key(&key) {
            while self.folders.len() >= MAX_FOLDERS {
                if !self.evict_oldest() {
                    return;
                }
            }
        }
        let mut text = String::with_capacity(files.iter().map(|name| name.len() + 1).sum());
        for name in files {
            text.push_str(name);
            text.push('\n');
        }
        self.seq += 1;
        self.names = self.names.saturating_sub(replaced) + added;
        self.folders.insert(
            key,
            Entry {
                slot,
                dev: stamp.dev,
                ino: stamp.ino,
                mtime_ns: stamp.mtime_ns,
                size: stamp.size,
                seq: self.seq,
                files: text,
            },
        );
        self.dirty = true;
    }

    /// A seal whose files were verified again unchanged for this slot: no listing, and the next
    /// slot verifies them once more.
    pub fn set_slot(&mut self, kind: &str, folder: &Path, slot: u64) {
        let key = key(kind, folder);
        self.seq += 1;
        let seq = self.seq;
        let Some(entry) = self.folders.get_mut(&key) else {
            return;
        };
        entry.slot = slot;
        entry.seq = seq;
        self.dirty = true;
    }

    /// The folder changed, or its files are no longer settled: it is listed again and its seal
    /// leaves the index.
    pub fn forget(&mut self, kind: &str, folder: &Path) {
        let key = key(kind, folder);
        let Some(entry) = self.folders.remove(&key) else {
            return;
        };
        self.names = self.names.saturating_sub(entry.name_count());
        self.dirty = true;
    }

    fn evict_oldest(&mut self) -> bool {
        let Some(oldest) = self
            .folders
            .iter()
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(key, _)| key.clone())
        else {
            return false;
        };
        if let Some(entry) = self.folders.remove(&oldest) {
            self.names = self.names.saturating_sub(entry.name_count());
            self.dirty = true;
        }
        true
    }

    /// Write the index when a seal changed: a whole file, replaced by rename, no other pass's
    /// index left half-written.
    pub fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return;
        }
        let doc = DocRef {
            version: VERSION,
            folders: &self.folders,
        };
        let Ok(bytes) = serde_json::to_vec(&doc) else {
            return;
        };
        if bytes.len() as u64 > MAX_BYTES {
            return;
        }
        let temp = path.with_file_name(format!("{FILE_NAME}.new"));
        if private_write(&temp, &bytes).is_err() || fs::rename(&temp, &path).is_err() {
            let _ = fs::remove_file(&temp);
            return;
        }
        self.dirty = false;
    }
}

#[derive(Serialize)]
struct DocRef<'a> {
    version: u32,
    folders: &'a BTreeMap<String, Entry>,
}

fn key(kind: &str, folder: &Path) -> String {
    let text = util::path_text(&util::abspath(folder));
    util::sha256_hex(format!("aac-seal-v1:{kind}\u{0}{text}").as_bytes())[..32].to_string()
}

fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(size: u64) -> Stamp {
        Stamp {
            dev: 1,
            ino: 2,
            mtime_ns: 3,
            size,
        }
    }

    #[test]
    fn a_seal_round_trips_with_its_names_and_its_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir.path().join("analytics-scan-index-v1"));
        let mut seals = Seals::load(&path);
        let folder = Path::new("/home/fixture/.codex/sessions/2026/11/20");
        let files = [Box::from("a.jsonl"), Box::from("b.jsonl")];
        seals.note("codex", folder, stamp(9), 7, &files);
        seals.save();
        let mut reloaded = Seals::load(&path);
        let entry = reloaded.entry("codex", folder).expect("the seal is on disk");
        assert_eq!(entry.slot(), 7);
        assert_eq!(entry.stamp(), stamp(9));
        assert_eq!(entry.files().collect::<Vec<_>>(), vec!["a.jsonl", "b.jsonl"]);
        // A stamp that moved, or a sealed folder gone, leaves the index.
        reloaded.forget("codex", folder);
        assert!(reloaded.entry("codex", folder).is_none());
    }

    #[test]
    fn the_index_stops_at_its_folder_and_name_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let mut seals = Seals::load(&store_path(&dir.path().join("scan-index")));
        let name: Box<str> = Box::from("rollout-2026-11-20T12-00-00-11111111-2222-3333-4444-555555555555.jsonl");
        for n in 0..(MAX_FOLDERS + 8) {
            let folder = format!("/home/fixture/sessions/{n:06}");
            seals.note(
                "codex",
                Path::new(&folder),
                stamp(n as u64),
                1,
                std::slice::from_ref(&name),
            );
        }
        assert_eq!(seals.folders.len(), MAX_FOLDERS);
        // The oldest seal left, the newest stayed.
        assert!(
            seals
                .entry("codex", Path::new("/home/fixture/sessions/000000"))
                .is_none()
        );
        assert!(
            seals
                .entry(
                    "codex",
                    Path::new(&format!("/home/fixture/sessions/{:06}", MAX_FOLDERS + 7))
                )
                .is_some()
        );
        let crammed: Vec<Box<str>> = (0..MAX_NAMES).map(|n| Box::from(format!("{n:040}.jsonl"))).collect();
        seals.note("codex", Path::new("/home/fixture/huge"), stamp(1), 1, &crammed);
        assert!(seals.entry("codex", Path::new("/home/fixture/huge")).is_none());
    }

    #[test]
    fn a_corrupt_or_absent_index_walks_every_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir.path().join("scan-index"));
        assert!(Seals::load(&path).enabled());
        fs::write(&path, b"{\"version\":99}").unwrap();
        let mut seals = Seals::load(&path);
        assert_eq!(seals.folders.len(), 0);
        seals.note("codex", Path::new("/home/fixture/x"), stamp(1), 1, &[]);
        seals.save();
        assert!(seals.entry("codex", Path::new("/home/fixture/x")).is_some());
        assert!(
            Seals::load(&path)
                .entry("codex", Path::new("/home/fixture/x"))
                .is_some()
        );
    }
}
