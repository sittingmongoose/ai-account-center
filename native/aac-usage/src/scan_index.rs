use crate::util::{WriteTime, WriteTimeProof};
use crate::{discover, fsx, util};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const KINDS: [&str; 4] = ["codex", "claude", "omp", "muse"];

#[derive(Default, Serialize, Deserialize)]
struct Listing {
    stamp: String,
    names: Vec<String>,
    #[serde(rename = "windows", default, skip_serializing_if = "Option::is_none")]
    snapshot: Option<ListingSnapshot>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ListingSnapshot {
    digest: String,
    recheck: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    future: Option<WriteTimeProof>,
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
        match stamp.write_time {
            WriteTime::Settled => self.recheck,
            WriteTime::Recent => true,
            WriteTime::Future => self.future.as_ref().is_none_or(|proof| !proof.settled(stamp.observed)),
        }
    }

    fn observe(&mut self, stamp: &DirectoryStamp) {
        self.future = (stamp.write_time == WriteTime::Future)
            .then(|| WriteTimeProof::observe(stamp.value.clone(), stamp.observed, self.future.take()));
        self.recheck = self.needs_recheck(stamp) && stamp.write_time != WriteTime::Settled;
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
fn stamp(path: &Path) -> std::io::Result<DirectoryStamp> {
    let observed = SystemTime::now();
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
        let deadline = Instant::now() + budget;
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
            .take_while(|_| Instant::now() < deadline)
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
        while entries < cap && Instant::now() < deadline {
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
                if entries >= cap || Instant::now() >= deadline {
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
            self.listings.retain(|path, _| self.used.contains(path));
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

pub(crate) fn walk(home: &Path, cache: &Path, budget: Duration, cap: usize) -> discover::ExperimentRoots {
    let attempt = || -> std::io::Result<discover::ExperimentRoots> {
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
        builder.create(cache)?;
        let _lock = crate::fsx::private_files::lock_file(&cache.join("index.lock"))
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
        index.walk(home, budget, cap);
        let result = index.result();
        let bytes = serde_json::to_vec(&index)?;
        if bytes.len() as u64 <= MAX_BYTES {
            let temp = cache.join("index.next");
            let mut file = private_open(&temp)?;
            file.set_len(0)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(temp, saved)?;
            #[cfg(unix)]
            File::open(cache)?.sync_all()?;
        }
        Ok(result)
    };
    attempt().unwrap_or_else(|_| discover::experiment_roots(home, budget))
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
