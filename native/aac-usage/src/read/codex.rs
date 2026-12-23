use super::LineBox;
use super::fast_hash::{DualXxh64, key_hash};
use crate::collector::{Collector, MAX_LINE_BYTES, Tokens};
use crate::discover::{self, Env, T3Instance};
use crate::evidence::{Clock, Record};
use crate::fsx;
use crate::prior::PriorPrint;
use crate::util::{self, CodexMessagePrefix, path_text};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn conversation_id(name: &str) -> Option<String> {
    let stem = name
        .strip_suffix(".jsonl.zst")
        .or_else(|| name.strip_suffix(".jsonl"))?
        .as_bytes();
    let tail = stem.get(stem.len().checked_sub(36)?..)?;
    let ok = tail.iter().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => *b == b'-',
        _ => b.is_ascii_hexdigit(),
    });
    ok.then(|| String::from_utf8_lossy(tail).to_lowercase())
}

pub fn file_key(path: &Path) -> String {
    util::filekey_text(
        "codex",
        &format!("aac-conversation-v1:{}", super::copy_key("codex", path)),
    )
}

pub fn file_key_for(session: &str) -> String {
    util::filekey_text("codex", &format!("aac-conversation-v1:{session}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionPeek {
    Found(String),
    NoHeader,
    Unreadable,
}

pub(super) struct HeaderBinding {
    pub identity: (u64, u64),
    pub settled_change_stamp: Option<i128>,
}

pub(super) type GroupingPeek = (SessionPeek, Option<HeaderBinding>);

fn validated_id(value: Option<&Value>) -> Option<String> {
    let id = util::clean_text(value, util::SESSION_MAX_LEN)?;
    let bytes = id.as_bytes();
    let uuid = bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    Some(if uuid { id.to_lowercase() } else { id })
}

fn header_id<R: Read>(reader: R) -> SessionPeek {
    use std::io::BufRead;
    let mut reader = BufReader::with_capacity(1 << 16, reader);
    let mut spent: u64 = 0;
    for _ in 0..16 {
        if spent >= MAX_LINE_BYTES as u64 {
            break;
        }
        let mut line = Vec::new();
        let read = match reader
            .by_ref()
            .take(MAX_LINE_BYTES as u64 + 2 - spent.min(MAX_LINE_BYTES as u64))
            .read_until(b'\n', &mut line)
        {
            Ok(read) => read as u64,
            Err(_) => return SessionPeek::Unreadable,
        };
        if read == 0 {
            break;
        }
        spent += read;
        let Ok(text) = std::str::from_utf8(&line) else {
            continue;
        };
        if !text.contains("\"session_meta\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
            continue;
        };
        if record.get("type").and_then(Value::as_str) != Some("session_meta") {
            continue;
        }
        return match record
            .get("payload")
            .filter(|p| p.is_object())
            .and_then(|p| validated_id(p.get("id")))
        {
            Some(id) => SessionPeek::Found(id),
            None => SessionPeek::NoHeader,
        };
    }
    SessionPeek::NoHeader
}

pub fn session_id_of(path: &Path) -> SessionPeek {
    session_id_until(path, None)
}

pub fn session_id_until(path: &Path, deadline: Option<Instant>) -> SessionPeek {
    let peek = peek_session_header(path, deadline);
    #[cfg(feature = "test-seams")]
    seam::peeked(path);
    peek
}

#[cfg(feature = "test-seams")]
pub mod seam {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    type AfterPeek = Box<dyn FnOnce() + Send>;
    type Hooks = Mutex<Vec<(PathBuf, AfterPeek)>>;

    static AFTER_PEEK: Hooks = Mutex::new(Vec::new());
    static BEFORE_BODY_OPEN: Hooks = Mutex::new(Vec::new());

    pub fn after_next_peek(path: &Path, action: impl FnOnce() + Send + 'static) {
        register(&AFTER_PEEK, path, action);
    }

    pub fn before_next_body_open(path: &Path, action: impl FnOnce() + Send + 'static) {
        register(&BEFORE_BODY_OPEN, path, action);
    }

    fn register(hooks: &Hooks, path: &Path, action: impl FnOnce() + Send + 'static) {
        hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path.to_path_buf(), Box::new(action)));
    }

    pub(in crate::read) fn peeked(path: &Path) {
        run(&AFTER_PEEK, path);
    }

    pub(in crate::read) fn body_opening(path: &Path) {
        run(&BEFORE_BODY_OPEN, path);
    }

    fn run(hooks: &Hooks, path: &Path) {
        let due = {
            let mut waiting = hooks.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(index) = waiting.iter().position(|(at, _)| at.file_name() == path.file_name()) else {
                return;
            };
            waiting.remove(index).1
        };
        due();
    }
}

fn peek_session_header(path: &Path, deadline: Option<Instant>) -> SessionPeek {
    match fsx::open_regular(path) {
        Ok(file) => opened_session_id(&file, path, deadline),
        Err(_) => SessionPeek::Unreadable,
    }
}

pub(super) fn opened_session_id(file: &File, path: &Path, deadline: Option<Instant>) -> SessionPeek {
    if path_text(path).ends_with(".jsonl.zst") {
        archive_session_id(file, deadline)
    } else {
        header_id(file)
    }
}

pub(super) fn archive_session_id<R: Read>(source: R, deadline: Option<Instant>) -> SessionPeek {
    fn decoded<R: Read>(source: R) -> SessionPeek {
        zstd::stream::read::Decoder::new(source).map_or(SessionPeek::Unreadable, header_id)
    }
    match deadline {
        Some(deadline) => decoded(super::UntilDeadline::until(source, deadline)),
        None => decoded(source),
    }
}

const HEADER_RECHECK: std::time::Duration = std::time::Duration::from_secs(1);

pub(super) fn grouping_header(path: &Path, deadline: Option<Instant>) -> GroupingPeek {
    let Ok(file) = fsx::open_regular(path) else {
        return (SessionPeek::Unreadable, None);
    };
    let binding = file.metadata().ok().and_then(|meta| {
        let identity = fsx::opened_identity(&file, &meta)?;
        let settled_change_stamp = fsx::opened_change_time_ns(&file, &meta).filter(|stamp| {
            crate::clock::now_unix_ns().is_some_and(|now| now.saturating_sub(*stamp) >= BIND_SETTLE_NS)
        });
        Some(HeaderBinding {
            identity,
            settled_change_stamp,
        })
    });
    let peek = opened_session_id(&file, path, deadline);
    drop(file);
    #[cfg(feature = "test-seams")]
    seam::peeked(path);
    (peek, binding)
}

fn opened_file_identity(file: &File) -> Option<(u64, u64)> {
    file.metadata().ok().and_then(|meta| fsx::opened_identity(file, &meta))
}

fn is_noted_file(noted: Option<&str>, opened: Option<(u64, u64)>) -> bool {
    match (noted, opened) {
        (Some(noted), Some((device, inode))) => noted == format!("{device:x}:{inode:x}"),
        _ => true,
    }
}

pub(super) fn opened_header(path: &Path, deadline: Instant) -> Option<(Option<(u64, u64)>, String)> {
    let file = fsx::open_regular(path).ok()?;
    let identity = opened_file_identity(&file);
    match opened_session_id(&file, path, Some(deadline)) {
        SessionPeek::Found(id) => Some((identity, file_key_for(&id))),
        SessionPeek::NoHeader | SessionPeek::Unreadable => None,
    }
}

pub(super) fn opened_as(
    file: &File,
    path: &Path,
    key: &str,
    noted: Option<&str>,
    stamp: Option<PlainFileStamp>,
    deadline: Instant,
) -> bool {
    let identity = stamp
        .map(|stamp| (stamp.dev, stamp.ino))
        .or_else(|| opened_file_identity(file));
    is_noted_file(noted, identity)
        && matches!(opened_session_id(file, path, Some(deadline)), SessionPeek::Found(id) if file_key_for(&id) == key)
}

pub(super) fn witness_holds(seen: &crate::collector::RolloutHeader, deadline: Instant) -> bool {
    #[cfg(unix)]
    if let Some(stamp) = seen.settled_change_stamp
        && let Ok(meta) = fsx::metadata(&seen.path)
        && meta.is_file()
        && fsx::identity_and_change_stamp(&seen.path, &meta) == Some((seen.identity, stamp))
    {
        return true;
    }

    let Ok(file) = fsx::open_regular(&seen.path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if fsx::opened_identity(&file, &meta) != Some(seen.identity) {
        return false;
    }
    if let Some(stamp) = seen.settled_change_stamp
        && fsx::opened_change_time_ns(&file, &meta) == Some(stamp)
    {
        return true;
    }
    matches!(opened_session_id(&file, &seen.path, Some(deadline)), SessionPeek::Found(id) if file_key_for(&id) == seen.session)
}

pub(super) fn still_holds(path: &Path, key: &str, noted: Option<&str>) -> bool {
    let until = crate::clock::now() + HEADER_RECHECK;
    opened_header(path, until).is_some_and(|(identity, session)| session == key && is_noted_file(noted, identity))
}

pub(crate) fn is_plain(kind: &str, path: &Path) -> bool {
    kind == "codex" && !path_text(path).ends_with(".zst")
}

const BIND_SETTLE_NS: i128 = 50_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PlainFileStamp {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
}

impl PlainFileStamp {
    fn grew_since(self, before: Self) -> bool {
        (self.dev, self.ino) == (before.dev, before.ino) && self.size > before.size
    }
}

pub(super) fn file_stamp(file: &File) -> Option<PlainFileStamp> {
    let meta = file.metadata().ok()?;
    let (dev, ino) = fsx::opened_identity(file, &meta)?;
    let ctime_ns = fsx::opened_change_time_ns(file, &meta)?;
    Some(PlainFileStamp {
        dev,
        ino,
        size: meta.len(),
        mtime_ns: util::mtime_ns(&meta),
        ctime_ns,
    })
}

#[cfg(test)]
type BeforeGrowthStamp = std::cell::RefCell<Option<Box<dyn FnOnce()>>>;

#[cfg(test)]
std::thread_local! {
    pub(super) static BEFORE_GROWTH_STAMP: BeforeGrowthStamp = const { std::cell::RefCell::new(None) };
}

pub(super) struct PlainBodyRead {
    end: u64,
    head: Option<DualXxh64>,
    prefix: Option<DualXxh64>,
    body: Option<(u64, DualXxh64)>,
}

impl PlainBodyRead {
    pub(super) fn new(end: u64) -> Self {
        Self {
            end,
            head: None,
            prefix: None,
            body: None,
        }
    }

    pub(super) fn end(&self) -> u64 {
        self.end
    }

    pub(super) fn record_full_read(&mut self, hash: DualXxh64) {
        self.head = None;
        self.prefix = None;
        self.body = Some((0, hash));
    }

    pub(super) fn note_resume_head(&mut self, head: DualXxh64) {
        self.head = Some(head);
    }

    pub(super) fn seed_prefix(&mut self, prefix: DualXxh64) {
        self.prefix = Some(prefix);
    }

    pub(super) fn reader<'a>(read: Option<&'a mut Self>, file: &'a mut File, offset: u64) -> impl Read + 'a {
        let (limit, hash) = if let Some(read) = read {
            let prefix = read.prefix.take().filter(|prefix| prefix.total_len() == offset);
            let (start, hash) = match prefix {
                Some(prefix) => (0, prefix),
                None => (offset, DualXxh64::new()),
            };
            let (_, hash) = read.body.insert((start, hash));
            (read.end.saturating_sub(offset), Some(hash))
        } else {
            (u64::MAX, None)
        };
        PlainBodyReader {
            file: file.take(limit),
            hash,
        }
    }

    pub(super) fn verifies_growth(
        &self,
        file: &mut File,
        before: PlainFileStamp,
        after: PlainFileStamp,
        collector: &Collector,
    ) -> bool {
        let Some((offset, body)) = &self.body else {
            return false;
        };
        let verify_prefix = |file: &mut File| {
            self.head
                .as_ref()
                .is_none_or(|head| matches_read_range(file, 0, head, collector))
                && matches_read_range(file, *offset, body, collector)
        };
        if !after.grew_since(before) || !verify_prefix(file) {
            return false;
        }
        #[cfg(test)]
        if let Some(action) = BEFORE_GROWTH_STAMP.take() {
            action();
        }
        let Some(checked) = file_stamp(file) else {
            return false;
        };
        checked == after
            || (checked.grew_since(after)
                && verify_prefix(file)
                && file_stamp(file).is_some_and(|end| end == checked || end.grew_since(checked)))
    }
}

struct PlainBodyReader<'a> {
    file: std::io::Take<&'a mut File>,
    hash: Option<&'a mut DualXxh64>,
}

impl Read for PlainBodyReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.file.read(buffer)?;
        if let Some(hash) = &mut self.hash {
            hash.update(&buffer[..count]);
        }
        Ok(count)
    }
}

fn matches_read_range(file: &mut File, start: u64, expected: &DualXxh64, collector: &Collector) -> bool {
    read_range_hash(file, start, expected.total_len(), collector)
        .is_some_and(|actual| actual.finish_u128() == expected.finish_u128())
}

pub(super) fn read_range_hash(file: &mut File, start: u64, len: u64, collector: &Collector) -> Option<DualXxh64> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut actual = DualXxh64::new();
    let mut remaining = len;
    let mut buffer = [0u8; 64 * 1024];
    while remaining > 0 {
        if collector.expired() {
            return None;
        }
        let chunk = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..chunk]).ok()?;
        actual.update(&buffer[..chunk]);
        remaining -= chunk as u64;
    }
    (!collector.expired()).then_some(actual)
}

pub(crate) fn settled_change_stamp(path: &Path) -> Option<i128> {
    let meta = fsx::metadata(path).ok()?;
    let (_, stamp) = fsx::identity_and_change_stamp(path, &meta)?;
    (crate::clock::now_unix_ns()?.saturating_sub(stamp) >= BIND_SETTLE_NS).then_some(stamp)
}

#[cfg(test)]
pub(super) fn session_key_until(path: &Path, deadline: Option<Instant>) -> Option<String> {
    match session_id_until(path, deadline) {
        SessionPeek::Found(id) => Some(file_key_for(&id)),
        SessionPeek::NoHeader | SessionPeek::Unreadable => None,
    }
}

pub(super) fn compute_bind(
    stamp: &PlainFileStamp,
    head: &str,
    tail: &str,
    end: u64,
    digest: &str,
    midstate: &str,
) -> String {
    util::sha256_hex(
        format!(
            "aac-plain-codex-bind-v1:{:x}:{:x}:{}:{}:{}:{head}:{tail}:{end}:{digest}:{midstate}",
            stamp.dev, stamp.ino, stamp.size, stamp.mtime_ns, stamp.ctime_ns
        )
        .as_bytes(),
    )
}

pub(super) fn settled_bind(
    stamp: &PlainFileStamp,
    head: &str,
    tail: &str,
    end: u64,
    digest: &str,
    midstate: &str,
) -> Option<String> {
    let now_ns = crate::clock::now_unix_ns()?;
    (now_ns.saturating_sub(stamp.ctime_ns) >= BIND_SETTLE_NS)
        .then(|| compute_bind(stamp, head, tail, end, digest, midstate))
}

pub(super) fn line_boundary_ok(file: &mut File, offset: u64) -> bool {
    if offset == 0 {
        return true;
    }
    if file.seek(SeekFrom::Start(offset - 1)).is_err() {
        return false;
    }
    let mut byte = [0u8; 1];
    file.read_exact(&mut byte).is_ok() && byte[0] == b'\n'
}

pub(super) fn resume_plain_midstate(file: &mut File, end: u64, digest: &str, midstate: &str) -> Option<DualXxh64> {
    let tail_len = DualXxh64::tail_len(end) as u64;
    let hasher = super::resume_midstate(file, 0, end, midstate)?;
    super::note_plain_codex_hashed(tail_len);
    if hasher.finish_hex() != digest || !line_boundary_ok(file, end) {
        return None;
    }
    Some(hasher)
}

pub(super) fn dual_prefix_hasher(
    file: &mut File,
    end: u64,
    cursor: u64,
    deadline: Instant,
) -> Option<(DualXxh64, u64)> {
    dual_prefix_hasher_from(file, end, cursor, deadline, None)
}

fn dual_prefix_hasher_from(
    file: &mut File,
    end: u64,
    cursor: u64,
    deadline: Instant,
    verified: Option<&DualXxh64>,
) -> Option<(DualXxh64, u64)> {
    let mut hasher = verified
        .filter(|hash| {
            hash.total_len() <= end && hash.total_len() <= cursor && line_boundary_ok(file, hash.total_len())
        })
        .cloned()
        .unwrap_or_default();
    let mut offset = hasher.total_len();
    let mut boundary = offset;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buffer = [0; 64 * 1024];
    while offset < end {
        if crate::clock::now() >= deadline {
            return None;
        }
        let chunk = (end - offset).min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..chunk]).ok()?;
        hasher.update(&buffer[..chunk]);
        super::note_plain_codex_hashed(chunk as u64);
        let before_cursor = cursor.saturating_sub(offset).min(chunk as u64) as usize;
        if let Some(index) = buffer[..before_cursor].iter().rposition(|byte| *byte == b'\n') {
            boundary = offset + index as u64 + 1;
        }
        offset += chunk as u64;
    }
    Some((hasher, boundary))
}

fn verify_v1_and_upgrade(
    file: &mut File,
    end: u64,
    cursor: u64,
    expected_sha256: &str,
    deadline: Instant,
) -> Option<(DualXxh64, u64)> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut sha = Sha256::new();
    let mut dual = DualXxh64::new();
    let mut offset = 0;
    let mut boundary = 0;
    let mut buffer = [0; 64 * 1024];
    while offset < end {
        if crate::clock::now() >= deadline {
            return None;
        }
        let chunk = (end - offset).min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..chunk]).ok()?;
        sha.update(&buffer[..chunk]);
        dual.update(&buffer[..chunk]);
        super::note_plain_codex_hashed(chunk as u64);
        let before_cursor = cursor.saturating_sub(offset).min(chunk as u64) as usize;
        if let Some(index) = buffer[..before_cursor].iter().rposition(|byte| *byte == b'\n') {
            boundary = offset + index as u64 + 1;
        }
        offset += chunk as u64;
    }
    (util::digest_hex(&sha.finalize()) == expected_sha256).then_some((dual, boundary))
}

fn legacy_message_prefix(file: &mut File, prior: &PriorPrint, through: u64) -> Option<(u64, DualXxh64)> {
    let head = prior.msg_head()?;
    let size = if through <= 256 { through } else { prior.size()? };
    if size > 512 || through > size {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut buffer = [0; 512];
    let bytes = &mut buffer[..size as usize];
    file.read_exact(bytes).ok()?;
    if !head.eq_str(&util::sha256_hex(&bytes[..bytes.len().min(256)]))
        || (through > 256 && !prior.tail_eq(&util::sha256_hex(&bytes[bytes.len() - 256..])))
    {
        return None;
    }
    let boundary = bytes[..through as usize]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let mut hasher = DualXxh64::new();
    hasher.update(&bytes[..boundary]);
    super::note_plain_codex_hashed(boundary as u64);
    Some((boundary as u64, hasher))
}

pub(crate) fn restore_message_cursor(
    file: &mut File,
    prior: &PriorPrint,
    current: &mut util::Print,
    allow_complete: bool,
    deadline: Instant,
    verified: Option<&DualXxh64>,
) -> Option<DualXxh64> {
    current.msg_through = None;
    current.msg_head = None;
    current.codex_message_prefix = None;
    let through = prior.msg_through().filter(|through| *through <= current.size)?;
    if prior.has_file_identity()
        && !file
            .metadata()
            .ok()
            .and_then(|meta| fsx::opened_identity(file, &meta))
            .is_some_and(|(device, inode)| prior.file_identity_eq_pair(device, inode))
    {
        return None;
    }
    let complete = prior.msg_head().is_some();
    let stamp = file_stamp(file);
    let prefix = prior
        .codex_message_prefix()
        .cloned()
        .or_else(|| CodexMessagePrefix::from_complete(through, &prior.msg_head()?.to_hex_string()));
    let (boundary, prefix, hasher) = match prefix {
        Some(prefix) => {
            if through > prefix.end || prefix.end > current.size {
                return None;
            }
            if let Some(midstate) = prefix.midstate.as_deref() {
                if let Some(bind) = prefix.bind.as_deref()
                    && let Some(stamp) = stamp.as_ref()
                    && stamp.size == current.size
                    && compute_bind(
                        stamp,
                        &current.head,
                        &current.tail,
                        prefix.end,
                        &prefix.digest,
                        midstate,
                    ) == bind
                    && (through == prefix.end || line_boundary_ok(file, through))
                {
                    let tail_ok = prefix.end.checked_add(prefix.tail_len()) == Some(current.size)
                        && prefix.tail.as_ref().is_none_or(|tail| {
                            tail_digest(file, prefix.end, tail.len, deadline).is_some_and(|seen| seen == tail.digest)
                        });
                    let resumed = if allow_complete {
                        None
                    } else {
                        match verified.filter(|hash| hash.total_len() == prefix.end) {
                            Some(hash) => (hash.finish_hex() == prefix.digest).then(|| hash.clone()),
                            None => resume_plain_midstate(file, prefix.end, &prefix.digest, midstate),
                        }
                    };
                    if !allow_complete && resumed.is_none() {
                        return None;
                    }
                    current.set_codex_message_cursor(through, prefix, allow_complete && complete && tail_ok);
                    return resumed;
                }
                let (hasher, boundary) = dual_prefix_hasher_from(file, prefix.end, through, deadline, verified)?;
                if hasher.finish_hex() != prefix.digest {
                    return None;
                }
                let bind = stamp
                    .as_ref()
                    .filter(|stamp| stamp.size == current.size && prefix.end == current.size && prefix.tail.is_none())
                    .and_then(|stamp| {
                        settled_bind(
                            stamp,
                            &current.head,
                            &current.tail,
                            prefix.end,
                            &prefix.digest,
                            midstate,
                        )
                    });
                let refreshed =
                    CodexMessagePrefix::v2(prefix.end, prefix.digest, midstate.to_owned(), bind, prefix.tail);
                (boundary, refreshed, Some(hasher))
            } else {
                let (hasher, boundary) = verify_v1_and_upgrade(file, prefix.end, through, &prefix.digest, deadline)?;
                let digest = hasher.finish_hex();
                let midstate = hasher.encode_midstate();
                let bind = stamp
                    .as_ref()
                    .filter(|stamp| stamp.size == current.size && prefix.end == current.size && prefix.tail.is_none())
                    .and_then(|stamp| {
                        settled_bind(stamp, &current.head, &current.tail, prefix.end, &digest, &midstate)
                    });
                let upgraded = CodexMessagePrefix::v2(prefix.end, digest, midstate, bind, prefix.tail);
                (boundary, upgraded, Some(hasher))
            }
        }
        None => {
            let (boundary, hasher) = legacy_message_prefix(file, prior, through)?;
            let digest = hasher.finish_hex();
            let midstate = hasher.encode_midstate();
            let bind = stamp
                .as_ref()
                .filter(|stamp| stamp.size == current.size && boundary == current.size)
                .and_then(|stamp| settled_bind(stamp, &current.head, &current.tail, boundary, &digest, &midstate));
            let upgraded = CodexMessagePrefix::v2(boundary, digest, midstate, bind, None);
            (boundary, upgraded, Some(hasher))
        }
    };
    let complete = allow_complete
        && complete
        && boundary == through
        && prefix.end.checked_add(prefix.tail_len()) == Some(current.size)
        && prefix.tail.as_ref().is_none_or(|tail| {
            tail_digest(file, prefix.end, tail.len, deadline).is_some_and(|seen| seen == tail.digest)
        });
    current.set_codex_message_cursor(boundary, prefix, complete);
    hasher
}

fn tail_digest(file: &mut File, start: u64, len: u64, deadline: Instant) -> Option<String> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut hasher = Sha256::new();
    let mut left = len;
    let mut buffer = [0; 64 * 1024];
    while left > 0 {
        if crate::clock::now() >= deadline {
            return None;
        }
        let chunk = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..chunk]).ok()?;
        hasher.update(&buffer[..chunk]);
        left -= chunk as u64;
    }
    Some(util::digest_hex(&hasher.finalize()))
}

fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => match n.as_f64() {
            Some(v) if v.is_finite() && v > 0.0 => v,
            _ => 0.0,
        },
        _ => 0.0,
    }
}

fn snapshot(value: Option<&Value>) -> Option<[f64; 4]> {
    let value = value?.as_object()?;
    let cache_read = number(value.get("cached_input_tokens"));
    let cache_write = number(value.get("cache_write_input_tokens"));
    Some([
        (number(value.get("input_tokens")) - cache_read - cache_write).max(0.0),
        cache_write,
        cache_read,
        number(value.get("output_tokens")),
    ])
}

pub(crate) fn oversized_may_carry_usage(record_type: Option<&str>) -> bool {
    record_type.is_none_or(|record_type| matches!(record_type, "event_msg" | "session_meta" | "turn_context"))
}

fn note_turn_and_gap(
    collector: &mut Collector,
    record: &Record<'_>,
    own: Option<Tokens>,
    key_of: impl Fn(Tokens) -> String,
) {
    let mut turn = own.unwrap_or(record.tokens);
    let mut gap = record.tokens;
    for (own, rest) in turn.iter_mut().zip(&mut gap) {
        *own = (*own).min(*rest);
        *rest -= *own;
    }
    let whole = record.ids[0];
    if own.is_none() {
        collector.note_record(record);
        collector.saw_records(
            record.kind,
            record.filekey,
            &[&crate::evidence::gap_id(key_hash(whole))],
        );
        return;
    }
    if gap == Tokens::default() {
        collector.note_record(record);
        return;
    }
    let turn_key = key_of(turn);
    let gap_key = format!("{whole}|before");
    collector.note_record(&Record {
        ids: &[turn_key.as_str(), whole],
        tokens: turn,
        ..*record
    });
    collector.note_record(&Record {
        ids: &[gap_key.as_str()],
        tokens: gap,
        events: 0,
        ..*record
    });
    collector.saw_records(
        record.kind,
        record.filekey,
        &[&crate::evidence::gap_id(key_hash(&gap_key))],
    );
}

pub fn parse_line(line: &str, collector: &mut Collector, kind: &str, filekey: &str, line_box: &mut LineBox) {
    if !line.contains("\"type\"") {
        return;
    }
    let meta = line.contains("\"session_meta\"");
    let turn = line.contains("\"turn_context\"");
    if !meta && !turn && !line.contains("\"event_msg\"") {
        return;
    }
    if !line.contains("\"token_count\"") && !meta && !turn {
        return;
    }
    let Ok(record) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let payload = record.get("payload").filter(|p| p.is_object());
    let kind_of = record.get("type").and_then(Value::as_str);
    if kind_of == Some("session_meta")
        && let Some(payload) = payload
    {
        if let Some(session) = payload
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !util::py_strip(s).is_empty())
        {
            line_box.session = Some(session.to_string());
        }
        if let Some(provider) = payload
            .get("model_provider")
            .and_then(Value::as_str)
            .filter(|s| !util::py_strip(s).is_empty())
        {
            line_box.provider = Some(provider.to_string());
        }
        if let Some(cwd) = payload.get("cwd").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            line_box.cwd = Some(cwd.to_string());
        }
        return;
    }
    if kind_of == Some("turn_context")
        && let Some(payload) = payload
    {
        if let Some(model) = payload
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| !util::py_strip(s).is_empty())
        {
            line_box.model = Some(model.to_string());
        }
        if line_box.cwd.is_none()
            && let Some(cwd) = payload.get("cwd").and_then(Value::as_str).filter(|s| !s.is_empty())
        {
            line_box.cwd = Some(cwd.to_string());
        }
        return;
    }
    let Some(payload) = payload else {
        return;
    };
    if kind_of != Some("event_msg")
        || payload.get("type").and_then(Value::as_str) != Some("token_count")
        || line_box.session.is_none()
        || matches!(line_box.provider.as_deref(), Some("cliproxy") | Some("ccs_runtime"))
    {
        return;
    }
    let Some(info) = payload.get("info").filter(|i| i.is_object()) else {
        return;
    };
    let Some(total) = snapshot(info.get("total_token_usage")) else {
        return;
    };
    let last = snapshot(info.get("last_token_usage"));
    if line_box.previous == Some(total) {
        return;
    }
    let delta = match line_box.previous {
        None => match last {
            Some(last) if last.iter().any(|v| *v > 0.0) => last,
            _ => total,
        },
        Some(previous) => {
            let mut delta = [0.0; 4];
            for i in 0..4 {
                delta[i] = (total[i] - previous[i]).max(0.0);
            }
            delta
        }
    };
    line_box.previous = Some(total);
    if !delta.iter().any(|v| *v > 0.0) {
        return;
    }
    let Some(timestamp) = record
        .get("timestamp")
        .and_then(Value::as_str)
        .filter(|t| !util::py_strip(t).is_empty())
    else {
        return;
    };
    let Some(epoch_ms) = util::iso_ms(timestamp) else {
        return;
    };
    if epoch_ms < collector.min_date_ms {
        return;
    }
    let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
        return;
    };
    let raw_model = line_box
        .model
        .clone()
        .unwrap_or_else(|| "unknown-codex-model".to_string());
    let Some(model) = util::clean_model(Some(&Value::String(raw_model))) else {
        return;
    };
    let counts = |usage: [f64; 4]| -> Tokens { [usage[0], usage[3], usage[2], usage[1]].map(util::int_of) };
    let tokens = counts(delta);
    let session = line_box.session.clone().unwrap_or_default();
    let key_of = |tokens: Tokens| {
        format!(
            "c:{session}|{timestamp}|{model}|[{}, {}, {}, {}]",
            tokens[0], tokens[1], tokens[2], tokens[3]
        )
    };
    let record_key = key_of(tokens);
    if !collector.keep_record(Some(record_key.clone())) {
        line_box.deduped_usage = true;
        return;
    }
    let session_key = util::session_key(kind, Some(&session));
    let record = Record {
        kind,
        filekey,
        ids: &[record_key.as_str()],
        at: epoch_ms,
        hour: &hour,
        model: &model,
        provider: None,
        session: session_key.as_deref(),
        tokens,
        cost: 0.0,
        clock: Clock::Verified,
        stamped: false,
        events: 1,
    };
    if collector.usage_rows(&record) {
        let own = last.filter(|last| last.iter().any(|v| *v > 0.0)).map(counts);
        note_turn_and_gap(collector, &record, own, key_of);
        line_box.emitted_usage = true;
    }
    collector.note_session(kind, Some(filekey), &session, line_box.cwd.clone());
    if line_box.offset >= line_box.message_from {
        let key = util::sha256_hex(format!("aac-msg-v1:{kind}:{record_key}").as_bytes())[..16].to_string();
        let sent = collector.message(
            kind,
            filekey,
            key,
            epoch_ms,
            session_key.as_deref(),
            &model,
            None,
            tokens,
            0.0,
            Some(line_box.offset),
        );
        if !sent && collector.messages_cut && line_box.plain_messages {
            line_box.plain_message_cut.get_or_insert(line_box.offset);
        }
    }
}

pub fn collect(
    collector: &mut Collector,
    home: &Path,
    env: &Env,
    extra: &[PathBuf],
    experiments: &[PathBuf],
    instances: &[T3Instance],
) -> &'static str {
    let mut plan = discover::codex_roots(home, env, extra, instances, collector.deadline());
    if let Some((read, total)) = plan.limit {
        collector.search_limit("codex", read, Some(total));
    }
    for base in &plan.failed_bases {
        collector.unreadable_folder("codex", base);
    }
    for (path, cause) in &plan.search_failures {
        collector.note_root("codex", path, "signature");
        collector.root_failure("codex", path, "unreadable", cause);
    }
    plan.others
        .extend(experiments.iter().map(|p| (p.clone(), "experiment")));
    for (path, origin) in plan.defaults.iter().chain(plan.others.iter()) {
        collector.note_root("codex", path, origin);
    }
    let defaults: Vec<PathBuf> = plan.defaults.iter().map(|(p, _)| p.clone()).collect();
    let dirs = crate::fsx::dedup_dirs(&collector.reachable_dirs("codex", &defaults));
    let candidates: Vec<PathBuf> = plan.others.iter().map(|(p, _)| p.clone()).collect();
    let others: Vec<PathBuf> = crate::fsx::dedup_dirs(&collector.reachable_dirs("codex", &candidates));
    if others.is_empty() && dirs.is_empty() {
        return "not_installed";
    }
    let accept =
        |name: &str| name.starts_with("rollout-") && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"));
    super::scan_kind_files(collector, "codex", &dirs, &accept, parse_line, None, &others);
    "ok"
}
