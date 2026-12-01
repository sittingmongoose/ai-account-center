//! Private, bounded seekable copies of partially read Codex archives. A zstd frame cannot be
//! entered at a decoded offset. Preparing the complete file once makes later resumes seekable.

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
            private::directory(&self.root).ok()?;
            if !valid_key(key) {
                return None;
            }
            let saved = self.root.join(format!("{key}.bin"));
            let fingerprint = match fingerprint(source, path) {
                Ok(fingerprint) => fingerprint,
                Err(_) => {
                    let _ = fs::remove_file(&saved);
                    return None;
                }
            };
            if let Ok(copy) = open_copy(&saved, &fingerprint) {
                return Some(copy);
            }
            let _ = fs::remove_file(&saved);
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
                let _ = fs::remove_file(path);
            }
        }
        complete.sort_unstable();
        let remove = complete.len().saturating_sub(MAX_ENTRIES - 1);
        for (_, path) in complete.into_iter().take(remove) {
            match fs::remove_file(path) {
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
        let mut output = private::create(&temp)?;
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
            fs::rename(&temp, saved)?;
            Ok(decoded)
        })();
        match result {
            Ok(len) => Ok(Copy { file: output, len }),
            Err(error) => {
                drop(output);
                let _ = fs::remove_file(&temp);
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
    let mut file = private::open(path)?;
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

#[cfg(unix)]
mod private {
    use super::*;
    use std::fs::{DirBuilder, OpenOptions};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    pub(super) fn directory(path: &Path) -> io::Result<()> {
        match DirBuilder::new().mode(0o700).create(path) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            result => result?,
        }
        let meta = fs::symlink_metadata(path)?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.mode() & 0o777 != 0o700 || meta.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "decoded cache directory is not private",
            ));
        }
        Ok(())
    }

    pub(super) fn create(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
    }

    pub(super) fn open(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        // SAFETY: geteuid has no preconditions.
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
mod private {
    use super::*;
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
            // Protected DACL granting access only to the object's owner (OW). Each file receives
            // its own explicit descriptor, so a writable ancestor cannot supply inherited grants.
            let sddl: Vec<u16> = "D:P(A;;FA;;;OW)\0".encode_utf16().collect();
            let mut descriptor = null_mut();
            // SAFETY: the string is NUL terminated and the output pointer is valid.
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
                // SAFETY: both descriptors came from Win32 and the outputs point to locals.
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
            // SAFETY: the converter allocated this descriptor with LocalAlloc.
            unsafe {
                LocalFree(self.0.as_ptr());
            }
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        super::super::sqlite::verbatim(&util::path_text(path))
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

    pub(super) fn directory(path: &Path) -> io::Result<()> {
        let descriptor = Descriptor::owner_only()?;
        let name = wide(path);
        // SAFETY: name and attributes remain valid until the call returns.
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
        // SAFETY: aligned output buffer with the stated byte length.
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

    pub(super) fn create(path: &Path) -> io::Result<File> {
        let descriptor = Descriptor::owner_only()?;
        let name = wide(path);
        // SAFETY: name and attributes remain valid. A successful call transfers one owned handle.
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
        // SAFETY: the handle has not been closed or transferred.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    pub(super) fn open(path: &Path) -> io::Result<File> {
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
        // SAFETY: the handle is borrowed from the live file and the buffer is valid.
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
