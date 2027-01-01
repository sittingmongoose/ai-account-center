use crate::error::{Error, Result};
use crate::event::Event;
use crate::fail;
use crate::frame::{self, Problem};
use crate::fsx;
use crate::gate::Ask;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const GENERATION: u64 = 1;
pub const SEGMENT_MAX_BYTES: u64 = 8 << 20;
pub const LEASE_BLOCK: u64 = 4096;
pub const ZSTD_LEVEL: i32 = 9;
const MANIFEST_MAGIC: [u8; 8] = *b"AACMAN1\0";
const MANIFEST_FILE: &str = "manifest.v1.msgpack";
const DAY_MS: u64 = 86_400_000;

#[derive(Clone)]
pub(crate) struct EncodedEvent {
    sequence_id: u64,
    observed_at_ms: u64,
    touches_runs: bool,
    bytes: Vec<u8>,
}

impl EncodedEvent {
    pub(crate) fn new(event: &Event) -> Result<Self> {
        let header = event.header_bytes()?;
        let payload = event.payload_bytes()?;
        if header.len() > frame::MAX_HEADER || payload.len() > frame::MAX_PAYLOAD {
            fail!("too_large", "event {} is over the frame caps", event.event_type);
        }
        Ok(Self {
            sequence_id: event.sequence_id,
            observed_at_ms: event.observed_at_ms,
            touches_runs: event.event_type.starts_with("run."),
            bytes: frame::encode(GENERATION, event.sequence_id, &header, &payload),
        })
    }
}

pub(crate) enum BufferedEvent {
    Decoded(Event),
    Encoded(EncodedEvent),
}

impl BufferedEvent {
    pub(crate) fn touches_runs(&self) -> bool {
        match self {
            Self::Decoded(event) => event.event_type.starts_with("run."),
            Self::Encoded(event) => event.touches_runs,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SegmentEntry {
    pub start_seq: u64,
    pub end_seq: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub frames: u64,
    pub raw_bytes: u64,
    pub raw_sha256: String,
    pub zst_bytes: u64,
    pub compressed: bool,
    pub state: String,
    pub loss: Option<String>,
    #[serde(default)]
    pub accepted: Option<Accepted>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Accepted {
    pub at_ms: u64,
    pub kind: String,
    pub note: String,
}

pub enum Content {
    AsSealed(Vec<u8>),
    Damaged(Vec<u8>),
    Undecodable(Error),
    Gone,
    NotNow(Error),
}

impl SegmentEntry {
    pub fn content(&self, dir: &Path) -> Content {
        let path = dir.join(self.file_name());
        match stored_bytes(&path, self.compressed, self.raw_bytes) {
            Ok(bytes) if fsx::sha256_hex(&bytes) == self.raw_sha256 => Content::AsSealed(bytes),
            Ok(bytes) => Content::Damaged(bytes),
            Err(e) => Content::refused(&path, e),
        }
    }

    fn is_named_by(&self, finding: &Finding) -> bool {
        finding.range() == (Some(self.start_seq), Some(self.end_seq))
    }

    pub fn file_name(&self) -> String {
        if self.compressed {
            zst_name(self.start_seq, self.end_seq)
        } else {
            sealed_name(self.start_seq, self.end_seq)
        }
    }
}

pub struct Retirement {
    pub gone: Vec<SegmentEntry>,
    pub losses: Vec<Finding>,
    digest: Option<String>,
    pub waits_for: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ActiveEntry {
    pub start_seq: u64,
    pub start_ms: u64,
    pub watermark_offset: u64,
    pub watermark_seq: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest {
    pub version: u32,
    pub log: String,
    pub generation: u64,
    pub segments: Vec<SegmentEntry>,
    pub active: Option<ActiveEntry>,
    pub lease_high: u64,
    pub retired_below: u64,
    #[serde(default)]
    pub retired_digest: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Finding {
    pub log: String,
    pub kind: String,
    pub detail: String,
    pub start_seq: Option<u64>,
    pub end_seq: Option<u64>,
}

impl Content {
    fn refused(path: &Path, error: std::io::Error) -> Content {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Content::Gone;
        }
        match read_error(path, error) {
            e if e.code == UNREADABLE => Content::NotNow(e),
            e => Content::Undecodable(e),
        }
    }
}

impl Finding {
    fn new(log: &str, kind: &str, detail: impl Into<String>, range: Option<(u64, u64)>) -> Finding {
        Finding {
            log: log.into(),
            kind: kind.into(),
            detail: detail.into(),
            start_seq: range.map(|r| r.0),
            end_seq: range.map(|r| r.1),
        }
    }

    pub fn range(&self) -> (Option<u64>, Option<u64>) {
        (self.start_seq, self.end_seq)
    }

    pub fn ends_when_the_file_is_back(&self) -> bool {
        match self.kind.as_str() {
            SEGMENT_MISSING | SEGMENT_UNREADABLE => true,
            SEGMENT_DEGRADED => self.detail == NOT_AS_SEALED,
            _ => false,
        }
    }
}

struct Active {
    file: File,
    start_seq: u64,
    start_ms: u64,
    len: u64,
    last_seq: Option<u64>,
}

pub struct Log {
    pub name: String,
    short: String,
    dir: PathBuf,
    manifest: Manifest,
    active: Option<Active>,
    next_seq: u64,
    failed: bool,
    next_start_checks: bool,
}

pub struct Scanned {
    pub offset: usize,
    pub len: usize,
    pub seq: u64,
    pub observed_ms: u64,
}

pub struct Scan {
    pub frames: Vec<Scanned>,
    pub valid_end: usize,
    pub stop: Option<(usize, Problem)>,
}

fn walk(buf: &[u8]) -> Option<Vec<Scanned>> {
    let mut frames = Vec::new();
    let mut offset = 0usize;
    let mut previous = None;
    while offset < buf.len() {
        let f = frame::decode(&buf[offset..], GENERATION, previous).ok()?;
        frames.push(Scanned {
            offset,
            len: f.len,
            seq: f.sequence,
            observed_ms: 0,
        });
        previous = Some(f.sequence);
        offset += f.len;
    }
    Some(frames)
}

fn sealed_frames(entry: &SegmentEntry, bytes: &[u8]) -> Option<Vec<Scanned>> {
    let frames = walk(bytes)?;
    let ends = (frames.first().map(|f| f.seq), frames.last().map(|f| f.seq));
    (ends == (Some(entry.start_seq), Some(entry.end_seq))).then_some(frames)
}

pub const UNREADABLE: &str = "unreadable";
pub const SEGMENT_NOT_READ: &str = "segment_not_read";
pub const SEGMENT_MISSING: &str = "segment_missing";
pub const SEGMENT_DEGRADED: &str = "segment_degraded";
pub const SEGMENT_UNREADABLE: &str = "segment_unreadable";
const FILE_FINDINGS: [&str; 4] = [SEGMENT_NOT_READ, SEGMENT_MISSING, SEGMENT_DEGRADED, SEGMENT_UNREADABLE];
const HASH_MISMATCH: &str = "hash mismatch";
const NOT_AS_SEALED: &str = "hash mismatch on read";
const SEALED_INCOMPLETE: &str = "sealed frames are damaged or incomplete";

pub fn scan(buf: &[u8]) -> Scan {
    let mut frames = Vec::new();
    let mut offset = 0usize;
    let mut previous = None;
    while offset < buf.len() {
        match frame::decode(&buf[offset..], GENERATION, previous) {
            Ok(f) => match Event::decode(&f) {
                Ok(event) => {
                    frames.push(Scanned {
                        offset,
                        len: f.len,
                        seq: f.sequence,
                        observed_ms: event.observed_at_ms,
                    });
                    previous = Some(f.sequence);
                    offset += f.len;
                }
                Err(_) => {
                    return Scan {
                        frames,
                        valid_end: offset,
                        stop: Some((offset, Problem::Corrupt("event"))),
                    };
                }
            },
            Err(problem) => {
                return Scan {
                    frames,
                    valid_end: offset,
                    stop: Some((offset, problem)),
                };
            }
        }
    }
    Scan {
        frames,
        valid_end: offset,
        stop: None,
    }
}

pub fn salvage(buf: &[u8]) -> (Vec<Scanned>, Vec<(usize, usize)>) {
    let mut frames: Vec<Scanned> = Vec::new();
    let mut holes = Vec::new();
    let mut offset = 0usize;
    while offset < buf.len() {
        let previous = frames.last().map(|f| f.seq);
        let ok = frame::decode(&buf[offset..], GENERATION, previous)
            .ok()
            .and_then(|f| Event::decode(&f).ok().map(|e| (f, e)));
        match ok {
            Some((f, event)) => {
                frames.push(Scanned {
                    offset,
                    len: f.len,
                    seq: f.sequence,
                    observed_ms: event.observed_at_ms,
                });
                offset += f.len;
            }
            None => {
                let hole_start = offset;
                let mut next = offset + 1;
                loop {
                    match find_magic(buf, next) {
                        None => {
                            next = buf.len();
                            break;
                        }
                        Some(at) => {
                            let valid = frame::decode(&buf[at..], GENERATION, previous)
                                .ok()
                                .map(|f| Event::decode(&f).is_ok())
                                .unwrap_or(false);
                            if valid {
                                next = at;
                                break;
                            }
                            next = at + 1;
                        }
                    }
                }
                holes.push((hole_start, next));
                offset = next;
            }
        }
    }
    (frames, holes)
}

fn find_magic(buf: &[u8], from: usize) -> Option<usize> {
    if from >= buf.len() {
        return None;
    }
    buf[from..]
        .windows(frame::MAGIC.len())
        .position(|w| w == frame::MAGIC)
        .map(|p| p + from)
}

fn active_name(start: u64) -> String {
    format!("seg-{GENERATION:06}-{start:020}.active")
}
fn sealed_name(start: u64, end: u64) -> String {
    format!("seg-{GENERATION:06}-{start:020}-{end:020}.seglog")
}
fn zst_name(start: u64, end: u64) -> String {
    format!("{}.zst", sealed_name(start, end))
}

fn file_stamp(path: &Path, meta: &fs::Metadata) -> Option<String> {
    #[cfg(unix)]
    {
        let _ = path;
        use std::os::unix::fs::MetadataExt;
        Some(format!(
            "{}:{}.{}:{}.{}:{}:{}",
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.dev(),
            meta.ino()
        ))
    }
    #[cfg(windows)]
    {
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        let created = meta.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        let changed = fsx::change_time(path)?;
        Some(format!(
            "{}:{}:{}:{}",
            meta.len(),
            modified.as_nanos(),
            created.as_nanos(),
            changed
        ))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        let created = meta.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(format!("{}:{}:{}", meta.len(), modified.as_nanos(), created.as_nanos()))
    }
}

fn parse_name(name: &str) -> Option<(u64, Option<u64>, &'static str)> {
    let rest = name.strip_prefix("seg-")?;
    let (generation, rest) = rest.split_once('-')?;
    if generation.parse::<u64>().ok()? != GENERATION {
        return None;
    }
    if let Some(start) = rest.strip_suffix(".active") {
        return Some((start.parse().ok()?, None, "active"));
    }
    let (body, kind) = if let Some(b) = rest.strip_suffix(".seglog.zst") {
        (b, "zst")
    } else {
        let b = rest.strip_suffix(".seglog")?;
        (b, "seglog")
    };
    let (start, end) = body.split_once('-')?;
    Some((start.parse().ok()?, Some(end.parse().ok()?), kind))
}

fn unreadable(path: &Path, cause: impl std::fmt::Display) -> Error {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Error::new(UNREADABLE, format!("{name} cannot be read now: {cause}"))
}

fn read_error(path: &Path, error: std::io::Error) -> Error {
    if fsx::refused_by_system(&error) {
        unreadable(path, error)
    } else {
        error.into()
    }
}

pub fn read_manifest(dir: &Path) -> Result<Option<Manifest>> {
    let path = dir.join(MANIFEST_FILE);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(read_error(&path, e)),
    };
    decode_manifest(&bytes).map(Some)
}

fn decode_manifest(bytes: &[u8]) -> Result<Manifest> {
    if bytes.len() < 12 || bytes[..8] != MANIFEST_MAGIC {
        fail!("corrupt", "manifest magic");
    }
    let crc = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if frame::crc32(&bytes[12..]) != crc {
        fail!("corrupt", "manifest checksum");
    }
    let manifest: Manifest = crate::msgpack::from_bytes(&bytes[12..])?;
    if manifest.version != 1 {
        fail!("newer_store", "manifest version {}", manifest.version);
    }
    if manifest.generation != GENERATION {
        fail!("newer_store", "segment generation {}", manifest.generation);
    }
    Ok(manifest)
}

fn encode_manifest(manifest: &Manifest) -> Result<Vec<u8>> {
    let body = crate::msgpack::to_bytes(manifest)?;
    let mut out = Vec::with_capacity(body.len() + 12);
    out.extend_from_slice(&MANIFEST_MAGIC);
    out.extend_from_slice(&frame::crc32(&body).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

fn stored_bytes(path: &Path, compressed: bool, raw_bytes: u64) -> std::io::Result<Vec<u8>> {
    if !compressed {
        return fs::read(path);
    }
    let mut decoder = zstd::stream::read::Decoder::new(File::open(path)?)?;
    let mut out = Vec::with_capacity(raw_bytes as usize);
    (&mut decoder)
        .take(SEGMENT_MAX_BYTES + 2 * frame::MAX_PAYLOAD as u64)
        .read_to_end(&mut out)?;
    Ok(out)
}

impl Log {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.active
            .as_ref()
            .and_then(|a| a.last_seq)
            .or_else(|| self.manifest.segments.iter().map(|s| s.end_seq).max())
    }

    pub fn open(dir: &Path, name: &str, short: &str) -> Result<(Log, Vec<Finding>)> {
        fsx::private_dir(dir)?;
        fsx::remove_temporaries(dir)?;
        let mut findings = Vec::new();
        let manifest = match read_manifest(dir) {
            Ok(Some(m)) => {
                if m.log != name {
                    fail!("corrupt", "manifest belongs to log {}", m.log);
                }
                m
            }
            Ok(None) => Manifest {
                version: 1,
                log: name.to_string(),
                generation: GENERATION,
                segments: Vec::new(),
                active: None,
                lease_high: 1,
                retired_below: 0,
                retired_digest: Some(String::new()),
            },
            Err(e) if ["newer_store", UNREADABLE].contains(&e.code) => return Err(e),
            Err(e) => {
                findings.push(Finding::new(
                    name,
                    "manifest_rebuilt",
                    format!("manifest unreadable: {}", e.message),
                    None,
                ));
                Manifest {
                    version: 1,
                    log: name.to_string(),
                    generation: GENERATION,
                    segments: Vec::new(),
                    active: None,
                    lease_high: 1,
                    retired_below: 0,
                    retired_digest: None,
                }
            }
        };
        let mut log = Log {
            name: name.to_string(),
            short: short.to_string(),
            dir: dir.to_path_buf(),
            manifest,
            active: None,
            next_seq: 1,
            failed: false,
            next_start_checks: false,
        };
        log.reconcile(&mut findings)?;
        let seen = log.last_seq().map(|s| s + 1).unwrap_or(1);
        log.next_seq = log.manifest.lease_high.max(seen);
        log.manifest.lease_high = log.next_seq + LEASE_BLOCK;
        log.write_manifest()?;
        Ok((log, findings))
    }

    fn reconcile(&mut self, findings: &mut Vec<Finding>) -> Result<()> {
        let mut files: Vec<(String, u64, Option<u64>, &'static str)> = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|e| read_error(&self.dir, e))? {
            let entry = entry.map_err(|e| read_error(&self.dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((start, end, kind)) = parse_name(&name) {
                files.push((name, start, end, kind));
            }
        }
        let exists = |name: &str| files.iter().any(|f| f.0 == name);

        let mut segments = std::mem::take(&mut self.manifest.segments);
        for entry in segments.iter_mut() {
            let raw = sealed_name(entry.start_seq, entry.end_seq);
            let zst = zst_name(entry.start_seq, entry.end_seq);
            if entry.compressed {
                if exists(&zst) && exists(&raw) {
                    fs::remove_file(self.dir.join(&raw))?;
                }
            } else if exists(&raw) {
                if exists(&zst) {
                    fs::remove_file(self.dir.join(&zst))?;
                }
            } else if exists(&zst) {
                let mut probe = entry.clone();
                probe.compressed = true;
                if let Content::AsSealed(_) | Content::NotNow(_) = probe.content(&self.dir) {
                    entry.compressed = true;
                    entry.zst_bytes = fs::metadata(self.dir.join(&zst))?.len();
                }
            }
            entry.loss.take_if(|loss| *loss == HASH_MISMATCH);
            let is_damaged = || matches!(entry.content(&self.dir), Content::Damaged(_) | Content::Undecodable(_));
            let is_degraded = entry.loss.is_some() || (entry.state == "degraded" && is_damaged());
            entry.state = if is_degraded { "degraded" } else { "sealed" }.into();
            if !exists(&entry.file_name()) {
                entry.state = "missing".into();
                findings.push(Finding::new(
                    &self.name,
                    SEGMENT_MISSING,
                    entry.file_name(),
                    Some((entry.start_seq, entry.end_seq)),
                ));
            }
        }
        self.manifest.segments = segments;

        let listed: Vec<u64> = self.manifest.segments.iter().map(|s| s.start_seq).collect();
        let active_start = self.manifest.active.as_ref().map(|a| a.start_seq);
        for (name, start, end, kind) in files.iter().cloned() {
            if kind == "active" || listed.contains(&start) {
                continue;
            }
            let end = end.unwrap_or(start);
            if end < self.manifest.retired_below {
                fs::remove_file(self.dir.join(&name))?;
                continue;
            }
            if kind == "zst" && files.iter().any(|f| f.1 == start && f.3 == "seglog") {
                fs::remove_file(self.dir.join(&name))?;
                continue;
            }
            let path = self.dir.join(&name);
            let bytes = stored_bytes(&path, kind == "zst", SEGMENT_MAX_BYTES).map_err(|e| read_error(&path, e))?;
            let entry = self.entry_from_bytes(start, end, &bytes, kind == "zst", findings)?;
            if Some(start) == active_start {
                self.manifest.active = None;
            } else {
                findings.push(Finding::new(
                    &self.name,
                    "segment_adopted",
                    name.clone(),
                    Some((entry.start_seq, entry.end_seq)),
                ));
            }
            self.manifest.segments.push(entry);
        }
        self.manifest.segments.sort_by_key(|s| s.start_seq);

        let active_file = files.iter().find(|f| f.3 == "active").map(|f| (f.0.clone(), f.1));
        let others: Vec<_> = files.iter().filter(|f| f.3 == "active").skip(1).cloned().collect();
        if let Some((name, ..)) = others.into_iter().next() {
            fail!("corrupt", "two active segments ({name})");
        }
        match active_file {
            None => {
                if let Some(a) = self.manifest.active.take()
                    && a.watermark_offset > 0
                {
                    findings.push(Finding::new(
                        &self.name,
                        "active_missing",
                        "the active segment is gone",
                        Some((a.start_seq, a.watermark_seq)),
                    ));
                }
            }
            Some((name, start)) => {
                let watermark = match &self.manifest.active {
                    Some(a) if a.start_seq == start => a.watermark_offset,
                    _ => 0,
                };
                self.recover_active(&name, start, watermark, findings)?;
            }
        }
        Ok(())
    }

    fn entry_from_bytes(
        &self,
        start: u64,
        end_seq: u64,
        bytes: &[u8],
        compressed: bool,
        findings: &mut Vec<Finding>,
    ) -> Result<SegmentEntry> {
        let (frames, holes) = salvage(bytes);
        let first = frames.first();
        let last = frames.last();
        let mut entry = SegmentEntry {
            start_seq: start,
            end_seq,
            start_ms: first.map(|f| f.observed_ms).unwrap_or(0),
            end_ms: last.map(|f| f.observed_ms).unwrap_or(0),
            frames: frames.len() as u64,
            raw_bytes: bytes.len() as u64,
            raw_sha256: fsx::sha256_hex(bytes),
            zst_bytes: 0,
            compressed,
            state: "sealed".into(),
            loss: None,
            accepted: None,
        };
        let named_wrong = last.map(|f| f.seq) != Some(end_seq) || first.map(|f| f.seq) != Some(start);
        if !holes.is_empty() || named_wrong {
            entry.state = "degraded".into();
            entry.loss = Some(if holes.is_empty() {
                "frames do not match the segment name".to_string()
            } else {
                format!("{} hole(s), first at byte {}", holes.len(), holes[0].0)
            });
            findings.push(Finding::new(
                &self.name,
                SEGMENT_DEGRADED,
                entry.loss.clone().unwrap(),
                Some((start, end_seq)),
            ));
        }
        if compressed {
            entry.zst_bytes = fs::metadata(self.dir.join(zst_name(start, end_seq)))?.len();
        }
        Ok(entry)
    }

    fn recover_active(&mut self, name: &str, start: u64, watermark: u64, findings: &mut Vec<Finding>) -> Result<()> {
        let path = self.dir.join(name);
        let mut file = fsx::open_private(&path, false).map_err(|e| match e.code {
            "io" => unreadable(&path, e.message),
            _ => e,
        })?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| read_error(&path, e))?;
        let mut result = scan(&bytes);
        if result.stop.is_none() && (bytes.len() as u64) < watermark {
            result.stop = Some((bytes.len(), Problem::Incomplete));
        }
        if let Some((offset, problem)) = &result.stop {
            if *offset as u64 >= watermark {
                file.set_len(*offset as u64)?;
                file.sync_all()?;
                findings.push(Finding::new(
                    &self.name,
                    "torn_tail_truncated",
                    format!(
                        "{} bytes after the last valid frame ({problem:?})",
                        bytes.len() - offset
                    ),
                    None,
                ));
                bytes.truncate(*offset);
            } else {
                drop(file);
                let (frames, holes) = salvage(&bytes);
                let end = frames.last().map(|f| f.seq).unwrap_or(start);
                let sealed = sealed_name(start, end);
                fs::rename(&path, self.dir.join(&sealed))?;
                fsx::sync_dir(&self.dir)?;
                let mut entry = SegmentEntry {
                    start_seq: start,
                    end_seq: end,
                    start_ms: frames.first().map(|f| f.observed_ms).unwrap_or(0),
                    end_ms: frames.last().map(|f| f.observed_ms).unwrap_or(0),
                    frames: frames.len() as u64,
                    raw_bytes: bytes.len() as u64,
                    raw_sha256: fsx::sha256_hex(&bytes),
                    zst_bytes: 0,
                    compressed: false,
                    state: "degraded".into(),
                    loss: Some(format!(
                        "{problem:?} at byte {offset}, below the durable watermark {watermark}; {} hole(s)",
                        holes.len()
                    )),
                    accepted: None,
                };
                if holes.is_empty() {
                    entry.loss = Some(format!("{problem:?} at byte {offset}"));
                }
                findings.push(Finding::new(
                    &self.name,
                    "active_degraded",
                    entry.loss.clone().unwrap(),
                    Some((start, end)),
                ));
                self.manifest.segments.push(entry);
                self.manifest.segments.sort_by_key(|s| s.start_seq);
                self.manifest.active = None;
                return Ok(());
            }
        }
        if result.frames.is_empty() {
            drop(file);
            fs::remove_file(&path)?;
            self.manifest.active = None;
            return Ok(());
        }
        let len = bytes.len() as u64;
        let last = result.frames.last().unwrap();
        let start_ms = result.frames[0].observed_ms;
        self.active = Some(Active {
            file,
            start_seq: start,
            start_ms,
            len,
            last_seq: Some(last.seq),
        });
        self.manifest.active = Some(ActiveEntry {
            start_seq: start,
            start_ms,
            watermark_offset: len,
            watermark_seq: last.seq,
        });
        Ok(())
    }

    pub fn write_manifest(&mut self) -> Result<()> {
        let bytes = encode_manifest(&self.manifest)?;
        fsx::write_atomic(&self.dir.join(MANIFEST_FILE), &bytes)
    }

    pub fn assign(&mut self, event: &mut Event) -> Result<()> {
        if self.failed {
            fail!("writer_closed", "the {} log stopped after a failed write", self.name);
        }
        if self.next_seq >= self.manifest.lease_high {
            self.manifest.lease_high = self.next_seq + LEASE_BLOCK;
            self.write_manifest()?;
        }
        event.sequence_id = self.next_seq;
        event.event_id = format!("{}-{:016x}", self.short, self.next_seq);
        self.next_seq += 1;
        Ok(())
    }

    pub fn write(&mut self, events: &[Event]) -> Result<()> {
        self.write_frames(events.iter().map(|event| EncodedEvent::new(event).map(Cow::Owned)))
    }

    pub(crate) fn write_buffered(&mut self, events: &[BufferedEvent]) -> Result<()> {
        self.write_frames(events.iter().map(|event| match event {
            BufferedEvent::Decoded(event) => EncodedEvent::new(event).map(Cow::Owned),
            BufferedEvent::Encoded(event) => Ok(Cow::Borrowed(event)),
        }))
    }

    fn write_frames<'a>(&mut self, events: impl ExactSizeIterator<Item = Result<Cow<'a, EncodedEvent>>>) -> Result<()> {
        if self.failed {
            fail!("writer_closed", "the {} log stopped after a failed write", self.name);
        }
        if events.len() == 0 {
            return Ok(());
        }
        let result = self.write_inner(events);
        if result.is_err() {
            self.failed = true;
            let (offset, seq) = self
                .manifest
                .active
                .as_ref()
                .map(|a| (a.watermark_offset, a.watermark_seq))
                .unwrap_or((0, 0));
            if let Some(active) = self.active.as_mut() {
                let _ = active.file.set_len(offset);
                active.len = offset;
                active.last_seq = (offset > 0).then_some(seq);
            }
        }
        result
    }

    fn write_inner<'a>(&mut self, events: impl Iterator<Item = Result<Cow<'a, EncodedEvent>>>) -> Result<()> {
        for event in events {
            let event = event?;
            let bytes = &event.bytes;
            if let Some(active) = &self.active {
                let new_day = event.observed_at_ms / DAY_MS != active.start_ms / DAY_MS;
                if active.len + bytes.len() as u64 > SEGMENT_MAX_BYTES || new_day {
                    self.seal()?;
                }
            }
            if self.active.is_none() {
                let path = self.dir.join(active_name(event.sequence_id));
                let file = fsx::open_private(&path, true)?;
                file.set_len(0)?;
                fsx::sync_dir(&self.dir)?;
                self.active = Some(Active {
                    file,
                    start_seq: event.sequence_id,
                    start_ms: event.observed_at_ms,
                    len: 0,
                    last_seq: None,
                });
            }
            let active = self.active.as_mut().unwrap();
            active.file.seek(SeekFrom::Start(active.len))?;
            active.file.write_all(bytes)?;
            active.len += bytes.len() as u64;
            active.last_seq = Some(event.sequence_id);
        }
        let active = self.active.as_mut().unwrap();
        active.file.sync_all()?;
        self.manifest.active = Some(ActiveEntry {
            start_seq: active.start_seq,
            start_ms: active.start_ms,
            watermark_offset: active.len,
            watermark_seq: active.last_seq.unwrap_or(0),
        });
        self.write_manifest()
    }

    pub fn seal(&mut self) -> Result<()> {
        let Some(active) = self.active.take() else {
            return Ok(());
        };
        let Some(last) = active.last_seq else {
            drop(active.file);
            let _ = fs::remove_file(self.dir.join(active_name(active.start_seq)));
            self.manifest.active = None;
            return self.write_manifest();
        };
        active.file.sync_all()?;
        let mut file = active.file;
        let file_len = file.metadata()?.len();
        let acknowledged = active.len;
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::with_capacity(file_len.max(acknowledged) as usize);
        file.read_to_end(&mut bytes)?;
        drop(file);
        let scanned = scan(&bytes);
        let length_matches = file_len == acknowledged && bytes.len() as u64 == acknowledged;
        let endpoints_hold = scanned.stop.is_none()
            && scanned.frames.first().map(|f| f.seq) == Some(active.start_seq)
            && scanned.frames.last().map(|f| f.seq) == Some(last);
        let loss = if !endpoints_hold {
            Some(SEALED_INCOMPLETE.to_string())
        } else if !length_matches {
            Some(format!(
                "acknowledged length {acknowledged} does not match the active file ({file_len} bytes); a record in {}..={last} was lost",
                active.start_seq
            ))
        } else {
            None
        };
        fs::rename(
            self.dir.join(active_name(active.start_seq)),
            self.dir.join(sealed_name(active.start_seq, last)),
        )?;
        fsx::sync_dir(&self.dir)?;
        self.manifest.segments.push(SegmentEntry {
            start_seq: active.start_seq,
            end_seq: last,
            start_ms: active.start_ms,
            end_ms: scanned.frames.last().map(|f| f.observed_ms).unwrap_or(active.start_ms),
            frames: scanned.frames.len() as u64,
            raw_bytes: bytes.len() as u64,
            raw_sha256: fsx::sha256_hex(&bytes),
            zst_bytes: 0,
            compressed: false,
            state: if loss.is_some() { "degraded" } else { "sealed" }.into(),
            loss,
            accepted: None,
        });
        self.manifest.active = None;
        self.write_manifest()
    }

    pub fn proven_losses(&self) -> Vec<Finding> {
        let proven = |s: &SegmentEntry| {
            let range = Some((s.start_seq, s.end_seq));
            let loss = s.loss.clone()?;
            Some(Finding::new(&self.name, SEGMENT_DEGRADED, loss, range))
        };
        self.manifest.segments.iter().filter_map(proven).collect()
    }

    pub fn compress_candidates(&self) -> Vec<(u64, PathBuf, String)> {
        self.manifest
            .segments
            .iter()
            .filter(|s| !s.compressed && s.state == "sealed")
            .map(|s| {
                (
                    s.start_seq,
                    self.dir.join(sealed_name(s.start_seq, s.end_seq)),
                    s.raw_sha256.clone(),
                )
            })
            .collect()
    }

    pub fn compress_file(raw: &Path, sha: &str) -> Result<(PathBuf, u64)> {
        let bytes = fs::read(raw)?;
        if fsx::sha256_hex(&bytes) != sha {
            fail!("corrupt", "sealed segment does not match its manifest hash");
        }
        let temp = fsx::temp_path(&raw.with_extension("seglog.zst"));
        let mut encoder = zstd::stream::write::Encoder::new(fsx::open_private(&temp, true)?, ZSTD_LEVEL)?;
        encoder.include_checksum(true)?;
        encoder.set_pledged_src_size(Some(bytes.len() as u64))?;
        encoder.write_all(&bytes)?;
        let file = encoder.finish()?;
        file.sync_all()?;
        drop(file);
        let mut decoded = Vec::with_capacity(bytes.len());
        zstd::stream::read::Decoder::new(File::open(&temp)?)?.read_to_end(&mut decoded)?;
        if fsx::sha256_hex(&decoded) != sha {
            let _ = fs::remove_file(&temp);
            fail!("corrupt", "compressed copy does not decode to the sealed bytes");
        }
        let len = fs::metadata(&temp)?.len();
        Ok((temp, len))
    }

    pub fn finish_compress(&mut self, start: u64, temp: &Path, zst_bytes: u64) -> Result<()> {
        let Some(entry) = self
            .manifest
            .segments
            .iter_mut()
            .find(|s| s.start_seq == start && !s.compressed)
        else {
            let _ = fs::remove_file(temp);
            return Ok(());
        };
        let (s, e) = (entry.start_seq, entry.end_seq);
        fs::rename(temp, self.dir.join(zst_name(s, e)))?;
        fsx::sync_dir(&self.dir)?;
        entry.compressed = true;
        entry.zst_bytes = zst_bytes;
        self.write_manifest()?;
        fs::remove_file(self.dir.join(sealed_name(s, e)))?;
        fsx::sync_dir(&self.dir)
    }

    pub fn segment_named(&self, file: &str) -> Option<SegmentEntry> {
        self.manifest.segments.iter().find(|s| s.file_name() == file).cloned()
    }

    pub fn accept(&mut self, start_seq: u64, accepted: Accepted) -> Result<()> {
        let Some(entry) = self.manifest.segments.iter_mut().find(|s| s.start_seq == start_seq) else {
            fail!("invalid", "that segment is not in this log");
        };
        entry.accepted = Some(accepted);
        self.write_manifest()
    }

    pub fn retirement(&self, through_start: u64, ask: Ask<'_>) -> Result<Retirement> {
        let mut gone = Vec::new();
        let mut losses = Vec::new();
        let mut waits_for = None;
        let mut digest = self.base_digest();
        for entry in self.manifest.segments.iter().filter(|s| s.start_seq <= through_start) {
            ask()?;
            let (bytes, frames, loss) = match self.segment_frames(entry) {
                Err(e) if e.code == UNREADABLE => {
                    waits_for = Some(e.message);
                    break;
                }
                Ok((_, _, None)) if entry.state != "sealed" => {
                    waits_for = Some(format!("{} is back and is used from the next start", entry.file_name()));
                    break;
                }
                read => read?,
            };
            losses.extend(loss);
            for f in frames {
                let event = Event::decode(
                    &frame::decode(&bytes[f.offset..], GENERATION, None)
                        .map_err(|p| Error::new("corrupt", format!("{p:?}")))?,
                )?;
                digest = digest.map(|d| crate::db::chain_digest(&d, event.sequence_id, &event.event_id));
            }
            gone.push(entry.clone());
        }
        Ok(Retirement {
            gone,
            losses,
            digest,
            waits_for,
        })
    }

    pub fn retire(&mut self, retirement: Retirement) -> Result<()> {
        let Retirement { gone, digest, .. } = retirement;
        let Some(last) = gone.last() else {
            return Ok(());
        };
        self.manifest.segments.retain(|s| s.start_seq > last.start_seq);
        self.manifest.retired_digest = digest;
        self.manifest.retired_below = gone
            .iter()
            .map(|s| s.end_seq + 1)
            .max()
            .unwrap_or(0)
            .max(self.manifest.retired_below);
        self.write_manifest()?;
        for s in &gone {
            let _ = fs::remove_file(self.dir.join(sealed_name(s.start_seq, s.end_seq)));
            let _ = fs::remove_file(self.dir.join(zst_name(s.start_seq, s.end_seq)));
        }
        fsx::sync_dir(&self.dir)
    }

    pub fn verify_sealed(&mut self, ask: Ask<'_>) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        for entry in &self.manifest.segments {
            ask()?;
            let (kind, detail) = match entry.content(&self.dir) {
                Content::AsSealed(bytes) if entry.loss.is_some() || sealed_frames(entry, &bytes).is_some() => continue,
                Content::AsSealed(_) => (SEGMENT_DEGRADED, SEALED_INCOMPLETE.into()),
                Content::Damaged(_) | Content::Undecodable(_) => (SEGMENT_DEGRADED, HASH_MISMATCH.into()),
                Content::Gone => (SEGMENT_MISSING, entry.file_name()),
                Content::NotNow(cause) => (SEGMENT_NOT_READ, cause.message),
            };
            findings.push(Finding::new(
                &self.name,
                kind,
                detail,
                Some((entry.start_seq, entry.end_seq)),
            ));
        }
        self.note_files(&findings)?;
        Ok(findings)
    }

    pub fn note_files(&mut self, seen: &[Finding]) -> Result<()> {
        let of_a_file = |f: &&Finding| f.log == self.name && FILE_FINDINGS.contains(&f.kind.as_str());
        let mut marked = false;
        for finding in seen.iter().filter(of_a_file) {
            self.next_start_checks = true;
            if [SEGMENT_DEGRADED, SEGMENT_UNREADABLE].contains(&finding.kind.as_str()) {
                for entry in self.manifest.segments.iter_mut().filter(|s| s.is_named_by(finding)) {
                    marked |= entry.state != "degraded";
                    entry.state = "degraded".into();
                }
            }
        }
        if marked {
            self.write_manifest()?;
        }
        Ok(())
    }

    pub fn verified_fingerprint(&self) -> Option<String> {
        if self.next_start_checks
            || self.active.is_some()
            || self.manifest.active.is_some()
            || self.base_digest().is_none()
            || self
                .manifest
                .segments
                .iter()
                .any(|s| s.state != "sealed" || s.loss.is_some())
        {
            return None;
        }
        let mut stamps = Vec::with_capacity(self.manifest.segments.len());
        for s in &self.manifest.segments {
            let (name, bytes) = if s.compressed {
                (zst_name(s.start_seq, s.end_seq), s.zst_bytes)
            } else {
                (sealed_name(s.start_seq, s.end_seq), s.raw_bytes)
            };
            let path = self.dir.join(&name);
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.len() != bytes {
                return None;
            }
            stamps.push(file_stamp(&path, &meta)?);
        }
        let named = (
            &self.manifest.log,
            self.manifest.generation,
            &self.manifest.segments,
            self.manifest.retired_below,
            &self.manifest.retired_digest,
            stamps,
        );
        crate::msgpack::to_bytes(&named)
            .ok()
            .map(|bytes| fsx::sha256_hex(&bytes))
    }

    pub fn base_digest(&self) -> Option<String> {
        if self.manifest.retired_below == 0 {
            return Some(String::new());
        }
        self.manifest.retired_digest.clone()
    }

    pub fn set_base_digest(&mut self, digest: &str) -> Result<()> {
        if self.base_digest().as_deref() == Some(digest) {
            return Ok(());
        }
        self.manifest.retired_digest = Some(digest.to_string());
        self.write_manifest()
    }

    fn not_read(&self, entry: &SegmentEntry, cause: Error) -> Finding {
        let range = Some((entry.start_seq, entry.end_seq));
        Finding::new(&self.name, SEGMENT_NOT_READ, cause.message, range)
    }

    pub fn ensure_readable(&self, after: u64) -> Result<()> {
        for entry in &self.manifest.segments {
            if entry.end_seq <= after || entry.state == "missing" {
                continue;
            }
            let path = self.dir.join(entry.file_name());
            let read = File::open(&path).and_then(|mut file| std::io::copy(&mut file, &mut std::io::sink()));
            if let Err(e) = read
                && let Content::NotNow(e) = Content::refused(&path, e)
            {
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn is_whole(&self, loss: &Finding) -> bool {
        let segments = &self.manifest.segments;
        segments.iter().any(|s| s.is_named_by(loss) && s.state == "sealed")
    }

    pub fn holds(&self, sequence: u64) -> bool {
        let written = |a: &Active| a.start_seq <= sequence && a.last_seq >= Some(sequence);
        let sealed = |s: &SegmentEntry| s.state == "sealed" && (s.start_seq..=s.end_seq).contains(&sequence);
        self.active.as_ref().is_some_and(written) || self.manifest.segments.iter().any(sealed)
    }

    fn active_bytes(&self, active: &Active) -> Result<Vec<u8>> {
        let path = self.dir.join(active_name(active.start_seq));
        let mut bytes = Vec::with_capacity(active.len as usize);
        File::open(&path)
            .and_then(|file| file.take(active.len).read_to_end(&mut bytes))
            .map_err(|e| read_error(&path, e))?;
        Ok(bytes)
    }

    fn segment_frames(&self, entry: &SegmentEntry) -> Result<(Vec<u8>, Vec<Scanned>, Option<Finding>)> {
        let range = Some((entry.start_seq, entry.end_seq));
        let lost = |kind, detail: String| {
            let finding = Finding::new(&self.name, kind, detail, range);
            Ok((Vec::new(), Vec::new(), Some(finding)))
        };
        let (bytes, as_sealed) = match entry.content(&self.dir) {
            Content::AsSealed(bytes) => (bytes, true),
            Content::Damaged(bytes) => (bytes, false),
            Content::Undecodable(e) => return lost(SEGMENT_UNREADABLE, e.message),
            Content::Gone => return lost(SEGMENT_MISSING, "skipped".into()),
            Content::NotNow(e) => return Err(e),
        };
        let loss = match entry.loss.as_deref() {
            _ if !as_sealed => NOT_AS_SEALED,
            Some(loss) => loss,
            None => match sealed_frames(entry, &bytes) {
                Some(frames) => return Ok((bytes, frames, None)),
                None => SEALED_INCOMPLETE,
            },
        };
        let frames = salvage(&bytes).0;
        let finding = Finding::new(&self.name, SEGMENT_DEGRADED, loss, range);
        Ok((bytes, frames, Some(finding)))
    }

    fn each_frame(
        &self,
        after: Option<u64>,
        mut visit: impl FnMut(&frame::FrameRef<'_>) -> Result<()>,
    ) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        let floor = after.unwrap_or(0);
        fn decode<'b>(bytes: &'b [u8], f: &Scanned) -> Result<frame::FrameRef<'b>> {
            frame::decode(&bytes[f.offset..], GENERATION, None).map_err(|p| Error::new("corrupt", format!("{p:?}")))
        }
        for entry in &self.manifest.segments {
            if after.is_some() && entry.end_seq <= floor {
                continue;
            }
            let (bytes, frames, finding) = self.segment_frames(entry)?;
            findings.extend(finding);
            for f in frames.iter().filter(|f| after.is_none() || f.seq > floor) {
                visit(&decode(&bytes, f)?)?;
            }
        }
        if let Some(active) = &self.active {
            let bytes = self.active_bytes(active)?;
            for f in scan(&bytes).frames.iter().filter(|f| after.is_none() || f.seq > floor) {
                visit(&decode(&bytes, f)?)?;
            }
        }
        Ok(findings)
    }

    pub fn read_after(&self, after: Option<u64>, mut visit: impl FnMut(Event) -> Result<()>) -> Result<Vec<Finding>> {
        self.each_frame(after, |f| visit(Event::decode(f)?))
    }

    pub fn read_ids(&self, mut visit: impl FnMut(u64, &str)) -> Result<Vec<Finding>> {
        fn event_id(bytes: &[u8], f: &Scanned) -> Result<String> {
            let at = f.offset;
            let header_len = u16::from_le_bytes([bytes[at + 9], bytes[at + 10]]) as usize;
            let header = &bytes[at + frame::PREFIX_LEN..at + frame::PREFIX_LEN + header_len];
            match crate::msgpack::decode(header)? {
                crate::msgpack::Value::Array(mut items) if items.len() == 8 => match items.swap_remove(1) {
                    crate::msgpack::Value::Str(id) => Ok(id),
                    _ => fail!("corrupt", "header event id"),
                },
                _ => fail!("corrupt", "header is not an eight-element tuple"),
            }
        }
        let mut findings = Vec::new();
        for entry in &self.manifest.segments {
            let (bytes, frames, finding) = match self.segment_frames(entry) {
                Err(e) if e.code == UNREADABLE => {
                    findings.push(self.not_read(entry, e));
                    continue;
                }
                frames => frames?,
            };
            findings.extend(finding);
            for f in &frames {
                visit(f.seq, &event_id(&bytes, f)?);
            }
        }
        if let Some(active) = &self.active {
            let bytes = self.active_bytes(active)?;
            for f in &scan(&bytes).frames {
                visit(f.seq, &event_id(&bytes, f)?);
            }
        }
        Ok(findings)
    }

    pub fn info(&self) -> serde_json::Value {
        let sealed_raw: u64 = self.manifest.segments.iter().map(|s| s.raw_bytes).sum();
        let on_disk: u64 = self
            .manifest
            .segments
            .iter()
            .map(|s| if s.compressed { s.zst_bytes } else { s.raw_bytes })
            .sum::<u64>()
            + self.active.as_ref().map(|a| a.len).unwrap_or(0);
        serde_json::json!({
            "name": self.name,
            "segments": self.manifest.segments.len(),
            "sealedRawBytes": sealed_raw,
            "bytesOnDisk": on_disk,
            "activeBytes": self.active.as_ref().map(|a| a.len).unwrap_or(0),
            "lastSequence": self.last_seq(),
            "watermark": self.manifest.active.as_ref().map(|a| a.watermark_seq),
            "retiredBelow": self.manifest.retired_below,
            "oldestMs": self.manifest.segments.first().map(|s| s.start_ms).or(self.active.as_ref().map(|a| a.start_ms)),
            "degraded": self.manifest.segments.iter().filter(|s| s.state != "sealed").map(|s| serde_json::json!({
                "startSeq": s.start_seq, "endSeq": s.end_seq, "state": s.state,
                "loss": s.loss.as_deref().or((s.state == "degraded").then_some(HASH_MISMATCH)),
            })).collect::<Vec<_>>(),
            "writerClosed": self.failed,
        })
    }

    pub fn backup_files(&self) -> (Vec<(String, PathBuf, String, u64)>, Option<(String, PathBuf, u64)>) {
        let sealed = self
            .manifest
            .segments
            .iter()
            .map(|s| {
                let name = if s.compressed {
                    zst_name(s.start_seq, s.end_seq)
                } else {
                    sealed_name(s.start_seq, s.end_seq)
                };
                (name.clone(), self.dir.join(&name), s.raw_sha256.clone(), s.raw_bytes)
            })
            .collect();
        let active = self.manifest.active.as_ref().map(|a| {
            let name = active_name(a.start_seq);
            (name.clone(), self.dir.join(name), a.watermark_offset)
        });
        (sealed, active)
    }

    pub fn manifest_bytes(&self) -> Result<Vec<u8>> {
        encode_manifest(&self.manifest)
    }
}
