//! One file policy (L2): path admission ([`path`]), the hardened read ([`read`]), the private-file
//! registry shared with TS ([`registry`]) and durable, leased same-folder replacement
//! ([`OwnedStore`]). Every Rust reader and writer of a file outside the store goes through here;
//! `cargo run -p aac-xtask -- check one-file-policy` refuses a raw open, link flag or
//! rename elsewhere.
use aac_core::{Cause, Failure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub mod windows_acl;

pub mod antigravity_store;
pub mod auth_owner;
#[allow(missing_docs)]
pub mod claude_profile_settings;
pub mod claude_settings;
pub mod codex_identity;
pub mod codex_registry;
mod config_recovery;
pub mod credential;
pub mod deployed_build;
#[cfg(unix)]
pub mod history_snapshots;
pub mod history_transaction;
pub mod install_gate;
pub mod kernel;
pub mod key_sweep;
pub mod lifecycle_queue;
pub mod login_rollback;
pub mod path;
pub mod presence;
pub mod process;
pub mod profile_staging;
pub mod profile_writes;
pub mod read;
pub mod registry;
pub mod share;
mod step3_switch;
#[allow(missing_docs)]
pub mod tool_key_file;
pub mod web_session;
pub mod zoneinfo;

use read::{Read, ReadPolicy};

/// Storage classification used for retention and credential separation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Provider credentials; never part of ordinary history.
    Credential,
    /// Owner settings.
    Setting,
    /// Mutable operational state.
    State,
    /// Reconstructible bounded cache.
    Cache,
    /// Permanent historical facts.
    History,
    /// Diagnostic logs.
    Log,
    /// Recovery copies.
    Backup,
}

/// Backup treatment belongs to each store declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupClass {
    /// Excluded, for reconstructible caches only.
    Rebuild,
    /// Include in a consistent settings/state snapshot.
    Snapshot,
    /// Requires the owning engine's consistent backup protocol.
    Engine,
    /// Requires explicit credential backup authorization.
    Sensitive,
}

/// How a writer makes and checks the folders above its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Parents {
    /// The root is canonical; every folder from `/` down is a real folder, never a link; a
    /// missing folder is made 0700. The target must be a regular file or missing.
    Private,
    /// The rule of the Python helper that is still the reference for this file: missing parents
    /// are made at the umask default and followed as Python's `mkdir(parents=True)` does; the
    /// file's own folder is made 0700, must be a real folder this user owns, and loses any group
    /// or other bit. The target is replaced as `os.replace` does (anything but a folder).
    Reference,
}

/// Where a writer's kernel lease is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lease {
    /// `<name>.lock` beside the file.
    File,
    /// The file's folder itself (`flock` on its descriptor), for folders whose listing another
    /// implementation reads and counts, where a lock file would change the answer.
    Folder,
}

/// A single relative private file and the process role allowed to write it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreSpec {
    /// Relative path under the explicitly supplied private root.
    pub path: PathBuf,
    /// Retention/security category.
    pub class: Class,
    /// Unix permission bits; private files must declare 0600.
    pub mode: u32,
    /// Hard byte cap for reads and replacement writes.
    pub max_size: usize,
    /// Unique writer role during the strangler phase.
    pub owner: String,
    /// Stable schema identifier, including version.
    pub schema: String,
    /// Backup treatment.
    pub backup: BackupClass,
}

/// A registry rejects duplicate declarations and refuses writes by the wrong owner.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    stores: BTreeMap<PathBuf, StoreSpec>,
}

fn require_absolute(path: &Path) -> Result<(), Failure> {
    if path::node::absolute(path)?.as_os_str() != path.as_os_str() {
        return Err(Failure::new(Cause::Refused, "store root must be canonical"));
    }
    Ok(())
}

fn relative(path: &Path) -> bool {
    use std::path::Component;
    !path.as_os_str().is_empty()
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && !path.to_string_lossy().contains(['\\', ':'])
        && !path.components().any(|c| matches!(c, Component::Normal(name) if name == ".trash" || name.to_string_lossy().ends_with(".lock")))
}

impl Registry {
    /// Register exactly one writer per path; no absolute paths, traversal or weak modes.
    pub fn register(&mut self, spec: StoreSpec) -> Result<(), Failure> {
        if !relative(&spec.path)
            || spec.mode != 0o600
            || spec.max_size == 0
            || spec.max_size == usize::MAX
            || spec.owner.is_empty()
            || spec.schema.is_empty()
            || self.stores.contains_key(&spec.path)
        {
            return Err(Failure::new(
                Cause::Refused,
                "invalid or duplicate store declaration",
            ));
        }
        self.stores.insert(spec.path.clone(), spec);
        Ok(())
    }

    /// Acquire a nonblocking advisory writer lease for a registered path and owner role.
    /// The root must be absolute and lexically canonical. Existing ancestors must be real
    /// directories, never symlinks; new directories are 0700 on Unix. Existing owner/mode
    /// validation is the caller's responsibility until the private-root hardening follow-up.
    pub fn claim(&self, root: &Path, path: &Path, owner: &str) -> Result<OwnedStore, Failure> {
        require_absolute(root)?;
        let spec = self
            .stores
            .get(path)
            .ok_or_else(|| Failure::new(Cause::Refused, "unregistered store"))?;
        if owner != spec.owner {
            return Err(Failure::new(
                Cause::Refused,
                "store belongs to another process role",
            ));
        }
        OwnedStore::open(
            root,
            &spec.path,
            spec.max_size,
            Parents::Private,
            Lease::File,
        )
    }
}

/// A writer lease held until drop; kernel advisory locks also release after process crashes.
/// Locks serialize cooperating AAC processes; they are not a defence against a hostile owner
/// concurrently replacing parent directories. The private root must remain owner-controlled.
#[derive(Debug)]
pub struct OwnedStore {
    path: PathBuf,
    max_size: usize,
    parents: Parents,
    mode: u32,
    _lock: StoreLock,
}

#[derive(Debug)]
enum StoreLock {
    Kernel {
        file: File,
        #[cfg(unix)]
        dir: File,
        inherited: bool,
    },
    Folder {
        #[cfg(unix)]
        dir: File,
        #[cfg(not(unix))]
        file: File,
        inherited: bool,
    },
    Config {
        _guard: ConfigLock,
        #[cfg(unix)]
        dir: File,
    },
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        match self {
            StoreLock::Kernel {
                file,
                inherited: false,
                ..
            } => {
                let _ = FileExt::unlock(file);
            }
            #[cfg(unix)]
            StoreLock::Folder {
                dir,
                inherited: false,
            } => {
                let _ = FileExt::unlock(dir);
            }
            #[cfg(not(unix))]
            StoreLock::Folder {
                file,
                inherited: false,
            } => {
                let _ = FileExt::unlock(file);
            }
            _ => {}
        }
    }
}

/// The exclusive, legacy-compatible marker for a configuration write.
#[derive(Debug)]
pub struct ConfigLock {
    file: PathBuf,
    claim: Vec<u8>,
}

impl ConfigLock {
    /// Take the config marker, reclaiming an unchanged dead claim or abandoned empty marker.
    pub fn take(parent: &Path) -> Result<Self, Failure> {
        ensure_directory(parent)?;
        let file = parent.join("config.yaml.lock");
        let mut pending = tempfile::Builder::new()
            .prefix(".config-claim-")
            .tempfile_in(parent)?;
        set_private(pending.as_file())?;
        let token = pending
            .path()
            .file_name()
            .ok_or_else(|| Failure::new(Cause::Refused, "missing config claim name"))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Failure::new(Cause::Refused, "invalid config claim clock"))?
            .as_millis();
        let claim =
            format!("{}\n{now}\n{}", std::process::id(), token.to_string_lossy()).into_bytes();
        pending.as_file_mut().write_all(&claim)?;
        pending.as_file().sync_all()?;
        match pending.persist_noclobber(&file) {
            Ok(_) => {}
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                let held = read_bounded(&file, 1024)?;
                let busy = || Failure::new(Cause::Busy, "config writer already active");
                if !held.is_empty() && !Self::proven_dead(&held) {
                    return Err(busy());
                }
                let empty = held
                    .is_empty()
                    .then(|| fs::symlink_metadata(&file))
                    .transpose()?;
                let _takeover = WriterLease::try_take(&parent.join("config.yaml.reclaim.lock"))?;
                let _empty_guard = if let Some(before) = empty {
                    Some(config_recovery::guard_empty(&file, &before)?)
                } else {
                    let again = read_bounded(&file, 1024)?;
                    if again != held || !Self::proven_dead(&again) {
                        return Err(busy());
                    }
                    None
                };
                error.file.persist(&file).map_err(|error| error.error)?;
            }
            Err(error) => return Err(error.error.into()),
        }
        Ok(Self { file, claim })
    }

    fn proven_dead(claim: &[u8]) -> bool {
        std::str::from_utf8(claim)
            .ok()
            .and_then(|text| text.trim().lines().next())
            .and_then(|pid| pid.parse::<u32>().ok())
            .is_some_and(process::is_dead)
    }
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        if read_bounded(&self.file, 1024).is_ok_and(|bytes| bytes == self.claim) {
            let _ = fs::remove_file(&self.file);
        }
    }
}

/// Cross-process lease shared with the TypeScript writer for short filesystem operations.
#[derive(Debug)]
pub struct WriterLease {
    #[cfg(target_os = "linux")]
    _file: File,
    #[cfg(not(target_os = "linux"))]
    directory: PathBuf,
}

impl WriterLease {
    /// Wait briefly for another writer, without retrying filesystem or policy errors.
    pub fn take(path: &Path, wait: std::time::Duration) -> Result<Self, Failure> {
        let start = std::time::Instant::now();
        loop {
            match Self::try_take(path) {
                Err(error) if error.cause == Cause::Busy && start.elapsed() < wait => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                result => return result,
            }
        }
    }

    /// Acquire the lease without blocking. The parent must already exist.
    pub fn try_take(path: &Path) -> Result<Self, Failure> {
        #[cfg(target_os = "linux")]
        {
            let file = open_lock(path)?;
            FileExt::try_lock_exclusive(&file)
                .map_err(|_| Failure::new(Cause::Busy, "writer lease busy"))?;
            Ok(Self { _file: file })
        }
        #[cfg(not(target_os = "linux"))]
        {
            private_builder().create(path).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    Failure::new(Cause::Busy, "writer lease busy")
                } else {
                    error.into()
                }
            })?;
            Ok(Self {
                directory: path.to_path_buf(),
            })
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for WriterLease {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self._file);
    }
}

#[cfg(not(target_os = "linux"))]
impl Drop for WriterLease {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.directory);
    }
}

/// Outcome of a failed Status journal append.
#[cfg(unix)]
#[derive(Debug)]
pub enum AnswerAppendError {
    /// No record was written or its compensating void is durable.
    Refused,
    /// A record may have reached disk without a durable void.
    Unclear,
}

impl OwnedStore {
    #[cfg(unix)]
    pub(crate) fn dir(&self) -> &File {
        match &self._lock {
            StoreLock::Kernel { dir, .. }
            | StoreLock::Folder { dir, .. }
            | StoreLock::Config { dir, .. } => dir,
        }
    }

    /// Acquire the existing cross-language config writer lock for one read-modify-write.
    pub fn claim_dashboard_config(root: &Path) -> Result<Self, Failure> {
        require_absolute(root)?;
        let path = root.join("config.yaml");
        #[cfg(unix)]
        let dir = {
            let dir = open_private_directory(root)?;
            reject_special_at(&dir, std::ffi::OsStr::new("config.yaml"), true)?;
            dir
        };
        #[cfg(not(unix))]
        {
            ensure_directory(root)?;
            reject_special(&path, true)?;
        }
        Ok(Self {
            path,
            max_size: 4 * 1024 * 1024,
            parents: Parents::Private,
            mode: 0o600,
            _lock: StoreLock::Config {
                _guard: ConfigLock::take(root)?,
                #[cfg(unix)]
                dir,
            },
        })
    }

    /// Hold the root's collection producer lease for the lifetime of the sampler.
    pub fn claim_collection(root: &Path) -> Result<Self, Failure> {
        Self::open(
            root,
            Path::new("collection-owner"),
            0,
            Parents::Private,
            Lease::File,
        )
    }

    /// Hold the private dashboard descriptor's lease until its embedded owner stops.
    pub fn claim_dashboard_service(root: &Path) -> Result<Self, Failure> {
        Self::open(
            root,
            Path::new("run/aac-http.json"),
            8192,
            Parents::Private,
            Lease::File,
        )
    }

    /// Remove a private store's leaf under its writer lease. A symlink is unlinked as a name,
    /// never followed, and a directory is refused by the operating system.
    pub fn remove(&self) -> Result<(), Failure> {
        require_absolute(&self.path)?;
        #[cfg(unix)]
        {
            let name = self
                .path
                .file_name()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
            match rustix::fs::unlinkat(self.dir(), name, rustix::fs::AtFlags::empty()) {
                Ok(()) => self.dir().sync_all().map_err(Failure::from),
                Err(rustix::io::Errno::NOENT) => Ok(()),
                Err(error) => Err(io::Error::from(error).into()),
            }
        }
        #[cfg(not(unix))]
        {
            let parent = self
                .path
                .parent()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store parent"))?;
            folders(parent, self.parents)?;
            match fs::remove_file(&self.path) {
                Ok(()) => sync_directory(parent),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            }
        }
    }

    fn open(
        root: &Path,
        relative: &Path,
        max_size: usize,
        parents: Parents,
        lease: Lease,
    ) -> Result<Self, Failure> {
        let file = match parents {
            Parents::Private => {
                require_absolute(root)?;
                ensure_directory(root)?;
                path::node::resolve(root, relative)?
            }
            Parents::Reference => {
                if !root.is_absolute() {
                    return Err(Failure::new(Cause::Refused, "store root must be absolute"));
                }
                root.join(relative)
            }
        };
        let parent = file
            .parent()
            .ok_or_else(|| Failure::new(Cause::Refused, "missing store parent"))?;
        #[cfg(unix)]
        let lock = {
            let dir = match parents {
                Parents::Private => open_private_directory(parent)?,
                Parents::Reference => reference_folder(parent)?,
            };
            match lease {
                Lease::File => {
                    let name = file
                        .file_name()
                        .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
                    let mut lock_name = name.to_os_string();
                    lock_name.push(".lock");
                    let lock = open_lock_at(&dir, &lock_name)?;
                    FileExt::try_lock_exclusive(&lock)
                        .map_err(|_| Failure::new(Cause::Busy, "store writer already active"))?;
                    StoreLock::Kernel {
                        file: lock,
                        dir,
                        inherited: false,
                    }
                }
                Lease::Folder => {
                    FileExt::try_lock_exclusive(&dir)
                        .map_err(|_| Failure::new(Cause::Busy, "store writer already active"))?;
                    StoreLock::Folder {
                        dir,
                        inherited: false,
                    }
                }
            }
        };
        #[cfg(not(unix))]
        let lock = {
            folders(parent, parents)?;
            match lease {
                Lease::File => {
                    let name = file
                        .file_name()
                        .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
                    let mut lock_name = name.to_os_string();
                    lock_name.push(".lock");
                    let lock = open_lock(&parent.join(lock_name))?;
                    FileExt::try_lock_exclusive(&lock)
                        .map_err(|_| Failure::new(Cause::Busy, "store writer already active"))?;
                    StoreLock::Kernel {
                        file: lock,
                        inherited: false,
                    }
                }
                Lease::Folder => {
                    let lock = open_folder(parent)?;
                    FileExt::try_lock_exclusive(&lock)
                        .map_err(|_| Failure::new(Cause::Busy, "store writer already active"))?;
                    StoreLock::Folder {
                        file: lock,
                        inherited: false,
                    }
                }
            }
        };
        Ok(OwnedStore {
            path: file,
            max_size,
            parents,
            mode: 0o600,
            _lock: lock,
        })
    }

    #[cfg(unix)]
    fn inherit(
        root: &Path,
        row: &registry::Row,
        name: Option<&str>,
        lock: File,
    ) -> Result<Self, Failure> {
        use std::os::unix::fs::MetadataExt;

        require_absolute(root)?;
        let file = path::node::resolve(root, Path::new(&row.file(name)?))?;
        let lock_path = match row.lease {
            Lease::File => {
                let mut lock_path = file.as_os_str().to_os_string();
                lock_path.push(".lock");
                PathBuf::from(lock_path)
            }
            Lease::Folder => file
                .parent()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store parent"))?
                .to_path_buf(),
        };
        require_absolute(&lock_path)?;
        let current = fs::symlink_metadata(lock_path)?;
        let held = lock.metadata()?;
        let same_kind = match row.lease {
            Lease::File => current.is_file() && held.is_file(),
            Lease::Folder => current.is_dir() && held.is_dir(),
        };
        if !same_kind
            || held.uid() != path::uid()
            || held.mode() & 0o077 != 0
            || held.dev() != current.dev()
            || held.ino() != current.ino()
        {
            return Err(Failure::new(Cause::Refused, "wrong store writer lease"));
        }
        FileExt::try_lock_exclusive(&lock)
            .map_err(|_| Failure::new(Cause::Busy, "store writer already active"))?;
        let max_size = usize::try_from(row.max_bytes)
            .map_err(|_| Failure::new(Cause::Refused, "invalid byte cap"))?;
        let store_lock = match row.lease {
            Lease::File => {
                let parent = file
                    .parent()
                    .ok_or_else(|| Failure::new(Cause::Refused, "missing store parent"))?;
                StoreLock::Kernel {
                    file: lock,
                    dir: open_folder(parent)?,
                    inherited: true,
                }
            }
            Lease::Folder => StoreLock::Folder {
                dir: lock,
                inherited: true,
            },
        };
        Ok(Self {
            path: file,
            max_size,
            parents: row.parents,
            mode: if row.mode == "0644" { 0o644 } else { 0o600 },
            _lock: store_lock,
        })
    }

    /// The store's resolved path. For a store with its own engine (the reset claims SQLite),
    /// the lease is the one-writer proof and the engine opens this path itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The row's declared mode for the replacement (R4 share rows write 0644, as their TS
    /// writer did). Only the registry's two modes are admitted; anything else keeps 0600.
    pub fn with_mode(mut self, mode: u32) -> Self {
        if mode == 0o644 {
            self.mode = mode;
        }
        self
    }

    /// Read only a regular file and enforce the declared cap during streaming.
    pub fn read(&self) -> Result<Vec<u8>, Failure> {
        if self.parents == Parents::Private {
            require_absolute(&self.path)?;
        }
        #[cfg(unix)]
        {
            let name = self
                .path
                .file_name()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
            read_bounded_at(self.dir(), name, self.max_size)
        }
        #[cfg(not(unix))]
        read_bounded(&self.path, self.max_size)
    }

    /// Replace all bytes durably, retaining the old file on pre-rename failure.
    pub fn write(&self, bytes: &[u8]) -> Result<(), Failure> {
        self.write_with(|out| out.write_all(bytes))
    }

    /// Replace an owner-only cache, refusing hard links and loose existing modes.
    pub fn write_private_cache(&self, bytes: &[u8]) -> Result<(), Failure> {
        #[cfg(unix)]
        {
            let owner = self.dir().metadata()?;
            if !private_cache_metadata(&owner, true, true) {
                return Err(Failure::new(
                    Cause::Refused,
                    "cache directory is not private",
                ));
            }
            let name = self
                .path
                .file_name()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
            match rustix::fs::statat(self.dir(), name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) if private_cache_stat(&stat, self.max_size) => {}
                Err(rustix::io::Errno::NOENT) => {}
                _ => return Err(Failure::new(Cause::Refused, "cache file is not private")),
            }
        }
        #[cfg(not(unix))]
        {
            let parent = self
                .path
                .parent()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            let owner = fs::symlink_metadata(parent)?;
            if !private_cache_metadata(&owner, true, true) {
                return Err(Failure::new(
                    Cause::Refused,
                    "cache directory is not private",
                ));
            }
            match fs::symlink_metadata(&self.path) {
                Ok(meta)
                    if private_cache_metadata(&meta, false, single_link(&self.path))
                        && meta.len() <= self.max_size as u64 => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(Failure::new(Cause::Refused, "cache file is not private")),
            }
        }
        self.write(bytes)
    }

    /// Clear a single owner-only cache while holding its writer lease.
    pub fn clear_private_cache(&self) -> Result<(), Failure> {
        #[cfg(unix)]
        {
            if !private_cache_metadata(&self.dir().metadata()?, true, true) {
                return Err(Failure::new(
                    Cause::Refused,
                    "cache directory is not private",
                ));
            }
            let name = self
                .path
                .file_name()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
            match rustix::fs::statat(self.dir(), name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) if private_cache_stat(&stat, self.max_size) => {
                    rustix::fs::unlinkat(self.dir(), name, rustix::fs::AtFlags::empty())
                        .map_err(io::Error::from)?;
                    self.dir().sync_all().map_err(Failure::from)
                }
                Err(rustix::io::Errno::NOENT) => Ok(()),
                _ => Err(Failure::new(Cause::Refused, "cache file is not private")),
            }
        }
        #[cfg(not(unix))]
        {
            let parent = self
                .path
                .parent()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            if !private_cache_metadata(&fs::symlink_metadata(parent)?, true, true) {
                return Err(Failure::new(
                    Cause::Refused,
                    "cache directory is not private",
                ));
            }
            match fs::symlink_metadata(&self.path) {
                Ok(meta)
                    if private_cache_metadata(&meta, false, single_link(&self.path))
                        && meta.len() <= self.max_size as u64 =>
                {
                    fs::remove_file(&self.path)?;
                    sync_directory(parent)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                _ => Err(Failure::new(Cause::Refused, "cache file is not private")),
            }
        }
    }

    /// Keep at most `count` validated cache records, including the file just written.
    /// The writer holds its folder lease. Unknown or changed entries are left in place.
    pub fn prune_private_cache(
        &self,
        count: usize,
        matches_name: impl Fn(&str) -> bool,
        matches_record: impl Fn(&str, &[u8]) -> bool,
    ) {
        let Some(parent) = self.path.parent() else {
            return;
        };
        let folder = match &self._lock {
            #[cfg(unix)]
            StoreLock::Folder { dir, .. } => lease_folder(dir, parent),
            #[cfg(not(unix))]
            StoreLock::Folder { file: lock, .. } => lease_folder(lock, parent),
            _ => return,
        };
        let Some(folder) = folder else {
            return;
        };
        let same = |a: &fs::Metadata, b: &fs::Metadata| same_file(a, b);
        let unchanged = || {
            fs::symlink_metadata(parent)
                .is_ok_and(|meta| private_cache_metadata(&meta, true, true) && same(&meta, &folder))
        };
        if count == 0 || !unchanged() {
            return;
        }
        let Ok(entries) = fs::read_dir(parent) else {
            return;
        };
        let entries = entries.take(4097).collect::<Result<Vec<_>, _>>();
        let Ok(entries) = entries else { return };
        if entries.len() <= count || entries.len() > 4096 {
            return;
        }
        let entries = entries
            .into_iter()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                matches_name(&name).then(|| (entry.path(), name))
            })
            .collect::<Vec<_>>();
        if entries.len() <= count {
            return;
        }
        let policy = ReadPolicy::capped(self.max_size as u64)
            .mode(read::Mode::Private)
            .owner(read::Owner::Mine);
        let mut records = Vec::new();
        for (path, name) in entries {
            let Ok(stat) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !private_cache_metadata(&stat, false, single_link(&path)) {
                continue;
            }
            let Read::Bytes(bytes, _) = read::read(&path, &policy) else {
                continue;
            };
            if matches_record(&name, &bytes) {
                records.push((path, stat));
            }
        }
        records.sort_unstable_by(|(a, am), (b, bm)| {
            (a == &self.path, am.modified().ok(), a).cmp(&(b == &self.path, bm.modified().ok(), b))
        });
        let excess = records.len().saturating_sub(count);
        for (path, before) in records.into_iter().take(excess) {
            if !unchanged() {
                return;
            }
            if fs::symlink_metadata(&path).is_ok_and(|after| {
                private_cache_metadata(&after, false, single_link(&path))
                    && same(&before, &after)
                    && before.len() == after.len()
                    && before.modified().ok() == after.modified().ok()
            }) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// Stage bytes through a capped writer in a new file beside the target (`O_EXCL`, a
    /// random `.<name>.<random>.tmp` name) at the row's mode (0600, or 0644 for a share row),
    /// fsync them, rename on the same filesystem, then fsync the folder on Unix. Closure
    /// failure or unwinding removes the staging file. A post-rename folder-sync failure is
    /// reported although the new file is visible.
    pub fn write_with(
        &self,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> Result<(), Failure> {
        self.write_staged(write, &mut |_| Ok(()), false)
    }

    /// Replace a settings leaf without opening it. Renaming over a symlink replaces the
    /// link itself. Parent and lease checks still apply, and a directory cannot be replaced.
    /// As with the legacy settings writers, syncing the directory after rename is best effort.
    pub fn replace_settings(&self, bytes: &[u8]) -> Result<(), Failure> {
        self.write_staged(|out| out.write_all(bytes), &mut |_| Ok(()), true)
    }

    /// Append a Status journal record under the registry writer lease. The cap applies to
    /// an individual record, since existing history stays in the append-only file.
    #[cfg(unix)]
    pub fn append_answer(&self, bytes: &[u8], cancel: &[u8]) -> Result<(), AnswerAppendError> {
        use rustix::fs::{Mode, OFlags};
        let Some(name) = self.path.file_name() else {
            return Err(AnswerAppendError::Refused);
        };
        if bytes.len() > self.max_size
            || cancel.len() > self.max_size
            || require_absolute(&self.path).is_err()
            || reject_special_at(self.dir(), name, true).is_err()
        {
            return Err(AnswerAppendError::Refused);
        }
        let fd = rustix::fs::openat(
            self.dir(),
            name,
            OFlags::WRONLY
                | OFlags::APPEND
                | OFlags::CREATE
                | OFlags::NOFOLLOW
                | OFlags::NONBLOCK
                | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|_| AnswerAppendError::Refused)?;
        let mut file = File::from(fd);
        if !file.metadata().is_ok_and(|meta| meta.is_file()) {
            return Err(AnswerAppendError::Refused);
        }
        if set_mode(&file, 0o600).is_err() {
            return Err(AnswerAppendError::Refused);
        }
        match file.write(bytes) {
            Ok(len) if len == bytes.len() && file.sync_all().is_ok() => Ok(()),
            Ok(0) | Err(_) => Err(AnswerAppendError::Refused),
            Ok(_)
                if !cancel.is_empty()
                    && file.write_all(cancel).is_ok()
                    && file.sync_all().is_ok() =>
            {
                Err(AnswerAppendError::Refused)
            }
            Ok(_) => Err(AnswerAppendError::Unclear),
        }
    }

    /// Confirm that a settings leaf is absent or can be replaced without following it.
    pub fn can_replace_settings(&self) -> Result<(), Failure> {
        if self.parents == Parents::Private {
            require_absolute(&self.path)?;
        }
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, FileType};
            let name = self
                .path
                .file_name()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
            match rustix::fs::statat(self.dir(), name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat)
                    if matches!(
                        FileType::from_raw_mode(stat.st_mode),
                        FileType::RegularFile | FileType::Symlink
                    ) =>
                {
                    Ok(())
                }
                Err(rustix::io::Errno::NOENT) => Ok(()),
                Err(error) => Err(io::Error::from(error).into()),
                Ok(_) => Err(Failure::new(
                    Cause::Refused,
                    "settings leaf cannot be replaced",
                )),
            }
        }
        #[cfg(not(unix))]
        match fs::symlink_metadata(&self.path) {
            Ok(metadata) if metadata.is_file() || metadata.file_type().is_symlink() => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
            Ok(_) => Err(Failure::new(
                Cause::Refused,
                "settings leaf cannot be replaced",
            )),
        }
    }

    /// Remove this settings leaf without following it. An absent leaf is equivalent.
    pub fn remove_settings(&self) -> Result<(), Failure> {
        self.can_replace_settings()?;
        #[cfg(unix)]
        {
            let name = self
                .path
                .file_name()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing store name"))?;
            match rustix::fs::unlinkat(self.dir(), name, rustix::fs::AtFlags::empty()) {
                Ok(()) => {
                    let _ = self.dir().sync_all();
                    Ok(())
                }
                Err(rustix::io::Errno::NOENT) => Ok(()),
                Err(error) => Err(io::Error::from(error).into()),
            }
        }
        #[cfg(not(unix))]
        match fs::remove_file(&self.path) {
            Ok(()) => {
                if let Some(parent) = self.path.parent() {
                    let _ = sync_directory(parent);
                }
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Remove legacy settings staging files beside this store after a successful replacement.
    /// The writer lease is still held. Unlink never follows a symlink.
    pub fn clean_settings_temporaries(&self) {
        let Some(name) = self.path.file_name() else {
            return;
        };
        let prefix = format!("{}.", name.to_string_lossy());
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, Dir, Mode, OFlags};
            let Ok(scan_fd) = rustix::fs::openat(
                self.dir(),
                ".",
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            ) else {
                return;
            };
            let Ok(entries) = Dir::read_from(&scan_fd) else {
                return;
            };
            for entry in entries.flatten() {
                let raw = entry.file_name().to_bytes();
                if raw == b"." || raw == b".." {
                    continue;
                }
                let text = String::from_utf8_lossy(raw);
                if text.starts_with(&prefix) && text.ends_with(".tmp") {
                    let _ = rustix::fs::unlinkat(self.dir(), entry.file_name(), AtFlags::empty());
                }
            }
        }
        #[cfg(not(unix))]
        {
            let Some(parent) = self.path.parent() else {
                return;
            };
            if let Ok(entries) = fs::read_dir(parent) {
                for entry in entries.flatten() {
                    let entry_name = entry.file_name();
                    let text = entry_name.to_string_lossy();
                    if text.starts_with(&prefix) && text.ends_with(".tmp") {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }

    fn write_staged(
        &self,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
        step: &mut dyn FnMut(Step) -> io::Result<()>,
        replace_settings_leaf: bool,
    ) -> Result<(), Failure> {
        let name = self
            .path
            .file_name()
            .ok_or_else(|| Failure::new(Cause::Refused, "missing name"))?;
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, Mode, OFlags};
            use std::os::unix::fs::MetadataExt;
            let dir = self.dir();
            if self.parents == Parents::Private {
                require_absolute(&self.path)?;
                if !replace_settings_leaf {
                    reject_special_at(dir, name, true)?;
                }
            } else {
                let meta = dir.metadata()?;
                if !meta.is_dir() || meta.uid() != path::uid() {
                    return Err(Failure::new(Cause::Refused, "store folder refused"));
                }
                if meta.mode() & 0o077 != 0 {
                    rustix::fs::fchmod(dir, Mode::from_raw_mode(0o700)).map_err(io::Error::from)?;
                }
            }
            struct UnlinkAtGuard<'a> {
                dir: &'a File,
                name: std::ffi::OsString,
                armed: bool,
            }
            impl Drop for UnlinkAtGuard<'_> {
                fn drop(&mut self) {
                    if self.armed {
                        let _ = rustix::fs::unlinkat(self.dir, &self.name, AtFlags::empty());
                    }
                }
            }
            let mut opened = None;
            for _ in 0..16 {
                let mut candidate = std::ffi::OsString::from(".");
                candidate.push(name);
                candidate.push(".");
                candidate.push(profile_writes::random_hex_16()?);
                candidate.push(".tmp");
                match rustix::fs::openat(
                    dir,
                    &candidate,
                    OFlags::WRONLY
                        | OFlags::CREATE
                        | OFlags::EXCL
                        | OFlags::NOFOLLOW
                        | OFlags::CLOEXEC,
                    file_mode(self.mode),
                ) {
                    Ok(fd) => {
                        opened = Some((candidate, File::from(fd)));
                        break;
                    }
                    Err(rustix::io::Errno::EXIST) => continue,
                    Err(error) => return Err(io::Error::from(error).into()),
                }
            }
            let (staged_name, mut staged) =
                opened.ok_or_else(|| Failure::new(Cause::NotWritable, "staging failed"))?;
            let mut guard = UnlinkAtGuard {
                dir,
                name: staged_name,
                armed: true,
            };
            set_mode(&staged, self.mode)?;
            step(Step::Staged)?;
            {
                let mut capped = CappedWriter {
                    inner: &mut staged,
                    left: self.max_size,
                    exceeded: false,
                };
                let result = write(&mut capped);
                if capped.exceeded {
                    return Err(Failure::new(
                        Cause::OutputTooLarge,
                        "store byte cap exceeded",
                    ));
                }
                result?;
                capped.flush()?;
            }
            step(Step::Written)?;
            staged.sync_all()?;
            step(Step::Synced)?;
            drop(staged);
            rustix::fs::renameat(dir, &guard.name, dir, name)
                .map_err(|_| Failure::new(Cause::NotWritable, "atomic replacement failed"))?;
            guard.armed = false;
            step(Step::Renamed)?;
            let synced = dir.sync_all().map_err(Failure::from);
            if !replace_settings_leaf {
                synced?;
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            if self.parents == Parents::Private {
                require_absolute(&self.path)?;
                if !replace_settings_leaf {
                    reject_special(&self.path, true)?;
                }
            }
            let parent = self
                .path
                .parent()
                .ok_or_else(|| Failure::new(Cause::Refused, "missing parent"))?;
            folders(parent, self.parents)?;
            struct TempPathGuard {
                path: PathBuf,
                armed: bool,
            }
            impl Drop for TempPathGuard {
                fn drop(&mut self) {
                    if self.armed {
                        let _ = fs::remove_file(&self.path);
                    }
                }
            }
            let parent_dir = windows_acl::open_dir(parent)?;
            let mut opened = None;
            for _ in 0..16 {
                let mut candidate = std::ffi::OsString::from(".");
                candidate.push(name);
                candidate.push(".");
                candidate.push(profile_writes::random_hex_16()?);
                candidate.push(".tmp");
                let created = if self.mode == 0o600 {
                    windows_acl::create_owner_only_file_at(&parent_dir, &candidate)
                } else {
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(parent.join(&candidate))
                };
                match created {
                    Ok(file) => {
                        opened = Some((parent.join(candidate), file));
                        break;
                    }
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(error.into()),
                }
            }
            drop(parent_dir);
            let (staged_path, file) =
                opened.ok_or_else(|| Failure::new(Cause::NotWritable, "staging failed"))?;
            let mut guard = TempPathGuard {
                path: staged_path,
                armed: true,
            };
            let mut staged = file;
            step(Step::Staged)?;
            {
                let mut capped = CappedWriter {
                    inner: &mut staged,
                    left: self.max_size,
                    exceeded: false,
                };
                let result = write(&mut capped);
                if capped.exceeded {
                    return Err(Failure::new(
                        Cause::OutputTooLarge,
                        "store byte cap exceeded",
                    ));
                }
                result?;
                capped.flush()?;
            }
            step(Step::Written)?;
            staged.sync_all()?;
            step(Step::Synced)?;
            drop(staged);
            fs::rename(&guard.path, &self.path)
                .map_err(|_| Failure::new(Cause::NotWritable, "atomic replacement failed"))?;
            guard.armed = false;
            step(Step::Renamed)?;
            let synced = sync_directory(parent);
            if !replace_settings_leaf {
                synced?;
            }
            Ok(())
        }
    }

    /// Atomically move the store into a unique private trash directory beside it.
    /// Trash stays on the same filesystem and is never purged implicitly.
    pub fn trash(&self) -> Result<PathBuf, Failure> {
        require_absolute(&self.path)?;
        let parent = self
            .path
            .parent()
            .ok_or_else(|| Failure::new(Cause::Refused, "missing parent"))?;
        let name = self
            .path
            .file_name()
            .ok_or_else(|| Failure::new(Cause::Refused, "missing name"))?;
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, Mode, OFlags};
            let dir = self.dir();
            reject_special_at(dir, name, false)?;
            match rustix::fs::mkdirat(dir, ".trash", Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(error) => return Err(io::Error::from(error).into()),
            }
            let trash_fd = rustix::fs::openat(
                dir,
                ".trash",
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| Failure::new(Cause::Refused, "non-directory ancestor refused"))?;
            let trash_dir = File::from(trash_fd);
            let mut created = None;
            for _ in 0..16 {
                let slot_name = format!("aac-{}", profile_writes::random_hex_16()?);
                match rustix::fs::mkdirat(&trash_dir, &slot_name, Mode::from_raw_mode(0o700)) {
                    Ok(()) => {
                        let slot_fd = rustix::fs::openat(
                            &trash_dir,
                            &slot_name,
                            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                            Mode::empty(),
                        )
                        .map_err(io::Error::from)?;
                        created = Some((slot_name, File::from(slot_fd)));
                        break;
                    }
                    Err(rustix::io::Errno::EXIST) => continue,
                    Err(error) => return Err(io::Error::from(error).into()),
                }
            }
            let (slot_name, slot_dir) =
                created.ok_or_else(|| Failure::new(Cause::NotWritable, "trash staging failed"))?;
            struct RmdirAtGuard<'a> {
                parent: &'a File,
                name: String,
                armed: bool,
            }
            impl Drop for RmdirAtGuard<'_> {
                fn drop(&mut self) {
                    if self.armed {
                        let _ = rustix::fs::unlinkat(self.parent, &self.name, AtFlags::REMOVEDIR);
                    }
                }
            }
            let mut guard = RmdirAtGuard {
                parent: &trash_dir,
                name: slot_name,
                armed: true,
            };
            rustix::fs::renameat(dir, name, &slot_dir, name).map_err(io::Error::from)?;
            guard.armed = false;
            slot_dir.sync_all()?;
            trash_dir.sync_all()?;
            dir.sync_all()?;
            Ok(parent.join(".trash").join(&guard.name).join(name))
        }
        #[cfg(not(unix))]
        {
            reject_special(&self.path, false)?;
            let trash = parent.join(".trash");
            ensure_directory(&trash)?;
            let slot = tempfile::Builder::new().prefix("aac-").tempdir_in(&trash)?;
            let destination = slot.path().join(name);
            fs::rename(&self.path, &destination)?;
            let directory = slot.keep();
            sync_directory(&directory)?;
            sync_directory(&trash)?;
            sync_directory(parent)?;
            Ok(destination)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Staged,
    Written,
    Synced,
    Renamed,
}

struct CappedWriter<'a> {
    inner: &'a mut File,
    left: usize,
    exceeded: bool,
}
impl Write for CappedWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.left {
            self.exceeded = true;
            return Err(io::Error::other("size cap"));
        }
        let n = self.inner.write(bytes)?;
        self.left -= n;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn map_bounded_read(outcome: Read) -> Result<Vec<u8>, Failure> {
    match outcome {
        Read::Bytes(bytes, _) => Ok(bytes),
        Read::Absent => Err(io::Error::from(io::ErrorKind::NotFound).into()),
        Read::Unreadable(kind) | Read::ChainUnreadable(kind) => Err(io::Error::from(kind).into()),
        Read::TooLarge => Err(Failure::new(Cause::OutputTooLarge, "byte cap exceeded")),
        Read::Link | Read::Directory | Read::NotRegular => Err(Failure::new(
            Cause::Refused,
            "symlink or special file refused",
        )),
        Read::Unproved | Read::Foreign | Read::BadMode => Err(Failure::new(
            Cause::Refused,
            "file changed while it was opened",
        )),
    }
}

/// Read a regular non-symlink file with a byte cap, through [`read::read`]; the failure keeps
/// the classification callers already report.
pub fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, Failure> {
    map_bounded_read(read::read(path, &ReadPolicy::capped(max as u64)))
}

#[cfg(unix)]
fn read_bounded_at(dir: &File, name: &std::ffi::OsStr, max: usize) -> Result<Vec<u8>, Failure> {
    map_bounded_read(read::read_at(dir, name, &ReadPolicy::capped(max as u64)))
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
fn private_cache_stat(stat: &rustix::fs::Stat, max_size: usize) -> bool {
    rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::RegularFile
        && stat.st_uid == path::uid()
        && (stat.st_mode as u32) & 0o077 == 0
        && stat.st_nlink == 1
        && u64::try_from(stat.st_size).is_ok_and(|len| len <= max_size as u64)
}

#[cfg(unix)]
fn private_cache_metadata(meta: &fs::Metadata, directory: bool, single: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.mode() & 0o077 == 0
        && meta.uid() == path::uid()
        && if directory {
            meta.is_dir()
        } else {
            meta.is_file() && single
        }
}

#[cfg(not(unix))]
fn private_cache_metadata(meta: &fs::Metadata, directory: bool, single: bool) -> bool {
    !meta.file_type().is_symlink()
        && if directory {
            meta.is_dir()
        } else {
            meta.is_file() && single
        }
}

/// The platform's link count for one path, or `None` when it cannot be read.
pub fn link_count(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(u32::try_from(fs::symlink_metadata(path).ok()?.nlink()).unwrap_or(u32::MAX))
    }
    #[cfg(not(unix))]
    {
        windows_links(path)
    }
}

/// The volume and file ID of a regular file that has more than one hard link.
pub fn hard_link_identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(path).ok()?;
        (meta.is_file() && meta.nlink() > 1).then_some((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        let opened = profile_writes::open_leaf(path, false).ok()?;
        let (volume, file, links) = profile_writes::file_key(&opened).ok()?;
        (links > 1).then_some((volume, file))
    }
}

#[cfg(unix)]
fn single_link(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|meta| meta.nlink() == 1)
}

#[cfg(not(unix))]
fn single_link(path: &Path) -> bool {
    windows_links(path).is_some_and(|links| links == 1)
}

#[cfg(windows)]
fn windows_links(path: &Path) -> Option<u32> {
    let file = fs::File::open(path).ok()?;
    windows_handle_links(&file)
}

#[cfg(unix)]
pub(crate) fn single_link_file(_file: &File, meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() == 1
}

#[cfg(not(unix))]
pub(crate) fn single_link_file(file: &File, _meta: &fs::Metadata) -> bool {
    windows_handle_links(file).is_some_and(|links| links == 1)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_handle_links(file: &File) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, info.as_mut_ptr()) };
    (ok != 0).then(|| unsafe { info.assume_init() }.nNumberOfLinks)
}

#[cfg(unix)]
fn lease_folder(lock: &File, _parent: &Path) -> Option<fs::Metadata> {
    lock.metadata().ok()
}

#[cfg(not(unix))]
fn lease_folder(_lock: &File, parent: &Path) -> Option<fs::Metadata> {
    fs::symlink_metadata(parent).ok()
}

#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    a.creation_time() == b.creation_time()
        && a.file_size() == b.file_size()
        && a.last_write_time() == b.last_write_time()
}

fn reject_special(path: &Path, missing_ok: bool) -> Result<(), Failure> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => Ok(()),
        Err(error) if missing_ok && error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
        _ => Err(Failure::new(
            Cause::Refused,
            "symlink or special file refused",
        )),
    }
}

#[cfg(unix)]
fn reject_special_at(dir: &File, name: &std::ffi::OsStr, missing_ok: bool) -> Result<(), Failure> {
    use rustix::fs::{AtFlags, FileType};
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile => Ok(()),
        Err(rustix::io::Errno::NOENT) if missing_ok => Ok(()),
        Err(error) => Err(io::Error::from(error).into()),
        Ok(_) => Err(Failure::new(
            Cause::Refused,
            "symlink or special file refused",
        )),
    }
}

#[cfg(unix)]
fn open_lock_at(dir: &File, name: &std::ffi::OsStr) -> Result<File, Failure> {
    use rustix::fs::{Mode, OFlags};
    reject_special_at(dir, name, true)?;
    let fd = rustix::fs::openat(
        dir,
        name,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let file = File::from(fd);
    if !file.metadata()?.is_file() {
        return Err(Failure::new(Cause::Refused, "not a regular file"));
    }
    set_private(&file)?;
    Ok(file)
}

fn open_lock(path: &Path) -> Result<File, Failure> {
    reject_special(path, true)?;
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(Failure::new(Cause::Refused, "not a regular file"));
    }
    #[cfg(windows)]
    if windows_reparse_point(&meta) {
        return Err(Failure::new(
            Cause::Refused,
            "writer lock is a reparse point",
        ));
    }
    set_private(&file)?;
    Ok(file)
}

/// An exclusive kernel lock on one open lock file. Dropping it unlocks the file before
/// closing it, so a child process forked meanwhile, still holding a copy of the handle
/// until it starts its program, cannot keep the lock. A process that ends without
/// dropping it still releases the lock when its handles close.
#[derive(Debug)]
pub struct FileLease(File);

impl FileLease {
    /// Lock `file` exclusively without waiting; a refusal hands the file back with the error.
    pub fn try_hold(file: File) -> Result<Self, (File, io::Error)> {
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => Ok(Self(file)),
            Err(error) => Err((file, error)),
        }
    }

    pub(crate) fn hold(file: File) -> io::Result<Self> {
        FileExt::lock_exclusive(&file)?;
        Ok(Self(file))
    }
}

impl Drop for FileLease {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

/// Take a nonblocking kernel lease on one lock file, the same `open_lock` + exclusive-lock
/// scheme [`OwnedStore`] holds for its writer lease. The parent folder must already exist.
/// Dropping the lease (or the process ending, however it ends) releases the lock.
/// A held lease is [`Cause::Busy`], never a wait.
pub fn try_lock_file(path: &Path) -> Result<FileLease, Failure> {
    FileLease::try_hold(open_lock(path)?).map_err(|_| Failure::new(Cause::Busy, "file lease busy"))
}

fn open_folder(path: &Path) -> Result<File, Failure> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let folder = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        if !folder.metadata()?.is_dir() {
            return Err(Failure::new(Cause::Refused, "not a folder"));
        }
        Ok(folder)
    }
    #[cfg(not(unix))]
    {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.file_type().is_symlink() || windows_reparse_point(&meta) {
            return Err(Failure::new(Cause::Refused, "not a folder"));
        }
        open_lock(&path.join(".writer.lock"))
    }
}

fn set_private(file: &File) -> Result<(), Failure> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

#[cfg(unix)]
fn file_mode(mode: u32) -> rustix::fs::Mode {
    let permissions = u64::from(mode & 0o7777);
    rustix::fs::Mode::from_raw_mode(
        permissions
            .try_into()
            .expect("Unix permission bits fit the native file mode"),
    )
}

#[cfg(unix)]
fn set_mode(file: &File, mode: u32) -> Result<(), Failure> {
    rustix::fs::fchmod(file, file_mode(mode)).map_err(io::Error::from)?;
    Ok(())
}

#[cfg(not(unix))]
fn folders(parent: &Path, parents: Parents) -> Result<(), Failure> {
    match parents {
        Parents::Private => ensure_directory(parent),
        Parents::Reference => reference_folder(parent),
    }
}

#[cfg(unix)]
pub(crate) fn open_private_directory(path: &Path) -> Result<File, Failure> {
    open_private_directory_with(path, true, &mut |_| {})
}

#[cfg(unix)]
pub(crate) fn open_existing_private_directory(path: &Path) -> Result<File, Failure> {
    open_private_directory_with(path, false, &mut |_| {})
}

#[cfg(unix)]
fn open_private_directory_with(
    path: &Path,
    create: bool,
    between: &mut dyn FnMut(usize),
) -> Result<File, Failure> {
    use rustix::fs::{Mode, OFlags};
    use std::path::Component;
    if !path.is_absolute() {
        return Err(Failure::new(Cause::Refused, "store root must be absolute"));
    }
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(name) => parts.push(name),
            Component::ParentDir | Component::Prefix(_) => {
                return Err(Failure::new(
                    Cause::Refused,
                    "non-directory ancestor refused",
                ));
            }
        }
    }
    let mut dir = if parts.is_empty() {
        File::from(
            rustix::fs::open(
                "/",
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(io::Error::from)?,
        )
    } else {
        read::open_dir_handle(None, std::ffi::OsStr::new("/"), false)?
    };
    between(0);
    let open_step = |parent: &File, part: &std::ffi::OsStr, is_last: bool| -> io::Result<File> {
        if is_last {
            rustix::fs::openat(
                parent,
                part,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map(File::from)
            .map_err(io::Error::from)
        } else {
            read::open_dir_handle(Some(parent), part, true)
        }
    };
    let map_open_error = |error: io::Error| -> Failure {
        if matches!(
            error.raw_os_error(),
            Some(libc::ELOOP) | Some(libc::ENOTDIR)
        ) {
            Failure::new(Cause::Refused, "non-directory ancestor refused")
        } else {
            error.into()
        }
    };
    for (index, part) in parts.iter().enumerate() {
        let is_last = index + 1 == parts.len();
        let next = match open_step(&dir, part, is_last) {
            Ok(file) => file,
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                match rustix::fs::mkdirat(&dir, *part, Mode::from_raw_mode(0o700)) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                    Err(error) => return Err(io::Error::from(error).into()),
                }
                open_step(&dir, part, is_last).map_err(map_open_error)?
            }
            Err(error) => return Err(map_open_error(error)),
        };
        dir = next;
        between(index + 1);
    }
    if !dir.metadata()?.is_dir() {
        return Err(Failure::new(
            Cause::Refused,
            "non-directory ancestor refused",
        ));
    }
    Ok(dir)
}

fn ensure_directory(path: &Path) -> Result<(), Failure> {
    #[cfg(unix)]
    {
        open_private_directory(path)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let mut ancestors: Vec<_> = path
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        ancestors.reverse();
        for directory in ancestors {
            match fs::symlink_metadata(directory) {
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                Ok(_) => {
                    return Err(Failure::new(
                        Cause::Refused,
                        "non-directory ancestor refused",
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match private_builder().create(directory) {
                        Ok(()) => {}
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists =>
                        {
                            match fs::symlink_metadata(directory) {
                                Ok(meta)
                                    if meta.is_dir()
                                        && !meta.file_type().is_symlink()
                                        && !windows_reparse_point(&meta) => {}
                                Ok(_) => {
                                    return Err(Failure::new(
                                        Cause::Refused,
                                        "non-directory ancestor refused",
                                    ));
                                }
                                Err(error) => return Err(error.into()),
                            }
                        }
                        Err(create_error) => return Err(create_error.into()),
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

fn private_builder() -> fs::DirBuilder {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder
}

#[cfg(unix)]
fn open_reference_folder_with(folder: &Path, between: &mut dyn FnMut()) -> Result<File, Failure> {
    use rustix::fs::{Mode, OFlags};
    use std::os::unix::fs::MetadataExt;
    let refused = || Failure::new(Cause::Refused, "store folder refused");
    fs::create_dir_all(folder.parent().ok_or_else(refused)?)?;
    match private_builder().create(folder) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        result => result?,
    }
    let fd = rustix::fs::open(
        folder,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| refused())?;
    let dir = File::from(fd);
    let meta = dir.metadata()?;
    if !meta.is_dir() || meta.uid() != path::uid() {
        return Err(refused());
    }
    between();
    if meta.mode() & 0o077 != 0 {
        rustix::fs::fchmod(&dir, Mode::from_raw_mode(0o700)).map_err(io::Error::from)?;
    }
    Ok(dir)
}

#[cfg(unix)]
fn reference_folder(folder: &Path) -> Result<File, Failure> {
    open_reference_folder_with(folder, &mut || {})
}

#[cfg(windows)]
fn reference_folder(folder: &Path) -> Result<(), Failure> {
    let refused = || Failure::new(Cause::Refused, "store folder refused");
    ensure_directory(folder)?;
    let meta = fs::symlink_metadata(folder)?;
    if !meta.is_dir() || meta.file_type().is_symlink() || windows_reparse_point(&meta) {
        return Err(refused());
    }
    Ok(())
}

#[cfg(windows)]
fn windows_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn sync_directory(path: &Path) -> Result<(), Failure> {
    #[cfg(unix)]
    open_folder(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(all(test, unix))]
pub(crate) mod forked_child {
    use std::{
        io::{PipeWriter, Read, Write},
        os::{fd::AsRawFd, unix::process::CommandExt},
        process::{Command, ExitStatus},
        sync::mpsc,
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    const CAP: Duration = Duration::from_secs(20);

    pub(crate) struct HeldBeforeExec {
        let_exec: PipeWriter,
        child: Option<JoinHandle<std::io::Result<ExitStatus>>>,
    }

    impl HeldBeforeExec {
        #[allow(unsafe_code)]
        pub(crate) fn fork() -> Self {
            let (mut forked, mut tell_forked) = std::io::pipe().expect("fork signal pipe");
            let (mut may_exec, let_exec) = std::io::pipe().expect("exec gate pipe");
            let parents_end = let_exec.as_raw_fd();
            let mut held = Self {
                let_exec,
                child: None,
            };
            held.child = Some(thread::spawn(move || {
                let mut command = Command::new("true");
                unsafe {
                    command.pre_exec(move || {
                        libc::close(parents_end);
                        tell_forked.write_all(b"f")?;
                        may_exec.read_exact(&mut [0u8; 1])
                    });
                }
                command.status()
            }));
            let (seen, forked_seen) = mpsc::channel();
            thread::spawn(move || {
                let _ = seen.send(forked.read_exact(&mut [0u8; 1]).map_err(|e| e.kind()));
            });
            match forked_seen.recv_timeout(CAP) {
                Ok(Ok(())) => held,
                other => panic!("no child was forked within {CAP:?}: {other:?}"),
            }
        }

        pub(crate) fn exec(mut self) {
            self.release_and_reap().expect("finish the forked child");
        }

        fn release_and_reap(&mut self) -> Result<(), String> {
            let child = self.child.take().expect("forked child");
            let released = self.let_exec.write_all(b"g");
            let deadline = Instant::now() + CAP;
            while !child.is_finished() {
                if Instant::now() >= deadline {
                    return Err(format!("the forked child was not reaped within {CAP:?}"));
                }
                thread::sleep(Duration::from_millis(5));
            }
            let status = child
                .join()
                .map_err(|_| "the fork thread panicked".to_owned())?
                .map_err(|error| format!("could not run and reap the forked child: {error}"))?;
            released.map_err(|error| format!("could not release the forked child: {error}"))?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("the forked child exited with {status}"))
            }
        }
    }

    impl Drop for HeldBeforeExec {
        fn drop(&mut self) {
            if self.child.is_some()
                && let Err(error) = self.release_and_reap()
            {
                if thread::panicking() {
                    eprintln!("{error}");
                } else {
                    panic!("{error}");
                }
            }
        }
    }
}

fn safe_dir_component(component: &str) -> bool {
    !component.is_empty()
        && component != "."
        && component != ".."
        && !component.contains('/')
        && !component.contains('\\')
        && !component.contains('\0')
}

fn is_real_dir(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    if windows_reparse_point(meta) {
        return false;
    }
    meta.is_dir() && !meta.file_type().is_symlink()
}

/// Atomically install a staged private subdirectory into `store/<name>`, recovering any
/// crash-left `.retired-<name>` directory, rolling back on rename failure, and setting
/// private owner-only permissions on Unix. On Windows there are no POSIX `0700`/`0600`
/// mode bits; NTFS directory ACL inheritance governs permissions while reparse points
/// and junctions are refused before any rename.
pub fn swap_staged_dir(
    store: &Path,
    staging: &str,
    name: &str,
    private_files: &[&str],
) -> Result<(), Failure> {
    swap_staged_dir_with(store, staging, name, private_files, &mut || {})
}

fn swap_staged_dir_with(
    store: &Path,
    staging: &str,
    name: &str,
    private_files: &[&str],
    before_install: &mut dyn FnMut(),
) -> Result<(), Failure> {
    if !store.is_absolute()
        || !safe_dir_component(staging)
        || !safe_dir_component(name)
        || staging == name
    {
        return Err(Failure::new(
            Cause::Refused,
            "invalid staged directory name",
        ));
    }
    let store_meta = fs::symlink_metadata(store)?;
    if !is_real_dir(&store_meta) {
        return Err(Failure::new(Cause::Refused, "invalid store directory"));
    }
    let staging_dir = store.join(staging);
    let stage_meta = fs::symlink_metadata(&staging_dir)?;
    if !is_real_dir(&stage_meta) {
        return Err(Failure::new(Cause::Refused, "invalid staged directory"));
    }
    let final_dir = store.join(name);
    let retired = store.join(format!(".retired-{name}"));
    if let Ok(meta) = fs::symlink_metadata(&retired) {
        if !is_real_dir(&meta) {
            return Err(Failure::new(Cause::Refused, "invalid retired directory"));
        }
        if final_dir.exists() {
            let _ = fs::remove_dir_all(&retired);
        } else {
            let _ = fs::rename(&retired, &final_dir);
        }
    }
    let had_final = match fs::symlink_metadata(&final_dir) {
        Ok(meta) => {
            if !is_real_dir(&meta) {
                return Err(Failure::new(Cause::Refused, "invalid target directory"));
            }
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    if had_final && fs::rename(&final_dir, &retired).is_err() {
        return Err(Failure::new(
            Cause::NotWritable,
            "staged directory swap failed",
        ));
    }
    before_install();
    if fs::rename(&staging_dir, &final_dir).is_err() {
        if had_final {
            let _ = fs::rename(&retired, &final_dir);
        }
        return Err(Failure::new(
            Cause::NotWritable,
            "staged directory swap failed",
        ));
    }
    if had_final {
        let _ = fs::remove_dir_all(&retired);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(store, fs::Permissions::from_mode(0o700));
        let _ = fs::set_permissions(&final_dir, fs::Permissions::from_mode(0o700));
        for file in private_files {
            if safe_dir_component(file) {
                let _ =
                    fs::set_permissions(final_dir.join(file), fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = private_files;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_dropped_file_lease_is_free_while_a_forked_child_still_holds_its_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lease.lock");
        let lease = try_lock_file(&path).unwrap();
        let child = forked_child::HeldBeforeExec::fork();
        drop(lease);
        let next = try_lock_file(&path)
            .map(drop)
            .map_err(|failure| failure.cause);
        child.exec();
        assert_eq!(
            next,
            Ok(()),
            "a child forked under the lease and not yet started kept the lock"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dropped_writer_lease_is_free_while_a_child_keeps_the_inherited_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("writer.lock");
        let lease = WriterLease::try_take(&path).unwrap();
        let child = forked_child::HeldBeforeExec::fork();
        drop(lease);
        let next = WriterLease::try_take(&path)
            .map(drop)
            .map_err(|failure| failure.cause);
        assert_eq!(
            next,
            Ok(()),
            "a child holding the inherited lock handle kept the dropped writer lease"
        );
        child.exec();
    }

    fn store(root: &Path, parents: Parents, lease: Lease) -> OwnedStore {
        OwnedStore::open(root, Path::new("d/state.json"), 64, parents, lease).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_private_directory_creation_accepts_the_winner() {
        for round in 0..100 {
            let dir = tempfile::tempdir().unwrap();
            let target = fs::canonicalize(dir.path()).unwrap().join("nested/deep");
            let ready = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (sender, receiver) = std::sync::mpsc::channel();
            let mut threads = Vec::new();
            for _ in 0..8 {
                let ready = ready.clone();
                let open = open.clone();
                let sender = sender.clone();
                let target = target.clone();
                threads.push(std::thread::spawn(move || {
                    ready.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                    while !open.load(std::sync::atomic::Ordering::SeqCst) {
                        if std::time::Instant::now() >= deadline {
                            sender
                                .send(Err(format!("round {round} start gate timed out")))
                                .unwrap();
                            return;
                        }
                        std::thread::yield_now();
                    }
                    let result =
                        ensure_directory(&target).map_err(|failure| format!("{:?}", failure.cause));
                    sender.send(result).unwrap();
                }));
            }
            drop(sender);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while ready.load(std::sync::atomic::Ordering::SeqCst) < 8 {
                assert!(
                    std::time::Instant::now() < deadline,
                    "round {round} start gate timed out"
                );
                std::thread::yield_now();
            }
            open.store(true, std::sync::atomic::Ordering::SeqCst);
            let mut results = Vec::new();
            for _ in 0..8 {
                results.push(
                    receiver
                        .recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap_or_else(|_| panic!("round {round} result timed out")),
                );
            }
            let mut joins = Vec::new();
            for thread in threads {
                joins.push(thread.join());
            }
            for joined in joins {
                assert!(joined.is_ok(), "round {round} thread panicked");
            }
            for result in results {
                assert_eq!(result, Ok(()), "round {round}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn private_directory_creation_refuses_a_file_at_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir(root.join("nested")).unwrap();
        let target = root.join("nested/deep");
        fs::write(&target, b"not a directory").unwrap();
        assert_eq!(ensure_directory(&target).unwrap_err().cause, Cause::Refused);
    }

    #[test]
    fn try_lock_file_is_busy_while_held_and_free_after_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("capture.lock");
        let held = try_lock_file(&path).unwrap();
        assert_eq!(try_lock_file(&path).unwrap_err().cause, Cause::Busy);
        let _other = try_lock_file(&dir.path().join("other.lock")).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        drop(held);
        let _again = try_lock_file(&path).unwrap();
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_write_interrupted_before_its_rename_keeps_the_committed_file() {
        for (parents, lease, lock) in [
            (Parents::Private, Lease::File, true),
            (Parents::Reference, Lease::Folder, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let store = store(&root, parents, lease);
            store.write(b"committed").unwrap();
            for at in [Step::Staged, Step::Written, Step::Synced] {
                let result = store.write_staged(
                    |out| out.write_all(b"replacement"),
                    &mut |now| {
                        if now == at {
                            Err(io::Error::other("interrupted"))
                        } else {
                            Ok(())
                        }
                    },
                    false,
                );
                assert!(result.is_err(), "{at:?}");
                assert_eq!(store.read().unwrap(), b"committed", "{at:?}");
                let mut expected = vec!["state.json".to_owned()];
                if lock {
                    expected.push("state.json.lock".to_owned());
                } else {
                    #[cfg(windows)]
                    expected.push(".writer.lock".to_owned());
                }
                expected.sort();
                assert_eq!(names(&root.join("d")), expected, "{at:?}");
            }
            let result = store.write_staged(
                |out| out.write_all(b"renamed"),
                &mut |now| {
                    if now == Step::Renamed {
                        Err(io::Error::other("interrupted"))
                    } else {
                        Ok(())
                    }
                },
                false,
            );
            assert!(result.is_err());
            assert_eq!(store.read().unwrap(), b"renamed");
        }
    }

    #[cfg(unix)]
    #[test]
    fn reference_folders_follow_the_python_helper() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("home/.ccs");
        let file = Path::new("account-usage/keys/zai-12345678.json");
        let store = OwnedStore::open(&root, file, 4096, Parents::Reference, Lease::Folder).unwrap();
        store.write(b"{}").unwrap();
        let keys = root.join("account-usage/keys");
        assert_eq!(fs::metadata(&keys).unwrap().mode() & 0o777, 0o700);
        assert_eq!(
            fs::metadata(keys.join("zai-12345678.json")).unwrap().mode() & 0o777,
            0o600
        );
        let parent = fs::metadata(root.join("account-usage")).unwrap().mode() & 0o777;
        let probe = dir.path().join("probe");
        fs::create_dir(&probe).unwrap();
        assert_eq!(parent, fs::metadata(&probe).unwrap().mode() & 0o777);
        assert_eq!(names(&keys), vec!["zai-12345678.json".to_owned()]);
        let busy = OwnedStore::open(&root, file, 4096, Parents::Reference, Lease::Folder);
        assert_eq!(busy.unwrap_err().cause, Cause::Busy);
        drop(store);
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o755)).unwrap();
        drop(OwnedStore::open(&root, file, 4096, Parents::Reference, Lease::Folder).unwrap());
        assert_eq!(fs::metadata(&keys).unwrap().mode() & 0o777, 0o700);
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_file(keys.join("zai-12345678.json")).unwrap();
        fs::remove_dir(&keys).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &keys).unwrap();
        assert!(reference_folder(&keys).is_err());
        assert!(OwnedStore::open(&root, file, 4096, Parents::Reference, Lease::Folder).is_err());
        assert!(names(&elsewhere).is_empty());
        assert_eq!(fs::metadata(&elsewhere).unwrap().mode() & 0o777, 0o755);
    }

    #[test]
    fn a_hard_linked_cache_file_is_refused_and_only_one_name_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let store = store(&root, Parents::Private, Lease::File);
        store.write_private_cache(b"{}").unwrap();
        let file = store.path().to_path_buf();
        assert_eq!(link_count(&file), Some(1));
        let link = root.join("d/cache-link.json");
        fs::hard_link(&file, &link).unwrap();
        assert_eq!(link_count(&file), Some(2));
        assert!(store.write_private_cache(b"{\"two\":1}").is_err());
        fs::remove_file(&link).unwrap();
        assert!(store.write_private_cache(b"{\"again\":1}").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn reference_folder_tightens_through_the_open_handle_not_a_swapped_link() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("account-usage/keys");
        fs::create_dir_all(&keys).unwrap();
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o755)).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755)).unwrap();
        let moved = dir.path().join("keys-moved");
        let dir_fd = open_reference_folder_with(&keys, &mut || {
            let _ = fs::rename(&keys, &moved);
            let _ = symlink(&elsewhere, &keys);
        })
        .unwrap();
        assert_eq!(
            fs::symlink_metadata(&elsewhere).unwrap().mode() & 0o777,
            0o755
        );
        assert_eq!(dir_fd.metadata().unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::symlink_metadata(&moved).unwrap().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn leased_folder_writes_through_the_leased_descriptor_after_path_swap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = Path::new("account-usage/keys/zai-12345678.json");
        let store = OwnedStore::open(&root, file, 4096, Parents::Reference, Lease::Folder).unwrap();
        store.write(b"first").unwrap();
        let keys = root.join("account-usage/keys");
        let moved = root.join("account-usage/keys-leased");
        fs::rename(&keys, &moved).unwrap();
        fs::create_dir(&keys).unwrap();
        store.write(b"second").unwrap();
        assert_eq!(
            fs::read(moved.join("zai-12345678.json")).unwrap(),
            b"second"
        );
        assert_eq!(store.read().unwrap(), b"second");
        assert!(names(&keys).is_empty());
        store.remove().unwrap();
        assert!(!moved.join("zai-12345678.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn append_answer_writes_through_the_leased_descriptor_after_path_swap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let store = OwnedStore::open(
            &root,
            Path::new("d/answers.jsonl"),
            4096,
            Parents::Private,
            Lease::File,
        )
        .unwrap();
        store.append_answer(b"first\n", b"").unwrap();
        let d = root.join("d");
        let moved = root.join("d-leased");
        fs::rename(&d, &moved).unwrap();
        fs::create_dir(&d).unwrap();
        store.append_answer(b"second\n", b"").unwrap();
        assert_eq!(
            fs::read(moved.join("answers.jsonl")).unwrap(),
            b"first\nsecond\n"
        );
        assert!(!d.join("answers.jsonl").exists());
    }

    #[cfg(unix)]
    #[test]
    fn trash_moves_the_leased_file_through_the_leased_descriptor_after_path_swap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let store = OwnedStore::open(
            &root,
            Path::new("d/state.json"),
            4096,
            Parents::Private,
            Lease::File,
        )
        .unwrap();
        store.write(b"leased-original").unwrap();
        let d = root.join("d");
        let moved = root.join("d-leased");
        fs::rename(&d, &moved).unwrap();
        fs::create_dir(&d).unwrap();
        fs::write(d.join("state.json"), b"unleased-decoy").unwrap();
        let returned = store.trash().unwrap();
        assert!(!moved.join("state.json").exists());
        assert_eq!(fs::read(d.join("state.json")).unwrap(), b"unleased-decoy");
        assert!(!d.join(".trash").exists());
        let slot = returned
            .parent()
            .and_then(Path::file_name)
            .expect("trash slot name");
        let actual = moved.join(".trash").join(slot).join("state.json");
        assert_eq!(fs::read(&actual).unwrap(), b"leased-original");
    }

    #[cfg(unix)]
    #[test]
    fn clean_settings_temporaries_unlinks_through_the_leased_descriptor_after_path_swap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let store = OwnedStore::open(
            &root,
            Path::new("d/settings.json"),
            4096,
            Parents::Private,
            Lease::File,
        )
        .unwrap();
        let d = root.join("d");
        fs::write(d.join("settings.json.1.tmp"), b"leased-tmp").unwrap();
        let moved = root.join("d-leased");
        fs::rename(&d, &moved).unwrap();
        fs::create_dir(&d).unwrap();
        fs::write(d.join("settings.json.2.tmp"), b"unleased-tmp").unwrap();
        store.clean_settings_temporaries();
        assert!(!moved.join("settings.json.1.tmp").exists());
        assert!(d.join("settings.json.2.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_directory_open_pins_ancestors_against_swap() {
        use std::os::unix::fs::{MetadataExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mid = root.join("mid");
        fs::create_dir(&mid).unwrap();
        let attacker = root.join("attacker");
        fs::create_dir(&attacker).unwrap();
        let moved = root.join("mid-moved");
        let target = mid.join("child/leaf");
        let mid_depth = mid.components().count() - 1;
        let opened = open_private_directory_with(&target, true, &mut |index| {
            if index == mid_depth {
                let _ = fs::rename(&mid, &moved);
                let _ = symlink(&attacker, &mid);
            }
        })
        .unwrap();
        assert!(
            !attacker.join("child").exists(),
            "ancestor swap must not redirect directory creation into attacker"
        );
        let expected_leaf = moved.join("child/leaf");
        assert!(expected_leaf.is_dir());
        assert_eq!(
            opened.metadata().unwrap().ino(),
            fs::symlink_metadata(&expected_leaf).unwrap().ino()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_folder_lease_fsync_and_search_capable_paths_work() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        assert!(read::search_capable());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let keys = root.join("account-usage/keys");
        fs::create_dir_all(&keys).unwrap();
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o755)).unwrap();

        let store =
            registry::claim_as_agent("account-keys", &root, Some("zai-12345678.json")).unwrap();
        assert_eq!(fs::symlink_metadata(&keys).unwrap().mode() & 0o777, 0o700);
        store.write(b"{\"macos\":1}").unwrap();
        store.dir().sync_all().unwrap();
        assert_eq!(store.read().unwrap(), b"{\"macos\":1}");
        assert_eq!(names(&keys), vec!["zai-12345678.json".to_owned()]);
        assert_eq!(
            registry::claim_as_agent("account-keys", &root, Some("zai-87654321.json"))
                .unwrap_err()
                .cause,
            Cause::Busy
        );
        drop(store);

        let sync_target = root.join("private-dir");
        let dir_handle = open_private_directory(&sync_target).unwrap();
        dir_handle.sync_all().unwrap();
        assert_eq!(
            fs::symlink_metadata(&sync_target).unwrap().mode() & 0o777,
            0o700
        );

        let alias = root.join("alias");
        symlink(&sync_target, &alias).unwrap();
        assert_eq!(
            open_private_directory(&alias.join("child"))
                .unwrap_err()
                .cause,
            Cause::Refused
        );
    }

    #[test]
    fn account_keys_folder_lease_and_private_writes_qualify_cross_platform() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let store =
            registry::claim_as_agent("account-keys", &root, Some("zai-12345678.json")).unwrap();
        store.write(b"{\"key\":\"fixture\"}").unwrap();
        let busy = registry::claim_as_agent("account-keys", &root, Some("zai-87654321.json"));
        assert_eq!(busy.unwrap_err().cause, Cause::Busy);
        let written = root.join("account-usage/keys/zai-12345678.json");
        let policy = ReadPolicy::capped(4096)
            .mode(read::Mode::OwnerOnly)
            .ancestors(read::Ancestors::NoLinkBelow(&root));
        assert!(matches!(
            read::read(&written, &policy),
            Read::Bytes(ref bytes, _) if bytes == b"{\"key\":\"fixture\"}"
        ));
        drop(store);
        let again =
            registry::claim_as_agent("account-keys", &root, Some("zai-12345678.json")).unwrap();
        assert_eq!(again.read().unwrap(), b"{\"key\":\"fixture\"}");

        let obs = OwnedStore::open(
            &root,
            Path::new("cache/obs-a.json"),
            4096,
            Parents::Private,
            Lease::Folder,
        )
        .unwrap();
        obs.write_private_cache(b"{\"ok\":true}").unwrap();
        assert!(matches!(
            read::read(obs.path(), &policy),
            Read::Bytes(ref bytes, _) if bytes == b"{\"ok\":true}"
        ));
        obs.clear_private_cache().unwrap();
        assert!(!obs.path().exists());
    }

    #[cfg(windows)]
    fn junction_to(base: &Path, name: &str) -> PathBuf {
        let target = base.join(format!("{name}-target"));
        let junction = base.join(name);
        fs::create_dir(&target).unwrap();
        let created = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output()
            .unwrap();
        assert!(
            created.status.success(),
            "create a fixture directory junction"
        );
        junction
    }

    #[cfg(windows)]
    const SETTINGS_TOKEN: &str = "sk-ant-oat01-TESTONLY-not-a-real-token-0000000000";

    #[cfg(windows)]
    #[test]
    fn deep69_l3_a_windows_settings_write_is_owner_only_and_reads_back() {
        use crate::claude_settings::{self, Inspection};
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        let profile = home.join("profile");
        fs::create_dir(&profile).unwrap();
        let fingerprint =
            claude_settings::write_token(&home, &profile, SETTINGS_TOKEN, |_| Ok(())).unwrap();
        let written = File::open(profile.join(claude_settings::FILE_NAME)).unwrap();
        let admitted = match windows_acl::admit_owner_only(&written) {
            Ok(()) => "owner-only",
            Err(Read::Foreign) => "another owner",
            Err(Read::BadMode) => "a grant beyond the owner",
            Err(_) => "unreadable descriptor",
        };
        assert_eq!(admitted, "owner-only");
        drop(written);
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Token(fingerprint)
        );
        assert!(claude_settings::remove_token(&home, &profile, |_| Ok(())).unwrap());
        let leftovers: Vec<_> = fs::read_dir(&profile)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[cfg(windows)]
    #[test]
    fn deep69_l3_a_windows_settings_write_refuses_a_junction() {
        use crate::claude_settings;
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        let junction = junction_to(&home, "profile");
        let refused =
            claude_settings::write_token(&home, &junction, SETTINGS_TOKEN, |_| Ok(())).unwrap_err();
        assert_eq!(refused.detail.as_str(), claude_settings::UNSAFE_ERROR);
        assert!(!home.join("profile-target").join("settings.json").exists());
    }

    #[test]
    fn swap_staged_dir_installs_replaces_and_recovers_retired() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = fs::canonicalize(dir.path())
            .expect("canonicalize")
            .join("own");
        fs::create_dir_all(store.join(".staging-a")).expect("stage a");
        fs::write(store.join(".staging-a/.claude.json"), b"v1").expect("write v1");
        swap_staged_dir(&store, ".staging-a", "acct", &[".claude.json"]).expect("install v1");
        assert_eq!(
            fs::read(store.join("acct/.claude.json")).expect("read v1"),
            b"v1"
        );
        assert!(!store.join(".staging-a").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&store)
                    .expect("store meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(store.join("acct"))
                    .expect("acct meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(store.join("acct/.claude.json"))
                    .expect("file meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }

        fs::create_dir_all(store.join(".retired-acct")).expect("retired");
        fs::write(store.join(".retired-acct/.claude.json"), b"stale").expect("write stale");
        fs::create_dir_all(store.join(".staging-b")).expect("stage b");
        fs::write(store.join(".staging-b/.claude.json"), b"v2").expect("write v2");
        swap_staged_dir(&store, ".staging-b", "acct", &[".claude.json"]).expect("replace v2");
        assert_eq!(
            fs::read(store.join("acct/.claude.json")).expect("read v2"),
            b"v2"
        );
        assert!(!store.join(".retired-acct").exists());

        fs::create_dir_all(store.join(".staging-c")).expect("stage c");
        fs::write(store.join(".staging-c/.claude.json"), b"v3").expect("write v3");
        let stage_c = store.join(".staging-c");
        let rollback =
            swap_staged_dir_with(&store, ".staging-c", "acct", &[".claude.json"], &mut || {
                fs::remove_dir_all(&stage_c).expect("remove stage before second rename");
            })
            .expect_err("missing stage after retire must fail and roll back");
        assert_eq!(rollback.cause, Cause::NotWritable);
        assert_eq!(
            fs::read(store.join("acct/.claude.json")).expect("rolled back v2"),
            b"v2"
        );
        assert!(!store.join(".retired-acct").exists());

        fs::rename(store.join("acct"), store.join(".retired-acct")).expect("simulate crash");
        assert!(!store.join("acct").exists());
        fs::create_dir_all(store.join(".staging-d")).expect("stage d");
        fs::write(store.join(".staging-d/.claude.json"), b"v4").expect("write v4");
        let stage_d = store.join(".staging-d");
        let crashed_rollback =
            swap_staged_dir_with(&store, ".staging-d", "acct", &[".claude.json"], &mut || {
                fs::remove_dir_all(&stage_d).expect("drop stage d");
            })
            .expect_err("crash recovery plus second-rename failure must restore recovered login");
        assert_eq!(crashed_rollback.cause, Cause::NotWritable);
        assert_eq!(
            fs::read(store.join("acct/.claude.json")).expect("crash-recovered v2"),
            b"v2"
        );
        assert!(!store.join(".retired-acct").exists());

        assert!(swap_staged_dir(&store, "../escape", "acct", &[]).is_err());
        assert!(swap_staged_dir(&store, ".staging-b", "a/b", &[]).is_err());
        assert!(swap_staged_dir(&store, "acct", "acct", &[]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn swap_staged_dir_refuses_a_junction() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = fs::canonicalize(dir.path()).expect("canonicalize");
        let store_junction = junction_to(&base, "own");
        fs::create_dir_all(base.join("own-target/.staging-a")).expect("stage");
        let err = swap_staged_dir(&store_junction, ".staging-a", "acct", &[])
            .expect_err("junction store must be refused");
        assert_eq!(err.cause, Cause::Refused);
        assert!(!base.join("own-target/acct").exists());

        let store = base.join("real-own");
        fs::create_dir_all(&store).expect("real store");
        let _stage_junction = junction_to(&store, ".staging-link");
        let err = swap_staged_dir(&store, ".staging-link", "acct", &[])
            .expect_err("junction staging must be refused");
        assert_eq!(err.cause, Cause::Refused);
        assert!(!store.join("acct").exists());
    }

    #[cfg(windows)]
    #[test]
    fn deep69_l3_a_windows_folder_lease_refuses_a_junction() {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let junction = junction_to(&base, "store");
        assert!(open_folder(&junction).is_err());
        assert!(!base.join("store-target").join(".writer.lock").exists());
        assert!(open_folder(&base).is_ok());
    }
}
