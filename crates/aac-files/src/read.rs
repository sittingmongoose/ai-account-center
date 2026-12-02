//! The one hardened read (L2). Every Rust reader of a private or reference file opens it here.
//! With [`Ancestors::NoLinkBelow`] on Unix the folders below the base are opened as a descriptor
//! chain (`openat`, each `O_NOFOLLOW | O_DIRECTORY`) while they are checked, and the leaf is
//! lstat'd and opened relative to the pinned parent: a folder swapped for a link at any point
//! cannot redirect the read (Wonder L12). The leaf itself: one `lstat`, one open with
//! `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY | O_CLOEXEC`, then every decision on that descriptor's
//! `fstat` plus a (dev, ino) identity check against the `lstat`, so a link, FIFO or other file
//! swapped in at the final name cannot change what is read either. With [`Ancestors::Any`] the
//! caller admitted the folders (or the reference follows them) and the leaf is opened by path;
//! the identity check still holds for the final name. Windows also opens each component relative
//! to its parent's handle for [`Ancestors::NoLinkBelow`], refusing reparse points. Windows named
//! reads retain the plain open (no `O_NOFOLLOW`) and do not apply Unix mode or inode checks;
//! `Mode::OwnerOnly` checks Windows ownership and the DACL on the opened file.
//!
//! The policy names the rules; [`Read`] names what was found. Each caller maps a [`Read`] to its
//! own reference's meaning (absent, unseen, incomplete or a fallback): this module never decides
//! that a refused file reads as empty.
#[cfg(not(windows))]
use crate::path;
#[cfg(not(any(unix, windows)))]
use crate::path::Walk;
use std::{
    fmt,
    fs::{self, File},
    io::{self, Read as _},
    path::{Path, PathBuf},
};

/// The descriptor's own metadata (`fstat`), never the path's.
pub type Meta = fs::Metadata;

/// The facts every admission check reads, from an `lstat`, an `fstatat` or an `fstat`.
///
/// Owner, mode and identity are Unix facts: Windows has no owner check, no POSIX bits and no
/// `(dev, ino)` pair to compare, so those checks are not compiled there. Keeping the methods out
/// of the trait on Windows is what let them stay warning-free under `-D warnings`.
/// The Windows `OwnerOnly` policy checks the opened file's security descriptor separately.
trait Facts {
    fn link(&self) -> bool;
    fn regular(&self) -> bool;
    fn directory(&self) -> bool;
    fn size(&self) -> u64;
    #[cfg(unix)]
    fn owner(&self) -> u32;
    #[cfg(unix)]
    fn bits(&self) -> u32;
    #[cfg(unix)]
    fn device(&self) -> u64;
    #[cfg(unix)]
    fn inode(&self) -> u64;
}

impl Facts for fs::Metadata {
    fn link(&self) -> bool {
        self.file_type().is_symlink()
    }
    fn regular(&self) -> bool {
        self.is_file()
    }
    fn directory(&self) -> bool {
        self.is_dir()
    }
    fn size(&self) -> u64 {
        self.len()
    }
    #[cfg(unix)]
    fn owner(&self) -> u32 {
        use std::os::unix::fs::MetadataExt;
        self.uid()
    }
    #[cfg(unix)]
    fn bits(&self) -> u32 {
        use std::os::unix::fs::MetadataExt;
        self.mode()
    }
    #[cfg(unix)]
    fn device(&self) -> u64 {
        use std::os::unix::fs::MetadataExt;
        self.dev()
    }
    #[cfg(unix)]
    fn inode(&self) -> u64 {
        use std::os::unix::fs::MetadataExt;
        self.ino()
    }
}

// Share the conversion with a cfg-independent test at both mode_t widths: Darwin uses u16,
// Linux uses u32. Keep the cast even where it is an identity conversion.
#[cfg(any(unix, test))]
macro_rules! mode_bits {
    ($mode:expr) => {{
        #[allow(clippy::unnecessary_cast)]
        {
            $mode as u32
        }
    }};
}

/// An `fstatat` result: the leaf's facts before it is opened, relative to the pinned parent.
#[cfg(unix)]
struct RawStat(libc::stat);

#[cfg(unix)]
impl Facts for RawStat {
    fn link(&self) -> bool {
        self.0.st_mode & libc::S_IFMT == libc::S_IFLNK
    }
    fn regular(&self) -> bool {
        self.0.st_mode & libc::S_IFMT == libc::S_IFREG
    }
    fn directory(&self) -> bool {
        self.0.st_mode & libc::S_IFMT == libc::S_IFDIR
    }
    fn size(&self) -> u64 {
        u64::try_from(self.0.st_size).unwrap_or(0)
    }
    fn owner(&self) -> u32 {
        self.0.st_uid
    }
    fn bits(&self) -> u32 {
        mode_bits!(self.0.st_mode)
    }
    // dev_t and ino_t are platform-sized (already u64 on Linux, signed on macOS).
    #[allow(clippy::unnecessary_cast)]
    fn device(&self) -> u64 {
        self.0.st_dev as u64
    }
    #[allow(clippy::unnecessary_cast)]
    fn inode(&self) -> u64 {
        self.0.st_ino as u64
    }
}

/// What a link at the final name means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaf {
    /// [`Read::Link`]: never followed, never opened.
    Refuse,
    /// [`Read::Absent`], for readers whose reference treats a linked file as missing.
    Absent,
}

/// Which folders on the way to the file must not be links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ancestors<'a> {
    /// Not checked (the caller admitted the folders, or the reference follows them).
    Any,
    /// No folder strictly between this base and the file is a link ([`Read::Link`]); a path not
    /// below the base is [`Read::Unproved`].
    NoLinkBelow(&'a Path),
}

/// Who must own the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Anyone.
    Any,
    /// This process's user ([`Read::Foreign`] otherwise; Windows has no such check).
    Mine,
}

/// Which permissions the file may grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Any.
    Any,
    /// No group or other bit (`mode & 0o077 == 0`, TS `isPrivate`); [`Read::BadMode`] otherwise.
    /// Windows reports no POSIX bits, so every file passes there.
    Private,
    /// The current user owns the file. Unix admits only owner mode bits. Windows admits
    /// an ACL with grants only to the owner, verified on the opened descriptor.
    OwnerOnly,
}

/// One reader's rules. Build it with [`ReadPolicy::capped`] and the setters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadPolicy<'a> {
    /// At most this many bytes; `cap + 1` are read, so growth during the read is caught.
    /// `u64::MAX` is no cap (header readers that apply their own size rules after the open).
    pub cap: u64,
    /// A link at the final name.
    pub leaf: Leaf,
    /// Links on the folders above it.
    pub ancestors: Ancestors<'a>,
    /// The owner rule.
    pub owner: Owner,
    /// The mode rule.
    pub mode: Mode,
}

impl<'a> ReadPolicy<'a> {
    /// A regular file of at most `cap` bytes, a final link refused, nothing else checked.
    pub const fn capped(cap: u64) -> Self {
        Self {
            cap,
            leaf: Leaf::Refuse,
            ancestors: Ancestors::Any,
            owner: Owner::Any,
            mode: Mode::Any,
        }
    }
    /// The same policy with another leaf rule.
    pub const fn leaf(mut self, leaf: Leaf) -> Self {
        self.leaf = leaf;
        self
    }
    /// The same policy with another ancestor rule.
    pub const fn ancestors(mut self, ancestors: Ancestors<'a>) -> Self {
        self.ancestors = ancestors;
        self
    }
    /// The same policy with another owner rule.
    pub const fn owner(mut self, owner: Owner) -> Self {
        self.owner = owner;
        self
    }
    /// The same policy with another mode rule.
    pub const fn mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }
}

/// What one read found. Only `Bytes` carries content.
pub enum Read {
    /// The whole file (at most the cap) and the metadata of the descriptor it came from.
    Bytes(Vec<u8>, Box<Meta>),
    /// No such name (`ENOENT`). A folder on the way that is not a folder is
    /// `Unreadable(NotADirectory)`: readers whose reference counts that as missing say so.
    Absent,
    /// The final name, or (with [`Ancestors::NoLinkBelow`]) a folder above it, is a link.
    Link,
    /// Not this user's file ([`Owner::Mine`]).
    Foreign,
    /// A group or other permission bit ([`Mode::Private`]).
    BadMode,
    /// A directory, by its `lstat` or by the opened descriptor.
    Directory,
    /// A FIFO, socket or device, by its `lstat` or by the opened descriptor.
    NotRegular,
    /// Over the cap, by its metadata or by the bytes read.
    TooLarge,
    /// An `lstat`, open, `fstat` or read error (never `ENOENT` at the first `lstat`).
    Unreadable(io::ErrorKind),
    /// A step of the pinned ancestor chain failed before the leaf was opened — the base or a
    /// folder below it, or the leaf's own `lstat` through its pinned parent. A denied chain
    /// cannot prove the reference's named read would fail on platforms without a search-capable
    /// descriptor, so callers that must match the reference decline rather than answer.
    ChainUnreadable(io::ErrorKind),
    /// The descriptor is not the file the path named when it was checked (replaced, removed or
    /// linked in between), or the path is not below the policy's base.
    Unproved,
}

impl fmt::Debug for Read {
    // Never prints file contents: private files hold credentials.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Read::Bytes(bytes, _) => write!(f, "Bytes({} bytes)", bytes.len()),
            Read::Absent => f.write_str("Absent"),
            Read::Link => f.write_str("Link"),
            Read::Foreign => f.write_str("Foreign"),
            Read::BadMode => f.write_str("BadMode"),
            Read::Directory => f.write_str("Directory"),
            Read::NotRegular => f.write_str("NotRegular"),
            Read::TooLarge => f.write_str("TooLarge"),
            Read::Unreadable(kind) => write!(f, "Unreadable({kind:?})"),
            Read::ChainUnreadable(kind) => write!(f, "ChainUnreadable({kind:?})"),
            Read::Unproved => f.write_str("Unproved"),
        }
    }
}

/// Read one file under `policy`.
pub fn read(path: &Path, policy: &ReadPolicy) -> Read {
    read_with(path, policy, &mut |_| {})
}

#[cfg(unix)]
pub(crate) fn read_at(dir: &File, leaf: &std::ffi::OsStr, policy: &ReadPolicy) -> Read {
    let before = match stat_at(dir, leaf) {
        Ok(stat) => stat,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Read::Absent,
        Err(error) => return Read::Unreadable(error.kind()),
    };
    if before.link() {
        return match policy.leaf {
            Leaf::Refuse => Read::Link,
            Leaf::Absent => Read::Absent,
        };
    }
    if let Err(outcome) = admit(&before, policy) {
        return outcome;
    }
    let file = match open_at(
        Some(dir),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY,
    ) {
        Ok(file) => file,
        Err(error) if replaced(&error) => return Read::Unproved,
        Err(error) => return Read::Unreadable(error.kind()),
    };
    let (file, meta) = match opened_checks(file, &before, policy) {
        Ok(opened) => opened,
        Err(outcome) => return outcome,
    };
    let mut bytes = Vec::new();
    if let Err(error) = (&file)
        .take(policy.cap.saturating_add(1))
        .read_to_end(&mut bytes)
    {
        return Read::Unreadable(error.kind());
    }
    if bytes.len() as u64 > policy.cap {
        return Read::TooLarge;
    }
    Read::Bytes(bytes, Box::new(meta))
}

/// The lifecycle private-JSON policy. A registered store may live in a symlinked
/// directory, but its target must be a directory and must not be world-writable.
pub fn private_store(path: &Path, cap: u64) -> Read {
    #[cfg(unix)]
    {
        let Some(parent) = path.parent() else {
            return Read::Unproved;
        };
        match fs::metadata(parent) {
            Ok(meta) if meta.is_dir() && meta.bits() & 0o002 == 0 => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Read::Absent,
            _ => return Read::Unproved,
        }
    }
    read(path, &ReadPolicy::capped(cap).mode(Mode::Private))
}

/// Check the key store's private, non-link directory before reading key metadata.
pub fn private_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        #[cfg(unix)]
        if meta.bits() & 0o077 != 0 {
            return false;
        }
        meta.is_dir() && !meta.file_type().is_symlink()
    })
}

/// Open one file under `policy` for a reader that needs only part of it (an archive header, a
/// byte range). The cap applies to the metadata; the caller bounds what it reads.
pub fn open(path: &Path, policy: &ReadPolicy) -> Result<(File, Meta), Read> {
    open_with(path, policy, &mut |_| {})
}

/// The path the kernel holds for an open descriptor (`/proc/self/fd/N`), for readers whose
/// reference confines the resolved path; `None` where the platform cannot say.
#[allow(unsafe_code)]
pub fn opened_path(file: &File) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
        };
        let handle = file.as_raw_handle();
        let mut buffer = vec![0u16; 512];
        let length = loop {
            // SAFETY: the buffer is a live, zeroed u16 slice and the handle is owned by `file`.
            let written = unsafe {
                GetFinalPathNameByHandleW(
                    handle,
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
                )
            };
            if written == 0 {
                return None;
            }
            let length = written as usize;
            if length < buffer.len() {
                break length;
            }
            buffer.resize(length + 1, 0);
        };
        Some(PathBuf::from(std::ffi::OsString::from_wide(
            &buffer[..length],
        )))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        None
    }
}

/// Where the test seam runs: after the ancestor phase, before the leaf's `lstat` (`Walk`), after
/// every check on the path, before the open (`Open`), and after every check on the descriptor,
/// before the bytes are read (`Read`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Walk,
    Open,
    Read,
}

fn read_with(path: &Path, policy: &ReadPolicy, between: &mut dyn FnMut(Stage)) -> Read {
    let (file, meta) = match open_with(path, policy, between) {
        Ok(opened) => opened,
        Err(outcome) => return outcome,
    };
    between(Stage::Read);
    let mut bytes = Vec::new();
    if let Err(error) = (&file)
        .take(policy.cap.saturating_add(1))
        .read_to_end(&mut bytes)
    {
        return Read::Unreadable(error.kind());
    }
    if bytes.len() as u64 > policy.cap {
        return Read::TooLarge;
    }
    Read::Bytes(bytes, Box::new(meta))
}

fn open_with(
    path: &Path,
    policy: &ReadPolicy,
    between: &mut dyn FnMut(Stage),
) -> Result<(File, Meta), Read> {
    let (file, meta) = open_path(path, policy, between)?;
    // Check the final data handle regardless of how the path was resolved.
    #[cfg(windows)]
    if policy.mode == Mode::OwnerOnly {
        crate::windows_acl::admit_owner_only(&file)?;
    }
    Ok((file, meta))
}

fn open_path(
    path: &Path,
    policy: &ReadPolicy,
    between: &mut dyn FnMut(Stage),
) -> Result<(File, Meta), Read> {
    if let Ancestors::NoLinkBelow(base) = policy.ancestors {
        #[cfg(any(unix, windows))]
        return open_below(base, path, policy, between);
        #[cfg(not(any(unix, windows)))]
        match path::walk(base, path, false) {
            Walk::Clear => {}
            Walk::Link => return Err(Read::Link),
            Walk::Outside => return Err(Read::Unproved),
            Walk::Failed(kind) => return Err(Read::Unreadable(kind)),
        }
    }
    between(Stage::Walk);
    open_named(path, policy, between)
}

/// The leaf by its full path: one `lstat`, the path-only admission, then the descriptor checks.
fn open_named(
    path: &Path,
    policy: &ReadPolicy,
    between: &mut dyn FnMut(Stage),
) -> Result<(File, Meta), Read> {
    let before = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[cfg(windows)]
            if error.raw_os_error()
                == Some(windows_sys::Win32::Foundation::ERROR_PATH_NOT_FOUND as i32)
            {
                return Err(missing_windows_path(path));
            }
            return Err(Read::Absent);
        }
        Err(error) => return Err(Read::Unreadable(error.kind())),
    };
    if before.link() {
        return Err(match policy.leaf {
            Leaf::Refuse => Read::Link,
            Leaf::Absent => Read::Absent,
        });
    }
    // Decide what the path alone can: an unusual, oversized, foreign or loose file is never opened.
    admit(&before, policy)?;
    between(Stage::Open);
    let file = open_descriptor(path).map_err(|error| {
        if replaced(&error) {
            Read::Unproved
        } else {
            Read::Unreadable(error.kind())
        }
    })?;
    opened_checks(file, &before, policy)
}

/// Windows reports a child of a regular file as a missing path. Distinguish that
/// from a genuinely absent name without opening an entry for data.
#[cfg(windows)]
fn missing_windows_path(path: &Path) -> Read {
    for ancestor in path
        .ancestors()
        .skip(1)
        .take_while(|p| !p.as_os_str().is_empty())
    {
        match fs::metadata(ancestor) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => return Read::Unreadable(io::ErrorKind::NotADirectory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Read::Unreadable(error.kind()),
        }
    }
    Read::Absent
}

/// The leaf relative to a pinned chain of the folders below `base` (Wonder L12). Each folder is
/// opened `O_NOFOLLOW | O_DIRECTORY` as it is checked, so a later swap of any of them cannot
/// redirect the leaf's `lstat` or open. `base` itself may be a link: the caller admitted it (the
/// walk never checked it). Search-capable descriptors preserve access through search-only
/// folders; other platforms retain the read-only open. A chain step's failure (the leaf's
/// `lstat` included) is `ChainUnreadable`, so callers can decline a denied chain while a
/// denied leaf itself stays `Unreadable` (qwen lane 2 recheck L1).
#[cfg(unix)]
fn open_below(
    base: &Path,
    path: &Path,
    policy: &ReadPolicy,
    between: &mut dyn FnMut(Stage),
) -> Result<(File, Meta), Read> {
    let Ok(rest) = path.strip_prefix(base) else {
        return Err(Read::Unproved);
    };
    let parts: Vec<_> = rest.components().collect();
    let mut dir = open_at(None, base.as_os_str(), directory_flags()).map_err(chain_error)?;
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        // Check the name, then pin it: a link is refused before the open, and a swap between
        // the two is caught by the open's own `O_NOFOLLOW | O_DIRECTORY`.
        let stat = stat_at(&dir, part.as_os_str()).map_err(chain_error)?;
        if stat.link() {
            return Err(Read::Link);
        }
        dir = open_at(
            Some(&dir),
            part.as_os_str(),
            directory_flags() | libc::O_NOFOLLOW,
        )
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ELOOP) => Read::Link,
            // O_DIRECTORY reports a link as ENOTDIR: say which the name became.
            Some(libc::ENOTDIR) => match stat_at(&dir, part.as_os_str()) {
                Ok(now) if now.link() => Read::Link,
                _ => Read::Unreadable(io::ErrorKind::NotADirectory),
            },
            _ => chain_error(error),
        })?;
    }
    between(Stage::Walk);
    let leaf = parts
        .last()
        .map_or(std::ffi::OsStr::new("."), |part| part.as_os_str());
    // The leaf's stat goes through the pinned parent: its denial is the chain's, not the
    // leaf's — the file itself was never opened (qwen lane 2 recheck L1).
    let before = stat_at(&dir, leaf).map_err(chain_error)?;
    if before.link() {
        return Err(match policy.leaf {
            Leaf::Refuse => Read::Link,
            Leaf::Absent => Read::Absent,
        });
    }
    // Decide what the pinned name alone can: an unusual, oversized, foreign or loose file is
    // never opened.
    admit(&before, policy)?;
    between(Stage::Open);
    let file = open_at(
        Some(&dir),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY,
    )
    .map_err(|error| {
        if replaced(&error) {
            Read::Unproved
        } else {
            Read::Unreadable(error.kind())
        }
    })?;
    opened_checks(file, &before, policy)
}

/// Pin the admitted base and resolve one component at a time with an NT directory handle.
#[cfg(windows)]
fn open_below(
    base: &Path,
    path: &Path,
    policy: &ReadPolicy,
    between: &mut dyn FnMut(Stage),
) -> Result<(File, Meta), Read> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Component;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
        FILE_TRAVERSE, SYNCHRONIZE,
    };

    let mut parts = path
        .strip_prefix(base)
        .map_err(|_| Read::Unproved)?
        .components();
    let Some(leaf) = parts.next_back() else {
        between(Stage::Walk);
        return open_named(path, policy, between);
    };
    let Component::Normal(leaf) = leaf else {
        return Err(Read::Unproved);
    };
    let directory_access = FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    // The caller admitted the base itself, including any link through which it is reached.
    let mut dir = fs::OpenOptions::new()
        .access_mode(directory_access)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(base)
        .map_err(chain_error)?;
    if !dir.metadata().map_err(chain_error)?.is_dir() {
        return Err(Read::Unreadable(io::ErrorKind::NotADirectory));
    }
    for part in parts {
        let Component::Normal(part) = part else {
            return Err(Read::Unproved);
        };
        dir = windows_open_at(&dir, part, directory_access).map_err(chain_error)?;
        let meta = dir.metadata().map_err(chain_error)?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Read::Link);
        }
        if !meta.is_dir() {
            return Err(Read::Unreadable(io::ErrorKind::NotADirectory));
        }
    }
    between(Stage::Walk);

    let leaf_handle =
        windows_open_at(&dir, leaf, FILE_READ_ATTRIBUTES | SYNCHRONIZE).map_err(chain_error)?;
    let before = leaf_handle.metadata().map_err(chain_error)?;
    if before.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(match policy.leaf {
            Leaf::Refuse => Read::Link,
            Leaf::Absent => Read::Absent,
        });
    }
    admit(&before, policy)?;
    between(Stage::Open);
    let file = windows_open_data(&leaf_handle)?;
    let meta = file
        .metadata()
        .map_err(|error| Read::Unreadable(error.kind()))?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Read::Unproved);
    }
    admit(&meta, policy)?;
    Ok((file, meta))
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_open_at(dir: &File, name: &std::ffi::OsStr, access: u32) -> io::Result<File> {
    use std::os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle},
    };
    use windows_sys::{
        Wdk::{
            Foundation::OBJECT_ATTRIBUTES,
            Storage::FileSystem::{
                FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtOpenFile,
            },
        },
        Win32::{
            Foundation::{OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING},
            Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE},
            System::IO::IO_STATUS_BLOCK,
        },
    };

    let mut name: Vec<u16> = name.encode_wide().collect();
    if [0, b'/', b':', b'\\']
        .into_iter()
        .any(|ch| name.contains(&u16::from(ch)))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let length =
        u16::try_from(name.len().saturating_mul(2)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: name.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &mut name,
        Attributes: OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    let mut handle = std::ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: attributes name one component of the live directory handle. Both output
    // pointers are writable and the synchronous operation finishes before they go away.
    let status = unsafe {
        NtOpenFile(
            &mut handle,
            access,
            &attributes,
            &mut status_block,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
    };
    if status < 0 {
        // SAFETY: this function only takes an NTSTATUS value.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    // SAFETY: the successful call transferred this new file handle to us.
    Ok(unsafe { File::from_raw_handle(handle) })
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_open_data(checked: &File) -> Result<File, Read> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, ReOpenFile,
        },
    };
    // SAFETY: checked owns a valid handle. ReOpenFile opens that same object for data access.
    let handle = unsafe {
        ReOpenFile(
            checked.as_raw_handle(),
            FILE_GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        return Err(if replaced(&error) {
            Read::Unproved
        } else {
            Read::Unreadable(error.kind())
        });
    }
    // SAFETY: ReOpenFile returned a distinct owned handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// Pin a directory without requiring listing permission where the platform supports it.
#[cfg(unix)]
fn directory_flags() -> libc::c_int {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let access = libc::O_PATH;
    #[cfg(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "solaris",
        target_os = "illumos"
    ))]
    let access = libc::O_SEARCH;
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "solaris",
        target_os = "illumos"
    )))]
    let access = libc::O_RDONLY;
    access | libc::O_DIRECTORY
}

/// Whether this platform pins ancestors with a search-capable descriptor (`O_PATH` or
/// `O_SEARCH`), so a denied chain is told apart from a denied leaf and search-only folders
/// still read. Callers that must match a named-read reference decline a `ChainUnreadable`
/// everywhere, and a leaf `PermissionDenied` only where this is false.
pub const fn search_capable() -> bool {
    cfg!(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "solaris",
        target_os = "illumos"
    ))
}

/// The descriptor's own admission: type, identity against the earlier stat, then owner/mode/size.
fn opened_checks<B: Facts>(
    file: File,
    before: &B,
    policy: &ReadPolicy,
) -> Result<(File, Meta), Read> {
    let opened = file
        .metadata()
        .map_err(|error| Read::Unreadable(error.kind()))?;
    if !opened.is_file() {
        return Err(non_regular(&opened));
    }
    if !same_file(before, &opened) {
        return Err(Read::Unproved);
    }
    // The descriptor is authoritative: the same inode may have grown or changed hands.
    admit(&opened, policy)?;
    Ok((file, opened))
}

/// A chain step's error: the leaf was never opened. Missing is absent and a non-folder the
/// named unreadable; any other failure names the chain, so a caller can tell a denied
/// ancestor from a denied leaf (qwen lane 2 recheck L1).
#[cfg(any(unix, windows))]
fn chain_error(error: io::Error) -> Read {
    match error.kind() {
        io::ErrorKind::NotFound => Read::Absent,
        io::ErrorKind::NotADirectory => Read::Unreadable(io::ErrorKind::NotADirectory),
        kind => Read::ChainUnreadable(kind),
    }
}

/// The leaf's `lstat` relative to the pinned parent (`AT_SYMLINK_NOFOLLOW`).
#[cfg(unix)]
#[allow(unsafe_code)]
fn stat_at(dir: &File, name: &std::ffi::OsStr) -> io::Result<RawStat> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "interior NUL in path"))?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == 0 {
        Ok(RawStat(stat))
    } else {
        Err(io::Error::last_os_error())
    }
}

/// One open of the chain: relative to the pinned parent when there is one, `O_CLOEXEC` always.
#[cfg(unix)]
#[allow(unsafe_code)]
fn open_at(dir: Option<&File>, name: &std::ffi::OsStr, flags: libc::c_int) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "interior NUL in path"))?;
    let fd = unsafe {
        match dir {
            Some(dir) => libc::openat(dir.as_raw_fd(), name.as_ptr(), flags | libc::O_CLOEXEC, 0),
            None => libc::open(name.as_ptr(), flags | libc::O_CLOEXEC, 0),
        }
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

fn admit<S: Facts>(meta: &S, policy: &ReadPolicy) -> Result<(), Read> {
    if !meta.regular() {
        return Err(non_regular(meta));
    }
    if meta.size() > policy.cap {
        return Err(Read::TooLarge);
    }
    if (policy.owner == Owner::Mine || policy.mode == Mode::OwnerOnly) && foreign_owner(meta) {
        return Err(Read::Foreign);
    }
    if policy.mode != Mode::Any && loose(meta) {
        return Err(Read::BadMode);
    }
    Ok(())
}

fn non_regular(meta: &impl Facts) -> Read {
    if meta.directory() {
        Read::Directory
    } else {
        Read::NotRegular
    }
}

/// Not this process's user; Windows has no such check.
fn foreign_owner<S: Facts>(meta: &S) -> bool {
    #[cfg(unix)]
    {
        meta.owner() != path::uid()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

fn loose<S: Facts>(meta: &S) -> bool {
    #[cfg(unix)]
    {
        meta.bits() & 0o077 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

/// An open error that means the name changed after its `lstat`: a link (`ELOOP` under
/// `O_NOFOLLOW`) or nothing (`ENOENT`) where a regular file was.
fn replaced(error: &io::Error) -> bool {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return true;
    }
    error.kind() == io::ErrorKind::NotFound
}

fn open_descriptor(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC);
    }
    options.open(path)
}

fn same_file<B: Facts, O: Facts>(before: &B, opened: &O) -> bool {
    #[cfg(unix)]
    {
        (before.device(), before.inode()) == (opened.device(), opened.inode())
    }
    #[cfg(not(unix))]
    {
        let _ = (before, opened);
        true
    }
}

/// Why a bounded listing stopped early.
#[derive(Debug)]
pub enum Listed {
    /// More entries than the cap.
    TooMany,
    /// One entry could not be read.
    Entry(io::Error),
}

/// Whether the named entry exists, including a dangling link.
pub fn entry_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// A folder listing that yields at most `cap` entries, then [`Listed::TooMany`] once if there
/// are more. Entry errors are passed through in place, so each caller keeps its reference's
/// order of checks (a count bound on the raw listing, before any filtering).
pub struct Entries {
    inner: fs::ReadDir,
    left: usize,
    done: bool,
}

/// List `dir` with a count cap (the caller has already admitted the folder itself).
pub fn entries(dir: &Path, cap: usize) -> io::Result<Entries> {
    Ok(Entries {
        inner: fs::read_dir(dir)?,
        left: cap,
        done: false,
    })
}

impl Iterator for Entries {
    type Item = Result<fs::DirEntry, Listed>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let Some(item) = self.inner.next() else {
            self.done = true;
            return None;
        };
        if self.left == 0 {
            self.done = true;
            return Some(Err(Listed::TooMany));
        }
        self.left -= 1;
        Some(item.map_err(Listed::Entry))
    }
}

/// The facts a share scanner's stat-then-read rule needs (R4): what Node's `fs.stat` reports,
/// without opening the file. A final link is followed here, as `fs.stat` follows it; the
/// reader's own hardened open ([`read`]) still refuses it. Times are epoch milliseconds with
/// the platform's sub-millisecond precision, as Node's `mtimeMs` and `ctimeMs` (on Windows
/// `ctime` is the creation time, which is what Node reports there).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    /// The file's size in bytes.
    pub size: u64,
    /// Last modification, epoch milliseconds.
    pub mtime_ms: f64,
    /// Last status change (Windows: creation), epoch milliseconds.
    pub ctime_ms: f64,
    /// Device id (0 where the platform does not report one).
    pub device: u64,
    /// Inode (0 where the platform does not report one).
    pub inode: u64,
    /// A regular file.
    pub file: bool,
    /// A folder.
    pub dir: bool,
}

/// One `fs.stat`: the path's facts after following links, or the OS error (the scanner tells
/// `ENOENT` and `ESTALE` apart by its raw code, as the TS readers do).
pub fn stat(path: &Path) -> io::Result<Stat> {
    let meta = fs::metadata(path)?;
    #[cfg(unix)]
    let (mtime_ms, ctime_ms, device, inode) = {
        use std::os::unix::fs::MetadataExt;
        (
            meta.mtime() as f64 * 1000.0 + meta.mtime_nsec() as f64 / 1e6,
            meta.ctime() as f64 * 1000.0 + meta.ctime_nsec() as f64 / 1e6,
            meta.dev(),
            meta.ino(),
        )
    };
    #[cfg(not(unix))]
    let (mtime_ms, ctime_ms, device, inode) = {
        let ms = |time: std::time::SystemTime| {
            time.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0)
        };
        (
            meta.modified().map(ms).unwrap_or(0.0),
            meta.created().map(ms).unwrap_or(0.0),
            0,
            0,
        )
    };
    Ok(Stat {
        size: meta.len(),
        mtime_ms,
        ctime_ms,
        device,
        inode,
        file: meta.is_file(),
        dir: meta.is_dir(),
    })
}

#[cfg(test)]
mod tests {
    //! One test per rule. Each was also run against a copy of this module with that rule
    //! removed, and failed there (README-L2-files.md, "Fails before").
    use super::*;

    fn plain(cap: u64) -> ReadPolicy<'static> {
        ReadPolicy::capped(cap)
    }

    #[test]
    fn stat_mode_bits_widen_both_narrow_and_wide_platform_types() {
        // Removing the shared cast fails to compile this u16 case even on Linux.
        let narrow: u32 = mode_bits!(0o100600_u16);
        let wide: u32 = mode_bits!(0o100600_u32);
        assert_eq!(narrow, wide);
        assert_eq!(narrow, 0o100600);
    }

    #[test]
    fn an_ordinary_file_is_read_whole() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.json");
        fs::write(&file, b"{}")?;
        assert!(matches!(read(&file, &plain(2)), Read::Bytes(ref b, _) if b == b"{}"));
        assert!(matches!(
            read(&dir.path().join("none"), &plain(9)),
            Read::Absent
        ));
        // A file below a file: not "absent", so each reader states its reference's meaning.
        assert!(matches!(
            read(&file.join("below"), &plain(9)),
            Read::Unreadable(io::ErrorKind::NotADirectory)
        ));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn an_open_windows_file_proves_its_canonical_path() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("rapport-é.json");
        fs::write(&path, b"{}")?;
        let file = File::open(&path)?;

        assert_eq!(opened_path(&file), Some(path.canonicalize()?));
        Ok(())
    }

    #[test]
    fn oversize_by_metadata_and_by_bytes_read() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.json");
        fs::write(&file, b"12345678")?;
        assert!(matches!(read(&file, &plain(8)), Read::Bytes(..)));
        assert!(matches!(read(&file, &plain(7)), Read::TooLarge));
        // Growth of the same inode after the path check: the descriptor's size decides; after the
        // descriptor check: the cap + 1 read catches it.
        for stage in [Stage::Open, Stage::Read] {
            fs::write(&file, b"12345678")?;
            let mut grow = |now| {
                if now == stage {
                    let _ = fs::OpenOptions::new()
                        .append(true)
                        .open(&file)
                        .and_then(|mut f| io::Write::write_all(&mut f, b"9"));
                }
            };
            assert!(
                matches!(read_with(&file, &plain(8), &mut grow), Read::TooLarge),
                "{stage:?}"
            );
        }
        // `u64::MAX` reads without a cap.
        assert!(matches!(read(&file, &plain(u64::MAX)), Read::Bytes(ref b, _) if b.len() == 9));
        // Oversized by its metadata: never opened (this one could not be).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o000))?;
            let unopenable = fs::File::open(&file).is_err();
            assert!(matches!(read(&file, &plain(8)), Read::TooLarge));
            if unopenable {
                assert!(matches!(
                    read(&file, &plain(9)),
                    Read::Unreadable(io::ErrorKind::PermissionDenied)
                ));
            }
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_final_link_is_never_followed() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.json");
        fs::write(&file, b"{}")?;
        let link = dir.path().join("link.json");
        symlink(&file, &link)?;
        assert!(matches!(read(&link, &plain(1 << 20)), Read::Link));
        assert!(matches!(
            read(&link, &plain(1 << 20).leaf(Leaf::Absent)),
            Read::Absent
        ));
        let dangling = dir.path().join("dangling");
        symlink(dir.path().join("none"), &dangling)?;
        assert!(matches!(read(&dangling, &plain(9)), Read::Link));
        assert!(matches!(open(&link, &plain(9)), Err(Read::Link)));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_folder_below_the_base_is_refused() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let sub = dir.path().join("sub");
        fs::create_dir(&sub)?;
        fs::write(sub.join("x.json"), b"{}")?;
        symlink(&sub, dir.path().join("alias"))?;
        let below = |base| plain(9).ancestors(Ancestors::NoLinkBelow(base));
        let through = dir.path().join("alias/x.json");
        assert!(matches!(read(&through, &plain(9)), Read::Bytes(..)));
        assert!(matches!(read(&through, &below(dir.path())), Read::Link));
        assert!(matches!(
            read(&sub.join("x.json"), &below(dir.path())),
            Read::Bytes(..)
        ));
        assert!(matches!(
            read(&dir.path().join("gone/x.json"), &below(dir.path())),
            Read::Absent
        ));
        assert!(matches!(
            read(&sub.join("x.json"), &below(Path::new("/elsewhere"))),
            Read::Unproved
        ));
        Ok(())
    }

    /// The child marker for [`as_unprivileged`]: set only in the process that has dropped uid.
    #[cfg(unix)]
    const UNPRIVILEGED_CHILD: &str = "AAC_READ_UNPRIVILEGED_CHILD";

    /// Run one permission-sensitive case in a child that has dropped to an unprivileged uid.
    /// Root bypasses every permission check the fixtures rely on, so on a root runner the case
    /// runs here instead of returning `Ok(())` unasserted. The child must really run and pass:
    /// a filter that matches nothing fails here rather than passing silently.
    #[cfg(unix)]
    fn as_unprivileged(name: &str) -> io::Result<()> {
        use std::os::unix::fs::{PermissionsExt, chown};
        use std::os::unix::process::CommandExt;
        let scratch = tempfile::tempdir()?;
        fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o777))?;
        chown(scratch.path(), Some(65534), Some(65534))?;
        // The checkout the suite runs from is usually private to its own user, so the child
        // gets a copy of this binary that it can execute.
        let binary = scratch.path().join("test-binary");
        fs::copy(std::env::current_exe()?, &binary)?;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))?;
        chown(&binary, Some(65534), Some(65534))?;
        let output = std::process::Command::new(&binary)
            .arg(name)
            .arg("--test-threads=1")
            .env(UNPRIVILEGED_CHILD, "1")
            .env("TMPDIR", scratch.path())
            .uid(65534)
            .gid(65534)
            .output()?;
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("test result: ok. 1 passed"),
            "{name} did not run and pass as an unprivileged user:\n{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    /// qwen lane 2 recheck L1: a denied leaf is the reference's read_failed(), but a denied
    /// chain cannot prove the named read would fail — the two must be told apart.
    #[cfg(unix)]
    #[test]
    fn a_denied_leaf_is_unreadable_but_a_denied_chain_is_named() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if crate::path::uid() == 0 && std::env::var_os(UNPRIVILEGED_CHILD).is_none() {
            return as_unprivileged(
                "read::tests::a_denied_leaf_is_unreadable_but_a_denied_chain_is_named",
            );
        }
        let home = tempfile::tempdir()?;
        let userdata = home.path().join(".t3/userdata");
        fs::create_dir_all(&userdata)?;
        let file = userdata.join("settings.json");
        fs::write(&file, b"{}")?;
        let policy = ReadPolicy::capped(65536).ancestors(Ancestors::NoLinkBelow(home.path()));
        // The leaf itself denied: the chain reads, the file does not open.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000))?;
        let leaf = read(&file, &policy);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        assert!(
            matches!(leaf, Read::Unreadable(io::ErrorKind::PermissionDenied)),
            "{leaf:?}"
        );
        // An ancestor denied: the leaf was never opened, and the chain's denial is named.
        fs::set_permissions(&userdata, fs::Permissions::from_mode(0o000))?;
        let chain = read(&file, &policy);
        fs::set_permissions(&userdata, fs::Permissions::from_mode(0o700))?;
        assert!(
            matches!(
                chain,
                Read::ChainUnreadable(io::ErrorKind::PermissionDenied)
            ),
            "{chain:?}"
        );
        // Search-only ancestors still read where the platform pins them search-capable.
        for mode in [0o300, 0o100] {
            fs::set_permissions(&userdata, fs::Permissions::from_mode(mode))?;
            let outcome = read(&file, &policy);
            fs::set_permissions(&userdata, fs::Permissions::from_mode(0o700))?;
            if search_capable() {
                assert!(
                    matches!(outcome, Read::Bytes(..)),
                    "mode {mode:o}: {outcome:?}"
                );
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_folder_or_device_is_never_opened() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let fifo = dir.path().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status()?;
        assert!(made.success(), "mkfifo");
        // A blocking open of a FIFO with no writer would hang this test.
        assert!(matches!(read(&fifo, &plain(1 << 20)), Read::NotRegular));
        assert!(matches!(read(dir.path(), &plain(1 << 20)), Read::Directory));
        assert!(matches!(
            read(Path::new("/dev/null"), &plain(9)),
            Read::NotRegular
        ));
        // A FIFO swapped in after the check: the nonblocking open returns at once and the
        // descriptor's own type refuses it.
        let file = dir.path().join("a.json");
        fs::write(&file, b"{}")?;
        let mut swap = |stage| {
            if stage == Stage::Open {
                let _ = fs::remove_file(&file);
                let _ = fs::rename(&fifo, &file);
            }
        };
        assert!(matches!(
            read_with(&file, &plain(9), &mut swap),
            Read::NotRegular
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_foreign_owner_is_refused() -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir()?;
        let own = dir.path().join("own.json");
        fs::write(&own, b"{}")?;
        // A file this user does not own. Root owns /etc/passwd, so on a root runner (the Docker
        // job) the system file proves nothing: hand an owned fixture to another uid instead.
        let system = Path::new("/etc/passwd");
        let foreign = if fs::symlink_metadata(system)?.uid() == path::uid() {
            let foreign = dir.path().join("foreign.json");
            fs::write(&foreign, b"{}")?;
            std::os::unix::fs::chown(&foreign, Some(65534), Some(65534))?;
            assert_eq!(fs::symlink_metadata(&foreign)?.uid(), 65534);
            foreign
        } else {
            system.to_path_buf()
        };
        assert!(matches!(
            read(&foreign, &plain(1 << 20).owner(Owner::Mine)),
            Read::Foreign
        ));
        assert!(matches!(read(&foreign, &plain(1 << 20)), Read::Bytes(..)));
        assert!(matches!(
            read(&own, &plain(9).owner(Owner::Mine)),
            Read::Bytes(..)
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn group_or_other_bits_are_refused_when_private() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.json");
        fs::write(&file, b"{}")?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        assert!(matches!(
            read(&file, &plain(9).mode(Mode::Private)),
            Read::Bytes(..)
        ));
        for loose in [0o640, 0o604, 0o660] {
            fs::set_permissions(&file, fs::Permissions::from_mode(loose))?;
            assert!(matches!(
                read(&file, &plain(9).mode(Mode::Private)),
                Read::BadMode
            ));
        }
        assert!(matches!(read(&file, &plain(9)), Read::Bytes(..)));
        // Loosened after the check: the descriptor's own mode decides.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        let mut loosen = |stage| {
            if stage == Stage::Open {
                let _ = fs::set_permissions(&file, fs::Permissions::from_mode(0o644));
            }
        };
        assert!(matches!(
            read_with(&file, &plain(9).mode(Mode::Private), &mut loosen),
            Read::BadMode
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_file_replaced_between_check_and_open_is_unproved() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.json");
        fs::write(&file, b"checked")?;
        let other = dir.path().join("other.json");
        // Another ordinary file renamed over the checked one: a second inode.
        let mut replace = |stage| {
            if stage == Stage::Open {
                let _ = fs::write(&other, b"swapped");
                let _ = fs::rename(&other, &file);
            }
        };
        assert!(matches!(
            read_with(&file, &plain(64), &mut replace),
            Read::Unproved
        ));
        assert!(matches!(read(&file, &plain(64)), Read::Bytes(ref b, _) if b == b"swapped"));
        // A link swapped in: O_NOFOLLOW refuses it at the open.
        let target = dir.path().join("target.json");
        fs::write(&target, b"target")?;
        let mut relink = |stage| {
            if stage == Stage::Open {
                let _ = fs::remove_file(&file);
                let _ = symlink(&target, &file);
            }
        };
        assert!(matches!(
            read_with(&file, &plain(64), &mut relink),
            Read::Unproved
        ));
        // A link to the very inode that was checked: still a link, never followed.
        fs::remove_file(&file)?;
        fs::write(&file, b"same inode")?;
        let moved = dir.path().join("moved.json");
        let mut alias = |stage| {
            if stage == Stage::Open {
                let _ = fs::rename(&file, &moved);
                let _ = symlink(&moved, &file);
            }
        };
        assert!(matches!(
            read_with(&file, &plain(64), &mut alias),
            Read::Unproved
        ));
        // Removed in between.
        fs::remove_file(&file)?;
        fs::write(&file, b"again")?;
        let mut remove = |stage| {
            if stage == Stage::Open {
                let _ = fs::remove_file(&file);
            }
        };
        assert!(matches!(
            read_with(&file, &plain(64), &mut remove),
            Read::Unproved
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_ancestor_swapped_after_the_walk_cannot_redirect_the_read() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let sub = base.join("sub");
        fs::create_dir(&sub)?;
        let file = sub.join("x.json");
        fs::write(&file, b"original")?;
        let attacker = base.join("attacker");
        fs::create_dir(&attacker)?;
        fs::write(attacker.join("x.json"), b"attacker")?;
        let moved = base.join("sub.moved");
        // The finding's window: the folder becomes a link after the ancestor walk and before the
        // leaf's lstat, so path-only checks follow it consistently (Wonder L12).
        let mut swap = |stage| {
            if stage == Stage::Walk {
                let _ = fs::rename(&sub, &moved);
                let _ = symlink(&attacker, &sub);
            }
        };
        let policy = plain(64).ancestors(Ancestors::NoLinkBelow(base));
        let outcome = read_with(&file, &policy, &mut swap);
        assert!(
            matches!(&outcome, Read::Bytes(b, _) if b == b"original"),
            "the swapped ancestor must not redirect the read: {outcome:?}"
        );
        // A link already there at the walk is still refused.
        assert!(matches!(read(&file, &policy), Read::Link));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn unix_owner_only_and_ancestor_chain_enforce_their_descriptor_boundary() -> io::Result<()> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let dir = tempfile::tempdir()?;
        let base = dir.path().join("base");
        let sub = base.join("sub");
        fs::create_dir_all(&sub)?;
        let secret = sub.join("key.json");
        fs::write(&secret, b"owner-only")?;
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600))?;

        let linked_base = dir.path().join("base-link");
        symlink(&base, &linked_base)?;
        let linked_sub = base.join("sub-link");
        symlink(&sub, &linked_sub)?;

        let owner_any = plain(64).mode(Mode::OwnerOnly);
        let owner_below = |root| {
            plain(64)
                .mode(Mode::OwnerOnly)
                .ancestors(Ancestors::NoLinkBelow(root))
        };

        assert!(matches!(
            read(&secret, &owner_any),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(
            read(&secret, &owner_below(&base)),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(
            read(&linked_base.join("sub/key.json"), &owner_below(&linked_base)),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(
            read(&linked_sub.join("key.json"), &owner_below(&base)),
            Read::Link
        ));
        assert!(matches!(
            read(&linked_sub.join("key.json"), &owner_any),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));

        for loose in [0o640, 0o604] {
            fs::set_permissions(&secret, fs::Permissions::from_mode(loose))?;
            assert!(matches!(read(&secret, &owner_any), Read::BadMode));
            assert!(matches!(read(&secret, &owner_below(&base)), Read::BadMode));
        }

        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600))?;
        let mut loosen = |stage| {
            if stage == Stage::Open {
                let _ = fs::set_permissions(&secret, fs::Permissions::from_mode(0o644));
            }
        };
        assert!(matches!(
            read_with(&secret, &owner_below(&base), &mut loosen),
            Read::BadMode
        ));

        let system = Path::new("/etc/passwd");
        let foreign = if fs::symlink_metadata(system)?.uid() == path::uid() {
            let file = dir.path().join("foreign.json");
            fs::write(&file, b"{}")?;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
            std::os::unix::fs::chown(&file, Some(65534), Some(65534))?;
            file
        } else {
            system.to_path_buf()
        };
        assert!(matches!(
            read(&foreign, &plain(1 << 20).mode(Mode::OwnerOnly)),
            Read::Foreign
        ));

        let attacker = dir.path().join("attacker");
        fs::create_dir(&attacker)?;
        fs::write(attacker.join("key.json"), b"attacker")?;
        fs::set_permissions(attacker.join("key.json"), fs::Permissions::from_mode(0o600))?;
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600))?;
        let moved = dir.path().join("sub-moved");
        let mut swap = |stage| {
            if stage == Stage::Walk {
                let _ = fs::rename(&sub, &moved);
                let _ = symlink(&attacker, &sub);
            }
        };
        assert!(matches!(
            read_with(&secret, &owner_below(&base), &mut swap),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(read(&secret, &owner_below(&base)), Read::Link));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_read_keeps_the_directory_checked_at_the_walk() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let checked = base.join("checked");
        let saved = base.join("saved");
        let replacement = base.join("replacement");
        fs::create_dir(&checked)?;
        fs::create_dir(&replacement)?;
        let file = checked.join("fixture.txt");
        fs::write(&file, b"checked")?;
        fs::write(replacement.join("fixture.txt"), b"replacement")?;
        let policy = plain(64).ancestors(Ancestors::NoLinkBelow(base));

        let mut swapped = None;
        let outcome = read_with(&file, &policy, &mut |stage| {
            if stage == Stage::Walk {
                swapped = Some(
                    fs::rename(&checked, &saved).and_then(|()| fs::rename(&replacement, &checked)),
                );
            }
        });
        assert!(
            matches!(outcome, Read::Bytes(ref bytes, _) if bytes == b"checked"),
            "the read changed after admitting the directory: {outcome:?}"
        );
        if let Err(error) = swapped.expect("the read reached the walk boundary") {
            use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
            if error.kind() != io::ErrorKind::PermissionDenied
                && error.raw_os_error() != Some(ERROR_SHARING_VIOLATION as i32)
            {
                return Err(error);
            }
            // Windows can refuse a rename while an open handle pins the directory.
            fs::rename(&checked, &saved)?;
            fs::rename(&replacement, &checked)?;
        }
        assert!(
            matches!(read(&file, &policy), Read::Bytes(ref bytes, _) if bytes == b"replacement")
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_read_refuses_a_junction_below_the_base() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let target = base.join("target");
        let junction = base.join("junction");
        fs::create_dir(&target)?;
        fs::write(target.join("fixture.txt"), b"fixture")?;
        let created = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output()?;
        assert!(
            created.status.success(),
            "create a fixture directory junction"
        );

        let path = junction.join("fixture.txt");
        let policy = plain(64).ancestors(Ancestors::NoLinkBelow(base));
        assert!(matches!(read(&path, &policy), Read::Link));
        assert!(matches!(
            read(&junction, &policy.leaf(Leaf::Absent)),
            Read::Absent
        ));
        let approved_base = plain(64).ancestors(Ancestors::NoLinkBelow(&junction));
        assert!(
            matches!(read(&path, &approved_base), Read::Bytes(ref bytes, _) if bytes == b"fixture")
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_owner_only_reads_are_admitted_at_the_descriptor() -> io::Result<()> {
        use std::io::Write as _;
        let dir = tempfile::tempdir()?;
        let base = dir.path().canonicalize()?;
        let sub = base.join("sub");
        fs::create_dir(&sub)?;

        let owner_only = sub.join("owner-only.json");
        {
            let mut file = crate::windows_acl::create_owner_only(&owner_only)?;
            file.write_all(b"owner-only")?;
            file.sync_all()?;
        }
        let extra_grant = sub.join("extra-grant.json");
        {
            let mut file = crate::windows_acl::create_owner_only(&extra_grant)?;
            file.write_all(b"extra-grant")?;
            file.sync_all()?;
        }
        let granted = std::process::Command::new("icacls")
            .arg(&extra_grant)
            .args(["/grant", "*S-1-1-0:R"])
            .output()?;
        assert!(granted.status.success(), "grant read to Everyone");
        let inherited = sub.join("inherited.json");
        fs::write(&inherited, b"inherited")?;

        let owner_any = plain(64).mode(Mode::OwnerOnly);
        let owner_below = |root| {
            plain(64)
                .mode(Mode::OwnerOnly)
                .ancestors(Ancestors::NoLinkBelow(root))
        };

        assert!(matches!(
            read(&owner_only, &owner_any),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(
            read(&owner_only, &owner_below(&base)),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(read(&extra_grant, &owner_any), Read::BadMode));
        assert!(matches!(
            read(&extra_grant, &owner_below(&base)),
            Read::BadMode
        ));
        assert!(matches!(
            read(&inherited, &owner_any),
            Read::BadMode | Read::Foreign
        ));
        assert!(matches!(
            read(&inherited, &owner_below(&base)),
            Read::BadMode | Read::Foreign
        ));
        assert!(matches!(
            read(
                &extra_grant,
                &plain(64).mode(Mode::Private).owner(Owner::Mine)
            ),
            Read::Bytes(ref bytes, _) if bytes == b"extra-grant"
        ));

        let junction = base.join("sub-junction");
        let created = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&sub)
            .output()?;
        assert!(created.status.success(), "create fixture junction");
        assert!(matches!(
            read(&junction.join("owner-only.json"), &owner_below(&base)),
            Read::Link
        ));
        assert!(matches!(
            read(&junction.join("owner-only.json"), &owner_below(&junction)),
            Read::Bytes(ref bytes, _) if bytes == b"owner-only"
        ));
        assert!(matches!(
            read(&junction.join("extra-grant.json"), &owner_below(&junction)),
            Read::BadMode
        ));

        let swappable = sub.join("swappable.json");
        {
            let mut file = crate::windows_acl::create_owner_only(&swappable)?;
            file.write_all(b"strict")?;
            file.sync_all()?;
        }
        let mut swap_to_loose = |stage| {
            if stage == Stage::Open {
                let replacement = sub.join("replacement-loose.json");
                if let Ok(mut file) = crate::windows_acl::create_owner_only(&replacement) {
                    let _ = file.write_all(b"loose");
                    let _ = file.sync_all();
                    drop(file);
                    let _ = std::process::Command::new("icacls")
                        .arg(&replacement)
                        .args(["/grant", "*S-1-1-0:R"])
                        .output();
                    let _ = fs::rename(&replacement, &swappable);
                }
            }
        };
        assert!(matches!(
            read_with(&swappable, &owner_any, &mut swap_to_loose),
            Read::BadMode
        ));

        let loosened = sub.join("loosened.json");
        {
            let mut file = crate::windows_acl::create_owner_only(&loosened)?;
            file.write_all(b"strict")?;
            file.sync_all()?;
        }
        let mut loosen_acl = |stage| {
            if stage == Stage::Open {
                let _ = std::process::Command::new("icacls")
                    .arg(&loosened)
                    .args(["/grant", "*S-1-1-0:R"])
                    .output();
            }
        };
        assert!(matches!(
            read_with(&loosened, &owner_below(&base), &mut loosen_acl),
            Read::BadMode
        ));
        Ok(())
    }

    #[test]
    fn listings_stop_at_their_count_cap() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        for i in 0..3 {
            fs::write(dir.path().join(format!("{i}")), b"")?;
        }
        let all: Vec<_> = entries(dir.path(), 3)?.collect();
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(Result::is_ok));
        let capped: Vec<_> = entries(dir.path(), 2)?.collect();
        assert_eq!(capped.len(), 3);
        assert!(matches!(capped[2], Err(Listed::TooMany)));
        assert!(entries(dir.path(), 0)?.next().is_some_and(|e| e.is_err()));
        assert!(entries(&dir.path().join("none"), 1).is_err());
        Ok(())
    }

    #[test]
    fn debug_never_prints_contents() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("secret.json");
        fs::write(&file, b"fixture-secret-value")?;
        let text = format!("{:?}", read(&file, &plain(64)));
        assert_eq!(text, "Bytes(20 bytes)");
        Ok(())
    }
}
