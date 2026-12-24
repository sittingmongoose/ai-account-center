use crate::collector::Collector;
use crate::util::{self, abspath, normpath, path_text, realpath};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const WALK_MAX_DIRS: usize = 10_000;
pub const WALK_MAX_ENTRIES: usize = 100_000;
pub const T3_MAX_HOMES: usize = 64;
pub const SCAN_SKIP_DIRS: [&str; 10] = [
    "node_modules",
    ".git",
    "tests",
    "test",
    "fixtures",
    "__fixtures__",
    "target",
    "dist",
    "coverage",
    "test-results",
];

pub fn skipped(name: &str) -> bool {
    SCAN_SKIP_DIRS.contains(&name)
}

pub fn personal_or_cloud(name: &str) -> bool {
    const NAMES: [&str; 14] = [
        "OneDrive",
        "Dropbox",
        "iCloudDrive",
        "iCloud Drive",
        "Google Drive",
        "Library",
        "AppData",
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Movies",
        "Videos",
    ];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
        || name.starts_with("OneDrive - ")
        || name.starts_with("OneDrive-")
        || name.starts_with("GoogleDrive-")
}

static AVOID: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
static PROBES_STARTED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn fold(text: &str) -> String {
    if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else {
        text.to_string()
    }
}

fn under(text: &str, mount: &str) -> bool {
    let trimmed = mount.trim_end_matches(['\\', '/']);
    text == mount || text.starts_with(&format!("{trimmed}{}", std::path::MAIN_SEPARATOR))
}

fn avoided_text(text: &str) -> bool {
    let list = AVOID.lock().unwrap_or_else(|e| e.into_inner());
    if list.is_empty() {
        return false;
    }
    let folded = fold(text);
    list.iter().any(|mount| under(&folded, mount))
}

pub fn avoid(path: &Path) {
    let text = fold(&path_text(&abspath(path)));
    let mut list = AVOID.lock().unwrap_or_else(|e| e.into_inner());
    if !list.contains(&text) {
        list.push(text);
    }
}

pub fn avoided_under(base: &Path) -> usize {
    let base = fold(&path_text(&abspath(base)));
    AVOID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|mount| under(mount, &base))
        .count()
}

pub fn reset_avoided() {
    AVOID.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

pub fn avoided(path: &Path) -> bool {
    if AVOID.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return false;
    }
    let mut current = abspath(path);
    for _ in 0..8 {
        if avoided_text(&path_text(&current)) {
            return true;
        }
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        if !meta.file_type().is_symlink() {
            return false;
        }
        let Ok(target) = fs::read_link(&current) else {
            return false;
        };
        current = normpath(&current.parent().unwrap_or(Path::new("")).join(target));
    }
    false
}

pub fn is_avoided_entry(path: &Path) -> bool {
    avoided_text(&path_text(&abspath(path)))
}

pub fn is_link(path: &Path) -> bool {
    !avoided_text(&path_text(&abspath(path)))
        && fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
}

pub fn is_dir(path: &Path) -> bool {
    !avoided(path) && fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
}

pub fn is_file(path: &Path) -> bool {
    !avoided(path) && fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
}

pub fn metadata(path: &Path) -> io::Result<fs::Metadata> {
    if avoided(path) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "did not answer"));
    }
    fs::metadata(path)
}

pub fn discovery_metadata(collector: &mut Collector, kind: &str, path: &Path) -> Option<fs::Metadata> {
    match metadata(path) {
        Ok(meta) => Some(meta),
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => None,
        Err(_) => {
            collector.unreadable_folder(kind, path);
            None
        }
    }
}

pub fn placeholder(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const OFFLINE: u32 = 0x1000;
        const RECALL_ON_OPEN: u32 = 0x40000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
        meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

pub fn open_regular(path: &Path) -> io::Result<fs::File> {
    if avoided(path) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "did not answer"));
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(not(unix))]
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || placeholder(&meta) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        unsafe {
            let fd = file.as_raw_fd();
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
            }
        }
    }
    Ok(file)
}

#[cfg(windows)]
pub fn open_pinned_regular(path: &Path) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    if avoided(path) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "did not answer"));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || placeholder(&meta) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
    }
    Ok(file)
}

#[cfg(windows)]
pub fn windows_change_time(file: &std::fs::File) -> Option<i64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx};
    let mut info = std::mem::MaybeUninit::<FILE_BASIC_INFO>::uninit();
    unsafe {
        (GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            info.as_mut_ptr().cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ) != 0)
            .then(|| info.assume_init().ChangeTime)
    }
}

pub fn read_regular(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = open_regular(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub fn read_dir(directory: &Path) -> io::Result<fs::ReadDir> {
    if avoided(directory) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "did not answer"));
    }
    LISTINGS.with(|count| count.set(count.get() + 1));
    fs::read_dir(directory)
}

pub fn list_dir(directory: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for entry in read_dir(directory)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

thread_local! {
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn listings() -> usize {
    LISTINGS.with(std::cell::Cell::get)
}

pub fn reset_listings() {
    LISTINGS.with(|count| count.set(0));
}

fn listing(collector: &mut Collector, kind: &str, directory: &Path) -> Option<Vec<String>> {
    match list_dir(directory) {
        Ok(names) => Some(names),
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => None,
        Err(_) => {
            collector.unreadable_folder(kind, directory);
            None
        }
    }
}

fn leaves_unread(directory: &Path) -> bool {
    match fs::read_dir(directory) {
        Ok(entries) => entries
            .into_iter()
            .any(|entry| entry.map_or(true, |e| !skipped(&e.file_name().to_string_lossy()))),
        Err(_) => true,
    }
}

pub fn walk_files(
    kind: &str,
    root: &Path,
    accept: &dyn Fn(&str) -> bool,
    collector: &mut Collector,
    skip_dir: Option<&dyn Fn(&str) -> bool>,
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending: Vec<(PathBuf, usize, Option<crate::seal::Stamp>)> = vec![(root.to_path_buf(), 0, None)];
    let counted_root = util::realpath(root);
    let mut visited_dirs = 0usize;
    let mut visited_entries = 0usize;
    while let Some((directory, depth, stamp)) = pending.pop() {
        if visited_dirs >= WALK_MAX_DIRS || collector.expired() {
            collector.truncated = true;
            return found;
        }
        visited_dirs += 1;
        let stamp = match stamp {
            Some(stamp) => Some(stamp),
            None => crate::seal::Stamp::of(&directory),
        };
        if let Some(sealed) = stamp.and_then(|stamp| collector.sealed_folder(kind, &counted_root, &directory, stamp)) {
            found.extend(sealed);
            continue;
        }
        let cut_before = collector.truncated;
        let Some(names) = listing(collector, kind, &directory) else {
            continue;
        };
        let mut sealable = stamp.is_some();
        let mut settled_files: Vec<Box<str>> = Vec::new();
        for name in names {
            if visited_entries >= WALK_MAX_ENTRIES {
                collector.truncated = true;
                return found;
            }
            visited_entries += 1;
            if skipped(&name) {
                continue;
            }
            let path = directory.join(&name);
            if accept(&name) && collector.defers(kind, &path) {
                sealable = false;
                continue;
            }
            if accept(&name) && collector.skip_settled(kind, &counted_root, &path) {
                if crate::collector::copy_grouped(kind) {
                    found.push(path);
                }
                settled_files.push(name.into_boxed_str());
                continue;
            }
            let link = is_link(&path);
            if link && !accept(&name) {
                continue;
            }
            let Some(meta) = discovery_metadata(collector, kind, &path) else {
                sealable = false;
                continue;
            };
            if !link && meta.is_dir() {
                if skip_dir.is_some_and(|skip| skip(&name)) {
                    sealable = false;
                    continue;
                }
                if depth < 64 {
                    let stamp = crate::seal::Stamp::of(&path);
                    pending.push((path, depth + 1, stamp));
                    sealable = false;
                } else if leaves_unread(&path) {
                    collector.usage_partial.insert(kind.to_string());
                    sealable = false;
                } else {
                    sealable = false;
                }
            } else if accept(&name) && meta.is_file() && !placeholder(&meta) {
                found.push(path);
                sealable = false;
            } else {
                sealable = false;
            }
        }
        if sealable && collector.truncated == cut_before && !collector.expired() {
            if let Some(stamp) = stamp {
                collector.seal_folder(kind, &directory, stamp, &settled_files);
            }
        } else {
            collector.unseal_folder(kind, &directory);
        }
    }
    found
}

pub fn regular(path: &Path) -> bool {
    !avoided(path) && fs::metadata(path).is_ok_and(|m| m.is_file() && !placeholder(&m))
}

pub fn child_dirs(base: &Path) -> Vec<PathBuf> {
    child_dirs_checked(base).0
}

pub fn child_dirs_checked(base: &Path) -> (Vec<PathBuf>, bool) {
    let names = match list_dir(base) {
        Ok(names) => names,
        Err(error) => {
            return (
                Vec::new(),
                !matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory),
            );
        }
    };
    let mut found = Vec::new();
    let mut failed = false;
    for name in names {
        if found.len() >= T3_MAX_HOMES {
            break;
        }
        let path = base.join(&name);
        match metadata(&path) {
            Ok(meta) if meta.is_dir() => found.push(path),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => failed = true,
        }
    }
    (found, failed)
}

pub fn same_or_inside(child: &Path, roots: &[PathBuf]) -> bool {
    let fold = |p: &Path| {
        let text = path_text(p);
        if cfg!(windows) {
            text.replace('/', "\\").to_lowercase()
        } else {
            text
        }
    };
    let child = fold(child);
    let sep = std::path::MAIN_SEPARATOR;
    roots.iter().any(|root| {
        let root = fold(root);
        let trimmed = root.trim_end_matches(['\\', '/']);
        child == root || child.starts_with(&format!("{trimmed}{sep}"))
    })
}

fn in_checkout(path: &Path, start: &Path) -> bool {
    let mut cursor = path;
    loop {
        if fs::symlink_metadata(cursor.join(".git")).is_ok() {
            return true;
        }
        if cursor == start {
            return false;
        }
        match cursor.parent() {
            Some(parent) if same_or_inside(parent, &[start.to_path_buf()]) => cursor = parent,
            _ => return false,
        }
    }
}

pub fn link_inside(path: &Path, start: &Path) -> Option<PathBuf> {
    let written = fs::read_link(path).ok()?;
    let mut text = path_text(&written);
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        text = format!(r"\\{rest}");
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        text = rest.to_string();
    }
    let target = normpath(&path.parent().unwrap_or(Path::new("")).join(text));
    if !same_or_inside(&target, &[start.to_path_buf()]) || avoided(&target) {
        return None;
    }
    let real = realpath(path);
    let roots = [start.to_path_buf(), realpath(start)];
    if same_or_inside(&real, &roots) {
        Some(real)
    } else {
        None
    }
}

pub fn dedup_dirs(candidates: &[PathBuf]) -> Vec<PathBuf> {
    let mut reals: Vec<PathBuf> = candidates.iter().map(|c| realpath(c)).collect();
    reals.sort_by(|a, b| {
        let (ta, tb) = (path_text(a), path_text(b));
        ta.chars().count().cmp(&tb.chars().count()).then(ta.cmp(&tb))
    });
    reals.dedup();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for real in reals {
        if !same_or_inside(&real, &dirs) {
            dirs.push(real);
        }
    }
    dirs
}

pub fn identity(path: &Path) -> Option<(u64, u64)> {
    if avoided(path) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(path).ok()?;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        windows_identity(path)
    }
}

pub fn metadata_identity(_path: &Path, _metadata: &fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((_metadata.dev(), _metadata.ino()))
    }
    #[cfg(windows)]
    {
        windows_identity(_path)
    }
}

pub(crate) fn opened_identity(_file: &fs::File, _metadata: &fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        metadata_identity(Path::new(""), _metadata)
    }
    #[cfg(windows)]
    {
        opened_attributes_identity(_file).map(|(_, identity)| identity)
    }
}

#[cfg(windows)]
fn opened_attributes_identity(file: &fs::File) -> Option<(u32, (u64, u64))> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    Some((
        info.dwFileAttributes,
        (
            info.dwVolumeSerialNumber as u64,
            ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        ),
    ))
}

pub fn identity_and_change_stamp(_path: &Path, _metadata: &fs::Metadata) -> Option<((u64, u64), i128)> {
    #[cfg(unix)]
    {
        Some((
            metadata_identity(_path, _metadata)?,
            opened_change_time_ns_from_metadata(_metadata)?,
        ))
    }
    #[cfg(windows)]
    {
        let file = open_regular(_path).ok()?;
        let opened = file.metadata().ok()?;
        Some((opened_identity(&file, &opened)?, opened_change_time_ns(&file, &opened)?))
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

#[cfg(unix)]
fn opened_change_time_ns_from_metadata(metadata: &fs::Metadata) -> Option<i128> {
    use std::os::unix::fs::MetadataExt;
    Some(i128::from(metadata.ctime()) * 1_000_000_000 + i128::from(metadata.ctime_nsec()))
}

pub(crate) const SETTLE_NS: i128 = 50_000_000;
const WHOLE_SECOND_NS: i128 = 1_000_000_000;

pub(crate) fn settled(change_ns: i128) -> Option<i128> {
    settled_at(crate::clock::now_unix_ns()?, change_ns)
}

pub(crate) fn settled_at(now_ns: i128, change_ns: i128) -> Option<i128> {
    let margin = if change_ns.rem_euclid(WHOLE_SECOND_NS) == 0 {
        2 * WHOLE_SECOND_NS
    } else {
        SETTLE_NS
    };
    (now_ns.saturating_sub(change_ns) >= margin).then_some(change_ns)
}

fn folder_changed(changed: Option<i128>) -> Option<i128> {
    settled(changed.filter(|value| *value != 0)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Links {
    Follow,
    Refuse,
}

const REPARSE_POINT: u32 = 0x400;
const NAME_SURROGATE: u32 = 0x2000_0000;

pub fn link_by_tag(attributes: u32, tag: u32) -> bool {
    attributes & REPARSE_POINT != 0 && tag & NAME_SURROGATE != 0
}

pub fn folder_change_stamp(_path: &Path, _links: Links) -> io::Result<Option<(u64, u64, i128)>> {
    if avoided(_path) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "did not answer"));
    }
    #[cfg(unix)]
    {
        let meta = match _links {
            Links::Follow => fs::metadata(_path)?,
            Links::Refuse => {
                let meta = fs::symlink_metadata(_path)?;
                if meta.file_type().is_symlink() {
                    return Err(io::Error::new(io::ErrorKind::NotFound, "not followed"));
                }
                meta
            }
        };
        let Some((device, inode)) = metadata_identity(_path, &meta) else {
            return Ok(None);
        };
        Ok(folder_changed(opened_change_time_ns_from_metadata(&meta)).map(|changed| (device, inode, changed)))
    }
    #[cfg(windows)]
    {
        let file = open_folder(_path, _links)?;
        let Some((attributes, identity)) = opened_attributes_identity(&file) else {
            return Ok(None);
        };
        if _links == Links::Refuse {
            let link = if attributes & REPARSE_POINT != 0 {
                match opened_tag(&file) {
                    Some(tag) => link_by_tag(attributes, tag),
                    None => true,
                }
            } else {
                false
            };
            if link {
                return Err(io::Error::new(io::ErrorKind::NotFound, "not followed"));
            }
        }
        Ok(folder_changed(windows_change_ns(&file)).map(|changed| (identity.0, identity.1, changed)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(None)
    }
}

#[cfg(feature = "test-seams")]
pub fn raw_folder_change_ns(path: &Path) -> Option<i128> {
    #[cfg(unix)]
    {
        let meta = fs::symlink_metadata(path).ok()?;
        opened_change_time_ns_from_metadata(&meta).filter(|value| *value != 0)
    }
    #[cfg(windows)]
    {
        let file = open_folder(path, Links::Refuse).ok()?;
        windows_change_ns(&file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

pub(crate) fn opened_change_time_ns(_file: &fs::File, _metadata: &fs::Metadata) -> Option<i128> {
    #[cfg(unix)]
    {
        opened_change_time_ns_from_metadata(_metadata)
    }
    #[cfg(windows)]
    {
        windows_change_ns(_file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

#[cfg(windows)]
fn windows_change_ns(file: &fs::File) -> Option<i128> {
    let ticks = windows_change_time(file)?;
    if ticks <= 0 {
        return None;
    }
    Some(i128::from(ticks) * 100 - 11_644_473_600_000_000_000)
}

#[cfg(windows)]
fn opened_tag(file: &fs::File) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_TAG_INFO, FileAttributeTagInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    let size = std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32;
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    if ok == 0 { None } else { Some(info.ReparseTag) }
}

#[cfg(windows)]
fn wide_verbatim(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let text = path_text(path);
    let verbatim = if text.starts_with(r"\\?\") {
        text
    } else if let Some(rest) = text.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else if text.len() > 2 && text.as_bytes()[1] == b':' {
        format!(r"\\?\{}", text.replace('/', "\\"))
    } else {
        text
    };
    std::ffi::OsStr::new(&verbatim)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
pub fn open_folder(path: &Path, links: Links) -> io::Result<std::fs::File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let wide = wide_verbatim(path);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS
                | if links == Links::Refuse {
                    FILE_FLAG_OPEN_REPARSE_POINT
                } else {
                    0
                },
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}

#[cfg(windows)]
fn windows_identity(path: &Path) -> Option<(u64, u64)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
    };
    let wide = wide_verbatim(path);
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        let ok = GetFileInformationByHandle(handle, &mut info);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        Some((
            info.dwVolumeSerialNumber as u64,
            ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        ))
    }
}

pub(crate) mod private_files {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::path::{Path, PathBuf};

    pub(crate) const TEMP_SUFFIX: &str = ".next";

    pub(crate) fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        read_capped_into(path, cap, &mut bytes)?;
        Some(bytes)
    }

    pub(crate) fn read_capped_into(path: &Path, cap: u64, out: &mut Vec<u8>) -> Option<()> {
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.len() > cap {
            return None;
        }
        out.clear();
        File::open(path).ok()?.take(cap + 1).read_to_end(out).ok()?;
        (out.len() as u64 <= cap).then_some(())
    }

    fn private_options() -> OpenOptions {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        options
    }

    pub(crate) fn write_private_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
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

    pub(crate) fn open_temp(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
        let temp = dir.join(format!("{name}{TEMP_SUFFIX}"));
        match private_options().open(&temp).and_then(|file| {
            file.set_len(0)?;
            Ok(file)
        }) {
            Ok(file) => Ok((temp, file)),
            Err(error) => {
                let _ = fs::remove_file(&temp);
                Err(error)
            }
        }
    }

    pub(crate) fn write_temp(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        let (temp, mut file) = open_temp(dir, name)?;
        if let Err(error) = file.write_all(bytes) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        Ok(temp)
    }

    pub(crate) fn publish(temp: &Path, dest: &Path) -> io::Result<()> {
        fs::rename(temp, dest)
    }

    pub(crate) fn write_replacing(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
        let temp = write_temp(dir, name, bytes)?;
        publish(&temp, &dir.join(name))
    }

    pub(crate) fn replace_synced(path: &Path, bytes: &[u8]) -> bool {
        let temp = path.with_extension(format!("new-{}", std::process::id()));
        if write_private_synced(&temp, bytes).is_err() || publish(&temp, path).is_err() {
            let _ = fs::remove_file(&temp);
            return false;
        }
        true
    }

    pub(crate) fn private_dir(dir: &Path) -> Option<()> {
        if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir).ok()
    }

    pub(crate) struct HeldLock(File);

    impl Drop for HeldLock {
        fn drop(&mut self) {
            let _ = self.0.unlock();
        }
    }

    pub(crate) enum DirLock {
        Held(HeldLock),
        Busy,
        Unavailable,
    }

    impl DirLock {
        pub(crate) fn held(self) -> Option<HeldLock> {
            match self {
                DirLock::Held(lock) => Some(lock),
                DirLock::Busy | DirLock::Unavailable => None,
            }
        }
    }

    pub(crate) fn lock_file(path: &Path) -> DirLock {
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            return DirLock::Unavailable;
        }
        let Ok(lock) = private_options().open(path) else {
            return DirLock::Unavailable;
        };
        match lock.try_lock() {
            Ok(()) => DirLock::Held(HeldLock(lock)),
            Err(std::fs::TryLockError::WouldBlock) => DirLock::Busy,
            Err(std::fs::TryLockError::Error(_)) => DirLock::Unavailable,
        }
    }

    pub(crate) fn locked_dir(dir: &Path) -> DirLock {
        if private_dir(dir).is_none() {
            return DirLock::Unavailable;
        }
        lock_file(&dir.join("lock"))
    }

    #[cfg(all(test, target_os = "linux"))]
    mod linux_forked_child_and_flock_locks {
        use super::*;
        use std::io::{BufRead, Read, Write};
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        use std::path::Path;
        use std::sync::mpsc;
        use std::time::Duration;

        const WAIT_CAP: Duration = Duration::from_secs(30);

        fn state(lock: &DirLock) -> &'static str {
            match lock {
                DirLock::Held(_) => "held",
                DirLock::Busy => "busy",
                DirLock::Unavailable => "unavailable",
            }
        }

        fn within_cap<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
            let (sent, got) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sent.send(work());
            });
            got.recv_timeout(WAIT_CAP)
                .unwrap_or_else(|_| panic!("{what} did not happen within {WAIT_CAP:?}"))
        }

        fn while_a_forked_child_holds_copies<T>(during: impl FnOnce() -> T) -> T {
            let (mut forked, tell) = std::io::pipe().expect("fork pipe");
            let (wait, mut release) = std::io::pipe().expect("release pipe");
            let release_fd = release.as_raw_fd();
            let mut command = std::process::Command::new("/bin/true");
            unsafe {
                command.pre_exec(move || {
                    libc::close(release_fd);
                    let _ = (&tell).write(b"f");
                    let mut byte = [0u8; 1];
                    let _ = (&wait).read(&mut byte);
                    Ok(())
                });
            }
            let (exited, child_status) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = exited.send(command.status().map(|status| status.success()));
            });
            within_cap("the forked child's report", move || {
                let mut byte = [0u8; 1];
                forked.read_exact(&mut byte).expect("the forked child reports");
            });
            let out = during();
            release.write_all(b"g").expect("release the forked child");
            let status = child_status
                .recv_timeout(WAIT_CAP)
                .unwrap_or_else(|_| panic!("the released child did not exit within {WAIT_CAP:?}"));
            assert!(status.expect("the child ran"), "the released child exits cleanly");
            out
        }

        fn free_right_after_drop(take: fn(&Path) -> DirLock, path: &Path) {
            let held = take(path).held().expect("the first holder takes the lock");
            let again = while_a_forked_child_holds_copies(|| {
                drop(held);
                take(path)
            });
            assert_eq!(state(&again), "held", "a forked child's copy kept the dropped lock");
        }

        #[test]
        fn the_record_index_lock_is_free_after_drop_while_a_forked_child_holds_a_copy() {
            let home = tempfile::tempdir().expect("home");
            free_right_after_drop(locked_dir, &home.path().join("records"));
        }

        #[test]
        fn the_scan_index_lock_is_free_after_drop_while_a_forked_child_holds_a_copy() {
            let home = tempfile::tempdir().expect("home");
            free_right_after_drop(lock_file, &home.path().join("index.lock"));
        }

        #[test]
        fn a_lock_still_held_answers_busy_while_a_forked_child_holds_a_copy() {
            let home = tempfile::tempdir().expect("home");
            let dir = home.path().join("records");
            let held = locked_dir(&dir).held().expect("the first holder takes the lock");
            let again = while_a_forked_child_holds_copies(|| locked_dir(&dir));
            assert_eq!(state(&again), "busy");
            drop(held);
            assert_eq!(state(&locked_dir(&dir)), "held");
        }

        #[test]
        fn a_lock_held_by_another_process_answers_busy_until_that_process_ends() {
            let home = tempfile::tempdir().expect("home");
            let dir = home.path().join("records");
            private_dir(&dir).expect("records folder");
            let mut holder = std::process::Command::new("flock")
                .arg(dir.join("lock"))
                .args(["sh", "-c", "echo held; read -r _"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("the flock tool runs");
            let stdout = holder.stdout.take().expect("holder output");
            let line = within_cap("the other process's lock", move || {
                let mut line = String::new();
                std::io::BufReader::new(stdout)
                    .read_line(&mut line)
                    .expect("holder line");
                line
            });
            assert_eq!(line.trim(), "held");
            assert_eq!(state(&locked_dir(&dir)), "busy");
            holder
                .stdin
                .take()
                .expect("holder input")
                .write_all(b"end\n")
                .expect("release the other process");
            let status = within_cap("the other process's exit", move || holder.wait());
            assert!(status.expect("holder status").success());
            assert_eq!(state(&locked_dir(&dir)), "held");
        }
    }
}

pub(crate) mod decoded_files {
    use std::fs::{self, File};
    use std::io;
    use std::path::Path;

    #[cfg(unix)]
    pub(crate) use unix::{create, directory, open};
    #[cfg(windows)]
    pub(crate) use windows::{create, directory, open};

    pub(crate) fn publish(temporary: &Path, saved: &Path) -> io::Result<()> {
        fs::rename(temporary, saved)
    }

    pub(crate) fn remove(path: impl AsRef<Path>) -> io::Result<()> {
        fs::remove_file(path)
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use std::fs::{DirBuilder, OpenOptions};
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

        pub(crate) fn directory(path: &Path) -> io::Result<()> {
            match DirBuilder::new().mode(0o700).create(path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                result => result?,
            }
            let meta = fs::symlink_metadata(path)?;
            if !meta.is_dir() || meta.mode() & 0o777 != 0o700 || meta.uid() != unsafe { libc::geteuid() } {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "decoded cache directory is not private",
                ));
            }
            Ok(())
        }

        pub(crate) fn create(path: &Path) -> io::Result<File> {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(path)
        }

        pub(crate) fn open(path: &Path) -> io::Result<File> {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            let meta = file.metadata()?;
            if !meta.is_file() || meta.mode() & 0o777 != 0o600 || meta.uid() != unsafe { libc::geteuid() } {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "decoded cache file is not private",
                ));
            }
            Ok(file)
        }
    }

    #[cfg(windows)]
    mod windows {
        use super::*;
        use crate::util;
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        use std::ptr::{NonNull, null_mut};
        use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, LocalFree};
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetFileSecurityW, GetKernelObjectSecurity, GetSecurityDescriptorControl,
            GetSecurityDescriptorDacl, PSECURITY_DESCRIPTOR, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ,
        };

        struct Descriptor(NonNull<std::ffi::c_void>);

        impl Descriptor {
            fn owner_only() -> io::Result<Self> {
                let sddl: Vec<u16> = "D:P(A;;FA;;;OW)\0".encode_utf16().collect();
                let mut descriptor = null_mut();
                if unsafe {
                    ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        sddl.as_ptr(),
                        SDDL_REVISION_1,
                        &mut descriptor,
                        null_mut(),
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                NonNull::new(descriptor)
                    .map(Self)
                    .ok_or_else(|| io::Error::other("missing security descriptor"))
            }

            fn attributes(&self) -> SECURITY_ATTRIBUTES {
                SECURITY_ATTRIBUTES {
                    nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: self.0.as_ptr(),
                    bInheritHandle: 0,
                }
            }

            fn matches(&self, actual: PSECURITY_DESCRIPTOR) -> bool {
                let acl = |descriptor| {
                    let (mut control, mut revision) = (0, 0);
                    let (mut present, mut defaulted) = (0, 0);
                    let mut acl: *mut ACL = null_mut();
                    unsafe {
                        if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
                            || control & SE_DACL_PROTECTED == 0
                            || GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) == 0
                            || present == 0
                        {
                            return None;
                        }
                        let acl = NonNull::new(acl)?;
                        Some(std::slice::from_raw_parts(
                            acl.as_ptr().cast::<u8>(),
                            acl.as_ref().AclSize as usize,
                        ))
                    }
                };
                acl(actual).is_some_and(|actual| acl(self.0.as_ptr()) == Some(actual))
            }
        }

        impl Drop for Descriptor {
            fn drop(&mut self) {
                unsafe {
                    LocalFree(self.0.as_ptr());
                }
            }
        }

        fn wide(path: &Path) -> Vec<u16> {
            crate::read::sqlite::verbatim(&util::path_text(path))
                .encode_utf16()
                .chain(Some(0))
                .collect()
        }

        fn denied() -> io::Error {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "decoded cache requires a private Windows ACL",
            )
        }

        pub(crate) fn directory(path: &Path) -> io::Result<()> {
            let descriptor = Descriptor::owner_only()?;
            let name = wide(path);
            if unsafe { CreateDirectoryW(name.as_ptr(), &descriptor.attributes()) } == 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
            let meta = fs::symlink_metadata(path)?;
            if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(denied());
            }
            let mut bytes = [0usize; 64];
            let mut len = 0;
            let actual = bytes.as_mut_ptr().cast();
            if unsafe {
                GetFileSecurityW(
                    name.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    actual,
                    std::mem::size_of_val(&bytes) as u32,
                    &mut len,
                )
            } == 0
                || !descriptor.matches(actual)
            {
                return Err(denied());
            }
            Ok(())
        }

        pub(crate) fn create(path: &Path) -> io::Result<File> {
            let descriptor = Descriptor::owner_only()?;
            let name = wide(path);
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_DELETE,
                    &descriptor.attributes(),
                    CREATE_NEW,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                    null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(unsafe { File::from_raw_handle(handle) })
        }

        pub(crate) fn open(path: &Path) -> io::Result<File> {
            let descriptor = Descriptor::owner_only()?;
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            let meta = file.metadata()?;
            if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(denied());
            }
            let mut bytes = [0usize; 64];
            let mut len = 0;
            let actual = bytes.as_mut_ptr().cast();
            if unsafe {
                GetKernelObjectSecurity(
                    file.as_raw_handle(),
                    DACL_SECURITY_INFORMATION,
                    actual,
                    std::mem::size_of_val(&bytes) as u32,
                    &mut len,
                )
            } == 0
                || !descriptor.matches(actual)
            {
                return Err(denied());
            }
            Ok(file)
        }
    }
}

pub fn walk_t3_files(
    kind: &str,
    root: &Path,
    accept: &dyn Fn(&str) -> bool,
    collector: &mut Collector,
    exclude: &[PathBuf],
) -> Vec<(PathBuf, (u64, u64))> {
    let mut found = Vec::new();
    let start = realpath(root);
    if fs::symlink_metadata(start.join(".git")).is_ok()
        || same_or_inside(&start, exclude)
        || !discovery_metadata(collector, kind, &start).is_some_and(|meta| meta.is_dir())
    {
        return found;
    }
    let mut pending: Vec<(PathBuf, usize)> = vec![(start.clone(), 0)];
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut entries = 0usize;
    while let Some((directory, depth)) = pending.pop() {
        if seen.len() >= WALK_MAX_DIRS || collector.expired() {
            collector.truncated = true;
            return found;
        }
        match identity(&directory) {
            Some(id) => {
                if !seen.insert(id) {
                    continue;
                }
            }
            None => {
                if !matches!(metadata(&directory), Err(error) if error.kind() == io::ErrorKind::NotFound) {
                    collector.unreadable_folder(kind, &directory);
                }
                continue;
            }
        }
        let Some(names) = listing(collector, kind, &directory) else {
            continue;
        };
        for name in names {
            entries += 1;
            if entries > WALK_MAX_ENTRIES {
                collector.truncated = true;
                return found;
            }
            if skipped(&name) {
                continue;
            }
            let path = directory.join(&name);
            if is_link(&path) && link_inside(&path, &start).is_some_and(|real| in_checkout(&real, &start)) {
                continue;
            }
            if accept(&name) && !same_or_inside(&path, exclude) && collector.defers(kind, &path) {
                continue;
            }
            if accept(&name) && !same_or_inside(&path, exclude) && collector.skip_settled(kind, &start, &path) {
                if crate::collector::copy_grouped(kind)
                    && let Some(id) = collector.known_identity(kind, &path)
                {
                    found.push((path, id));
                }
                continue;
            }
            let real = if is_link(&path) {
                link_inside(&path, &start)
            } else {
                Some(path.clone())
            };
            let Some(real) = real else {
                continue;
            };
            if same_or_inside(&real, exclude) {
                continue;
            }
            if real != path && accept(&name) && collector.defers(kind, &real) {
                continue;
            }
            if real != path && accept(&name) && collector.skip_settled(kind, &start, &real) {
                if crate::collector::copy_grouped(kind)
                    && let Some(id) = collector.known_identity(kind, &real)
                {
                    found.push((real, id));
                }
                continue;
            }
            let Some(meta) = discovery_metadata(collector, kind, &real) else {
                continue;
            };
            if meta.is_dir() {
                if fs::symlink_metadata(real.join(".git")).is_ok() {
                    continue;
                }
                if depth < 64 {
                    pending.push((real, depth + 1));
                } else if leaves_unread(&real) {
                    collector.usage_partial.insert(kind.to_string());
                }
            } else if accept(&name) && meta.is_file() && !placeholder(&meta) {
                match identity(&real) {
                    Some(id) => found.push((real, id)),
                    None => {
                        if !matches!(metadata(&real), Err(error) if error.kind() == io::ErrorKind::NotFound) {
                            collector.read_failure(kind, util::filekey(kind, &real));
                        }
                    }
                }
            }
        }
    }
    found
}

pub fn absolute_text(text: &str) -> bool {
    Path::new(text).is_absolute()
        || (text.len() > 2 && text.as_bytes()[1] == b':' && matches!(text.as_bytes()[2], b'\\' | b'/'))
}

pub fn home_path(value: Option<&serde_json::Value>, home: &Path) -> Option<PathBuf> {
    let text = util::py_strip(value?.as_str()?);
    if text.is_empty() || text.chars().count() > 1024 || text.contains('\0') {
        return None;
    }
    let expanded = if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        home.join(rest)
    } else {
        PathBuf::from(text)
    };
    if expanded.is_absolute() {
        Some(normpath(&expanded))
    } else {
        None
    }
}

pub fn exists(path: &Path) -> bool {
    !avoided_text(&path_text(&abspath(path))) && fs::symlink_metadata(path).is_ok()
}

pub fn abs(path: &Path) -> PathBuf {
    abspath(path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Readable(PathBuf),
    Absent,
    Failed { state: &'static str, cause: &'static str },
}

pub fn error_cause(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::PermissionDenied => "permission_denied",
        io::ErrorKind::TimedOut => "did_not_answer",
        _ => "io_error",
    }
}

fn failed(linked: bool, error: &io::Error) -> Probe {
    let cause = error_cause(error);
    Probe::Failed {
        state: if !linked {
            "unreadable"
        } else if cause == "did_not_answer" {
            "link_unreachable"
        } else {
            "link_unreadable"
        },
        cause,
    }
}

fn dangling(path: &Path) -> bool {
    let Ok(target) = fs::read_link(path) else {
        return false;
    };
    let target = path.parent().unwrap_or(Path::new("")).join(target);
    matches!(fs::symlink_metadata(&target), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn probe_one(path: &Path, folder: bool, linked: bool) -> Probe {
    if avoided(path) {
        return failed(linked, &io::Error::new(io::ErrorKind::TimedOut, "did not answer"));
    }
    let real = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(error) if linked && (error.kind() == io::ErrorKind::NotFound || dangling(path)) => {
            return Probe::Failed {
                state: "link_unreachable",
                cause: "target_missing",
            };
        }
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
            return Probe::Absent;
        }
        Err(error) => return failed(linked, &error),
    };
    let readable = if folder {
        fs::read_dir(&real).map(|_| ())
    } else {
        fs::metadata(&real).and_then(|meta| {
            if meta.is_file() {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"))
            }
        })
    };
    match readable {
        Ok(()) => Probe::Readable(real),
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Probe::Absent,
        Err(error) => failed(linked, &error),
    }
}

pub fn probe_dirs(dirs: &[PathBuf], wait: Duration) -> Vec<(PathBuf, Probe)> {
    probe_paths(dirs, wait, true)
}

pub fn probe_files(files: &[PathBuf], wait: Duration) -> Vec<(PathBuf, Probe)> {
    probe_paths(files, wait, false)
}

enum Heard {
    Linked(usize, bool),
    Done(usize, Probe),
}

fn probe_paths(paths: &[PathBuf], wait: Duration, folder: bool) -> Vec<(PathBuf, Probe)> {
    let mut unique: Vec<PathBuf> = Vec::new();
    let mut slots: Vec<usize> = Vec::with_capacity(paths.len());
    for path in paths {
        let index = unique.iter().position(|known| known == path).unwrap_or_else(|| {
            unique.push(path.clone());
            unique.len() - 1
        });
        slots.push(index);
    }
    let deadline = std::time::Instant::now() + wait;
    let (sender, receiver) = std::sync::mpsc::channel();
    for (index, path) in unique.iter().enumerate() {
        let sender = sender.clone();
        let path = path.clone();
        std::thread::spawn(move || {
            #[cfg(test)]
            PROBES_STARTED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(path.clone());
            let linked = is_link(&path);
            let _ = sender.send(Heard::Linked(index, linked));
            let _ = sender.send(Heard::Done(index, probe_one(&path, folder, linked)));
        });
    }
    drop(sender);
    let mut probes: Vec<Option<Probe>> = vec![None; unique.len()];
    let mut links: Vec<Option<bool>> = vec![None; unique.len()];
    let mut left = unique.len();
    while left > 0 {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        match receiver.recv_timeout(deadline - now) {
            Ok(Heard::Linked(index, linked)) => links[index] = Some(linked),
            Ok(Heard::Done(index, probe)) => {
                probes[index] = Some(probe);
                left -= 1;
            }
            Err(_) => break,
        }
    }
    let results: Vec<(PathBuf, Probe)> = unique
        .into_iter()
        .zip(probes.into_iter().zip(links))
        .map(|(path, (probe, linked))| {
            let probe = probe.unwrap_or_else(|| {
                let linked = linked == Some(true);
                if linked && let Ok(target) = fs::read_link(&path) {
                    avoid(&normpath(&path.parent().unwrap_or(Path::new("")).join(target)));
                }
                avoid(&path);
                failed(linked, &io::Error::new(io::ErrorKind::TimedOut, "did not answer"))
            });
            (path, probe)
        })
        .collect();
    slots.into_iter().map(|index| results[index].clone()).collect()
}

pub fn network_mounts() -> Vec<PathBuf> {
    const TYPES: [&str; 14] = [
        "nfs",
        "nfs4",
        "cifs",
        "smb3",
        "smbfs",
        "sshfs",
        "9p",
        "davfs",
        "webdav",
        "afpfs",
        "ncpfs",
        "glusterfs",
        "ceph",
        "autofs",
    ];
    let network = |fstype: &str| TYPES.contains(&fstype) || fstype.starts_with("fuse") || fstype.contains("fuse");
    #[cfg(target_os = "linux")]
    {
        let Ok(text) = fs::read_to_string("/proc/self/mountinfo") else {
            return Vec::new();
        };
        let unescape = |field: &str| {
            let bytes = field.as_bytes();
            let mut out = Vec::with_capacity(bytes.len());
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'\\'
                    && i + 3 < bytes.len()
                    && bytes[i + 1..i + 4].iter().all(|b| (b'0'..=b'7').contains(b))
                {
                    out.push((bytes[i + 1] - b'0') * 64 + (bytes[i + 2] - b'0') * 8 + (bytes[i + 3] - b'0'));
                    i += 4;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            String::from_utf8_lossy(&out).into_owned()
        };
        text.lines()
            .filter_map(|line| {
                let (left, right) = line.split_once(" - ")?;
                let point = left.split(' ').nth(4)?;
                let fstype = right.split(' ').next()?;
                network(fstype).then(|| PathBuf::from(unescape(point)))
            })
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        unsafe {
            let count = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT);
            if count <= 0 {
                return Vec::new();
            }
            let mut buffer: Vec<libc::statfs> = Vec::with_capacity(count as usize + 8);
            let size = (buffer.capacity() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
            let got = libc::getfsstat(buffer.as_mut_ptr(), size, libc::MNT_NOWAIT);
            if got <= 0 {
                return Vec::new();
            }
            buffer.set_len(got as usize);
            buffer
                .iter()
                .filter_map(|record| {
                    let text = |chars: &[libc::c_char]| {
                        let bytes: Vec<u8> = chars.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
                        String::from_utf8_lossy(&bytes).into_owned()
                    };
                    network(&text(&record.f_fstypename)).then(|| PathBuf::from(text(&record.f_mntonname)))
                })
                .collect()
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = network;
        Vec::new()
    }
}

pub fn guard_mounts(wait: Duration) -> usize {
    let mounts = network_mounts();
    probe_dirs(&mounts, wait)
        .into_iter()
        .filter(|(_, probe)| {
            matches!(
                probe,
                Probe::Failed {
                    cause: "did_not_answer",
                    ..
                }
            )
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_probe_thread_per_distinct_path() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("logs");
        std::fs::create_dir(&folder).unwrap();
        let probes = probe_dirs(
            &[folder.clone(), folder.clone(), folder.clone()],
            Duration::from_secs(5),
        );
        assert_eq!(probes.len(), 3);
        assert!(probes.iter().all(|(_, probe)| matches!(probe, Probe::Readable(_))));
        let started_for_this_folder = PROBES_STARTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|probed| **probed == folder)
            .count();
        assert_eq!(started_for_this_folder, 1);
    }
}
