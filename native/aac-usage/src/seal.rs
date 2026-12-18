use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_FOLDERS: usize = 20_000;
const MAX_NAMES: usize = 120_000;
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
const VERSION: u32 = 1;
const FILE_NAME: &str = "analytics-sealed-folders-v1";

pub fn store_path(index: &Path) -> PathBuf {
    index.with_file_name(FILE_NAME)
}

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

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    slot: u64,
    dev: u64,
    ino: u64,
    #[serde(rename = "mtimeNs")]
    mtime_ns: i64,
    size: u64,
    seq: u64,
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
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.split('\n').filter(|name| !name.is_empty())
    }
    fn name_count(&self) -> usize {
        self.files().count()
    }
}

pub struct Seals {
    path: Option<PathBuf>,
    folders: BTreeMap<String, Entry>,
    names: usize,
    seq: u64,
    dirty: bool,
}

impl Seals {
    pub fn none() -> Seals {
        Seals {
            path: None,
            folders: BTreeMap::new(),
            names: 0,
            seq: 0,
            dirty: false,
        }
    }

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

    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }

    pub fn entry(&self, kind: &str, folder: &Path) -> Option<&Entry> {
        self.folders.get(&key(kind, folder))
    }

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
        let temp = path.with_file_name(format!("{FILE_NAME}.new"));
        if private_write(&temp, &doc).is_err() || fs::rename(&temp, &path).is_err() {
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

struct Capped<W> {
    inner: W,
    left: u64,
}

impl<W: Write> Write for Capped<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() as u64 > self.left {
            return Err(std::io::Error::other("seal store over its size limit"));
        }
        let written = self.inner.write(buf)?;
        self.left -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn private_write(path: &Path, doc: &DocRef<'_>) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let mut out = std::io::BufWriter::new(Capped {
        inner: file,
        left: MAX_BYTES,
    });
    serde_json::to_writer(&mut out, doc)?;
    let capped = out.into_inner().map_err(std::io::IntoInnerError::into_error)?;
    capped.inner.sync_data()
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
    fn an_index_over_its_byte_bound_keeps_the_last_saved_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path(&dir.path().join("scan-index"));
        let mut seals = Seals::load(&path);
        let kept = Path::new("/home/fixture/kept");
        seals.note("codex", kept, stamp(1), 1, &[Box::from("a.jsonl")]);
        seals.save();
        let saved = fs::read(&path).unwrap();
        let names: Vec<Box<str>> = (0..100).map(|n| Box::from(format!("{n:0100}.jsonl"))).collect();
        for n in 0..1_000 {
            seals.note(
                "codex",
                Path::new(&format!("/home/fixture/big/{n:04}")),
                stamp(2),
                1,
                &names,
            );
        }
        assert!(seals.names <= MAX_NAMES);
        seals.save();
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert!(!path.with_file_name(format!("{FILE_NAME}.new")).exists());
        let reloaded = Seals::load(&path);
        assert!(reloaded.entry("codex", kept).is_some());
        assert!(reloaded.entry("codex", Path::new("/home/fixture/big/0000")).is_none());
        for n in 0..1_000 {
            seals.forget("codex", Path::new(&format!("/home/fixture/big/{n:04}")));
        }
        seals.note("codex", Path::new("/home/fixture/later"), stamp(3), 1, &[]);
        seals.save();
        assert!(
            Seals::load(&path)
                .entry("codex", Path::new("/home/fixture/later"))
                .is_some()
        );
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
