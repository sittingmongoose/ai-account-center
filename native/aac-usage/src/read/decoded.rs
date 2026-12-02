//! Private, bounded seekable copies of partially read Codex archives. A zstd frame cannot be
//! entered at a decoded offset. Preparing the complete file once makes later resumes seekable.

use super::fast_hash::DualXxh64;
use crate::fsx::decoded_files;
use crate::{fsx, util};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAGIC: &[u8; 8] = b"AACZST03";
const HEADER: usize = 8 + 64 + 8 + 4;
const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_DECODED: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 8;
const ALLOWANCE: Duration = Duration::from_secs(1);
const SKIP_TTL: Duration = Duration::from_secs(600);
const IO_BUF_BYTES: usize = 256 * 1024;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkipReason {
    TimedOut(u64),
    OverCap,
}

impl SkipReason {
    fn suppresses(self, budget_ms: u64) -> bool {
        match self {
            Self::TimedOut(failed) => {
                let ceiling = failed.saturating_add(failed / 5).max(failed.saturating_add(25));
                budget_ms <= ceiling
            }
            Self::OverCap => true,
        }
    }
}

enum PrepareError {
    Io(io::Error),
    OverCap,
}

impl From<io::Error> for PrepareError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub(crate) struct Cache {
    root: PathBuf,
    remaining: Duration,
    max_decoded: u64,
}

pub(crate) struct Copy {
    pub file: File,
    pub len: u64,
    pub offset: u64,
    /// Whole-archive fingerprint binding identity and every compressed byte.
    pub fingerprint: String,
    /// When this copy was prepared in this call and `capture_prefix_at` was reached, the
    /// decoded-prefix hasher state at that exact offset (avoids re-reading `[0, skip)`).
    pub prefix_at_skip: Option<DualXxh64>,
}

impl Cache {
    pub(crate) fn beside(index: &Path) -> Self {
        Self {
            root: index.with_file_name("analytics-scan-index-v1-decoded"),
            remaining: ALLOWANCE,
            max_decoded: MAX_DECODED,
        }
    }

    fn existing_directory(&self) -> bool {
        !fsx::avoided(&self.root)
            && fs::symlink_metadata(&self.root).is_ok()
            && decoded_files::directory(&self.root).is_ok()
    }

    pub(crate) fn remove_finished(&self, key: &str) {
        let path = self.root.join(format!("{key}.bin"));
        if valid_key(key) && self.existing_directory() {
            let _ = decoded_files::remove(path);
        }
    }

    pub(crate) fn prune(&self, deadline: Instant) {
        if !self.existing_directory() {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            if Instant::now() >= deadline {
                break;
            }
            let path = entry.path();
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            if is_decoded_copy(&path) {
                let discard = match CopyHeader::read(&path) {
                    Ok(header) => match fsx::metadata(&header.source) {
                        Ok(meta) => !meta.is_file(),
                        Err(error) => matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory),
                    },
                    Err(error) => matches!(error.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof),
                };
                if discard {
                    let _ = decoded_files::remove(path);
                }
            } else if path.extension().is_some_and(|ext| ext == "new")
                && entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > Duration::from_secs(600)))
            {
                let _ = decoded_files::remove(path);
            }
        }
    }

    /// Cache work is bounded by both clocks: validating a saved copy and preparing a new
    /// one both hash compressed bytes, so each pass stops at the earlier of the per-scan
    /// allowance and half the scan time left before `scan_deadline`, and its elapsed time
    /// is charged to the allowance (never added back to the scan deadline). Past that
    /// cap the caller streams with the rest of its budget. A private marker skips repeated
    /// attempts for the same archive identity until it expires. A larger budget can retry a
    /// timeout sooner. The returned reader is positioned at the first decoded byte.
    pub(crate) fn open(
        &mut self,
        source: &mut File,
        path: &Path,
        key: &str,
        scan_deadline: Instant,
        capture_prefix_at: Option<u64>,
    ) -> (Option<Copy>, Duration) {
        if !valid_key(key) || fsx::avoided(&self.root) || decoded_files::directory(&self.root).is_err() {
            return (None, Duration::ZERO);
        }
        let start = Instant::now();
        let budget = self.remaining.min(scan_deadline.saturating_duration_since(start) / 2);
        if budget.is_zero() {
            return (None, Duration::ZERO);
        }
        let deadline = start + budget;
        let budget_ms = budget.as_millis().min(u128::from(u64::MAX)) as u64;
        let saved = self.root.join(format!("{key}.bin"));
        let skip_marker = self.root.join(format!("{key}.skip"));
        let copy = (|| {
            let parts = source_parts(source).ok()?;
            if read_negative_cache(&skip_marker, &parts).is_some_and(|reason| reason.suppresses(budget_ms)) {
                return None;
            }

            // A saved copy can only be judged against a fresh whole-archive fingerprint.
            // A cold miss skips that pass: preparation hashes the bytes it consumes.
            let mut known = None;
            if fs::symlink_metadata(&saved).is_ok_and(|meta| meta.is_file()) {
                match fingerprint(source, path, deadline) {
                    Ok(fingerprint) => {
                        if let Ok(copy) = open_copy(&saved, &fingerprint, self.max_decoded) {
                            let _ = decoded_files::remove(&skip_marker);
                            return Some(copy);
                        }
                        let _ = decoded_files::remove(&saved);
                        known = Some(fingerprint);
                    }
                    Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                        write_negative_cache(&skip_marker, &parts, SkipReason::TimedOut(budget_ms));
                        return None;
                    }
                    Err(_) => {
                        let _ = decoded_files::remove(&saved);
                        return None;
                    }
                }
            }
            if Instant::now() >= deadline {
                write_negative_cache(&skip_marker, &parts, SkipReason::TimedOut(budget_ms));
                return None;
            }
            self.make_room().ok()?;
            match self.prepare(source, path, &saved, known.as_deref(), deadline, capture_prefix_at) {
                Ok(copy) => {
                    let _ = decoded_files::remove(&skip_marker);
                    Some(copy)
                }
                Err(PrepareError::Io(error)) if error.kind() == io::ErrorKind::TimedOut => {
                    write_negative_cache(&skip_marker, &parts, SkipReason::TimedOut(budget_ms));
                    None
                }
                Err(PrepareError::OverCap) => {
                    write_negative_cache(&skip_marker, &parts, SkipReason::OverCap);
                    None
                }
                Err(PrepareError::Io(_)) => None,
            }
        })();
        let spent = start.elapsed();
        self.remaining = self.remaining.saturating_sub(spent);
        (copy, spent)
    }

    /// Keep the newest complete copies and bound negative-cache markers. The cache is
    /// private and filenames are scoped to this module, so an old abandoned preparation
    /// can be safely removed at the same time.
    fn make_room(&self) -> io::Result<()> {
        let mut complete = Vec::new();
        let mut skips = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let path = entry.path();
            let meta = entry.metadata()?;
            if path.extension().is_some_and(|ext| ext == "bin")
                && path.file_stem().and_then(|stem| stem.to_str()).is_some_and(valid_key)
            {
                complete.push((meta.modified()?, path));
            } else if path.extension().is_some_and(|ext| ext == "skip")
                && path.file_stem().and_then(|stem| stem.to_str()).is_some_and(valid_key)
            {
                if meta.modified()?.elapsed().is_ok_and(|age| age >= SKIP_TTL) {
                    let _ = decoded_files::remove(path);
                } else {
                    skips.push((meta.modified()?, path));
                }
            } else if path.extension().is_some_and(|ext| ext == "new")
                && meta
                    .modified()?
                    .elapsed()
                    .is_ok_and(|age| age > Duration::from_secs(600))
            {
                let _ = decoded_files::remove(path);
            }
        }
        complete.sort_unstable();
        let remove = complete.len().saturating_sub(MAX_ENTRIES - 1);
        for (_, path) in complete.into_iter().take(remove) {
            match decoded_files::remove(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                result => result?,
            }
        }
        skips.sort_unstable();
        let remove_skips = skips.len().saturating_sub(MAX_ENTRIES);
        for (_, path) in skips.into_iter().take(remove_skips) {
            let _ = decoded_files::remove(path);
        }
        Ok(())
    }

    fn prepare(
        &self,
        source: &mut File,
        path: &Path,
        saved: &Path,
        signature: Option<&str>,
        deadline: Instant,
        capture_prefix_at: Option<u64>,
    ) -> Result<Copy, PrepareError> {
        let parts = source_parts(source)?;
        let source_path = encode_source(&util::abspath(path));
        if source_path.is_empty() || source_path.len() > MAX_SOURCE_BYTES {
            return Err(PrepareError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid archive path length",
            )));
        }
        let offset = (HEADER + source_path.len()) as u64;
        source.seek(SeekFrom::Start(0))?;
        let mut header = [0; 18];
        let read = source.read(&mut header)?;
        if zstd::zstd_safe::get_frame_content_size(&header[..read])
            .ok()
            .flatten()
            .is_some_and(|len| len > self.max_decoded)
        {
            return Err(PrepareError::OverCap);
        }
        source.seek(SeekFrom::Start(0))?;
        let temp = saved.with_extension(format!(
            "{}.{}.new",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let mut output = decoded_files::create(&temp)?;
        let result = (|| {
            output.write_all(MAGIC)?;
            match signature {
                Some(signature) => output.write_all(signature.as_bytes())?,
                None => output.write_all(&[b'0'; 64])?,
            }
            output.write_all(&0u64.to_le_bytes())?;
            output.write_all(&(source_path.len() as u32).to_le_bytes())?;
            output.write_all(&source_path)?;
            let mut decoded = 0u64;
            let mut prefix = capture_prefix_at.filter(|&at| at > 0).map(|at| (at, DualXxh64::new()));
            let mut captured_prefix = None;
            // One pass over the compressed bytes: the decoder's reader hashes and counts
            // every byte it pulls, still under the preparation deadline, so the published
            // fingerprint covers the exact source that was decoded (no second hash pass).
            let content = {
                let mut hashing = HashReader {
                    inner: &mut *source,
                    digest: DualXxh64::new(),
                    bytes: 0,
                    deadline,
                };
                let mut decoder = zstd::stream::read::Decoder::new(&mut hashing)?;
                decoder.window_log_max(28)?;
                let mut buffer = vec![0; IO_BUF_BYTES];
                loop {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "archive preparation deadline").into());
                    }
                    let read = decoder.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    let before = decoded;
                    decoded += read as u64;
                    if decoded > self.max_decoded {
                        return Err(PrepareError::OverCap);
                    }
                    if let Some((target, hasher)) = prefix.as_mut()
                        && before < *target
                    {
                        let take = ((*target - before) as usize).min(read);
                        hasher.update(&buffer[..take]);
                        if before + take as u64 == *target {
                            captured_prefix = Some(hasher.clone());
                        }
                    }
                    output.write_all(&buffer[..read])?;
                }
                drop(decoder);
                if hashing.bytes != parts.len {
                    return Err(
                        io::Error::new(io::ErrorKind::InvalidData, "archive changed during preparation").into(),
                    );
                }
                hashing.digest.finish_hex()
            };
            check_source_parts(source, path, &parts)?;
            let fingerprint = fingerprint_parts(&parts, &content);
            if signature.is_some_and(|known| known != fingerprint) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "archive changed during preparation").into());
            }
            output.seek(SeekFrom::Start(8))?;
            output.write_all(fingerprint.as_bytes())?;
            output.write_all(&decoded.to_le_bytes())?;
            output.flush()?;
            output.seek(SeekFrom::Start(offset))?;
            decoded_files::publish(&temp, saved)?;
            Ok((decoded, fingerprint, captured_prefix))
        })();
        match result {
            Ok((len, fingerprint, prefix_at_skip)) => Ok(Copy {
                file: output,
                len,
                offset,
                fingerprint,
                prefix_at_skip,
            }),
            Err(error) => {
                drop(output);
                let _ = decoded_files::remove(&temp);
                Err(error)
            }
        }
    }
}

fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn read_negative_cache(path: &Path, parts: &SourceParts) -> Option<SkipReason> {
    let file = decoded_files::open(path).ok()?;
    if file.metadata().ok()?.modified().ok()?.elapsed().ok()? >= SKIP_TTL {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(128).read_to_end(&mut bytes).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?.trim();
    let mut fields = text.split(':');
    if fields.next() != Some("v1") {
        return None;
    }
    let dev: u64 = fields.next()?.parse().ok()?;
    let ino: u64 = fields.next()?.parse().ok()?;
    let len: u64 = fields.next()?.parse().ok()?;
    let mtime_ns: i128 = fields.next()?.parse().ok()?;
    let reason = match fields.next()? {
        "over-cap" => SkipReason::OverCap,
        budget => SkipReason::TimedOut(budget.parse().ok()?),
    };
    if fields.next().is_some() {
        return None;
    }
    (dev == parts.dev && ino == parts.ino && len == parts.len && mtime_ns == parts.mtime_ns).then_some(reason)
}

fn write_negative_cache(path: &Path, parts: &SourceParts, reason: SkipReason) {
    let temp = path.with_extension(format!(
        "{}.{}.new",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let Ok(mut file) = decoded_files::create(&temp) else {
        return;
    };
    let reason = match reason {
        SkipReason::TimedOut(budget) => budget.to_string(),
        SkipReason::OverCap => "over-cap".into(),
    };
    let line = format!(
        "v1:{}:{}:{}:{}:{}\n",
        parts.dev, parts.ino, parts.len, parts.mtime_ns, reason
    );
    let wrote = file.write_all(line.as_bytes()).and_then(|()| file.flush());
    drop(file);
    if wrote.is_ok() {
        let _ = decoded_files::remove(path);
        if decoded_files::publish(&temp, path).is_ok() {
            return;
        }
    }
    let _ = decoded_files::remove(&temp);
}

/// Hashes and counts every byte the decoder pulls, refusing to read past the deadline.
struct HashReader<'a> {
    inner: &'a mut File,
    digest: DualXxh64,
    bytes: u64,
    deadline: Instant,
}

impl Read for HashReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "archive hash deadline"));
        }
        let read = self.inner.read(buffer)?;
        self.digest.update(&buffer[..read]);
        self.bytes += read as u64;
        Ok(read)
    }
}

/// The parts of an archive's identity a fingerprint binds, beside its content hash.
struct SourceParts {
    dev: u64,
    ino: u64,
    len: u64,
    mtime_ns: i128,
}

fn source_parts(source: &mut File) -> io::Result<SourceParts> {
    let meta = source.metadata()?;
    let (dev, ino) = fsx::opened_identity(source, &meta).ok_or_else(|| io::Error::other("missing archive identity"))?;
    Ok(SourceParts {
        dev,
        ino,
        len: meta.len(),
        mtime_ns: util::mtime_ns(&meta),
    })
}

fn check_source_parts(source: &mut File, path: &Path, parts: &SourceParts) -> io::Result<()> {
    let after = source.metadata()?;
    if after.len() != parts.len
        || util::mtime_ns(&after) != parts.mtime_ns
        || fsx::identity(path) != Some((parts.dev, parts.ino))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive changed while fingerprinting",
        ));
    }
    Ok(())
}

fn fingerprint_parts(parts: &SourceParts, content: &str) -> String {
    util::sha256_hex(format!("{}:{}:{}:{}:{content}", parts.dev, parts.ino, parts.len, parts.mtime_ns).as_bytes())
}

/// Fast full-archive digest of every compressed byte of the already-open file, stopping at
/// the deadline between chunks. A copy is reused only for the exact archive it was decoded
/// from: an in-place rewrite that keeps the size and mtime (and so slips past an edge
/// sample, REVIEW-r20 R20-3) still changes this digest.
fn hash_whole(source: &mut File, size: u64, deadline: Instant) -> io::Result<String> {
    source.seek(SeekFrom::Start(0))?;
    let mut digest = DualXxh64::new();
    let mut left = size;
    let mut buffer = vec![0u8; IO_BUF_BYTES];
    while left > 0 {
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "archive hash deadline"));
        }
        let take = left.min(buffer.len() as u64) as usize;
        source.read_exact(&mut buffer[..take])?;
        digest.update(&buffer[..take]);
        left -= take as u64;
    }
    Ok(digest.finish_hex())
}

fn fingerprint(source: &mut File, path: &Path, deadline: Instant) -> io::Result<String> {
    let parts = source_parts(source)?;
    let content = hash_whole(source, parts.len, deadline)?;
    check_source_parts(source, path, &parts)?;
    Ok(fingerprint_parts(&parts, &content))
}

struct CopyHeader {
    file: File,
    bytes: [u8; HEADER],
    len: u64,
    offset: u64,
    source: PathBuf,
}

impl CopyHeader {
    fn read(path: &Path) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid decoded cache entry");
        let mut file = decoded_files::open(path)?;
        let mut bytes = [0; HEADER];
        file.read_exact(&mut bytes)?;
        let len = u64::from_le_bytes(bytes[72..80].try_into().expect("decoded length field"));
        let source_len = u32::from_le_bytes(bytes[80..].try_into().expect("source length field")) as usize;
        let offset = (HEADER + source_len) as u64;
        if &bytes[..8] != MAGIC
            || source_len == 0
            || source_len > MAX_SOURCE_BYTES
            || file.metadata()?.len().checked_sub(offset) != Some(len)
        {
            return Err(invalid());
        }
        let mut source = vec![0; source_len];
        file.read_exact(&mut source)?;
        let source = decode_source(source)
            .filter(|path| path.is_absolute())
            .ok_or_else(invalid)?;
        Ok(Self {
            file,
            bytes,
            len,
            offset,
            source,
        })
    }
}

fn open_copy(path: &Path, fingerprint: &str, max_decoded: u64) -> io::Result<Copy> {
    let header = CopyHeader::read(path)?;
    if &header.bytes[8..72] != fingerprint.as_bytes() || header.len > max_decoded {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid decoded cache entry",
        ));
    }
    Ok(Copy {
        file: header.file,
        len: header.len,
        offset: header.offset,
        fingerprint: fingerprint.to_owned(),
        prefix_at_skip: None,
    })
}

fn is_decoded_copy(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "bin")
        && path.file_stem().and_then(|stem| stem.to_str()).is_some_and(valid_key)
}

#[cfg(unix)]
fn encode_source(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(windows)]
fn encode_source(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect()
}

#[cfg(unix)]
fn decode_source(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(windows)]
fn decode_source(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let wide: Vec<_> = bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    const KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    /// A scan deadline far enough out that only the allowance binds.
    fn far() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn open_first(cache: &mut Cache, path: &Path) -> (u8, Duration) {
        let mut source = fsx::open_regular(path).unwrap();
        let (copy, spent) = cache.open(&mut source, path, KEY, far(), None);
        let Copy { mut file, len, .. } = copy.expect("whole decoded copy");
        assert_eq!(len, 8192);
        let mut first = [0];
        file.read_exact(&mut first).unwrap();
        (first[0], spent)
    }

    fn restore_mtime(path: &Path, stamp: std::time::SystemTime) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    }

    fn saved_identity(cache: &Cache) -> Option<(u64, u64)> {
        fsx::identity(&cache.root.join(format!("{KEY}.bin")))
    }

    fn saved_signature(cache: &Cache) -> String {
        let bytes = fs::read(cache.root.join(format!("{KEY}.bin"))).unwrap();
        String::from_utf8(bytes[8..72].to_vec()).unwrap()
    }

    #[test]
    fn a_complete_copy_is_reused_and_a_changed_prefix_invalidates_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let compressed_a = zstd::bulk::compress(&[b'a'; 8192], 1).unwrap();
        let compressed_b = zstd::bulk::compress(&[b'b'; 8192], 1).unwrap();
        assert_eq!(compressed_a.len(), compressed_b.len());
        fs::write(&path, compressed_a).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        assert_ne!(open_first(&mut cache, &path).1, Duration::ZERO);
        let prepared = saved_identity(&cache);
        assert_eq!(open_first(&mut cache, &path).0, b'a');
        assert_eq!(saved_identity(&cache), prepared, "an unchanged archive reuses its copy");
        let signature_a = saved_signature(&cache);

        let stamp = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, compressed_b).unwrap();
        restore_mtime(&path, stamp);
        let rebuilt = open_first(&mut cache, &path);
        assert_eq!(rebuilt.0, b'b');
        assert_ne!(
            saved_signature(&cache),
            signature_a,
            "a changed archive is decoded again"
        );
    }

    /// One zstd skippable frame holding `fill` bytes: magic, little-endian size, payload.
    fn skippable(fill: &[u8]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(8 + fill.len());
        frame.extend_from_slice(&0x184d_2a50u32.to_le_bytes());
        frame.extend_from_slice(&(fill.len() as u32).to_le_bytes());
        frame.extend_from_slice(fill);
        frame
    }

    /// An archive whose first and last 64 KiB never reach the inner frame, so only a hash of
    /// every compressed byte can tell two payloads apart (REVIEW-r20 R20-3). The inner frame
    /// sits in a fixed-size slot, padded with a skippable frame, so both archives have the
    /// same total size.
    fn sandwiched(payload: &[u8; 8192]) -> Vec<u8> {
        let inner = zstd::bulk::compress(payload, 1).unwrap();
        assert!(inner.len() + 8 <= 8192, "inner frame fits its slot");
        let pad = 8192 - inner.len() - 8;
        let mut archive = skippable(&vec![0u8; 70_000]);
        archive.extend_from_slice(&inner);
        archive.extend_from_slice(&skippable(&vec![0u8; pad]));
        archive.extend_from_slice(&skippable(&vec![0u8; 70_000]));
        archive
    }

    #[test]
    fn an_interior_rewrite_with_the_same_size_and_mtime_redecodes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let archive_a = sandwiched(&[b'a'; 8192]);
        let archive_b = sandwiched(&[b'b'; 8192]);
        assert_eq!(archive_a.len(), archive_b.len());
        assert_eq!(&archive_a[..65_536], &archive_b[..65_536], "same head edge");
        assert_eq!(
            &archive_a[archive_a.len() - 65_536..],
            &archive_b[archive_b.len() - 65_536..],
            "same tail edge"
        );
        fs::write(&path, &archive_a).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        assert_eq!(open_first(&mut cache, &path).0, b'a');
        let prepared = saved_identity(&cache);
        assert_eq!(open_first(&mut cache, &path).0, b'a');
        assert_eq!(saved_identity(&cache), prepared, "unchanged file reuses");
        let signature_a = saved_signature(&cache);

        let stamp = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, &archive_b).unwrap();
        restore_mtime(&path, stamp);
        assert_eq!(fs::metadata(&path).unwrap().len(), archive_a.len() as u64);
        let rebuilt = open_first(&mut cache, &path);
        assert_eq!(rebuilt.0, b'b', "the copy must not serve the old decoded bytes");
        assert_ne!(
            saved_signature(&cache),
            signature_a,
            "a changed archive is decoded again"
        );
    }

    #[test]
    fn an_incomplete_decompression_leaves_no_seekable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let compressed = zstd::bulk::compress(&[b'a'; 8192], 1).unwrap();
        fs::write(&path, &compressed[..compressed.len() - 1]).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(cache.open(&mut source, &path, KEY, far(), None).0.is_none());
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }

    #[test]
    fn a_corrupt_archive_leaves_no_seekable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        fs::write(&path, b"not a zstd archive at all, just damaged bytes").unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(cache.open(&mut source, &path, KEY, far(), None).0.is_none());
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }

    #[test]
    fn a_half_truncated_archive_leaves_no_seekable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let payload: Vec<u8> = (0..65_536u32).map(|i| (i.wrapping_mul(31) % 251) as u8).collect();
        let compressed = zstd::bulk::compress(&payload, 1).unwrap();
        fs::write(&path, &compressed[..compressed.len() / 2]).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(
            cache.open(&mut source, &path, KEY, far(), None).0.is_none(),
            "a copy decoded from half an archive must never be served as complete"
        );
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }

    /// REVIEW-aac-agent16 Medium 2: the whole-archive hash stops at its deadline between
    /// chunks instead of reading a huge source to the end.
    #[test]
    fn a_hash_past_its_deadline_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        fs::write(&path, vec![0u8; 1 << 20]).unwrap();
        let mut source = fsx::open_regular(&path).unwrap();
        let error = hash_whole(&mut source, 1 << 20, Instant::now()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(
            source.stream_position().unwrap(),
            0,
            "no chunk is read past the deadline"
        );
    }

    /// REVIEW-aac-agent16 Medium 2 witness at the reviewer's scale: a valid 1 GiB
    /// skippable frame behind a small session must not stall the cache. Either the copy
    /// is prepared inside the allowance or the cache gives up and the caller streams.
    /// Ignored by default: it writes a 1 GiB archive.
    #[test]
    #[ignore = "writes a 1 GiB archive; run explicitly"]
    fn a_giant_skippable_tail_never_stalls_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let mut file = fs::File::create(&path).unwrap();
        file.write_all(&zstd::bulk::compress(&[b'a'; 8192], 1).unwrap())
            .unwrap();
        file.write_all(&0x184d_2a50u32.to_le_bytes()).unwrap();
        file.write_all(&(1u32 << 30).to_le_bytes()).unwrap();
        let zeros = [0u8; 1 << 20];
        for _ in 0..1024 {
            file.write_all(&zeros).unwrap();
        }
        drop(file);

        let mut cache = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        let start = Instant::now();
        let (copy, spent) = cache.open(&mut source, &path, KEY, far(), None);
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(5),
            "the cache must stop at its allowance, took {elapsed:?}"
        );
        assert!(
            spent <= ALLOWANCE + Duration::from_secs(1),
            "spent is charged to the allowance: {spent:?}"
        );
        if let Some(Copy { mut file, len, .. }) = copy {
            assert_eq!(len, 8192);
            let mut first = [0];
            file.read_exact(&mut first).unwrap();
            assert_eq!(first[0], b'a');
        }
    }

    /// REVIEW-aac-codex-decoded Finding 2: with no scan time left the cache is skipped
    /// outright, even with a valid saved copy and a full allowance.
    #[test]
    fn no_scan_time_left_serves_no_saved_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        fs::write(&path, zstd::bulk::compress(&[b'a'; 8192], 1).unwrap()).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        assert_eq!(open_first(&mut cache, &path).0, b'a', "copy prepared");

        let mut fresh = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        let (copy, spent) = fresh.open(&mut source, &path, KEY, Instant::now(), None);
        assert!(copy.is_none(), "no scan time left: stream instead");
        assert_eq!(spent, Duration::ZERO);
    }

    /// REVIEW-aac-agent16 Medium 2: validating a saved copy hashes every compressed byte,
    /// so with the per-scan allowance spent the cache must not even hash — the caller
    /// streams instead.
    #[test]
    fn an_exhausted_allowance_serves_no_saved_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        fs::write(&path, zstd::bulk::compress(&[b'a'; 8192], 1).unwrap()).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        assert_eq!(open_first(&mut cache, &path).0, b'a', "copy prepared");

        let mut spent_cache = Cache::beside(&dir.path().join("scan"));
        spent_cache.remaining = Duration::ZERO;
        let mut source = fsx::open_regular(&path).unwrap();
        let (copy, spent) = spent_cache.open(&mut source, &path, KEY, far(), None);
        assert!(copy.is_none(), "past the allowance the caller falls back to streaming");
        assert_eq!(spent, Duration::ZERO);
    }

    #[test]
    fn an_exhausted_allowance_prepares_no_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        fs::write(&path, zstd::bulk::compress(&[b'a'; 8192], 1).unwrap()).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        cache.remaining = Duration::ZERO;
        let mut source = fsx::open_regular(&path).unwrap();
        let (copy, spent) = cache.open(&mut source, &path, KEY, far(), None);
        assert!(copy.is_none(), "the per-scan allowance is spent");
        assert_eq!(spent, Duration::ZERO);
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }

    /// REVIEW-aac-codex-decoded-3: a timed-out cold preparation records a negative-cache
    /// marker so subsequent scans at the same or shorter budget skip preparation immediately,
    /// while a larger budget or a changed archive retries cleanly.
    #[test]
    fn timed_out_preparation_sets_negative_cache_and_larger_budget_retries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let payload: Vec<u8> = (0..1_048_576u32).map(|i| (i.wrapping_mul(31) % 251) as u8).collect();
        fs::write(&path, zstd::bulk::compress(&payload, 1).unwrap()).unwrap();
        let index = dir.path().join("scan");

        // Tiny budget (1 ns) forces preparation timeout and writes `{KEY}.skip`.
        let mut tiny = Cache::beside(&index);
        tiny.remaining = Duration::from_nanos(1);
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(tiny.open(&mut source, &path, KEY, far(), None).0.is_none());
        let skip_marker = tiny.root.join(format!("{KEY}.skip"));
        assert!(skip_marker.is_file(), "negative-cache marker written on timeout");

        // Same tiny budget (<= failed_budget_ms + slack) returns immediately without building.
        let mut same_budget = Cache::beside(&index);
        same_budget.remaining = Duration::from_millis(10);
        let mut source = fsx::open_regular(&path).unwrap();
        let (copy, spent) = same_budget.open(&mut source, &path, KEY, far(), None);
        assert!(copy.is_none(), "negative cache suppresses doomed retry");
        assert!(spent < Duration::from_millis(100));

        // Larger budget retries, prepares the copy, and clears the marker.
        let mut full = Cache::beside(&index);
        let mut source = fsx::open_regular(&path).unwrap();
        let (copy, _) = full.open(&mut source, &path, KEY, far(), Some(4096));
        let copy = copy.expect("larger budget prepares copy");
        assert_eq!(copy.len as usize, payload.len());
        let captured = copy.prefix_at_skip.expect("prefix captured during preparation");
        let mut expected = DualXxh64::new();
        expected.update(&payload[..4096]);
        assert_eq!(captured.finish_hex(), expected.finish_hex());
        assert!(!skip_marker.exists(), "marker cleared once copy is published");
    }

    #[test]
    fn a_full_budget_timeout_expires_without_another_archive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let payload = b"a complete archived reading";
        fs::write(&path, zstd::bulk::compress(payload, 1).unwrap()).unwrap();
        let index = dir.path().join("scan");
        let mut cache = Cache::beside(&index);
        decoded_files::directory(&cache.root).unwrap();
        let mut source = fsx::open_regular(&path).unwrap();
        let marker = cache.root.join(format!("{KEY}.skip"));
        let parts = source_parts(&mut source).unwrap();
        writeln!(
            decoded_files::create(&marker).unwrap(),
            "v1:{}:{}:{}:{}:{}",
            parts.dev,
            parts.ino,
            parts.len,
            parts.mtime_ns,
            ALLOWANCE.as_millis()
        )
        .unwrap();
        assert!(cache.open(&mut source, &path, KEY, far(), None).0.is_none());
        File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(601))
            .unwrap();

        let mut cache = Cache::beside(&index);
        let mut copy = cache
            .open(&mut source, &path, KEY, far(), None)
            .0
            .expect("the same log retries once its marker expires");
        let mut read = Vec::new();
        copy.file.read_to_end(&mut read).unwrap();
        assert_eq!(&read, payload);
        assert!(!marker.exists());
    }

    #[test]
    fn concurrent_preparations_never_serve_a_torn_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let payload: Vec<u8> = (0..262_144u32).map(|i| (i.wrapping_mul(31) % 251) as u8).collect();
        fs::write(&path, zstd::bulk::compress(&payload, 1).unwrap()).unwrap();
        let index = dir.path().join("scan");
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                let index = index.clone();
                std::thread::spawn(move || {
                    let mut cache = Cache::beside(&index);
                    let mut source = fsx::open_regular(&path).unwrap();
                    cache
                        .open(&mut source, &path, KEY, far(), None)
                        .0
                        .map(|Copy { mut file, len, .. }| {
                            let mut all = Vec::new();
                            file.read_to_end(&mut all).unwrap();
                            (len, all)
                        })
                })
            })
            .collect();
        let mut served = 0;
        for handle in handles {
            // Losing a publication race may honestly serve nothing (the caller then streams);
            // a served copy must always be the whole decoded archive, never torn bytes.
            if let Some((len, all)) = handle.join().unwrap() {
                served += 1;
                assert_eq!(len as usize, payload.len());
                assert_eq!(all, payload);
            }
        }
        assert!(served >= 1, "at least one scan prepares a copy");
        let copies = fs::read_dir(index.with_file_name("analytics-scan-index-v1-decoded"))
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "bin")
            })
            .count();
        assert_eq!(copies, 1, "one saved copy for the one archive key");
    }

    #[test]
    fn archives_over_the_decoded_cap_skip_preparation_until_the_archive_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let index = dir.path().join("scan");
        let mut cache = Cache::beside(&index);
        let single = zstd::bulk::compress(&[b'a'; 8192], 1).unwrap();
        let frame = zstd::bulk::compress(&[b'b'; 4096], 1).unwrap();
        // Exercise both the advertised size and the decoded count across multiple frames.
        for (compressed, byte) in [(single, b'a'), ([&frame[..], &frame[..]].concat(), b'b')] {
            fs::write(&path, compressed).unwrap();
            let mut source = fsx::open_regular(&path).unwrap();
            cache.max_decoded = 4096;
            assert!(cache.open(&mut source, &path, KEY, far(), None).0.is_none());
            assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 1);
            let marker = cache.root.join(format!("{KEY}.skip"));
            assert!(marker.is_file(), "oversized archives leave a skip marker");
            // Give the retry a fresh budget and room. The file position witnesses that the
            // cache leaves the source alone, while the normal stream can decode both frames.
            cache = Cache::beside(&index);
            source.rewind().unwrap();
            assert!(cache.open(&mut source, &path, KEY, far(), None).0.is_none());
            assert_eq!(source.stream_position().unwrap(), 0);
            assert_eq!(zstd::stream::decode_all(source).unwrap(), vec![byte; 8192]);
        }
        fs::write(&path, frame).unwrap();
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(cache.open(&mut source, &path, KEY, far(), None).0.is_some());
        assert!(!cache.root.join(format!("{KEY}.skip")).exists());
    }
}
