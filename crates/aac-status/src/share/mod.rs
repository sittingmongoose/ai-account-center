pub mod catalog;
pub mod check;
pub mod quota;
pub mod recent;
pub mod registry;
pub mod report;
pub mod reports;
pub mod seed;
pub mod status_docs;

use aac_files::read::{Read, ReadPolicy, Stat};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

pub const MISSING_GRACE_MS: u64 = 120_000;

pub const SEQ_WENT_BACK: &str = "its seq is lower than one already read, so this copy is ignored";

pub const PERSISTENT_SHARE_ERROR: &str = "could not be read on two scans in a row (the share says it is gone or stale)";

pub const PERSISTENT_LISTING_ERROR: &str =
    "folder could not be listed on two scans in a row (the share says it is gone or stale)";

pub fn folder_row_problem(folder_reason: &str) -> String {
    format!("its {folder_reason}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub file: String,
    pub reason: String,
    pub since: u64,
}

#[derive(Clone, Debug)]
pub struct Dirent {
    pub name: String,
    pub is_dir: bool,
    pub is_file: bool,
}

#[derive(Debug)]
pub enum ReadError {
    OverCap,
    Io(io::Error),
}

pub trait ShareFs {
    fn list(&self, dir: &Path) -> io::Result<Vec<Dirent>>;
    fn stat(&self, file: &Path) -> io::Result<Stat>;
    fn read(&self, file: &Path, cap: usize) -> Result<Vec<u8>, ReadError>;
}

const LIST_CAP: usize = 1_000_000;

pub struct NodeFs;

impl ShareFs for NodeFs {
    fn list(&self, dir: &Path) -> io::Result<Vec<Dirent>> {
        let entries = aac_files::read::entries(dir, LIST_CAP)?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(aac_files::read::Listed::TooMany) => {
                    return Err(io::Error::other("folder listing past the count cap"));
                }
                Err(aac_files::read::Listed::Entry(error)) => return Err(error),
            };
            let file_type = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            out.push(Dirent {
                name,
                is_dir: file_type.is_dir(),
                is_file: file_type.is_file(),
            });
        }
        Ok(out)
    }

    fn stat(&self, file: &Path) -> io::Result<Stat> {
        aac_files::read::stat(file)
    }

    fn read(&self, file: &Path, cap: usize) -> Result<Vec<u8>, ReadError> {
        match aac_files::read::read(file, &ReadPolicy::capped(cap as u64 + 1)) {
            Read::Bytes(bytes, _) => Ok(bytes),
            Read::TooLarge => Err(ReadError::OverCap),
            Read::Link | Read::Directory | Read::NotRegular => {
                Err(ReadError::Io(io::Error::other("not a regular file")))
            }
            Read::Absent => Err(ReadError::Io(io::Error::from_raw_os_error(2))),
            Read::Unreadable(kind) | Read::ChainUnreadable(kind) => {
                Err(ReadError::Io(io::Error::new(kind, "share read failed")))
            }
            Read::Foreign | Read::BadMode | Read::Unproved => Err(ReadError::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "share read refused",
            ))),
        }
    }
}

pub fn is_missing(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) || error.raw_os_error() == Some(20)
}

pub fn is_transient(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::NotFound {
        return true;
    }
    let raw = error.raw_os_error();
    raw == Some(116) || raw == Some(-116) || (cfg!(target_os = "macos") && raw == Some(70))
}

#[derive(Default)]
pub struct TransientMisses {
    first: HashMap<String, u64>,
}

impl TransientMisses {
    pub fn miss(&mut self, file: &str, now: u64) -> Option<u64> {
        match self.first.get(file) {
            Some(since) => Some(*since),
            None => {
                self.first.insert(file.to_string(), now);
                None
            }
        }
    }

    pub fn clear(&mut self, file: &str) {
        self.first.remove(file);
    }

    pub fn keep_only(&mut self, seen: &std::collections::HashSet<String>) {
        self.first.retain(|file, _| seen.contains(file));
    }
}

pub fn showable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| (0x21..=0x7e).contains(&b) && b != b'/' && b != b'\\')
}

pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    aac_num::intl::ascii_compare(a, b).unwrap_or_else(|| a.as_bytes().cmp(b.as_bytes()))
}

pub fn stat_key(stat: &Stat) -> String {
    format!(
        "{}:{}:{}:{}",
        stat.size,
        aac_num::ecma::to_string(stat.mtime_ms),
        stat.inode,
        aac_num::ecma::to_string(stat.ctime_ms)
    )
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn js_text(value: &Json) -> String {
    let mut out = String::new();
    write_js_text(&mut out, value);
    out
}

pub(crate) fn write_js_text(out: &mut String, value: &Json) {
    use std::fmt::Write;
    match value {
        Json::Number(number) => out.push_str(&aac_num::ecma::json(number.as_f64().unwrap_or(f64::NAN))),
        Json::Array(items) => {
            out.push('[');
            for (index, value) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_js_text(out, value);
            }
            out.push(']');
        }
        Json::Object(map) => {
            out.push('{');
            for (index, (key, value)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{}:", Json::from(key.as_str()));
                write_js_text(out, value);
            }
            out.push('}');
        }
        other => {
            let _ = write!(out, "{other}");
        }
    }
}

pub fn agent_reports_root(env_root: Option<&str>) -> PathBuf {
    match env_root.map(str::trim).filter(|root| !root.is_empty()) {
        Some(root) => PathBuf::from(root),
        None => machine_share_root().join("agent-reports"),
    }
}

pub fn pm_mail_registry_dir(env_dir: Option<&str>) -> PathBuf {
    match env_dir.map(str::trim).filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => machine_share_root().join("Inbox/registry"),
    }
}

pub fn share_local_path(given: &str, root: &Path) -> Option<PathBuf> {
    let share_root = root.parent()?.to_path_buf();
    let lower = given.to_ascii_lowercase();
    let candidate = if lower.starts_with("/mnt/cursor/") {
        share_root.join(given["/mnt/cursor/".len()..].replace('\\', "/"))
    } else if lower.starts_with("/volumes/cursor/") {
        share_root.join(given["/volumes/cursor/".len()..].replace('\\', "/"))
    } else if lower.starts_with("\\\\truenas\\cursor\\") {
        share_root.join(given["\\\\truenas\\cursor\\".len()..].replace('\\', "/"))
    } else if path_is_absolute(given) {
        PathBuf::from(given)
    } else {
        return None;
    };
    let normalized = normalize_absolute(&candidate)?;
    let text = normalized.to_string_lossy().replace('\\', "/");
    let prefix = format!("{}/", share_root.to_string_lossy().replace('\\', "/"));
    if text.starts_with(&prefix) {
        Some(normalized)
    } else {
        None
    }
}

fn path_is_absolute(path: &str) -> bool {
    #[cfg(unix)]
    {
        path.starts_with('/')
    }
    #[cfg(not(unix))]
    {
        let bytes = path.as_bytes();
        (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/'))
            || path.starts_with("\\\\")
            || path.starts_with('/')
            || path.starts_with('\\')
    }
}

fn normalize_absolute(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

#[must_use]
pub fn machine_share_root() -> &'static Path {
    Path::new(if cfg!(windows) {
        r"\\TRUENAS\Cursor"
    } else if cfg!(target_os = "macos") {
        "/Volumes/Cursor"
    } else {
        "/mnt/Cursor"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_errors_are_enoent_and_estale_only() {
        assert!(is_transient(&io::Error::from_raw_os_error(2)));
        assert!(!is_transient(&io::Error::from_raw_os_error(13)));
        assert!(is_missing(&io::Error::from_raw_os_error(2)));
        assert!(is_missing(&io::Error::from_raw_os_error(20)));
        assert!(!is_missing(&io::Error::from_raw_os_error(116)));
        assert!(is_transient(&io::Error::from_raw_os_error(116)));
        assert!(is_transient(&io::Error::from_raw_os_error(-116)));
    }

    #[test]
    fn misses_name_the_second_scan_only() {
        let mut misses = TransientMisses::default();
        assert_eq!(misses.miss("a", 10), None);
        assert_eq!(misses.miss("a", 20), Some(10));
        misses.clear("a");
        assert_eq!(misses.miss("a", 30), None);
        let mut seen = std::collections::HashSet::new();
        seen.insert("b".to_string());
        misses.miss("a", 40);
        misses.keep_only(&seen);
        assert_eq!(misses.miss("a", 50), None);
    }

    #[test]
    fn showable_names_are_printable_ascii_without_separators() {
        assert!(showable("vm.lead"));
        assert!(showable(&"a".repeat(100)));
        assert!(!showable(&"a".repeat(101)));
        assert!(!showable("a/b"));
        assert!(!showable("a\\b"));
        assert!(!showable(""));
        assert!(!showable("a b"));
        assert!(!showable("a\u{7f}"));
    }

    #[cfg(unix)]
    #[test]
    fn share_paths_stay_inside_the_share() {
        let root = Path::new("/mnt/Cursor/agent-reports");
        assert_eq!(
            share_local_path("/mnt/Cursor/share/board.md", root),
            Some(PathBuf::from("/mnt/Cursor/share/board.md"))
        );
        assert_eq!(
            share_local_path("\\\\TRUENAS\\Cursor\\share\\board.md", root),
            Some(PathBuf::from("/mnt/Cursor/share/board.md"))
        );
        assert_eq!(share_local_path("/etc/passwd", root), None);
        assert_eq!(share_local_path("/mnt/Cursor/../etc/passwd", root), None);
        assert_eq!(share_local_path("relative.md", root), None);
    }
}
