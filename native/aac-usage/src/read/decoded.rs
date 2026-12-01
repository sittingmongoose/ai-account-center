//! Private, bounded seekable copies of partially read Codex archives. A zstd frame cannot be
//! entered at a decoded offset. Preparing the complete file once makes later resumes seekable.

use crate::fsx::decoded_files;
use crate::{fsx, util};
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
        }
    }

    /// The time spent preparing a copy belongs to a separate per-scan allowance. The returned
    /// reader is positioned at the first decoded byte, past the cache file's header.
    pub(crate) fn open(&mut self, source: &mut File, path: &Path, key: &str) -> (Option<Copy>, Duration) {
        let mut spent = Duration::ZERO;
        let copy = (|| {
            decoded_files::directory(&self.root).ok()?;
            if !valid_key(key) {
                return None;
            }
            let saved = self.root.join(format!("{key}.bin"));
            let fingerprint = match fingerprint(source, path) {
                Ok(fingerprint) => fingerprint,
                Err(_) => {
                    let _ = decoded_files::remove(&saved);
                    return None;
                }
            };
            if let Ok(copy) = open_copy(&saved, &fingerprint) {
                return Some(copy);
            }
            let _ = decoded_files::remove(&saved);
            if self.remaining.is_zero() {
                return None;
            }
            let start = Instant::now();
            let copy = self
                .make_room()
                .and_then(|()| self.prepare(source, path, &saved, &fingerprint, start + self.remaining));
            let elapsed = start.elapsed();
            spent = elapsed;
            self.remaining = self.remaining.saturating_sub(elapsed);
            copy.ok()
        })();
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
        signature: &str,
        deadline: Instant,
    ) -> io::Result<Copy> {
        source.seek(SeekFrom::Start(0))?;
        let mut header = [0; 18];
        let read = source.read(&mut header)?;
        if zstd::zstd_safe::get_frame_content_size(&header[..read])
            .ok()
            .flatten()
            .is_some_and(|len| len > MAX_DECODED)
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
            let mut decoder = zstd::stream::read::Decoder::new(&mut *source)?;
            decoder.window_log_max(28)?;
            output.write_all(MAGIC)?;
            output.write_all(signature.as_bytes())?;
            output.write_all(&0u64.to_le_bytes())?;
            let mut decoded = 0;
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
                if decoded > MAX_DECODED {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "archive exceeds cache bound",
                    ));
                }
                output.write_all(&buffer[..read])?;
            }
            drop(decoder);
            if fingerprint(source, path)? != signature {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "archive changed during preparation",
                ));
            }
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

fn fingerprint(source: &mut File, path: &Path) -> io::Result<String> {
    let meta = source.metadata()?;
    let (dev, ino) = fsx::opened_identity(source, &meta).ok_or_else(|| io::Error::other("missing archive identity"))?;
    let (prefix, tail) = util::hash_file_edges(source, meta.len(), 65_536)?;
    let after = source.metadata()?;
    if meta.len() != after.len()
        || util::mtime_ns(&meta) != util::mtime_ns(&after)
        || fsx::identity(path) != Some((dev, ino))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive changed while fingerprinting",
        ));
    }
    Ok(util::sha256_hex(
        format!("{dev}:{ino}:{}:{}:{prefix}:{tail}", meta.len(), util::mtime_ns(&meta)).as_bytes(),
    ))
}

fn open_copy(path: &Path, fingerprint: &str) -> io::Result<Copy> {
    let mut file = decoded_files::open(path)?;
    let mut header = [0; HEADER as usize];
    file.read_exact(&mut header)?;
    let len = u64::from_le_bytes(header[72..].try_into().expect("decoded length field"));
    if &header[..8] != MAGIC
        || &header[8..72] != fingerprint.as_bytes()
        || len > MAX_DECODED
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
mod tests {
    use super::*;
    const KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    #[test]
    fn a_complete_copy_is_reused_and_a_changed_prefix_invalidates_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let compressed_a = zstd::bulk::compress(&[b'a'; 8192], 1).unwrap();
        let compressed_b = zstd::bulk::compress(&[b'b'; 8192], 1).unwrap();
        assert_eq!(compressed_a.len(), compressed_b.len());
        fs::write(&path, compressed_a).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        let open = |cache: &mut Cache| {
            let mut source = fsx::open_regular(&path).unwrap();
            let (copy, spent) = cache.open(&mut source, &path, KEY);
            let Copy { mut file, len } = copy.expect("whole decoded copy");
            assert_eq!(len, 8192);
            let mut first = [0];
            file.read_exact(&mut first).unwrap();
            (first[0], spent)
        };
        assert_ne!(open(&mut cache).1, Duration::ZERO);
        assert_eq!(open(&mut cache), (b'a', Duration::ZERO));

        let stem = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, compressed_b).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(stem)
            .unwrap();
        let rebuilt = open(&mut cache);
        assert_eq!(rebuilt.0, b'b');
        assert_ne!(rebuilt.1, Duration::ZERO);
    }

    #[test]
    fn an_incomplete_decompression_leaves_no_seekable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl.zst");
        let compressed = zstd::bulk::compress(&[b'a'; 8192], 1).unwrap();
        fs::write(&path, &compressed[..compressed.len() - 1]).unwrap();
        let mut cache = Cache::beside(&dir.path().join("scan"));
        let mut source = fsx::open_regular(&path).unwrap();
        assert!(cache.open(&mut source, &path, KEY).0.is_none());
        assert_eq!(fs::read_dir(&cache.root).unwrap().count(), 0);
    }
}
