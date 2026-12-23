use super::{LineBox, Outcome, newest_first, omp_oversized_may_carry_usage, read_file_with};
use crate::collector::{Collector, MAX_LINE_BYTES};
use crate::discover::{self, Env, T3Instance};
use crate::evidence::{Clock, Record};
use crate::fsx::{self, skipped};
use crate::util::{self, abspath, path_text};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCAN_MAX_DEPTH: usize = 12;
const SCAN_MAX_DIRS: usize = 100_000;
const SCAN_MAX_ENTRIES: usize = 2_000_000;
const SCAN_BUDGET_SHARE: f64 = 0.4;
const SCAN_MAX_ROOTS: usize = 512;
const SANDBOX_MARKER: &str = ".aac-synthetic";

#[cfg(feature = "test-seams")]
pub mod seam {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    type Hook = Box<dyn FnOnce(&Path) + Send>;
    static AFTER_FOLDER: Mutex<Vec<(PathBuf, Hook)>> = Mutex::new(Vec::new());

    pub fn after_next_folder(path: &Path, action: impl FnOnce(&Path) + Send + 'static) {
        AFTER_FOLDER
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path.to_path_buf(), Box::new(action)));
    }

    pub(in crate::read) fn folder_scanned(path: &Path) {
        let due = {
            let mut waiting = AFTER_FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(index) = waiting.iter().position(|(at, _)| at == path) else {
                return;
            };
            waiting.remove(index).1
        };
        due(path);
    }
}

fn is_ts_prefix(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 16
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10] == b'T'
        && b[11..13].iter().all(u8::is_ascii_digit)
        && (b[13] == b':' || b[13] == b'-')
        && b[14..16].iter().all(u8::is_ascii_digit)
}

pub fn is_session_filename(name: &str) -> bool {
    if name == "__advisor.jsonl" {
        return true;
    }
    if let Some(stem) = name.strip_suffix(".jsonl") {
        return is_ts_prefix(stem) || is_ts_prefix(name);
    }
    is_ts_prefix(name) && !name.contains('.') && name.contains('_')
}

fn session_id(path: &Path) -> Option<String> {
    let base = path.file_name()?.to_string_lossy().into_owned();
    if base != "__advisor.jsonl" && is_session_filename(&base) {
        let stem = base.strip_suffix(".jsonl").unwrap_or(&base);
        return Some(util::prefix_chars(stem, util::SESSION_MAX_LEN));
    }
    let parent = path.parent()?.file_name()?.to_string_lossy().into_owned();
    if parent.is_empty() || parent == "." {
        return None;
    }
    Some(util::prefix_chars(&parent, util::SESSION_MAX_LEN))
}

struct DirFacts {
    dirs: Vec<String>,
    session_file: bool,
    synthetic: bool,
    manifest: bool,
}

fn dir_facts(directory: &Path, names: &[String], failed: &mut Vec<PathBuf>) -> DirFacts {
    let mut facts = DirFacts {
        dirs: Vec::new(),
        session_file: false,
        synthetic: false,
        manifest: false,
    };
    for name in names {
        let path = directory.join(name);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                failed.push(path);
                continue;
            }
        };
        let file_type = meta.file_type();
        if file_type.is_dir() {
            facts.dirs.push(name.clone());
        } else if file_type.is_file() {
            if is_session_filename(name) {
                facts.session_file = true;
            }
            if name == SANDBOX_MARKER || name == "SANDBOX.md" {
                facts.synthetic = true;
            }
            if name == "MANIFEST.json" {
                facts.manifest = true;
            }
        }
    }
    facts
}

fn sandbox_manifest(directory: &Path) -> bool {
    let Ok(mut file) = File::open(directory.join("MANIFEST.json")) else {
        return false;
    };
    let mut text = Vec::new();
    if file.by_ref().take(64 * 1024 + 1).read_to_end(&mut text).is_err() || text.len() > 64 * 1024 {
        return false;
    }
    serde_json::from_slice::<Value>(&text)
        .ok()
        .and_then(|value| value.get("trees").cloned())
        .is_some_and(|trees| trees.is_object())
}

fn sessions_marker(
    directory: &Path,
    listing: &crate::scan_index::FolderListing,
    store: &mut crate::scan_index::SavedFolders,
    failed: &mut Vec<PathBuf>,
    keep_file: &dyn Fn(&str) -> bool,
) -> bool {
    let mut checked = 0usize;
    let mut stack: Vec<PathBuf> = Vec::new();
    for name in listing.names.iter().take(200) {
        checked += 1;
        if checked > 400 {
            return false;
        }
        let path = directory.join(name);
        let meta = match fsx::metadata(&path) {
            Ok(meta) => meta,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(_) => {
                failed.push(path);
                continue;
            }
        };
        if meta.is_file() {
            if is_session_filename(name) {
                return true;
            }
        } else if meta.is_dir() && !fsx::is_link(&path) {
            stack.push(path);
        }
    }
    let extra = usize::try_from(listing.count.min(200))
        .unwrap_or(0)
        .saturating_sub(listing.names.len());
    checked = checked.saturating_add(extra);
    while let Some(child) = stack.pop() {
        let (child_names, child_count) = match store.read_folder(&child, keep_file, true) {
            crate::scan_index::FolderRead::Folder(listing) => (listing.names, listing.count),
            crate::scan_index::FolderRead::Gone => continue,
            crate::scan_index::FolderRead::Unreadable => {
                failed.push(child);
                continue;
            }
        };
        for name in child_names.iter().take(200) {
            checked += 1;
            if checked > 400 {
                return false;
            }
            let path = child.join(name);
            let meta = match fsx::metadata(&path) {
                Ok(meta) => meta,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(_) => {
                    failed.push(path);
                    continue;
                }
            };
            if meta.is_file() && is_session_filename(name) {
                return true;
            }
        }
        let extra = usize::try_from(child_count.min(200))
            .unwrap_or(0)
            .saturating_sub(child_names.len());
        checked = checked.saturating_add(extra);
        if checked > 400 {
            return false;
        }
    }
    false
}

impl crate::scan_index::OmpState {
    fn push_found(&mut self, path: &Path) {
        if !self.found.iter().any(|root| root == path) {
            self.found.push(path.to_path_buf());
        }
    }

    fn revoke_subtree(&mut self, path: &Path) {
        self.found.retain(|root| root != path && !root.starts_with(path));
        self.pending
            .retain(|frame| frame.path != path && !frame.path.starts_with(path));
    }
}

fn scan_session_roots(home: &Path, collector: &mut Collector, index: Option<&Path>) -> Vec<PathBuf> {
    let base = home.join("PM-Experiments");
    let mut store = crate::scan_index::SavedFolders::open(home, index);
    let base_is_dir = match fsx::discovery_metadata(collector, "omp", &base) {
        Some(meta) => meta.is_dir(),
        None => false,
    };
    if !base_is_dir {
        store.drop_omp_folders();
        store.put_omp(crate::scan_index::OmpState::fresh(base));
        store.save();
        return Vec::new();
    }
    let deadline = collector
        .deadline()
        .min(crate::clock::now() + Duration::from_secs_f64(collector.budget * SCAN_BUDGET_SHARE));
    let keep_file = |name: &str| {
        is_session_filename(name) || name == SANDBOX_MARKER || name == "SANDBOX.md" || name == "MANIFEST.json"
    };
    let mut state = store
        .take_omp()
        .filter(|state| state.base.as_deref() == Some(base.as_path()))
        .unwrap_or_else(|| crate::scan_index::OmpState::fresh(base.clone()));
    let fresh = state.pending.is_empty();
    if fresh {
        state.reset_fresh(base.clone());
        state.pending.push_back(crate::scan_index::OmpFrame {
            path: base.clone(),
            depth: 0,
        });
    } else {
        let mut requeue: Vec<(PathBuf, usize)> = Vec::new();
        let mut known: HashSet<PathBuf> = HashSet::new();
        for (path, aux) in store.omp_entries() {
            if !path.starts_with(&base) {
                continue;
            }
            let target = if aux {
                match path.parent() {
                    Some(parent) if parent.starts_with(&base) => parent.to_path_buf(),
                    _ => continue,
                }
            } else {
                path.clone()
            };
            let status = store.folder_status(&path);
            if matches!(status, crate::scan_index::FolderStatus::Current) {
                continue;
            }
            store.forget_folder(&path);
            match status {
                crate::scan_index::FolderStatus::Unreadable => {
                    state.failed.insert(path);
                }
                _ => {}
            }
            if aux {
                if known.insert(target.clone()) {
                    let depth = target.strip_prefix(&base).map_or(0, |tail| tail.components().count());
                    state.revoke_subtree(&target);
                    requeue.push((target, depth));
                }
            } else if known.insert(target.clone()) {
                let depth = target.strip_prefix(&base).map_or(0, |tail| tail.components().count());
                state.revoke_subtree(&target);
                state.failed.remove(&target);
                requeue.push((target, depth));
            }
        }
        for (path, depth) in requeue.into_iter().rev() {
            state.pending.push_front(crate::scan_index::OmpFrame { path, depth });
        }
    }
    let mut visited = 0usize;
    let mut examined = 0usize;
    let mut limit_read: Option<usize> = None;
    while !state.pending.is_empty() {
        if state.found.len() >= SCAN_MAX_ROOTS {
            state.truncated = true;
            state.pending.clear();
            break;
        }
        if visited >= SCAN_MAX_DIRS || examined > SCAN_MAX_ENTRIES || crate::clock::now() >= deadline {
            limit_read = Some(state.found.len());
            break;
        }
        let Some(frame) = state.pending.pop_front() else {
            break;
        };
        let directory = frame.path;
        let depth = frame.depth;
        if depth > 0 && fsx::is_link(&directory) {
            continue;
        }
        if depth > SCAN_MAX_DEPTH + 1 {
            continue;
        }
        if depth == SCAN_MAX_DEPTH + 1 {
            visited += 1;
            let listing = match store.read_folder(&directory, &keep_file, false) {
                crate::scan_index::FolderRead::Folder(listing) => listing,
                crate::scan_index::FolderRead::Gone => continue,
                crate::scan_index::FolderRead::Unreadable => {
                    state.failed.insert(directory);
                    continue;
                }
            };
            examined = examined.saturating_add(usize::try_from(listing.count).unwrap_or(usize::MAX).saturating_add(1));
            let mut failures = Vec::new();
            let facts = dir_facts(&directory, &listing.names, &mut failures);
            #[cfg(feature = "test-seams")]
            seam::folder_scanned(&directory);
            let name = directory.file_name().and_then(|name| name.to_str()).unwrap_or("");
            let found = if facts.synthetic || (facts.manifest && sandbox_manifest(&directory)) {
                false
            } else if name == "sessions" {
                sessions_marker(&directory, &listing, &mut store, &mut failures, &keep_file)
            } else {
                facts.session_file
            };
            state.failed.extend(failures);
            if found {
                state.push_found(&directory);
            }
            continue;
        }
        visited += 1;
        let listing = match store.read_folder(&directory, &keep_file, false) {
            crate::scan_index::FolderRead::Folder(listing) => listing,
            crate::scan_index::FolderRead::Gone => continue,
            crate::scan_index::FolderRead::Unreadable => {
                state.failed.insert(directory);
                continue;
            }
        };
        examined = examined.saturating_add(usize::try_from(listing.count).unwrap_or(usize::MAX));
        if examined > SCAN_MAX_ENTRIES {
            state.truncated = true;
            state.pending.clear();
            break;
        }
        let mut failures = Vec::new();
        let facts = dir_facts(&directory, &listing.names, &mut failures);
        #[cfg(feature = "test-seams")]
        seam::folder_scanned(&directory);
        let sandbox = facts.synthetic || (facts.manifest && sandbox_manifest(&directory));
        if sandbox {
            state.failed.extend(failures);
            continue;
        }
        if directory != base {
            let name = directory.file_name().and_then(|name| name.to_str()).unwrap_or("");
            if name == "sessions" {
                let found = sessions_marker(&directory, &listing, &mut store, &mut failures, &keep_file);
                state.failed.extend(failures);
                if found {
                    state.push_found(&directory);
                }
                continue;
            }
            if facts.session_file {
                state.failed.extend(failures);
                state.push_found(&directory);
                continue;
            }
        }
        state.failed.extend(failures);
        if depth >= SCAN_MAX_DEPTH {
            if facts.dirs.iter().any(|name| !skipped(name)) {
                state.truncated = true;
            }
            if depth == SCAN_MAX_DEPTH {
                for name in facts.dirs.iter().rev() {
                    if name.contains("sessions") {
                        state.pending.push_front(crate::scan_index::OmpFrame {
                            path: directory.join(name),
                            depth: depth + 1,
                        });
                    }
                }
            }
            continue;
        }
        let mut children: Vec<&String> = facts.dirs.iter().filter(|name| !skipped(name)).collect();
        children.sort();
        for name in children {
            state.pending.push_back(crate::scan_index::OmpFrame {
                path: directory.join(name),
                depth: depth + 1,
            });
        }
    }
    if fresh && state.pending.is_empty() {
        store.prune_omp();
    }
    let roots = state.found.clone();
    let failed: Vec<PathBuf> = state.failed.iter().cloned().collect();
    let truncated = state.truncated;
    store.put_omp(state);
    store.save();
    if let Some(read) = limit_read {
        collector.search_limit("omp", read, None);
    }
    if truncated {
        collector.discovery_truncated = true;
    }
    for path in failed {
        collector.unreadable_folder("omp", &path);
    }
    roots
}

fn roots(
    home: &Path,
    env: &Env,
    collector: &mut Collector,
    extra: &[PathBuf],
    instances: &[T3Instance],
    index: Option<&Path>,
) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut add = |path: PathBuf, origin: &str, collector: &mut Collector, list: &mut Vec<PathBuf>| {
        let absolute = abspath(&path);
        if seen.insert(absolute.clone()) {
            collector.note_root("omp", &absolute, origin);
            list.push(absolute);
        }
    };
    let agent = home.join(".omp").join("agent");
    add(agent.join("sessions"), "default", collector, &mut list);
    let profiles = home.join(".omp").join("profiles");
    match fsx::list_dir(&profiles) {
        Ok(names) => {
            for name in names.into_iter().take(SCAN_MAX_ROOTS) {
                let candidate = profiles.join(name).join("agent").join("sessions");
                if fsx::discovery_metadata(collector, "omp", &candidate).is_some_and(|meta| meta.is_dir()) {
                    add(candidate, "default", collector, &mut list);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => collector.unreadable_folder("omp", &profiles),
    }
    if let Some(dir) = discover::env_dir(env, "PI_CODING_AGENT_DIR", home) {
        add(dir.join("sessions"), "env", collector, &mut list);
    }
    if let Some(extra_dirs) = env.get("OMP_SESSION_DIRS") {
        let separator = if cfg!(windows) { ';' } else { ':' };
        for piece in extra_dirs.split(separator) {
            let piece = util::py_strip(piece);
            if piece.is_empty() {
                continue;
            }
            let expanded = if let Some(rest) = piece.strip_prefix("~/").or_else(|| piece.strip_prefix("~\\")) {
                home.join(rest)
            } else if piece == "~" {
                home.to_path_buf()
            } else {
                PathBuf::from(piece)
            };
            if expanded.is_absolute() {
                add(expanded, "env", collector, &mut list);
            }
        }
    }
    for found in discover::omp_config_roots(home, instances) {
        add(found, "tool_config", collector, &mut list);
    }
    for found in scan_session_roots(home, collector, index) {
        add(found, "signature", collector, &mut list);
    }
    if list.len() > SCAN_MAX_ROOTS {
        collector.search_limit("omp", SCAN_MAX_ROOTS, Some(list.len()));
    }
    list.truncate(SCAN_MAX_ROOTS);
    for path in extra {
        let absolute = abspath(path);
        if seen.insert(absolute.clone()) {
            collector.note_root("omp", &absolute, "extra");
            list.push(absolute);
        }
    }
    list
}

fn session_copy_key(path: &Path) -> Option<String> {
    let parts: Vec<String> = abspath(path).iter().map(|p| p.to_string_lossy().into_owned()).collect();
    for index in (0..parts.len()).rev() {
        let part = &parts[index];
        if part != "__advisor.jsonl" && is_session_filename(part) {
            return Some(parts[index..].join("/"));
        }
    }
    None
}

fn is_prefix_copy(small: &(PathBuf, u64), large: &(PathBuf, u64)) -> bool {
    if small.1 > large.1 {
        return false;
    }
    let head = small.1.min(256) as usize;
    let tail = small.1.saturating_sub(256);
    let (Ok(mut left), Ok(mut right)) = (File::open(&small.0), File::open(&large.0)) else {
        return false;
    };
    let mut a = vec![0u8; head];
    let mut b = vec![0u8; head];
    if left.read_exact(&mut a).is_err() || right.read_exact(&mut b).is_err() || a != b {
        return false;
    }
    let length = (small.1 - tail) as usize;
    let mut a = vec![0u8; length];
    let mut b = vec![0u8; length];
    left.seek(SeekFrom::Start(tail)).is_ok()
        && right.seek(SeekFrom::Start(tail)).is_ok()
        && left.read_exact(&mut a).is_ok()
        && right.read_exact(&mut b).is_ok()
        && a == b
}

fn drop_resume_copies(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut groups: HashMap<String, Vec<(PathBuf, u64)>> = HashMap::new();
    for path in paths {
        let Some(key) = session_copy_key(path) else {
            continue;
        };
        if let Ok(meta) = fs::metadata(path) {
            groups.entry(key).or_default().push((path.clone(), meta.len()));
        }
    }
    let mut dropped: HashSet<PathBuf> = HashSet::new();
    for group in groups.values_mut() {
        if group.len() < 2 {
            continue;
        }
        group.sort_by(|a, b| b.1.cmp(&a.1).then(path_text(&a.0).cmp(&path_text(&b.0))));
        let mut kept: Vec<(PathBuf, u64)> = Vec::new();
        for item in group.iter() {
            if kept.iter().any(|larger| is_prefix_copy(item, larger)) {
                dropped.insert(item.0.clone());
            } else {
                kept.push(item.clone());
            }
        }
    }
    paths.iter().filter(|p| !dropped.contains(*p)).cloned().collect()
}

pub fn parse_line(line: &str, collector: &mut Collector, kind: &str, filekey: &str, line_box: &mut LineBox) {
    if line_box.offset == 0
        && line.contains("\"cwd\"")
        && collector.capture.is_none()
        && let Ok(header) = serde_json::from_str::<Value>(line)
        && let Some(cwd) = header.get("cwd").and_then(Value::as_str)
    {
        line_box.cwd = Some(cwd.to_string());
    }
    if !line.contains("\"type\"") || !line.contains("\"message\"") {
        return;
    }
    let record = match serde_json::from_str::<Value>(line) {
        Ok(record) => record,
        Err(_) => {
            let joined = joined_record(line);
            let prefix = joined.as_ref().map_or(line, |(index, _)| &line[..*index]);
            if may_have_unread_usage(prefix) {
                collector.note_unread_usage(kind, filekey);
            }
            let Some((_, record)) = joined else {
                return;
            };
            record
        }
    };
    parse_record(&record, collector, kind, filekey, line_box);
}

fn may_have_unread_usage(prefix: &str) -> bool {
    let compact: String = prefix.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("\"type\":\"message\"")
        && compact
            .split_once("\"role\":\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .is_none_or(|(role, _)| role == "assistant")
}

fn joined_record(line: &str) -> Option<(usize, Value)> {
    for (index, _) in line.match_indices("{\"type\"") {
        if index == 0 {
            continue;
        }
        if let Ok(record) = serde_json::from_str::<Value>(&line[index..])
            && record.is_object()
        {
            return Some((index, record));
        }
    }
    None
}

fn joined_record_bytes(bytes: &[u8]) -> Option<(usize, Value)> {
    let needle = b"{\"type\"";
    let mut from = 1usize;
    while from + needle.len() <= bytes.len() {
        let index = from + bytes[from..].windows(needle.len()).position(|w| w == needle)?;
        let parsed = serde_json::from_slice::<Value>(&bytes[index..])
            .ok()
            .or_else(|| serde_json::from_str::<Value>(&String::from_utf8_lossy(&bytes[index..])).ok());
        if let Some(record) = parsed.filter(Value::is_object) {
            return Some((index, record));
        }
        from = index + 1;
    }
    None
}

pub(super) enum OmpOversizedOutcome {
    CleanNonUsage,
    RecoveredClean { joined_offset_in_line: u64, record: Value },
    Partial { recovered: Option<(u64, Value)> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonExpect {
    RootOpen,
    ObjKeyOrEnd,
    ObjKey,
    ObjColon,
    Value,
    AfterValue,
    ArrayValueOrEnd,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StringEscape {
    None,
    Slash,
    Hex(u8),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumState {
    Sign,
    Zero,
    Int,
    Dot,
    Frac,
    ExpSign,
    ExpStart,
    Exp,
}

const PREV_TAIL_CAP: usize = 256;
const ROLLING_TAIL_CAP: usize = 512 * 1024;
const JSON_MAX_DEPTH: usize = 256;

pub(super) struct OmpOversizedLineScanner {
    offset: u64,
    prefix_bytes: Vec<u8>,
    stack: Vec<u8>,
    expect: JsonExpect,
    in_string: bool,
    string_is_key: bool,
    escape: StringEscape,
    key_buf: [u8; 16],
    key_len: usize,
    key_exact: bool,
    seen_top_type: bool,
    seen_top_message: bool,
    current_top_key_is_message: bool,
    in_message_value: bool,
    seen_message_role: bool,
    duplicate_key: bool,
    num_state: Option<NumState>,
    lit_rem: &'static [u8],
    last_lbrace_in_string: Option<u64>,
    string_just_closed_lbrace: Option<u64>,
    error_at: Option<u64>,
    recovery_start: Option<u64>,
    recovery_buf: Vec<u8>,
    recovery_overflow: bool,
    prev_tail: Vec<u8>,
    prev_tail_start: u64,
    rolling_tail: Vec<u8>,
    rolling_start: u64,
}

impl OmpOversizedLineScanner {
    pub(super) fn new() -> Self {
        Self {
            offset: 0,
            prefix_bytes: Vec::with_capacity(512),
            stack: Vec::with_capacity(16),
            expect: JsonExpect::RootOpen,
            in_string: false,
            string_is_key: false,
            escape: StringEscape::None,
            key_buf: [0; 16],
            key_len: 0,
            key_exact: true,
            seen_top_type: false,
            seen_top_message: false,
            current_top_key_is_message: false,
            in_message_value: false,
            seen_message_role: false,
            duplicate_key: false,
            num_state: None,
            lit_rem: b"",
            last_lbrace_in_string: None,
            string_just_closed_lbrace: None,
            error_at: None,
            recovery_start: None,
            recovery_buf: Vec::new(),
            recovery_overflow: false,
            prev_tail: Vec::with_capacity(PREV_TAIL_CAP),
            prev_tail_start: 0,
            rolling_tail: Vec::new(),
            rolling_start: 0,
        }
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let chunk_start = self.offset;
        if self.prefix_bytes.len() < 512 {
            let need = 512 - self.prefix_bytes.len();
            self.prefix_bytes.extend_from_slice(&bytes[..bytes.len().min(need)]);
        }
        if self.recovery_start.is_some() && !self.recovery_overflow {
            if self.recovery_buf.len().saturating_add(bytes.len()) > MAX_LINE_BYTES {
                self.recovery_overflow = true;
                self.recovery_buf.clear();
            } else {
                self.recovery_buf.extend_from_slice(bytes);
            }
        }
        if self.error_at.is_none() {
            let mut idx = 0usize;
            if chunk_start == 0 && bytes.starts_with(b"\xef\xbb\xbf") {
                idx = 3;
            }
            while idx < bytes.len() {
                let pos = chunk_start + idx as u64;
                if let Err(candidate) = self.step_byte(bytes[idx], pos) {
                    self.error_at = Some(pos);
                    if let Some(start) = candidate {
                        self.recovery_start = Some(start);
                        if start >= chunk_start {
                            let slice = &bytes[(start - chunk_start) as usize..];
                            if slice.len() > MAX_LINE_BYTES {
                                self.recovery_overflow = true;
                            } else {
                                self.recovery_buf.extend_from_slice(slice);
                            }
                        } else if start >= self.prev_tail_start {
                            let prefix = &self.prev_tail[(start - self.prev_tail_start) as usize..];
                            let total = prefix.len().saturating_add(bytes.len());
                            if total > MAX_LINE_BYTES {
                                self.recovery_overflow = true;
                            } else {
                                self.recovery_buf.reserve(total);
                                self.recovery_buf.extend_from_slice(prefix);
                                self.recovery_buf.extend_from_slice(bytes);
                            }
                        } else {
                            self.recovery_overflow = true;
                        }
                    }
                    break;
                }
                idx += 1;
            }
        }
        if bytes.len() >= PREV_TAIL_CAP {
            let cut = bytes.len() - PREV_TAIL_CAP;
            self.prev_tail.clear();
            self.prev_tail.extend_from_slice(&bytes[cut..]);
            self.prev_tail_start = chunk_start + cut as u64;
        } else {
            self.prev_tail.extend_from_slice(bytes);
            if self.prev_tail.len() > PREV_TAIL_CAP {
                let drop = self.prev_tail.len() - PREV_TAIL_CAP;
                self.prev_tail.drain(..drop);
                self.prev_tail_start += drop as u64;
            }
        }
        if bytes.len() >= ROLLING_TAIL_CAP {
            let cut = bytes.len() - ROLLING_TAIL_CAP;
            self.rolling_tail.clear();
            self.rolling_tail.extend_from_slice(&bytes[cut..]);
            self.rolling_start = chunk_start + cut as u64;
        } else {
            self.rolling_tail.extend_from_slice(bytes);
            if self.rolling_tail.len() > ROLLING_TAIL_CAP * 2 {
                let drop = self.rolling_tail.len() - ROLLING_TAIL_CAP;
                self.rolling_tail.drain(..drop);
                self.rolling_start += drop as u64;
            }
        }
        self.offset = chunk_start + bytes.len() as u64;
    }

    fn start_string(&mut self, is_key: bool) {
        self.in_string = true;
        self.string_is_key = is_key;
        self.escape = StringEscape::None;
        self.last_lbrace_in_string = None;
        self.string_just_closed_lbrace = None;
        self.key_len = 0;
        self.key_exact = true;
    }

    fn finish_key(&mut self) {
        let depth = self.stack.len();
        if depth == 1 {
            if self.key_exact {
                match &self.key_buf[..self.key_len] {
                    b"type" => {
                        if self.seen_top_type {
                            self.duplicate_key = true;
                        }
                        self.seen_top_type = true;
                        self.current_top_key_is_message = false;
                    }
                    b"message" => {
                        if self.seen_top_message {
                            self.duplicate_key = true;
                        }
                        self.seen_top_message = true;
                        self.current_top_key_is_message = true;
                    }
                    _ => self.current_top_key_is_message = false,
                }
            } else {
                if self.key_len < self.key_buf.len() {
                    self.duplicate_key = true;
                }
                self.current_top_key_is_message = false;
            }
        } else if depth == 2 && self.in_message_value {
            if self.key_exact && &self.key_buf[..self.key_len] == b"role" {
                if self.seen_message_role {
                    self.duplicate_key = true;
                }
                self.seen_message_role = true;
            } else if !self.key_exact && self.key_len < self.key_buf.len() {
                self.duplicate_key = true;
            }
        }
    }

    fn step_byte(&mut self, byte: u8, pos: u64) -> Result<(), Option<u64>> {
        if self.in_string {
            match self.escape {
                StringEscape::Slash => match byte {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                        self.escape = StringEscape::None;
                        self.key_exact = false;
                        return Ok(());
                    }
                    b'u' => {
                        self.escape = StringEscape::Hex(4);
                        self.key_exact = false;
                        return Ok(());
                    }
                    _ => return Err((byte == b'{').then_some(pos)),
                },
                StringEscape::Hex(rem) => {
                    if !byte.is_ascii_hexdigit() {
                        return Err((byte == b'{').then_some(pos));
                    }
                    self.escape = if rem <= 1 {
                        StringEscape::None
                    } else {
                        StringEscape::Hex(rem - 1)
                    };
                    return Ok(());
                }
                StringEscape::None => {
                    if byte == b'\\' {
                        self.escape = StringEscape::Slash;
                        return Ok(());
                    }
                    if byte == b'"' {
                        self.in_string = false;
                        self.string_just_closed_lbrace = self.last_lbrace_in_string.take();
                        if self.string_is_key {
                            self.finish_key();
                            self.expect = JsonExpect::ObjColon;
                        } else {
                            self.expect = JsonExpect::AfterValue;
                        }
                        return Ok(());
                    }
                    if byte < 0x20 {
                        return Err(None);
                    }
                    if byte == b'{' {
                        self.last_lbrace_in_string = Some(pos);
                    }
                    if self.string_is_key && self.key_exact {
                        if self.key_len < self.key_buf.len() {
                            self.key_buf[self.key_len] = byte;
                            self.key_len += 1;
                        } else {
                            self.key_exact = false;
                        }
                    }
                    return Ok(());
                }
            }
        }
        if !self.lit_rem.is_empty() {
            if byte == self.lit_rem[0] {
                self.lit_rem = &self.lit_rem[1..];
                if self.lit_rem.is_empty() {
                    self.expect = JsonExpect::AfterValue;
                }
                return Ok(());
            }
            return Err((byte == b'{').then_some(pos));
        }
        if let Some(state) = self.num_state {
            let next = match (state, byte) {
                (NumState::Sign, b'0') => Some(NumState::Zero),
                (NumState::Sign, b'1'..=b'9') => Some(NumState::Int),
                (NumState::Int, b'0'..=b'9') => Some(NumState::Int),
                (NumState::Zero | NumState::Int, b'.') => Some(NumState::Dot),
                (NumState::Dot | NumState::Frac, b'0'..=b'9') => Some(NumState::Frac),
                (NumState::Zero | NumState::Int | NumState::Frac, b'e' | b'E') => Some(NumState::ExpSign),
                (NumState::ExpSign, b'+' | b'-') => Some(NumState::ExpStart),
                (NumState::ExpSign | NumState::ExpStart | NumState::Exp, b'0'..=b'9') => Some(NumState::Exp),
                _ => None,
            };
            if let Some(next) = next {
                self.num_state = Some(next);
                return Ok(());
            }
            if matches!(state, NumState::Zero | NumState::Int | NumState::Frac | NumState::Exp) {
                self.num_state = None;
                self.expect = JsonExpect::AfterValue;
            } else {
                return Err((byte == b'{').then_some(pos));
            }
        }
        if matches!(byte, b' ' | b'\t' | b'\r') {
            return Ok(());
        }
        match self.expect {
            JsonExpect::RootOpen => {
                if byte == b'{' {
                    self.stack.push(b'{');
                    self.expect = JsonExpect::ObjKeyOrEnd;
                    Ok(())
                } else {
                    Err(None)
                }
            }
            JsonExpect::ObjKeyOrEnd => match byte {
                b'}' => {
                    self.pop_object();
                    Ok(())
                }
                b'"' => {
                    self.start_string(true);
                    Ok(())
                }
                _ => Err((byte == b'{').then_some(pos)),
            },
            JsonExpect::ObjKey => {
                if byte == b'"' {
                    self.start_string(true);
                    Ok(())
                } else {
                    Err((byte == b'{').then_some(pos))
                }
            }
            JsonExpect::ObjColon => {
                if byte == b':' {
                    self.string_just_closed_lbrace = None;
                    self.expect = JsonExpect::Value;
                    Ok(())
                } else {
                    Err((byte == b'{').then_some(pos).or(self.string_just_closed_lbrace))
                }
            }
            JsonExpect::ArrayValueOrEnd => {
                if byte == b']' {
                    self.stack.pop();
                    self.expect = JsonExpect::AfterValue;
                    Ok(())
                } else {
                    self.step_value(byte, pos)
                }
            }
            JsonExpect::Value => self.step_value(byte, pos),
            JsonExpect::AfterValue => match byte {
                b',' => {
                    self.string_just_closed_lbrace = None;
                    match self.stack.last().copied() {
                        Some(b'{') => {
                            if self.stack.len() == 1 {
                                self.current_top_key_is_message = false;
                            }
                            self.expect = JsonExpect::ObjKey;
                            Ok(())
                        }
                        Some(b'[') => {
                            self.expect = JsonExpect::Value;
                            Ok(())
                        }
                        _ => Err(None),
                    }
                }
                b'}' if self.stack.last() == Some(&b'{') => {
                    self.string_just_closed_lbrace = None;
                    self.pop_object();
                    Ok(())
                }
                b']' if self.stack.last() == Some(&b'[') => {
                    self.string_just_closed_lbrace = None;
                    self.stack.pop();
                    self.expect = JsonExpect::AfterValue;
                    Ok(())
                }
                _ => Err((byte == b'{').then_some(pos).or(self.string_just_closed_lbrace)),
            },
            JsonExpect::Done => Err((byte == b'{').then_some(pos)),
        }
    }

    fn pop_object(&mut self) {
        if self.stack.len() == 2 && self.in_message_value {
            self.in_message_value = false;
        }
        self.stack.pop();
        if self.stack.len() == 1 {
            self.current_top_key_is_message = false;
        }
        self.expect = if self.stack.is_empty() {
            JsonExpect::Done
        } else {
            JsonExpect::AfterValue
        };
    }

    fn step_value(&mut self, byte: u8, pos: u64) -> Result<(), Option<u64>> {
        match byte {
            b'{' => {
                if self.stack.len() >= JSON_MAX_DEPTH {
                    return Err(Some(pos));
                }
                let entering_message = self.stack.len() == 1 && self.current_top_key_is_message;
                self.stack.push(b'{');
                if entering_message {
                    self.in_message_value = true;
                }
                self.expect = JsonExpect::ObjKeyOrEnd;
                Ok(())
            }
            b'[' => {
                if self.stack.len() >= JSON_MAX_DEPTH {
                    return Err(None);
                }
                self.stack.push(b'[');
                self.expect = JsonExpect::ArrayValueOrEnd;
                Ok(())
            }
            b'"' => {
                self.start_string(false);
                Ok(())
            }
            b'-' => {
                self.num_state = Some(NumState::Sign);
                Ok(())
            }
            b'0' => {
                self.num_state = Some(NumState::Zero);
                Ok(())
            }
            b'1'..=b'9' => {
                self.num_state = Some(NumState::Int);
                Ok(())
            }
            b't' => {
                self.lit_rem = b"rue";
                Ok(())
            }
            b'f' => {
                self.lit_rem = b"alse";
                Ok(())
            }
            b'n' => {
                self.lit_rem = b"ull";
                Ok(())
            }
            _ => Err(None),
        }
    }

    pub(super) fn finish(self) -> OmpOversizedOutcome {
        let prefix = String::from_utf8_lossy(&self.prefix_bytes);
        let prefix = prefix.trim_start_matches('\u{feff}');
        let prefix_may_carry = omp_oversized_may_carry_usage(prefix);
        let single_valid_json = self.error_at.is_none()
            && !self.in_string
            && self.lit_rem.is_empty()
            && self.num_state.is_none()
            && self.expect == JsonExpect::Done
            && !self.duplicate_key;
        if single_valid_json {
            return if prefix_may_carry {
                OmpOversizedOutcome::Partial { recovered: None }
            } else {
                OmpOversizedOutcome::CleanNonUsage
            };
        }
        if let Some(candidate_start) = self.recovery_start
            && !self.recovery_overflow
            && !self.recovery_buf.is_empty()
        {
            let text = String::from_utf8_lossy(&self.recovery_buf);
            if let Ok(record) = serde_json::from_str::<Value>(&text)
                && record.is_object()
                && record.get("type").and_then(Value::as_str).is_some()
            {
                return if !prefix_may_carry && !self.duplicate_key {
                    OmpOversizedOutcome::RecoveredClean {
                        joined_offset_in_line: candidate_start,
                        record,
                    }
                } else {
                    OmpOversizedOutcome::Partial {
                        recovered: Some((candidate_start, record)),
                    }
                };
            }
            if let Some((rel, record)) = joined_record_bytes(&self.recovery_buf) {
                return OmpOversizedOutcome::Partial {
                    recovered: Some((candidate_start + rel as u64, record)),
                };
            }
        }
        if !self.rolling_tail.is_empty()
            && let Some((rel, record)) = joined_record_bytes(&self.rolling_tail)
        {
            return OmpOversizedOutcome::Partial {
                recovered: Some((self.rolling_start + rel as u64, record)),
            };
        }
        OmpOversizedOutcome::Partial { recovered: None }
    }
}

pub(super) fn parse_recovered_record(
    record: &Value,
    collector: &mut Collector,
    kind: &str,
    filekey: &str,
    line_box: &mut LineBox,
) {
    parse_record(record, collector, kind, filekey, line_box);
}

fn parse_record(record: &Value, collector: &mut Collector, kind: &str, filekey: &str, line_box: &mut LineBox) {
    if record.get("type").and_then(Value::as_str) != Some("message") {
        return;
    }
    let Some(message) = record.get("message").filter(|m| m.is_object()) else {
        return;
    };
    if message.get("role").and_then(Value::as_str) != Some("assistant") {
        return;
    }
    let model = util::clean_model(message.get("model"));
    let Some(usage) = message.get("usage").filter(|u| u.is_object()) else {
        return;
    };
    let values = [
        util::non_negative(usage.get("input")),
        util::non_negative(usage.get("output")),
        util::non_negative(usage.get("cacheRead")),
        util::non_negative(usage.get("cacheWrite")),
    ];
    let cost = usage
        .get("cost")
        .and_then(|c| util::non_negative(c.get("total")))
        .unwrap_or(0.0);
    if values.iter().all(Option::is_some) {
        let counted = values.iter().flatten().copied().sum::<f64>();
        if counted == 0.0 && cost == 0.0 {
            return;
        }
    }
    let (Some(model), false) = (model, values.iter().any(Option::is_none)) else {
        collector.note_unread_usage(kind, filekey);
        return;
    };
    let tokens = values.map(|v| util::int_of(v.unwrap_or(0.0)));
    let epoch_ms = match record.get("timestamp") {
        Some(Value::String(text)) => match util::iso_ms(text) {
            Some(ms) => ms,
            None => {
                collector.note_unread_usage(kind, filekey);
                return;
            }
        },
        Some(Value::Number(number)) => {
            let Some(mut seconds) = number.as_f64().map(|f| f as i64) else {
                collector.note_unread_usage(kind, filekey);
                return;
            };
            while seconds > 4_102_444_800 {
                seconds /= 1000;
            }
            seconds * 1000
        }
        _ => {
            collector.note_unread_usage(kind, filekey);
            return;
        }
    };
    if epoch_ms < collector.min_date_ms {
        return;
    }
    let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
        return;
    };
    let mut provider = util::clean_provider(message.get("provider"));
    if super::kimi::is_kimi_code_usage(Some(&model), provider.as_deref()) {
        provider = Some(super::kimi::KIMI_CODE_ROUTE.to_string());
    }
    let session = line_box.session.clone();
    let session_key = util::session_key(kind, session.as_deref());
    let id = match record.get("id").and_then(Value::as_str) {
        Some(id) => format!("{id}@{epoch_ms}"),
        None => util::record_tuple(None, epoch_ms, &model, &tokens),
    };
    collector.usage(&Record {
        kind,
        filekey,
        ids: &[id.as_str()],
        at: epoch_ms,
        hour: &hour,
        model: &model,
        provider: provider.as_deref(),
        session: session_key.as_deref(),
        tokens,
        cost,
        clock: Clock::Verified,
        stamped: false,
        events: 1,
    });
    if let Some(raw) = session.as_deref() {
        collector.note_session(kind, Some(filekey), raw, line_box.cwd.clone());
    }
    if line_box.offset >= line_box.message_from {
        let id = record.get("id").and_then(Value::as_str).map(str::to_string);
        let unit = id.map_or_else(
            || format!("@{filekey}:{}", line_box.offset),
            |id| format!("{}:{id}", session.as_deref().unwrap_or("")),
        );
        let key = util::sha256_hex(format!("aac-msg-v1:{kind}:{unit}").as_bytes())[..16].to_string();
        let sent = collector.message(
            kind,
            filekey,
            key,
            epoch_ms,
            session_key.as_deref(),
            &model,
            provider.as_deref(),
            tokens,
            cost,
            Some(line_box.offset),
        );
        if !sent && collector.messages_cut && line_box.omp_track_recovered {
            line_box.omp_recovered_message_cut = true;
        }
    }
}

fn unchanged_legacy_repair_size(collector: &Collector, path: &Path) -> Option<u64> {
    let key = util::filekey("omp", path);
    let prior = collector.prior_print("omp", &key)?;
    if !prior.usage_skip_predates_classifier("omp") {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    let size = meta.len();
    (prior.size() == Some(size) && prior.mtime_ms() == Some(util::mtime_ms(&meta))).then_some(size)
}

fn emit_recovered_offsets(
    collector: &mut Collector,
    path: &Path,
    filekey: &str,
    offsets: &[u64],
    line_box: &mut LineBox,
) -> Option<bool> {
    let mut file = fsx::open_regular(path).ok()?;
    if collector.capture_cwd && line_box.cwd.is_none() {
        let mut head_reader = BufReader::with_capacity(4096, &mut file);
        let mut first_line = Vec::new();
        if head_reader
            .by_ref()
            .take((MAX_LINE_BYTES + 2) as u64)
            .read_until(b'\n', &mut first_line)
            .is_ok()
            && !first_line.is_empty()
        {
            let text = String::from_utf8_lossy(&first_line);
            let text = text.trim_start_matches('\u{feff}');
            if text.contains("\"cwd\"")
                && let Ok(header) = serde_json::from_str::<Value>(text)
                && let Some(cwd) = header.get("cwd").and_then(Value::as_str)
            {
                line_box.cwd = Some(cwd.to_string());
            }
        }
    }
    let mut any_failed = false;
    let saved_message_from = line_box.message_from;
    line_box.message_from = 0;
    for &joined_offset in offsets {
        if file.seek(SeekFrom::Start(joined_offset)).is_err() {
            any_failed = true;
            continue;
        }
        let mut reader = BufReader::with_capacity(8192, &mut file);
        let mut raw = Vec::new();
        let read = match reader
            .by_ref()
            .take((MAX_LINE_BYTES + 2) as u64)
            .read_until(b'\n', &mut raw)
        {
            Ok(read) => read,
            Err(_) => {
                any_failed = true;
                continue;
            }
        };
        if read == 0 {
            any_failed = true;
            continue;
        }
        let body = raw.strip_suffix(b"\n").unwrap_or(&raw);
        if body.len() > MAX_LINE_BYTES {
            any_failed = true;
            continue;
        }
        let text = String::from_utf8_lossy(body);
        if let Ok(record) = serde_json::from_str::<Value>(&text)
            && record.is_object()
        {
            line_box.offset = joined_offset;
            parse_record(&record, collector, "omp", filekey, line_box);
        } else {
            any_failed = true;
        }
    }
    line_box.message_from = saved_message_from;
    Some(any_failed)
}

pub fn collect(
    collector: &mut Collector,
    home: &Path,
    env: &Env,
    extra: &[PathBuf],
    experiments: &[PathBuf],
    instances: &[T3Instance],
    index: Option<&Path>,
) -> &'static str {
    let mut listed = roots(home, env, collector, extra, instances, index);
    for path in experiments {
        collector.note_root("omp", path, "experiment");
        listed.push(path.clone());
    }
    let roots: Vec<PathBuf> = fsx::dedup_dirs(&collector.gate_dirs("omp", &listed));
    if roots.is_empty() {
        return "not_installed";
    }
    let accept = |name: &str| name.ends_with(".jsonl") || is_session_filename(name);
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut cap = crate::collector::FileCap::default();
    for root in &roots {
        let start = paths.len();
        let mut capped = false;
        for path in fsx::walk_files("omp", root, &accept, collector, None) {
            let admitted = cap.admit(collector, "omp", &path);
            paths.push(path);
            if !admitted {
                collector.truncated = true;
                capped = true;
                break;
            }
        }
        collector.count_root("omp", root, &paths[start..]);
        if collector.expired() || capped {
            break;
        }
    }
    let ordered = drop_resume_copies(&newest_first(&paths));
    drop(paths);
    let mut regular = Vec::with_capacity(ordered.len());
    let mut repairs: Vec<(u64, PathBuf)> = Vec::new();
    for path in ordered {
        if let Some(size) = unchanged_legacy_repair_size(collector, &path) {
            repairs.push((size, path));
        } else {
            regular.push(path);
        }
    }
    repairs.sort_by_key(|(size, _)| *size);
    for path in regular.into_iter().chain(repairs.into_iter().map(|(_, p)| p)) {
        if collector.expired() || collector.output_full("omp") {
            collector.truncated = true;
            return "ok";
        }
        let Some(filekey) = collector.note_file("omp", &path, None) else {
            let staged = util::filekey("omp", &path);
            if collector.is_pending("omp", &staged) {
                collector.confirm_file("omp", &staged);
            }
            continue;
        };
        let is_legacy_repair = collector.is_omp_skipped_recheck(&filekey);
        let (from, repair_state) = if is_legacy_repair {
            collector.resume_point("omp", &filekey)
        } else {
            (0, Value::Null)
        };
        let prior_found_skipped = repair_state
            .get("usageSkipped")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut recovered_offsets: Vec<u64> = repair_state
            .get("recoveredOffsets")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        let mut line_box = LineBox {
            session: session_id(&path),
            through: from,
            omp_legacy_resume: is_legacy_repair && from > 0,
            omp_track_recovered: is_legacy_repair,
            ..LineBox::default()
        };
        let outcome = read_file_with(collector, "omp", &path, &filekey, parse_line, None, &mut line_box);
        if is_legacy_repair && outcome == Outcome::Cut {
            let current_skipped = collector
                .pending
                .get("omp")
                .and_then(|m| m.get(&filekey))
                .is_some_and(|p| p.usage_skipped == Some(true));
            let mut found_skipped = prior_found_skipped || current_skipped;
            recovered_offsets.extend(line_box.omp_recovered_offsets);
            if recovered_offsets.len() > 256 {
                recovered_offsets.truncate(256);
                found_skipped = true;
            }
            collector.cut_omp_legacy_repair(
                &filekey,
                from,
                line_box.through,
                found_skipped,
                &recovered_offsets,
                &path,
            );
            return "ok";
        }
        if collector.unread_usage.remove(&("omp".to_string(), filekey.clone())) {
            collector.set_pending("omp", &filekey, |print| print.unread_usage = Some(true));
        }
        match outcome {
            Outcome::Cut => return "ok",
            Outcome::Unreadable => {
                collector.read_failure("omp", filekey.clone());
                collector.drop_file_rows(&HashSet::from([filekey]));
                continue;
            }
            Outcome::Ok => {
                if is_legacy_repair && from > 0 {
                    let current_skipped = collector
                        .pending
                        .get("omp")
                        .and_then(|m| m.get(&filekey))
                        .is_some_and(|p| p.usage_skipped == Some(true));
                    let mut found_skipped = prior_found_skipped || current_skipped;
                    recovered_offsets.extend(line_box.omp_recovered_offsets.iter().copied());
                    if !recovered_offsets.is_empty() {
                        let Some(any_failed) =
                            emit_recovered_offsets(collector, &path, &filekey, &recovered_offsets, &mut line_box)
                        else {
                            collector.read_failure("omp", filekey.clone());
                            collector.drop_file_rows(&HashSet::from([filekey]));
                            continue;
                        };
                        found_skipped |= any_failed;
                    }
                    if line_box.omp_recovered_message_cut {
                        if recovered_offsets.len() > 256 {
                            recovered_offsets.truncate(256);
                            found_skipped = true;
                        }
                        collector.cut_omp_legacy_repair(
                            &filekey,
                            from,
                            line_box.through,
                            found_skipped,
                            &recovered_offsets,
                            &path,
                        );
                        continue;
                    }
                    collector.set_pending("omp", &filekey, |print| {
                        if found_skipped {
                            print.usage_skipped = Some(true);
                            print.omp_oversized_checked = true;
                        } else {
                            print.usage_skipped = None;
                            print.omp_oversized_checked = false;
                        }
                        print.progress = Some(util::ReadProgress {
                            from: Some(from),
                            ..Default::default()
                        });
                    });
                    collector.confirm_file("omp", &filekey);
                } else if is_legacy_repair && line_box.omp_recovered_message_cut {
                    let current_skipped = collector
                        .pending
                        .get("omp")
                        .and_then(|m| m.get(&filekey))
                        .is_some_and(|p| p.usage_skipped == Some(true));
                    let mut found_skipped = prior_found_skipped || current_skipped;
                    let mut offsets = line_box.omp_recovered_offsets.clone();
                    if offsets.len() > 256 {
                        offsets.truncate(256);
                        found_skipped = true;
                    }
                    collector.cut_omp_legacy_repair(&filekey, from, line_box.through, found_skipped, &offsets, &path);
                } else {
                    collector.sent_through("omp", &filekey, &path, Some(line_box.through));
                    collector.confirm_file("omp", &filekey);
                }
            }
        }
    }
    "ok"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined_assistant() -> String {
        serde_json::json!({
            "type": "message",
            "id": "a-joined",
            "timestamp": 1_700_000_000_i64,
            "message": {
                "role": "assistant",
                "model": "fixture-model",
                "provider": "fixture-provider",
                "usage": {"input": 700, "output": 70, "cacheRead": 0, "cacheWrite": 0}
            }
        })
        .to_string()
    }

    fn recovered_offset(scanner: OmpOversizedLineScanner) -> u64 {
        match scanner.finish() {
            OmpOversizedOutcome::Partial {
                recovered: Some((offset, _)),
            } => offset,
            OmpOversizedOutcome::RecoveredClean {
                joined_offset_in_line, ..
            } => joined_offset_in_line,
            _ => panic!("expected a recovered record"),
        }
    }

    #[test]
    fn rolling_tail_recovery_offset_is_a_raw_byte_offset_on_utf8_boundaries() {
        let prefix = r#"{"type":"message","id":"tr1","message":{"role":"toolResult","content":"{abc"xyz"#;
        let joined = joined_assistant();
        let euro_count = 2_900_000usize;
        let phase = (euro_count * 3 + joined.len() - ROLLING_TAIL_CAP) % 3;
        let filler = (1 + 3 - phase) % 3;
        let mut bytes = Vec::with_capacity(prefix.len() + euro_count * 3 + filler + joined.len());
        bytes.extend_from_slice(prefix.as_bytes());
        for _ in 0..euro_count {
            bytes.extend_from_slice("€".as_bytes());
        }
        bytes.extend(std::iter::repeat_n(b'x', filler));
        let joined_at = bytes.len();
        bytes.extend_from_slice(joined.as_bytes());
        assert_eq!((bytes.len() - ROLLING_TAIL_CAP - prefix.len()) % 3, 1);
        let mut scanner = OmpOversizedLineScanner::new();
        scanner.feed(&bytes);
        assert_eq!(recovered_offset(scanner), joined_at as u64);
    }

    #[test]
    fn recovery_buffer_offset_is_a_raw_byte_offset_after_invalid_bytes() {
        let prefix = r#"{"type":"message","id":"tr1","message":{"role":"toolResult","content":"{abc"xyz"#;
        let joined = joined_assistant();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(prefix.as_bytes());
        bytes.extend_from_slice(&[0xff, 0xfe]);
        bytes.extend(std::iter::repeat_n(b'x', 4096));
        let joined_at = bytes.len();
        bytes.extend_from_slice(joined.as_bytes());
        let mut scanner = OmpOversizedLineScanner::new();
        scanner.feed(&bytes);
        assert_eq!(recovered_offset(scanner), joined_at as u64);
    }
}
