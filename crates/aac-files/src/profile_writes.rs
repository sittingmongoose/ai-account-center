//! Provider files whose existing transaction lock also coordinates the TypeScript fallback.
use super::{read_bounded, require_absolute, sync_directory};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, SystemTime};

/// Upper bound for individual private provider inputs.
pub const MAX_PROFILE_BYTES: usize = 1024 * 1024;

fn refused() -> io::Error {
    io::Error::other("provider file write refused")
}

pub(crate) fn owned_directory(dir: &Path) -> io::Result<()> {
    open_owned_dir(dir).map(|_| ())
}

/// Return lowercase hexadecimal text for `byte_len` random bytes.
pub fn random_hex(byte_len: usize) -> io::Result<String> {
    let mut bytes = vec![0u8; byte_len];
    getrandom::fill(&mut bytes).map_err(|_| refused())?;
    let mut out = String::with_capacity(byte_len.saturating_mul(2));
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

pub(crate) fn random_hex_16() -> io::Result<String> {
    random_hex(8)
}

pub(crate) fn open_owned_dir(dir: &Path) -> io::Result<File> {
    require_absolute(dir).map_err(|_| refused())?;
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        let fd = rustix::fs::open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        let file = File::from(fd);
        let meta = file.metadata()?;
        if !meta.is_dir()
            || super::path::foreign(&meta)
            || meta.mode() & 0o002 != 0
            || !is_this_directory(dir)?
        {
            return Err(refused());
        }
        Ok(file)
    }
    #[cfg(windows)]
    {
        let file = super::windows_acl::open_dir(dir)?;
        if !is_this_directory(dir)? {
            return Err(refused());
        }
        Ok(file)
    }
}

pub(crate) fn open_owned_child_dir(
    parent: &File,
    name: impl AsRef<OsStr>,
    private: bool,
) -> io::Result<File> {
    let name = name.as_ref();
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        let fd = rustix::fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        let file = File::from(fd);
        let meta = file.metadata()?;
        let forbidden = if private { 0o077 } else { 0o002 };
        if !meta.is_dir() || super::path::foreign(&meta) || meta.mode() & forbidden != 0 {
            return Err(refused());
        }
        Ok(file)
    }
    #[cfg(windows)]
    {
        let _ = private;
        super::windows_acl::open_dir_at(parent, name)
    }
}

pub(crate) fn create_private_dir_at(parent: &File, name: impl AsRef<OsStr>) -> io::Result<File> {
    create_private_dir_at_with(parent, name.as_ref(), &mut || {})
}

pub(crate) fn create_private_dir_at_with(
    parent: &File,
    name: impl AsRef<OsStr>,
    between: &mut dyn FnMut(),
) -> io::Result<File> {
    let name = name.as_ref();
    #[cfg(unix)]
    {
        use rustix::fs::{AtFlags, Mode, OFlags};
        rustix::fs::mkdirat(parent, name, Mode::from_raw_mode(0o700)).map_err(io::Error::from)?;
        let opened = rustix::fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from);
        let dir = match opened {
            Ok(fd) => File::from(fd),
            Err(error) => {
                let _ = rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR);
                return Err(error);
            }
        };
        between();
        if let Err(error) = rustix::fs::fchmod(&dir, Mode::from_raw_mode(0o700))
            .map_err(io::Error::from)
            .and_then(|()| {
                let meta = dir.metadata()?;
                if !meta.is_dir() || super::path::foreign(&meta) || meta.mode() & 0o777 != 0o700 {
                    return Err(refused());
                }
                Ok(())
            })
        {
            let _ = rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR);
            return Err(error);
        }
        Ok(dir)
    }
    #[cfg(windows)]
    {
        let dir = super::windows_acl::create_owner_only_dir_at(parent, name)?;
        between();
        Ok(dir)
    }
}

pub(crate) fn ensure_owned_child_dir(
    parent: &File,
    name: impl AsRef<OsStr>,
    private: bool,
) -> io::Result<File> {
    let name = name.as_ref();
    match create_private_dir_at(parent, name) {
        Ok(dir) => Ok(dir),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            open_owned_child_dir(parent, name, private)
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn create_file_at_with(
    parent: &File,
    name: impl AsRef<OsStr>,
    mode: u32,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<File> {
    let name = name.as_ref();
    #[cfg(unix)]
    {
        use rustix::fs::{AtFlags, OFlags};
        struct UnlinkOnDrop<'a> {
            parent: &'a File,
            name: &'a OsStr,
            armed: bool,
        }
        impl Drop for UnlinkOnDrop<'_> {
            fn drop(&mut self) {
                if self.armed {
                    let _ = rustix::fs::unlinkat(self.parent, self.name, AtFlags::empty());
                }
            }
        }
        let fd = rustix::fs::openat(
            parent,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            super::file_mode(mode),
        )
        .map_err(io::Error::from)?;
        let mut guard = UnlinkOnDrop {
            parent,
            name,
            armed: true,
        };
        let mut file = File::from(fd);
        rustix::fs::fchmod(&file, super::file_mode(mode)).map_err(io::Error::from)?;
        write(&mut file)?;
        file.sync_all()?;
        guard.armed = false;
        Ok(file)
    }
    #[cfg(windows)]
    {
        let _ = mode;
        struct DeleteOnDrop(Option<File>);
        impl Drop for DeleteOnDrop {
            fn drop(&mut self) {
                if let Some(file) = self.0.take() {
                    let _ = super::windows_acl::mark_delete_on_close(&file);
                    drop(file);
                }
            }
        }
        let mut guard = DeleteOnDrop(Some(super::windows_acl::create_owner_only_file_at(
            parent, name,
        )?));
        let file = guard.0.as_mut().ok_or_else(refused)?;
        write(file)?;
        file.sync_all()?;
        guard.0.take().ok_or_else(refused)
    }
}

pub(crate) fn create_file_at(
    parent: &File,
    name: impl AsRef<OsStr>,
    content: &[u8],
    mode: u32,
) -> io::Result<File> {
    create_file_at_with(parent, name, mode, |file| file.write_all(content))
}

fn is_this_directory(dir: &Path) -> io::Result<bool> {
    let canonical = fs::canonicalize(dir)?;
    if canonical == dir {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let spelled = super::windows_acl::long_spelling(dir).unwrap_or_else(|| dir.to_path_buf());
        if canonical == spelled {
            return Ok(true);
        }
        let wide: Vec<u16> = spelled.as_os_str().encode_wide().collect();
        let verbatim: Vec<u16> = if wide.starts_with(&[u16::from(b'\\'), u16::from(b'\\')]) {
            r"\\?\UNC\"
                .encode_utf16()
                .chain(wide.into_iter().skip(2))
                .collect()
        } else {
            r"\\?\".encode_utf16().chain(wide).collect()
        };
        if canonical == Path::new(&OsString::from_wide(&verbatim)) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn open_leaf(path: &Path, directory: bool) -> io::Result<File> {
    open_leaf_for_use(path, directory, false)
}

fn open_leaf_for_use(path: &Path, directory: bool, heartbeat: bool) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        let _ = heartbeat;
        options.custom_flags(
            libc::O_NOFOLLOW | libc::O_NONBLOCK | if directory { libc::O_DIRECTORY } else { 0 },
        );
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::GENERIC_READ;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_WRITE_ATTRIBUTES,
        };
        if heartbeat {
            options.access_mode(GENERIC_READ | FILE_WRITE_ATTRIBUTES);
        }
        options.custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT
                | if directory {
                    FILE_FLAG_BACKUP_SEMANTICS
                } else {
                    0
                },
        );
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if meta.file_type().is_symlink()
        || (if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        })
    {
        return Err(refused());
    }
    Ok(file)
}

#[cfg_attr(windows, allow(unsafe_code))]
pub(crate) fn file_key(file: &File) -> io::Result<(u64, u64, u64)> {
    #[cfg(unix)]
    {
        let meta = file.metadata()?;
        Ok((meta.dev(), meta.ino(), meta.nlink()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info: BY_HANDLE_FILE_INFORMATION = Default::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((
            u64::from(info.dwVolumeSerialNumber),
            u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
            u64::from(info.nNumberOfLinks),
        ))
    }
}

fn matches_named(file: &File, path: &Path, directory: bool) -> io::Result<bool> {
    let (volume, id, _) = file_key(file)?;
    let (named_volume, named_id, _) = file_key(&open_leaf(path, directory)?)?;
    Ok(volume == named_volume && id == named_id)
}

fn mode_is(meta: &fs::Metadata, mask: u32, value: u32) -> bool {
    #[cfg(unix)]
    {
        meta.mode() & mask == value
    }
    #[cfg(windows)]
    {
        let _ = (meta, mask, value);
        true
    }
}

/// An inherited descriptor of the exact marker created by the existing lock protocol.
pub struct LegacyLease(File);

fn held(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
}

/// Exclusively hold an existing Codex lock name through a short native write.
pub struct CodexLease {
    marker: PathBuf,
    lease: LegacyLease,
    stop: Arc<AtomicBool>,
    heartbeat: Option<std::thread::JoinHandle<()>>,
}

impl CodexLease {
    /// The activation lock shared by dashboard and CLI login writes.
    pub fn activation(home: &Path) -> io::Result<Self> {
        match super::private_builder().create(home) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        crate::wait_while(Duration::from_secs(10), held, || Self::try_activation(home))
    }

    /// Prefer an active dashboard transaction to a background renewal.
    pub fn try_activation(home: &Path) -> io::Result<Self> {
        let home = home.canonicalize()?;
        owned_directory(&home)?;
        Self::claim(
            home.join(".ccs-activation.lock"),
            Duration::from_secs(120),
            Duration::from_secs(5),
        )
    }

    /// The proper-lockfile path used for codex-profiles.yaml.
    pub fn registry(root: &Path) -> io::Result<Self> {
        owned_directory(root)?;
        let mut marker = root.as_os_str().to_os_string();
        marker.push(".lock");
        let marker = PathBuf::from(marker);
        crate::wait_while(crate::BUSY_WAIT, held, || {
            Self::claim(
                marker.clone(),
                Duration::from_secs(10),
                Duration::from_secs(5),
            )
        })
    }

    fn claim(marker: PathBuf, stale: Duration, update: Duration) -> io::Result<Self> {
        match super::private_builder().create(&marker) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                owned_directory(&marker)?;
                let held = open_leaf(&marker, true)?;
                let modified = held.metadata()?.modified()?;
                if !modified.elapsed().is_ok_and(|age| age > stale)
                    || !matches_named(&held, &marker, true)?
                    || held.metadata()?.modified()? != modified
                {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, error));
                }
                fs::remove_dir(&marker)?;
                super::private_builder()
                    .create(&marker)
                    .map_err(|error| match error.kind() {
                        io::ErrorKind::AlreadyExists => {
                            io::Error::new(io::ErrorKind::WouldBlock, error)
                        }
                        _ => error,
                    })?;
            }
            Err(error) => return Err(error),
        }
        let directory = open_leaf_for_use(&marker, true, true)?;
        let lease = LegacyLease::verify(&marker, directory)?;
        let stop = Arc::new(AtomicBool::new(false));
        let heartbeat = watch_lock(&lease.0, Arc::clone(&stop), update);
        Ok(Self {
            marker,
            lease,
            stop,
            heartbeat,
        })
    }

    /// The descriptor checked by each write while this hold lasts.
    pub fn writer(&self) -> &LegacyLease {
        &self.lease
    }
}

impl Drop for CodexLease {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(heartbeat) = self.heartbeat.take() {
            heartbeat.thread().unpark();
            let _ = heartbeat.join();
        }
        if self.lease.check(&self.marker).is_ok() {
            let _ = fs::remove_dir(&self.marker);
        }
    }
}

fn watch_lock(
    file: &File,
    stop: Arc<AtomicBool>,
    update: Duration,
) -> Option<std::thread::JoinHandle<()>> {
    let file = file.try_clone().ok()?;
    std::thread::Builder::new()
        .name("aac-codex-lock".into())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                std::thread::park_timeout(update);
                if !stop.load(Ordering::Acquire) {
                    let _ = file.set_times(fs::FileTimes::new().set_modified(SystemTime::now()));
                }
            }
        })
        .ok()
}

/// The record the holder of the Antigravity profile lock leaves in it, which lets a later
/// holder tell an abandoned lock from a live one.
pub fn antigravity_holder_record() -> Option<String> {
    let pid = std::process::id();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let started = aac_num::ecma::to_iso_string(i64::try_from(now).ok()?)?;
    let marker = serde_json::json!({
        "pid": pid,
        "startedAt": started,
        "processStart": process_start_ticks(pid),
        "bootId": recorded_boot_id(),
    });
    Some(marker.to_string())
}

/// The start time of process `pid` in clock ticks since boot, where `/proc` tells it.
#[cfg(not(target_os = "macos"))]
pub fn process_start_ticks(pid: u32) -> Option<String> {
    let bytes = read_bounded(Path::new(&format!("/proc/{pid}/stat")), 8192).ok()?;
    let stat = std::str::from_utf8(&bytes).ok()?;
    let start = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
    ((1..=20).contains(&start.len()) && start.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| start.to_owned())
}

/// The start time of the program that has number `pid` on the Mac, from its own process
/// information: whole microseconds since the epoch as one number, which this boot keeps apart for
/// two programs that held one number, and which every reader of a mark takes as digits.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn process_start_ticks(pid: u32) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let received = unsafe {
        libc::proc_pidinfo(
            i32::try_from(pid).ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if received != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    (info.pbi_start_tvsec != 0)
        .then(|| (info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec).to_string())
}

/// One program of this computer: its number, its start time where the system tells it, and the
/// boot it ran in. A number alone names whichever program has it now.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProcessMark {
    /// The process number.
    pub pid: u32,
    /// The start time as this computer tells it: clock ticks since boot where `/proc` tells it,
    /// whole microseconds since the epoch on a Mac.
    pub process_start: Option<String>,
    /// The boot the program ran in, where the system tells it.
    pub boot_id: Option<String>,
}

/// What this computer can say about the program a mark was taken of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whereabouts {
    /// The recorded program, surely: its number, its start time and the boot it ran in.
    TheProgram,
    /// Not that program: it has ended, or another one holds its number now.
    NotTheProgram,
    /// This computer cannot tell: the number has a program, and the record is too old or too
    /// unreadable to name it.
    CannotTell,
}

impl ProcessMark {
    /// The mark of the program that has number `pid` now.
    pub fn of(pid: u32) -> Self {
        Self {
            pid,
            process_start: process_start_ticks(pid),
            boot_id: crate::process::boot_id(),
        }
    }

    /// Which program holds this mark's number now, as far as this computer can say. A record that
    /// carries neither a start time nor a boot names nothing; on a computer that tells them, that
    /// record comes from an earlier version, so it is never the program and never holds a job. On
    /// a computer that tells neither, every record looks like that, and the answer is `CannotTell`.
    /// Ending a group is decided on `TheProgram` alone.
    pub fn whereabouts(&self) -> Whereabouts {
        if !i32::try_from(self.pid).is_ok_and(|pid| pid > 0) || crate::process::is_dead(self.pid) {
            return Whereabouts::NotTheProgram;
        }
        let now = Self::of(self.pid);
        if let (Some(recorded), Some(current)) = (&self.boot_id, &now.boot_id)
            && recorded != current
        {
            return Whereabouts::NotTheProgram;
        }
        let names_something = self.process_start.is_some() || self.boot_id.is_some();
        match (&self.process_start, &now.process_start) {
            (Some(recorded), Some(current)) if recorded == current => Whereabouts::TheProgram,
            (Some(_), Some(_)) => Whereabouts::NotTheProgram,
            _ if names_something => Whereabouts::CannotTell,
            _ if now.process_start.is_none() && now.boot_id.is_none() => Whereabouts::CannotTell,
            _ => Whereabouts::NotTheProgram,
        }
    }
}

/// Whether `value` is a boot id as the lock record writes it.
pub fn boot_id_shape(value: &str) -> bool {
    value.len() == 36
        && value
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// This boot's id as the lock record writes it, where `/proc` tells it.
pub fn recorded_boot_id() -> Option<String> {
    let bytes = read_bounded(Path::new("/proc/sys/kernel/random/boot_id"), 64).ok()?;
    let id = std::str::from_utf8(&bytes).ok()?.trim();
    boot_id_shape(id).then(|| id.to_owned())
}

/// A short maintenance transaction using the provider's existing directory lock.
pub struct AntigravityMaintenanceLease {
    marker: PathBuf,
    lease: Option<LegacyLease>,
    holder: Option<File>,
}

impl AntigravityMaintenanceLease {
    /// Create the private registry directory for a first dashboard sign-in.
    pub fn initialize(root: &Path) -> io::Result<()> {
        let root_dir = open_owned_dir(root)?;
        let _ = ensure_owned_child_dir(&root_dir, "antigravity-profiles", true)?;
        Ok(())
    }

    /// Reserve the same name as the compatibility registry. A present marker
    /// belongs to that transaction and must be left for its recovery path.
    pub fn claim(root: &Path, holder_record: &[u8]) -> io::Result<Self> {
        let root_dir = open_owned_dir(root)?;
        let parent_dir = open_owned_child_dir(&root_dir, "antigravity-profiles", true)?;
        let parent = root.join("antigravity-profiles");
        if holder_record.is_empty() || holder_record.len() > 512 {
            return Err(refused());
        }
        let marker = parent.join(".transaction-lock");
        if lock_entry_exists(&parent_dir, &marker, ".transaction-lock") {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction lock held",
            ));
        }
        let staged = stage_lock_folder_at_with(
            &parent_dir,
            &parent,
            ".transaction-lock.new-",
            holder_record,
            &mut || {},
        )?;
        let (directory, holder) =
            place_lock_folder_at(staged, ".transaction-lock").map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    io::Error::new(io::ErrorKind::WouldBlock, "transaction lock held")
                } else {
                    error
                }
            })?;
        let lease = LegacyLease::verify(&marker, directory)?;
        Ok(Self {
            marker,
            lease: Some(lease),
            holder: Some(holder),
        })
    }

    /// The verified descriptor used by the existing provider writer.
    pub fn writer(&self) -> &LegacyLease {
        self.lease
            .as_ref()
            .expect("the lease is released only in Drop")
    }

    /// Whether `.transaction-lock` exists and is held by a live (non-stale) process.
    /// Returns `Ok(false)` when absent or provably stale, `Ok(true)` when live, or `Err`
    /// if the lock entry is unsafe (e.g. symlink or non-directory).
    pub fn lock_held_live(
        root: &Path,
        now_ms: u64,
        stale_after_ms: u64,
        mut is_stale: impl FnMut(&[u8], u64) -> Option<bool>,
    ) -> io::Result<bool> {
        let marker = root.join("antigravity-profiles").join(".transaction-lock");
        let meta = match fs::symlink_metadata(&marker) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(refused());
        }
        Ok(stale_lock_reason(&marker, now_ms, stale_after_ms, &mut is_stale).is_none())
    }

    /// Acquire `.transaction-lock`, reclaiming a provably abandoned lock via a serialized
    /// `.transaction-lock.takeover` claim folder (`registry.ts:acquireLock`).
    /// Returns `(lease, Some(reason))` when a stale lock was recovered.
    pub fn claim_or_recover(
        root: &Path,
        holder_record: &[u8],
        now_ms: u64,
        stale_after_ms: u64,
        mut is_stale: impl FnMut(&[u8], u64) -> Option<bool>,
    ) -> io::Result<(Self, Option<String>)> {
        match Self::claim(root, holder_record) {
            Ok(lease) => return Ok((lease, None)),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err),
        }
        let root_dir = open_owned_dir(root)?;
        let parent_dir = open_owned_child_dir(&root_dir, "antigravity-profiles", true)?;
        let parent = root.join("antigravity-profiles");
        let marker = parent.join(".transaction-lock");
        let judged = match open_lock_dir_at(&parent_dir, ".transaction-lock") {
            Ok(dir) => dir,
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "transaction lock held",
                ));
            }
        };
        let Some(reason) = stale_lock_reason(&marker, now_ms, stale_after_ms, &mut is_stale) else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction lock held",
            ));
        };
        let claim_path = parent.join(".transaction-lock.takeover");
        let claim_stage = stage_lock_folder_at_with(
            &parent_dir,
            &parent,
            ".transaction-lock.takeover.new-",
            holder_record,
            &mut || {},
        )?;
        let placed = match place_lock_folder_at(claim_stage, ".transaction-lock.takeover") {
            Ok(placed) => Some(placed),
            Err(_)
                if stale_lock_reason(&claim_path, now_ms, stale_after_ms, &mut is_stale)
                    .is_some() =>
            {
                if let Ok(claim_judged) =
                    open_lock_dir_at(&parent_dir, ".transaction-lock.takeover")
                    && let Some(aside) = move_lock_aside(
                        &parent_dir,
                        &parent,
                        ".transaction-lock.takeover",
                        claim_judged,
                        ".transaction-lock.takeover.stale-",
                    )
                {
                    discard_stale_lock_dir(&aside);
                    let retry_stage = stage_lock_folder_at_with(
                        &parent_dir,
                        &parent,
                        ".transaction-lock.takeover.new-",
                        holder_record,
                        &mut || {},
                    )?;
                    place_lock_folder_at(retry_stage, ".transaction-lock.takeover").ok()
                } else {
                    None
                }
            }
            Err(_) => None,
        };
        let Some((claim_dir, claim_holder)) = placed else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction lock held",
            ));
        };
        let _claim_guard = ClaimDropGuard {
            path: claim_path,
            dir: Some(claim_dir),
            holder: Some(claim_holder),
        };
        if !matches_named(&judged, &marker, true).unwrap_or(false)
            || stale_lock_reason(&marker, now_ms, stale_after_ms, &mut is_stale).is_none()
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction lock held",
            ));
        }
        let Some(aside) = move_lock_aside(
            &parent_dir,
            &parent,
            ".transaction-lock",
            judged,
            ".transaction-lock.stale-",
        ) else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "transaction lock held",
            ));
        };
        let lease_result = Self::claim(root, holder_record);
        discard_stale_lock_dir(&aside);
        let lease = lease_result?;
        Ok((lease, Some(reason)))
    }
}

struct ClaimDropGuard {
    path: PathBuf,
    dir: Option<File>,
    holder: Option<File>,
}

impl Drop for ClaimDropGuard {
    fn drop(&mut self) {
        let Some(dir) = &self.dir else {
            return;
        };
        let file = self.path.join("holder.json");
        if matches_named(dir, &self.path, true).unwrap_or(false)
            && self
                .holder
                .as_ref()
                .is_some_and(|holder| matches_named(holder, &file, false).unwrap_or(false))
        {
            #[cfg(unix)]
            {
                let _ = rustix::fs::unlinkat(dir, "holder.json", rustix::fs::AtFlags::empty());
                if matches_named(dir, &self.path, true).unwrap_or(false) {
                    let _ = fs::remove_dir(&self.path);
                }
            }
            #[cfg(windows)]
            {
                drop(self.holder.take());
                drop(self.dir.take());
                let _ = fs::remove_file(&file);
                let _ = fs::remove_dir(&self.path);
            }
        }
    }
}

fn lock_entry_exists(parent_dir: &File, target: &Path, name: impl AsRef<OsStr>) -> bool {
    let name = name.as_ref();
    #[cfg(unix)]
    {
        let _ = target;
        rustix::fs::statat(parent_dir, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }
    #[cfg(windows)]
    {
        let _ = (parent_dir, name);
        fs::symlink_metadata(target).is_ok()
    }
}

fn open_lock_dir_at(parent_dir: &File, name: impl AsRef<OsStr>) -> io::Result<File> {
    let name = name.as_ref();
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        let fd = rustix::fs::openat(
            parent_dir,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        let dir = File::from(fd);
        if !dir.metadata()?.is_dir() {
            return Err(refused());
        }
        Ok(dir)
    }
    #[cfg(windows)]
    {
        super::windows_acl::open_dir_at(parent_dir, name)
    }
}

struct StagedLockFolder<'a> {
    parent_dir: &'a File,
    #[cfg(windows)]
    parent_path: &'a Path,
    name: String,
    #[cfg(unix)]
    dir: Option<File>,
    #[cfg(unix)]
    holder: Option<File>,
    #[cfg(windows)]
    dir_key: (u64, u64, u64),
    #[cfg(windows)]
    holder_key: (u64, u64, u64),
    armed: bool,
}

impl Drop for StagedLockFolder<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        #[cfg(unix)]
        {
            if let Some(dir) = &self.dir {
                let _ = rustix::fs::unlinkat(dir, "holder.json", rustix::fs::AtFlags::empty());
            }
            let _ =
                rustix::fs::unlinkat(self.parent_dir, &self.name, rustix::fs::AtFlags::REMOVEDIR);
        }
        #[cfg(windows)]
        {
            let stage = self.parent_path.join(&self.name);
            let _ = fs::remove_file(stage.join("holder.json"));
            let _ = fs::remove_dir(stage);
        }
    }
}

fn stage_lock_folder_at_with<'a>(
    parent_dir: &'a File,
    parent_path: &'a Path,
    prefix: &str,
    holder_record: &[u8],
    between: &mut dyn FnMut(),
) -> io::Result<StagedLockFolder<'a>> {
    stage_lock_folder_with_writer(parent_dir, parent_path, prefix, between, |file| {
        file.write_all(holder_record)
    })
}

fn stage_lock_folder_with_writer<'a>(
    parent_dir: &'a File,
    parent_path: &'a Path,
    prefix: &str,
    between: &mut dyn FnMut(),
    write_holder: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<StagedLockFolder<'a>> {
    #[cfg(unix)]
    let _ = parent_path;
    let mut name = String::new();
    let mut created_dir = None;
    for _ in 0..16 {
        let candidate = format!("{prefix}{}", random_hex_16()?);
        match create_private_dir_at_with(parent_dir, &candidate, between) {
            Ok(dir) => {
                name = candidate;
                created_dir = Some(dir);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    let dir = created_dir.ok_or_else(refused)?;
    #[cfg(unix)]
    {
        let mut staged = StagedLockFolder {
            parent_dir,
            name,
            dir: Some(dir),
            holder: None,
            armed: true,
        };
        let stage_dir = staged.dir.as_ref().ok_or_else(refused)?;
        let holder = create_file_at_with(stage_dir, "holder.json", 0o600, write_holder)?;
        rustix::fs::fsync(stage_dir).map_err(io::Error::from)?;
        staged.holder = Some(holder);
        Ok(staged)
    }
    #[cfg(windows)]
    {
        struct StageDirGuard {
            path: PathBuf,
            armed: bool,
        }
        impl Drop for StageDirGuard {
            fn drop(&mut self) {
                if self.armed {
                    let _ = fs::remove_file(self.path.join("holder.json"));
                    let _ = fs::remove_dir(&self.path);
                }
            }
        }
        let mut dir_guard = StageDirGuard {
            path: parent_path.join(&name),
            armed: true,
        };
        let dir = dir;
        let holder = create_file_at_with(&dir, "holder.json", 0o600, write_holder)?;
        let keys = file_key(&dir).and_then(|d| Ok((d, file_key(&holder)?)));
        drop(holder);
        drop(dir);
        let (dir_key, holder_key) = keys?;
        dir_guard.armed = false;
        Ok(StagedLockFolder {
            parent_dir,
            parent_path,
            name,
            dir_key,
            holder_key,
            armed: true,
        })
    }
}

fn place_lock_folder_at(
    mut staged: StagedLockFolder<'_>,
    target_name: impl AsRef<OsStr>,
) -> io::Result<(File, File)> {
    let target_name = target_name.as_ref();
    #[cfg(unix)]
    {
        match rustix::fs::statat(
            staged.parent_dir,
            target_name,
            rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
        ) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "transaction lock held",
                ));
            }
            Err(rustix::io::Errno::NOENT) => {}
            Err(error) => return Err(io::Error::from(error)),
        }
        #[cfg(target_os = "linux")]
        rustix::fs::renameat_with(
            staged.parent_dir,
            &staged.name,
            staged.parent_dir,
            target_name,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(io::Error::from)?;
        #[cfg(not(target_os = "linux"))]
        rustix::fs::renameat(
            staged.parent_dir,
            &staged.name,
            staged.parent_dir,
            target_name,
        )
        .map_err(io::Error::from)?;
        staged.armed = false;
        let _ = rustix::fs::fsync(staged.parent_dir);
        let directory = staged.dir.take().ok_or_else(refused)?;
        let holder = staged.holder.take().ok_or_else(refused)?;
        Ok((directory, holder))
    }
    #[cfg(windows)]
    {
        let target = staged.parent_path.join(target_name);
        if fs::symlink_metadata(&target).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "transaction lock held",
            ));
        }
        fs::rename(staged.parent_path.join(&staged.name), &target)?;
        staged.armed = false;
        let directory = super::windows_acl::open_dir_at(staged.parent_dir, target_name)?;
        if file_key(&directory)? != staged.dir_key {
            return Err(refused());
        }
        let holder = super::windows_acl::open_file_at(&directory, OsStr::new("holder.json"))?;
        if file_key(&holder)? != staged.holder_key {
            return Err(refused());
        }
        Ok((directory, holder))
    }
}

fn stale_lock_reason(
    lock: &Path,
    now_ms: u64,
    stale_after_ms: u64,
    is_stale: &mut impl FnMut(&[u8], u64) -> Option<bool>,
) -> Option<String> {
    let holder = lock.join("holder.json");
    if let Ok(meta) = fs::symlink_metadata(&holder)
        && meta.is_file()
        && !meta.file_type().is_symlink()
        && meta.len() <= 512
        && mode_is(&meta, 0o077, 0)
        && !crate::path::foreign(&meta)
        && let Ok(bytes) = read_bounded(&holder, 512)
    {
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(0);
        if let Some(stale) = is_stale(&bytes, mtime_ms) {
            return stale.then(|| "stale holder".to_owned());
        }
    }
    let meta = fs::symlink_metadata(lock).ok()?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_millis()).ok())?;
    (now_ms.saturating_sub(mtime_ms) > stale_after_ms)
        .then(|| format!("lock is older than {stale_after_ms}ms without a holder record"))
}

fn move_lock_aside(
    parent_dir: &File,
    parent: &Path,
    lock_name: impl AsRef<OsStr>,
    judged: File,
    prefix: &str,
) -> Option<PathBuf> {
    let lock_name = lock_name.as_ref();
    let lock = parent.join(lock_name);
    if !matches_named(&judged, &lock, true).unwrap_or(false) {
        return None;
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let aside_name = format!("{prefix}{}-{nonce}", std::process::id());
    let aside = parent.join(&aside_name);
    #[cfg(unix)]
    let moved = {
        let _ = judged;
        #[cfg(target_os = "linux")]
        let ok = rustix::fs::renameat_with(
            parent_dir,
            lock_name,
            parent_dir,
            &aside_name,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .is_ok();
        #[cfg(not(target_os = "linux"))]
        let ok = rustix::fs::renameat(parent_dir, lock_name, parent_dir, &aside_name).is_ok();
        if ok {
            let _ = rustix::fs::fsync(parent_dir);
        }
        ok
    };
    #[cfg(windows)]
    let moved = {
        let _ = parent_dir;
        drop(judged);
        fs::rename(&lock, &aside).is_ok()
    };
    moved.then_some(aside)
}

fn discard_stale_lock_dir(aside: &Path) {
    let Ok(entries) = fs::read_dir(aside) else {
        return;
    };
    let names: Vec<OsString> = entries.flatten().map(|e| e.file_name()).collect();
    if names.len() == 1 && names[0] == OsStr::new("holder.json") {
        let _ = fs::remove_file(aside.join("holder.json"));
    }
    if fs::read_dir(aside).is_ok_and(|mut it| it.next().is_none()) {
        let _ = fs::remove_dir(aside);
    }
}

impl Drop for AntigravityMaintenanceLease {
    fn drop(&mut self) {
        let file = self.marker.join("holder.json");
        let ours = self
            .holder
            .as_ref()
            .is_some_and(|holder| matches_named(holder, &file, false).unwrap_or(false));
        let lease = self
            .lease
            .as_ref()
            .expect("the lease is released only in Drop");
        if !ours || lease.check(&self.marker).is_err() {
            return;
        }
        #[cfg(unix)]
        {
            let _ = rustix::fs::unlinkat(&lease.0, "holder.json", rustix::fs::AtFlags::empty());
            if lease.check(&self.marker).is_ok() {
                let _ = fs::remove_dir(&self.marker);
            }
        }
        #[cfg(windows)]
        {
            drop(self.holder.take());
            drop(self.lease.take());
            let _ = fs::remove_file(&file);
            let _ = fs::remove_dir(&self.marker);
        }
    }
}

impl LegacyLease {
    /// Verify a marker name still identifies the caller's open directory.
    pub fn verify(marker: &Path, descriptor: File) -> io::Result<Self> {
        let lease = Self(descriptor);
        lease.check(marker)?;
        Ok(lease)
    }

    fn check(&self, marker: &Path) -> io::Result<()> {
        owned_directory(marker)?;
        if !matches_named(&self.0, marker, true)? {
            return Err(refused());
        }
        Ok(())
    }

    /// Publish a validated YAML registry while its proper-lockfile directory is held.
    pub fn codex_metadata(&self, root: &Path, bytes: &[u8]) -> io::Result<()> {
        owned_directory(root)?;
        let mut marker = root.as_os_str().to_os_string();
        marker.push(".lock");
        self.check(Path::new(&marker))?;
        replace(stage(root, bytes)?, &root.join("codex-profiles.yaml"))
    }

    /// Move a profile or staging directory to a vacant name under the activation lock.
    pub fn codex_move(&self, root: &Path, home: &Path, old: &str, new: &str) -> io::Result<()> {
        self.check(&home.join(".ccs-activation.lock"))?;
        if !codex_location(old) || !codex_location(new) {
            return Err(refused());
        }
        let parent = root.join("codex-instances");
        owned_directory(&parent)?;
        let previous = parent.join(old);
        let next = parent.join(new);
        owned_directory(&previous)?;
        match fs::symlink_metadata(&next) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(refused()),
            Err(error) => return Err(error),
        }
        fs::rename(previous, next)?;
        let _ = sync_directory(&parent);
        Ok(())
    }

    /// Preserve one staged removal under the same activation lease. The backup
    /// must be vacant and must name the same profile as the staged directory.
    pub fn codex_preserve(
        &self,
        root: &Path,
        home: &Path,
        staged: &str,
        backup: &str,
    ) -> io::Result<()> {
        self.check(&home.join(".ccs-activation.lock"))?;
        let profile = codex_removal_name(staged, ".deleting.").ok_or_else(refused)?;
        if codex_removal_name(backup, ".preserved.") != Some(profile) {
            return Err(refused());
        }
        let root_dir = open_owned_dir(root)?;
        let parent_dir = open_owned_child_dir(&root_dir, "codex-instances", false)?;
        let source_dir = open_owned_child_dir(&parent_dir, staged, false)?;
        let parent = root.join("codex-instances");
        let source = parent.join(staged);
        let target = parent.join(backup);
        let target_dir = create_private_dir_at(&parent_dir, backup)?;
        let copied = copy_profile_entries_at(&source_dir, &source, &target_dir, &target);
        drop(target_dir);
        drop(source_dir);
        match copied {
            Ok(()) => {
                #[cfg(unix)]
                let _ = rustix::fs::fsync(&parent_dir);
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_dir_all(target);
                Err(error)
            }
        }
    }

    /// Discard a staged removal or a preservation copy. The live profile
    /// name and sign-in staging area are outside this operation's scope.
    pub fn codex_discard(&self, root: &Path, home: &Path, name: &str) -> io::Result<()> {
        self.check(&home.join(".ccs-activation.lock"))?;
        if codex_removal_name(name, ".deleting.").is_none()
            && codex_removal_name(name, ".preserved.").is_none()
        {
            return Err(refused());
        }
        let parent = root.join("codex-instances");
        owned_directory(&parent)?;
        let target = parent.join(name);
        match owned_directory(&target) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
        fs::remove_dir_all(target)?;
        let _ = sync_directory(&parent);
        Ok(())
    }

    /// Replace an attested saved login and, when required, the same live login.
    pub fn codex_login(
        &self,
        root: &Path,
        home: &Path,
        profile: &str,
        live: bool,
        bytes: &[u8],
    ) -> Result<(), LoginInstallError> {
        self.check(&home.join(".ccs-activation.lock"))?;
        if !codex_profile(profile) {
            return Err(LoginInstallError::Refused);
        }
        let profile = root.join("codex-instances").join(profile).join("auth.json");
        let live = live.then(|| home.join("auth.json"));
        install_login(&profile, live.as_deref(), bytes, replace)
    }

    /// Delete only the credential files belonging to an unpublished profile.
    /// Returns the count of entries that could not be proved or removed.
    pub fn antigravity_discard(&self, root: &Path, profile: &str) -> io::Result<usize> {
        self.check(&root.join("antigravity-profiles/.transaction-lock"))?;
        if !antigravity_profile(profile) {
            return Err(refused());
        }
        let instances = root.join("antigravity-instances");
        private_profile_directory(&instances)?;
        Ok(discard_antigravity_files(&instances.join(profile)))
    }

    /// Retry cleanup of Antigravity profiles absent from the validated registry.
    /// Returns the number removed and the number of unproved entries retained.
    pub fn antigravity_sweep(&self, root: &Path, saved: &[String]) -> io::Result<(usize, usize)> {
        self.check(&root.join("antigravity-profiles/.transaction-lock"))?;
        if saved.iter().any(|id| !antigravity_profile(id)) {
            return Err(refused());
        }
        let instances = root.join("antigravity-instances");
        private_profile_directory(&instances)?;
        let mut removed = 0;
        let mut left = 0;
        for entry in fs::read_dir(&instances)? {
            let entry = entry?;
            let name = entry.file_name();
            if name
                .to_str()
                .is_some_and(|id| antigravity_profile(id) && !saved.iter().any(|saved| saved == id))
            {
                let profile = entry.path();
                left += discard_antigravity_files(&profile);
                if !profile.exists() {
                    removed += 1;
                }
            }
        }
        Ok((removed, left))
    }

    /// Save a new immutable Antigravity credential generation under its transaction lock.
    pub fn antigravity_credential(
        &self,
        root: &Path,
        profile: &str,
        fingerprint: &str,
        bytes: &[u8],
    ) -> io::Result<()> {
        self.check(&root.join("antigravity-profiles/.transaction-lock"))?;
        if !antigravity_profile(profile)
            || fingerprint.len() != 64
            || !fingerprint.bytes().all(lower_hex)
        {
            return Err(refused());
        }
        let root_dir = open_owned_dir(root)?;
        let instances_dir = ensure_owned_child_dir(&root_dir, "antigravity-instances", true)?;
        let profile_dir = ensure_owned_child_dir(&instances_dir, profile, true)?;
        let host_dir = ensure_owned_child_dir(&profile_dir, "ubuntu", true)?;
        let parent = root
            .join("antigravity-instances")
            .join(profile)
            .join("ubuntu");
        let file_name = format!("credential-{fingerprint}.bin");
        let file = parent.join(&file_name);
        match fs::symlink_metadata(&file) {
            Ok(meta)
                if meta.is_file()
                    && !super::path::foreign(&meta)
                    && mode_is(&meta, 0o077, 0)
                    && file_key(&open_leaf(&file, false)?)?.2 == 1 =>
            {
                let existing = read_bounded(&file, MAX_PROFILE_BYTES).map_err(|_| refused())?;
                return if existing == bytes {
                    Ok(())
                } else {
                    Err(refused())
                };
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(refused()),
        }
        publish_at(host_dir, &parent, &file_name, bytes)
    }

    /// Publish a validated Antigravity state revision without ever replacing a revision.
    pub fn antigravity_index(&self, root: &Path, generation: &str, bytes: &[u8]) -> io::Result<()> {
        let root_dir = open_owned_dir(root)?;
        let parent_dir = open_owned_child_dir(&root_dir, "antigravity-profiles", true)?;
        let parent = root.join("antigravity-profiles");
        self.check(&parent.join(".transaction-lock"))?;
        if generation.len() != 12 || !generation.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(refused());
        }
        let file_name = format!("registry-{generation}.json");
        publish_at(parent_dir, &parent, &file_name, bytes)
    }

    /// Keep the current generation and the reviewed previous generation. A
    /// repeated save of the current credential retains the newest previous file.
    pub fn antigravity_prune(
        &self,
        root: &Path,
        profile: &str,
        current: &str,
        previous: Option<&str>,
    ) -> io::Result<usize> {
        self.check(&root.join("antigravity-profiles/.transaction-lock"))?;
        if !antigravity_profile(profile)
            || !valid_fingerprint(current)
            || previous.is_some_and(|word| !valid_fingerprint(word))
        {
            return Err(refused());
        }
        let directory = root
            .join("antigravity-instances")
            .join(profile)
            .join("ubuntu");
        private_profile_directory(&directory)?;
        let mut candidates = Vec::new();
        let mut left = 0;
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(fingerprint) = name
                .to_str()
                .and_then(credential_filename)
                .filter(|word| *word != current)
            else {
                continue;
            };
            let path = entry.path();
            if let Ok(meta) = fs::symlink_metadata(&path)
                && credential_metadata(&meta)
            {
                candidates.push((fingerprint.to_owned(), path, meta.modified().ok()));
            } else if previous != Some(fingerprint) {
                left += 1;
            }
        }
        let keep = if previous == Some(current) {
            candidates
                .iter()
                .max_by(|left, right| (&left.2, &left.0).cmp(&(&right.2, &right.0)))
                .map(|entry| entry.0.as_str())
        } else {
            previous
        };
        for (fingerprint, path, _) in &candidates {
            if keep != Some(fingerprint) && fs::remove_file(path).is_err() {
                left += 1;
            }
        }
        let _ = sync_directory(&directory);
        Ok(left)
    }
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn valid_fingerprint(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(lower_hex)
}

fn credential_filename(name: &str) -> Option<&str> {
    let fingerprint = name.strip_prefix("credential-")?.strip_suffix(".bin")?;
    valid_fingerprint(fingerprint).then_some(fingerprint)
}

fn credential_metadata(meta: &fs::Metadata) -> bool {
    meta.is_file()
        && mode_is(meta, 0o777, 0o600)
        && !crate::path::foreign(meta)
        && meta.len() <= MAX_PROFILE_BYTES as u64
}

fn codex_profile(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && name.len() <= 64
        && !matches!(name, "default" | "current")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte))
}

fn codex_location(name: &str) -> bool {
    if let Some(id) = name.strip_prefix(".staging-job_") {
        return id.len() == 16 && id.bytes().all(lower_hex);
    }
    if let Some((profile, suffix)) = name
        .split_once(".deleting.")
        .or_else(|| name.split_once(".preserved."))
    {
        return codex_profile(profile)
            && suffix.split_once('.').is_some_and(|(pid, tag)| {
                !pid.is_empty()
                    && pid.bytes().all(|b| b.is_ascii_digit())
                    && !tag.is_empty()
                    && tag
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            });
    }
    codex_profile(name)
}

fn codex_removal_name<'a>(name: &'a str, divider: &str) -> Option<&'a str> {
    let (profile, _) = name.split_once(divider)?;
    codex_location(name).then_some(profile)
}

fn copy_profile_entries_at(
    source_dir: &File,
    source: &Path,
    target_dir: &File,
    target: &Path,
) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let from = entry.path();
        let to = target.join(&file_name);
        let expected = fs::symlink_metadata(&from)?;
        if expected.file_type().is_symlink() {
            let link = fs::read_link(&from)?;
            let link = crate::path::node::resolve(source, &link).map_err(|_| refused())?;
            #[cfg(unix)]
            rustix::fs::symlinkat(link, target_dir, &file_name).map_err(io::Error::from)?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
                if expected.file_type().is_symlink_dir() {
                    symlink_dir(link, &to)?;
                } else {
                    symlink_file(link, &to)?;
                }
            }
        } else if expected.is_dir() {
            let child_source = open_owned_child_dir(source_dir, &file_name, false)?;
            let child_target = create_private_dir_at(target_dir, &file_name)?;
            copy_profile_entries_at(&child_source, &from, &child_target, &to)?;
        } else if expected.is_file() {
            #[cfg(unix)]
            {
                use rustix::fs::{Mode, OFlags};
                let in_fd = rustix::fs::openat(
                    source_dir,
                    &file_name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(io::Error::from)?;
                let mut input = File::from(in_fd);
                let actual = input.metadata()?;
                if !actual.is_file()
                    || (actual.dev(), actual.ino()) != (expected.dev(), expected.ino())
                {
                    return Err(refused());
                }
                let mode = actual.mode() & 0o777;
                let _ = create_file_at_with(target_dir, &file_name, mode, |output| {
                    io::copy(&mut input, output).map(|_| ())
                })?;
            }
            #[cfg(windows)]
            {
                let mut input = super::windows_acl::open_read_file_at(source_dir, &file_name)?;
                let _ = create_file_at_with(target_dir, &file_name, 0o600, |output| {
                    io::copy(&mut input, output).map(|_| ())
                })?;
            }
        } else {
            return Err(refused());
        }
    }
    #[cfg(unix)]
    rustix::fs::fsync(target_dir).map_err(|_| refused())?;
    #[cfg(windows)]
    let _ = target_dir;
    Ok(())
}

fn antigravity_profile(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.len() <= 48
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte))
}

fn private_profile_directory(directory: &Path) -> io::Result<()> {
    let dir = open_owned_dir(directory)?;
    if !mode_is(&dir.metadata()?, 0o077, 0) {
        return Err(refused());
    }
    Ok(())
}

fn discard_antigravity_files(profile: &Path) -> usize {
    let host = profile.join("ubuntu");
    let entries = private_profile_directory(profile)
        .and_then(|()| private_profile_directory(&host))
        .and_then(|()| fs::read_dir(&host));
    let entries = match entries {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return 0,
        Err(_) => return 1,
    };
    let mut left = 0;
    for entry in entries {
        let delete = (|| {
            let entry = entry?;
            let name = entry.file_name();
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if name.to_str().and_then(credential_filename).is_none() || !credential_metadata(&meta)
            {
                return Err(refused());
            }
            fs::remove_file(path)
        })();
        if delete.is_err() {
            left += 1;
        }
    }
    for directory in [host.as_path(), profile] {
        let _ = fs::remove_dir(directory);
    }
    left
}

struct StagedFile {
    #[cfg(unix)]
    parent: File,
    #[cfg(unix)]
    name: String,
    #[cfg(windows)]
    path: PathBuf,
    armed: bool,
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        #[cfg(unix)]
        let _ = rustix::fs::unlinkat(&self.parent, &self.name, rustix::fs::AtFlags::empty());
        #[cfg(windows)]
        let _ = fs::remove_file(&self.path);
    }
}

fn stage_at(parent_dir: File, parent_path: &Path, bytes: &[u8]) -> io::Result<StagedFile> {
    #[cfg(unix)]
    let _ = parent_path;
    if bytes.is_empty() || bytes.len() > MAX_PROFILE_BYTES {
        return Err(refused());
    }
    for _ in 0..16 {
        let name = format!(".aac-profile-{}", random_hex_16()?);
        match create_file_at(&parent_dir, &name, bytes, 0o600) {
            Ok(file) => {
                drop(file);
                #[cfg(unix)]
                return Ok(StagedFile {
                    parent: parent_dir,
                    name,
                    armed: true,
                });
                #[cfg(windows)]
                {
                    drop(parent_dir);
                    return Ok(StagedFile {
                        path: parent_path.join(name),
                        armed: true,
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(refused())
}

fn stage(parent: &Path, bytes: &[u8]) -> io::Result<StagedFile> {
    let parent_dir = open_owned_dir(parent)?;
    stage_at(parent_dir, parent, bytes)
}

fn replace(mut file: StagedFile, target: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let leaf = target.file_name().ok_or_else(refused)?;
        rustix::fs::renameat(&file.parent, &file.name, &file.parent, leaf)
            .map_err(io::Error::from)?;
        file.armed = false;
        let _ = rustix::fs::fsync(&file.parent);
        Ok(())
    }
    #[cfg(windows)]
    {
        fs::rename(&file.path, target)?;
        file.armed = false;
        Ok(())
    }
}

fn publish_at(
    parent_dir: File,
    parent_path: &Path,
    leaf: impl AsRef<OsStr>,
    bytes: &[u8],
) -> io::Result<()> {
    let leaf = leaf.as_ref();
    #[cfg(unix)]
    {
        let file = stage_at(parent_dir, parent_path, bytes)?;
        #[cfg(target_os = "linux")]
        let mut file = file;
        #[cfg(target_os = "linux")]
        {
            rustix::fs::renameat_with(
                &file.parent,
                &file.name,
                &file.parent,
                leaf,
                rustix::fs::RenameFlags::NOREPLACE,
            )
            .map_err(io::Error::from)?;
            file.armed = false;
        }
        #[cfg(not(target_os = "linux"))]
        {
            rustix::fs::linkat(
                &file.parent,
                &file.name,
                &file.parent,
                leaf,
                rustix::fs::AtFlags::empty(),
            )
            .map_err(io::Error::from)?;
        }
        rustix::fs::fsync(&file.parent).map_err(|_| refused())?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let file = stage_at(parent_dir, parent_path, bytes)?;
        fs::hard_link(&file.path, parent_path.join(leaf))?;
        Ok(())
    }
}

#[cfg(unix)]
const CODEX_WRITE_LOCKS: [&str; 2] = ["auth.lock", "auth.json.lock"];

#[cfg(unix)]
fn hold_login_lock(home: &File, name: &str) -> io::Result<File> {
    use rustix::fs::OFlags;
    let file = File::from(
        rustix::fs::openat(
            home,
            name,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            super::file_mode(0o600),
        )
        .map_err(io::Error::from)?,
    );
    let meta = file.metadata()?;
    if !meta.is_file() || super::path::foreign(&meta) {
        return Err(refused());
    }
    fs2::FileExt::lock_exclusive(&file)?;
    Ok(file)
}

/// Replaces `auth.json` of a tool's own Codex home while holding Codex's write locks, so a running
/// Codex cannot save over it halfway. `next` sees the login under those locks (`None` when the
/// home is signed out) and returns the replacement, or `None` to leave the home unchanged (the
/// answer is then `false`). A login or lock file that is a link, has a second name or belongs to
/// someone else is refused.
#[cfg(unix)]
pub fn replace_codex_login(
    home: &Path,
    next: impl FnOnce(Option<&[u8]>) -> Option<Vec<u8>>,
) -> io::Result<bool> {
    replace_login(home, "auth.json", &CODEX_WRITE_LOCKS, next)
}

/// Replaces one tool's login file in a folder this user owns, never through a link: `next` sees
/// the file as it is and returns what belongs there, or nothing to leave it as it is.
#[cfg(unix)]
pub fn replace_login(
    home: &Path,
    file: &str,
    locks: &[&str],
    next: impl FnOnce(Option<&[u8]>) -> Option<Vec<u8>>,
) -> io::Result<bool> {
    use super::read::{Owner, Read, ReadPolicy};
    let folder = open_owned_dir(home)?;
    let mut held = Vec::with_capacity(locks.len());
    for name in locks {
        held.push(hold_login_lock(&folder, name)?);
    }
    let policy = ReadPolicy::capped(MAX_PROFILE_BYTES as u64).owner(Owner::Mine);
    let current = match super::read::read_at(&folder, OsStr::new(file), &policy) {
        Read::Absent => None,
        Read::Bytes(current, _) => {
            let named = rustix::fs::statat(&folder, file, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
                .map_err(io::Error::from)?;
            if named.st_nlink != 1 {
                return Err(refused());
            }
            Some(current)
        }
        _ => return Err(refused()),
    };
    let Some(replacement) = next(current.as_deref()) else {
        return Ok(false);
    };
    replace(stage_at(folder, home, &replacement)?, &home.join(file))?;
    Ok(true)
}

/// The saved-file and live-file result keeps the existing public job error mapping.
#[derive(Debug, PartialEq, Eq)]
pub enum LoginInstallError {
    /// Neither login was changed or the saved login was restored.
    Refused,
    /// The saved login changed and could not be restored after a failed live install.
    LiveNotUpdated,
}

impl From<io::Error> for LoginInstallError {
    fn from(_: io::Error) -> Self {
        Self::Refused
    }
}

fn install_login(
    profile: &Path,
    live: Option<&Path>,
    bytes: &[u8],
    mut rename: impl FnMut(StagedFile, &Path) -> io::Result<()>,
) -> Result<(), LoginInstallError> {
    let auth_folder = profile.parent().ok_or_else(refused)?;
    let Some(live) = live else {
        return rename(stage(auth_folder, bytes)?, profile).map_err(Into::into);
    };
    let live_folder = live.parent().ok_or_else(refused)?;
    owned_directory(auth_folder)?;
    owned_directory(live_folder)?;
    let previous = match fs::symlink_metadata(profile) {
        Ok(meta) if meta.is_file() => {
            Some(read_bounded(profile, MAX_PROFILE_BYTES).map_err(|_| refused())?)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        _ => return Err(LoginInstallError::Refused),
    };
    let saved = stage(auth_folder, bytes)?;
    let actual = stage(live_folder, bytes)?;
    let restore = previous
        .as_deref()
        .map(|old| stage(auth_folder, old))
        .transpose()?;
    rename(saved, profile)?;
    if rename(actual, live).is_ok() {
        return Ok(());
    }
    let restored = match restore {
        Some(file) => rename(file, profile),
        None => fs::remove_file(profile),
    };
    if restored.is_err() {
        return Err(LoginInstallError::LiveNotUpdated);
    }
    let _ = sync_directory(auth_folder);
    Err(LoginInstallError::Refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> std::io::Result<(tempfile::TempDir, PathBuf)> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        Ok((dir, root))
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_mark_whose_start_time_differs_is_not_the_program_holding_its_number() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("a program");
        let mark = ProcessMark::of(child.id());
        let start = mark
            .process_start
            .as_deref()
            .expect("the mark of a Mac program carries its start time");
        assert!(
            (1..=20).contains(&start.len()) && start.bytes().all(|byte| byte.is_ascii_digit()),
            "the start time is one whole number of microseconds, which every reader takes: {start}"
        );
        assert_eq!(
            mark.whereabouts(),
            Whereabouts::TheProgram,
            "the mark of a running program is that program"
        );
        let mut moved = mark.clone();
        moved.process_start = Some("1.000001".to_owned());
        assert_eq!(
            moved.whereabouts(),
            Whereabouts::NotTheProgram,
            "a start time that differs is another program in this number"
        );
        let mut older = mark.clone();
        older.process_start = None;
        older.boot_id = None;
        assert_eq!(
            older.whereabouts(),
            Whereabouts::NotTheProgram,
            "a record from before marks carried start times names nothing, so it ends nothing"
        );
        let mut unread = mark.clone();
        unread.process_start = None;
        assert_eq!(
            unread.whereabouts(),
            Whereabouts::CannotTell,
            "a mark of this version whose start time could not be read may still be the program"
        );
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn live_failure_rolls_back_or_reports_the_partial_commit()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, root) = temp_root()?;
        let saved = root.join("saved");
        let live = root.join("live");
        for fail_restore in [false, true] {
            let old = [0x11_u8; 8];
            let next = [0x22_u8; 8];
            fs::write(&saved, old)?;
            fs::write(&live, old)?;
            let mut attempts = 0;
            let outcome = install_login(&saved, Some(&live), &next, |staged, target| {
                attempts += 1;
                if target == live || (fail_restore && attempts == 3) {
                    return Err(refused());
                }
                replace(staged, target)
            });
            let (expected, kept) = if fail_restore {
                (LoginInstallError::LiveNotUpdated, next)
            } else {
                (LoginInstallError::Refused, old)
            };
            assert_eq!(outcome, Err(expected));
            assert!(fs::read(&saved)? == kept);
            assert!(fs::read(&live)? == old);
            assert_eq!(fs::read_dir(&root)?.count(), 2);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn lock_staging_restricts_and_writes_through_the_open_handle()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (_dir, root) = temp_root()?;
        AntigravityMaintenanceLease::initialize(&root)?;
        let parent = root.join("antigravity-profiles");
        let elsewhere = root.join("elsewhere");
        fs::create_dir(&elsewhere)?;
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755))?;
        let moved = root.join("moved-stage");
        let root_dir = open_owned_dir(&root)?;
        let parent_dir = open_owned_child_dir(&root_dir, "antigravity-profiles", true)?;
        let mut swapped = false;
        let staged = stage_lock_folder_at_with(
            &parent_dir,
            &parent,
            ".transaction-lock.new-",
            b"fixture-holder",
            &mut || {
                if !swapped {
                    swapped = true;
                    if let Ok(entries) = fs::read_dir(&parent) {
                        for entry in entries.flatten() {
                            let name = entry.file_name();
                            if name.to_string_lossy().starts_with(".transaction-lock.new-") {
                                let path = entry.path();
                                let _ = fs::rename(&path, &moved);
                                let _ = symlink(&elsewhere, &path);
                                break;
                            }
                        }
                    }
                }
            },
        )?;
        assert!(swapped);
        assert_eq!(
            fs::symlink_metadata(&elsewhere)?.permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(&elsewhere)?.count(), 0);
        assert_eq!(
            fs::symlink_metadata(&moved)?.permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::symlink_metadata(moved.join("holder.json"))?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(fs::read(moved.join("holder.json"))?, b"fixture-holder");
        drop(staged);
        Ok(())
    }

    #[test]
    fn maintenance_lease_claims_recovers_and_restricts_holder_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, root) = temp_root()?;
        AntigravityMaintenanceLease::initialize(&root)?;
        let lease = AntigravityMaintenanceLease::claim(&root, b"first-holder")?;
        let holder = root.join("antigravity-profiles/.transaction-lock/holder.json");
        let policy = crate::read::ReadPolicy::capped(512)
            .mode(crate::read::Mode::OwnerOnly)
            .ancestors(crate::read::Ancestors::NoLinkBelow(&root));
        assert!(matches!(
            crate::read::read(&holder, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"first-holder"
        ));
        let busy = AntigravityMaintenanceLease::claim(&root, b"second-holder");
        assert!(busy.is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock));
        drop(lease);
        assert!(!root.join("antigravity-profiles/.transaction-lock").exists());

        let stale_dir = root.join("antigravity-profiles/.transaction-lock");
        fs::create_dir(&stale_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&stale_dir, fs::Permissions::from_mode(0o700))?;
            fs::write(stale_dir.join("holder.json"), b"dead-holder")?;
            fs::set_permissions(
                stale_dir.join("holder.json"),
                fs::Permissions::from_mode(0o600),
            )?;
        }
        #[cfg(windows)]
        {
            let mut file = crate::windows_acl::create_owner_only(&stale_dir.join("holder.json"))?;
            file.write_all(b"dead-holder")?;
            file.sync_all()?;
        }
        let (recovered, reason) = AntigravityMaintenanceLease::claim_or_recover(
            &root,
            b"recovered-holder",
            10_000,
            1_000,
            |bytes, _| Some(bytes == b"dead-holder"),
        )?;
        assert_eq!(reason.as_deref(), Some("stale holder"));
        assert!(matches!(
            crate::read::read(&holder, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"recovered-holder"
        ));
        drop(recovered);
        assert!(!root.join("antigravity-profiles/.transaction-lock").exists());
        assert!(
            !root
                .join("antigravity-profiles/.transaction-lock.takeover")
                .exists()
        );
        let _next = AntigravityMaintenanceLease::claim(&root, b"third-holder")?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_codex_login_behind_a_link_or_a_second_name_is_left_alone()
    -> Result<(), Box<dyn std::error::Error>> {
        let scope = tempfile::tempdir()?;
        let root = scope.path().canonicalize()?;
        let elsewhere = root.join("elsewhere.json");
        fs::write(&elsewhere, b"kept")?;
        for (name, plant) in [("linked", true), ("twice-named", false)] {
            let home = root.join(name);
            fs::create_dir(&home)?;
            if plant {
                std::os::unix::fs::symlink(&elsewhere, home.join("auth.json"))?;
            } else {
                fs::hard_link(&elsewhere, home.join("auth.json"))?;
            }
            assert!(
                replace_codex_login(&home, |_| Some(b"new".to_vec())).is_err(),
                "{name}"
            );
            assert_eq!(fs::read(&elsewhere)?, b"kept", "{name}");
        }
        let home = root.join("plain");
        fs::create_dir(&home)?;
        assert!(replace_codex_login(&home, |current| {
            current.is_none().then(|| b"first".to_vec())
        })?);
        assert!(!replace_codex_login(&home, |_| None)?);
        assert_eq!(fs::read(home.join("auth.json"))?, b"first");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_codex_login_waits_for_the_lock_codex_holds() -> Result<(), Box<dyn std::error::Error>> {
        let scope = tempfile::tempdir()?;
        let home = scope.path().canonicalize()?;
        fs::write(home.join("auth.json"), b"old")?;
        let codex = File::create(home.join("auth.json.lock"))?;
        fs2::FileExt::lock_exclusive(&codex)?;
        let (done, written) = std::sync::mpsc::channel();
        let writer = {
            let home = home.clone();
            std::thread::spawn(move || {
                let replaced = replace_codex_login(&home, |_| Some(b"new".to_vec()));
                let _ = done.send(replaced.is_ok_and(|replaced| replaced));
            })
        };
        assert!(written.recv_timeout(Duration::from_millis(300)).is_err());
        assert_eq!(fs::read(home.join("auth.json"))?, b"old");
        fs2::FileExt::unlock(&codex)?;
        assert!(written.recv_timeout(Duration::from_secs(30))?);
        writer.join().expect("writer");
        assert_eq!(fs::read(home.join("auth.json"))?, b"new");
        Ok(())
    }

    #[test]
    fn staged_profile_writes_publish_owner_only_files() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, root) = temp_root()?;
        AntigravityMaintenanceLease::initialize(&root)?;
        let lease = AntigravityMaintenanceLease::claim(&root, b"writer-holder")?;
        let fingerprint = "a".repeat(64);
        lease
            .writer()
            .antigravity_credential(&root, "fixture", &fingerprint, b"cred-bytes")?;
        lease
            .writer()
            .antigravity_index(&root, "000000000001", b"{\"v\":1}")?;
        assert!(
            lease
                .writer()
                .antigravity_index(&root, "000000000001", b"{\"v\":2}")
                .is_err()
        );
        let policy = crate::read::ReadPolicy::capped(1024)
            .mode(crate::read::Mode::OwnerOnly)
            .ancestors(crate::read::Ancestors::NoLinkBelow(&root));
        let cred = root
            .join("antigravity-instances/fixture/ubuntu")
            .join(format!("credential-{fingerprint}.bin"));
        let index = root.join("antigravity-profiles/registry-000000000001.json");
        assert!(matches!(
            crate::read::read(&cred, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"cred-bytes"
        ));
        assert!(matches!(
            crate::read::read(&index, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"{\"v\":1}"
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn antigravity_staging_pins_its_handle_against_a_folder_swap()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::profile_staging::{antigravity_root, prepare_antigravity_with};
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (_dir, root) = temp_root()?;
        antigravity_root(&root)?;
        let elsewhere = root.join("elsewhere");
        fs::create_dir(&elsewhere)?;
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755))?;
        let name = ".staging-0123456789abcdef";
        let stage = root.join("antigravity-signin").join(name);
        let moved = root.join("moved-antigravity-stage");
        let mut swapped = false;
        prepare_antigravity_with(&root, name, b"<busconfig/>", &mut || {
            if !swapped {
                swapped = true;
                let _ = fs::rename(&stage, &moved);
                let _ = symlink(&elsewhere, &stage);
            }
        })?;
        assert!(swapped);
        assert_eq!(
            fs::symlink_metadata(&elsewhere)?.permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(&elsewhere)?.count(), 0);
        assert_eq!(
            fs::symlink_metadata(&moved)?.permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::symlink_metadata(moved.join("session-bus.conf"))?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::symlink_metadata(moved.join("browser-stubs/xdg-open"))?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(fs::read(moved.join("session-bus.conf"))?, b"<busconfig/>");
        Ok(())
    }

    #[test]
    fn staged_profiles_and_markers_are_owner_only() -> Result<(), Box<dyn std::error::Error>> {
        use crate::profile_staging::{
            antigravity_root, claim_antigravity_marker, marker_identity, prepare,
            prepare_antigravity, remove_antigravity_marker,
        };
        let (_dir, root) = temp_root()?;
        let shared = root.join("config.toml");
        fs::write(&shared, b"model = \"fixture\"\n")?;
        prepare(&root, ".staging-job_0123456789abcdef", &shared)?;
        assert!(
            root.join("codex-instances/.staging-job_0123456789abcdef")
                .is_dir()
        );

        antigravity_root(&root)?;
        let stage_name = ".staging-0123456789abcdef";
        prepare_antigravity(&root, stage_name, b"<busconfig/>")?;
        let policy = crate::read::ReadPolicy::capped(4096)
            .mode(crate::read::Mode::OwnerOnly)
            .ancestors(crate::read::Ancestors::NoLinkBelow(&root));
        let bus = root
            .join("antigravity-signin")
            .join(stage_name)
            .join("session-bus.conf");
        let stub = root
            .join("antigravity-signin")
            .join(stage_name)
            .join("browser-stubs/xdg-open");
        assert!(matches!(
            crate::read::read(&bus, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"<busconfig/>"
        ));
        assert!(matches!(
            crate::read::read(&stub, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"#!/bin/sh\nexit 0\n"
        ));

        assert!(claim_antigravity_marker(
            &root,
            "fixture.running",
            ".marker-0123456789abcdef",
            b"holder-one"
        )?);
        assert!(!claim_antigravity_marker(
            &root,
            "fixture.running",
            ".marker-fedcba9876543210",
            b"holder-two"
        )?);
        assert!(
            !root
                .join("antigravity-signin/.marker-fedcba9876543210")
                .exists()
        );
        let marker = root.join("antigravity-signin/fixture.running");
        assert!(matches!(
            crate::read::read(&marker, &policy),
            crate::read::Read::Bytes(ref bytes, _) if bytes == b"holder-one"
        ));
        let (dev, ino) = marker_identity(&marker)?;
        assert!(!remove_antigravity_marker(
            &root,
            "fixture.running",
            dev,
            ino.wrapping_add(1)
        )?);
        assert!(marker.exists());
        assert!(remove_antigravity_marker(
            &root,
            "fixture.running",
            dev,
            ino
        )?);
        assert!(!marker.exists());
        Ok(())
    }

    #[test]
    fn failed_staged_write_leaves_no_incomplete_file_or_lock_folder()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, root) = temp_root()?;
        AntigravityMaintenanceLease::initialize(&root)?;
        let parent = root.join("antigravity-profiles");
        let root_dir = open_owned_dir(&root)?;
        let parent_dir = open_owned_child_dir(&root_dir, "antigravity-profiles", true)?;

        let partial = create_file_at_with(&parent_dir, "partial.tmp", 0o600, |file| {
            file.write_all(b"incomplete")?;
            Err(io::Error::other("simulated write failure"))
        });
        assert!(partial.is_err());
        assert!(!parent.join("partial.tmp").exists());

        let failed_lock = stage_lock_folder_with_writer(
            &parent_dir,
            &parent,
            ".transaction-lock.new-",
            &mut || {},
            |file| {
                file.write_all(b"partial-holder")?;
                Err(io::Error::other("simulated holder failure"))
            },
        );
        assert!(failed_lock.is_err());
        assert_eq!(fs::read_dir(&parent)?.count(), 0);
        Ok(())
    }
}
