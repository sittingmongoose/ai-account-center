//! Private, bounded seekable copies of partially read Codex archives. A zstd frame cannot be
//! entered at a decoded offset. Preparing the complete file once makes later resumes seekable.

use crate::fsx::decoded_files;
use crate::{fsx, util};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAGIC: &[u8; 8] = b"AACZST01";
pub(super) const HEADER: u64 = 8 + 64 + 8;
const MAX_DECODED: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 8;
const ALLOWANCE: Duration = Duration::from_secs(1);
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Cache {
    root: PathBuf,
    remaining: Duration,
    max_decoded: u64,
}

pub(crate) struct Copy {
    pub file: File,
    pub len: u64,
}

impl Cache {
    pub(crate) fn beside(index: &Path) -> Self {
        Self {
            root: index.with_file_name("analytics-scan-index-v1-decoded"),
            remaining: ALLOWANCE,
            max_decoded: MAX_DECODED,
        }
    }

    /// Cache work is bounded by both clocks: validating a saved copy and preparing a new
    /// one both hash compressed bytes, so each pass stops at the earlier of the per-scan
    /// allowance and half the scan time left before `scan_deadline`, and its elapsed time
    /// is charged to the allowance (never added back to the scan deadline). Past that
    /// cap the caller streams with the rest of its budget. The returned reader is
    /// positioned at the first decoded byte, past the cache header.
    pub(crate) fn open(
        &mut self,
        source: &mut File,
        path: &Path,
        key: &str,
        scan_deadline: Instant,
    ) -> (Option<Copy>, Duration) {
        if !valid_key(key) || decoded_files::directory(&self.root).is_err() {
            return (None, Duration::ZERO);
        }
        let start = Instant::now();
        let budget = self.remaining.min(scan_deadline.saturating_duration_since(start) / 2);
        if budget.is_zero() {
            return (None, Duration::ZERO);
        }
        let deadline = start + budget;
        let saved = self.root.join(format!("{key}.bin"));
        let copy = (|| {
            // A saved copy can only be judged against a fresh whole-archive fingerprint.
            // A cold miss skips that pass: preparation hashes the bytes it consumes.
            let mut known = None;
            if fs::symlink_metadata(&saved).is_ok_and(|meta| meta.is_file()) {
                match fingerprint(source, path, deadline) {
                    Ok(fingerprint) => {
                        if let Ok(copy) = open_copy(&saved, &fingerprint, self.max_decoded) {
                            return Some(copy);
                        }
                        let _ = decoded_files::remove(&saved);
                        known = Some(fingerprint);
                    }
                    Err(error) if error.kind() == io::ErrorKind::TimedOut => return None,
                    Err(_) => {
                        let _ = decoded_files::remove(&saved);
                        return None;
                    }
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            self.make_room().ok()?;
            self.prepare(source, path, &saved, known.as_deref(), deadline).ok()
        })();
        let spent = start.elapsed();
        self.remaining = self.remaining.saturating_sub(spent);
        (copy, spent)
    }

    /// Keep the newest complete copies. The cache is private and filenames are scoped to this
    /// module, so an old abandoned preparation can be safely removed at the same time.
    fn make_room(&self) -> io::Result<()> {
        let mut complete = Vec::new();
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
        Ok(())
    }

    fn prepare(
        &self,
        source: &mut File,
        path: &Path,
        saved: &Path,
        signature: Option<&str>,
        deadline: Instant,
    ) -> io::Result<Copy> {
        let parts = source_parts(source)?;
        source.seek(SeekFrom::Start(0))?;
        let mut header = [0; 18];
        let read = source.read(&mut header)?;
        if zstd::zstd_safe::get_frame_content_size(&header[..read])
            .ok()
            .flatten()
            .is_some_and(|len| len > self.max_decoded)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "archive exceeds cache bound",
            ));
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
            let mut decoded = 0;
            // One pass over the compressed bytes: the decoder's reader hashes and counts
            // every byte it pulls, still under the preparation deadline, so the published
            // fingerprint covers the exact source that was decoded (no second hash pass).
            let content = {
                let mut hashing = HashReader {
                    inner: &mut *source,
                    digest: Sha256::new(),
                    bytes: 0,
                    deadline,
                };
                let mut decoder = zstd::stream::read::Decoder::new(&mut hashing)?;
                decoder.window_log_max(28)?;
                let mut buffer = vec![0; 64 * 1024];
                loop {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "archive preparation deadline"));
                    }
                    let read = decoder.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    decoded += read as u64;
                    if decoded > self.max_decoded {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "archive exceeds cache bound",
                        ));
                    }
                    output.write_all(&buffer[..read])?;
                }
                drop(decoder);
                if hashing.bytes != parts.len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "archive changed during preparation",
                    ));
                }
                hex_digest(&hashing.digest.finalize())
            };
            check_source_parts(source, path, &parts)?;
            let fingerprint = fingerprint_parts(&parts, &content);
            if signature.is_some_and(|known| known != fingerprint) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "archive changed during preparation",
                ));
            }
            output.seek(SeekFrom::Start(8))?;
            output.write_all(fingerprint.as_bytes())?;
            output.seek(SeekFrom::Start(HEADER - 8))?;
            output.write_all(&decoded.to_le_bytes())?;
            output.sync_data()?;
            output.seek(SeekFrom::Start(HEADER))?;
            decoded_files::publish(&temp, saved)?;
            Ok(decoded)
        })();
        match result {
            Ok(len) => Ok(Copy { file: output, len }),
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

fn hex_digest(digest: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// Hashes and counts every byte the decoder pulls, refusing to read past the deadline.
struct HashReader<'a> {
    inner: &'a mut File,
    digest: Sha256,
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

/// SHA-256 of every compressed byte of the already-open file, stopping at the deadline
/// between chunks. A copy is reused only for the exact archive it was decoded from: an
/// in-place rewrite that keeps the size and mtime (and so slips past an edge sample,
/// REVIEW-r20 R20-3) still changes this digest.
fn hash_whole(source: &mut File, size: u64, deadline: Instant) -> io::Result<String> {
    source.seek(SeekFrom::Start(0))?;
    let mut digest = Sha256::new();
    let mut left = size;
    let mut buffer = [0u8; 64 * 1024];
    while left > 0 {
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "archive hash deadline"));
        }
        let take = left.min(buffer.len() as u64) as usize;
        source.read_exact(&mut buffer[..take])?;
        digest.update(&buffer[..take]);
        left -= take as u64;
    }
    Ok(hex_digest(&digest.finalize()))
}

fn fingerprint(source: &mut File, path: &Path, deadline: Instant) -> io::Result<String> {
    let parts = source_parts(source)?;
    let content = hash_whole(source, parts.len, deadline)?;
    check_source_parts(source, path, &parts)?;
    Ok(fingerprint_parts(&parts, &content))
}

fn open_copy(path: &Path, fingerprint: &str, max_decoded: u64) -> io::Result<Copy> {
    let mut file = decoded_files::open(path)?;
    let mut header = [0; HEADER as usize];
    file.read_exact(&mut header)?;
    let len = u64::from_le_bytes(header[72..].try_into().expect("decoded length field"));
    if &header[..8] != MAGIC
        || &header[8..72] != fingerprint.as_bytes()
        || len > max_decoded
        || file.metadata()?.len() != HEADER + len
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid decoded cache entry",
        ));
    }
    Ok(Copy { file, len })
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
        let (copy, spent) = cache.open(&mut source, path, KEY, far());
        let Copy { mut file, len } = copy.expect("whole decoded copy");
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
        assert!(cache.open(&mut source, &path, KEY, far()).0.is_none());
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }

    #[test]
    fn a_corrupt_archive_leaves_no_seekable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        fs::write(&path, b"not a zstd archive at all, just damaged bytes").unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(cache.open(&mut source, &path, KEY, far()).0.is_none());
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
            cache.open(&mut source, &path, KEY, far()).0.is_none(),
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
        let (copy, spent) = cache.open(&mut source, &path, KEY, far());
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(5),
            "the cache must stop at its allowance, took {elapsed:?}"
        );
        assert!(
            spent <= ALLOWANCE + Duration::from_secs(1),
            "spent is charged to the allowance: {spent:?}"
        );
        if let Some(Copy { mut file, len }) = copy {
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
        let (copy, spent) = fresh.open(&mut source, &path, KEY, Instant::now());
        assert!(copy.is_none(), "no scan time left: stream instead");
        assert_eq!(spent, Duration::ZERO);
    }

    /// REVIEW-aac-agent16 Medium 2: validating a saved copy hashes every compressed byte,
    /// so with the per-scan allowance spent the cache must not even hash — the caller
    /// streams instead. (Today the initial hash runs before the allowance starts.)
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
        let (copy, spent) = spent_cache.open(&mut source, &path, KEY, far());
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
        let (copy, spent) = cache.open(&mut source, &path, KEY, far());
        assert!(copy.is_none(), "the per-scan allowance is spent");
        assert_eq!(spent, Duration::ZERO);
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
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
                        .open(&mut source, &path, KEY, far())
                        .0
                        .map(|Copy { mut file, len }| {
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
    fn an_archive_over_the_decoded_cap_leaves_no_seekable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let compressed = zstd::bulk::compress(&[b'a'; 8192], 1).unwrap();
        fs::write(&path, compressed).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        cache.max_decoded = 4096;
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(cache.open(&mut source, &path, KEY, far()).0.is_none());
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }
}
