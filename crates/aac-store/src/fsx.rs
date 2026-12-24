use crate::error::Result;
use crate::fail;
use crate::gate::Ask;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const STEP_BYTES: u64 = 8 << 20;
static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn refused_by_system(error: &std::io::Error) -> bool {
    error.raw_os_error().is_some()
}

pub fn real_dir_exists(path: &Path) -> Result<bool> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(false);
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        fail!("unsafe_path", "{} is not a private folder", path.display());
    }
    Ok(true)
}

pub fn private_dir(path: &Path) -> Result<()> {
    if !real_dir_exists(path)? {
        fs::create_dir_all(path)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub fn open_private(path: &Path, create: bool) -> Result<File> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        fail!("unsafe_path", "{} is not a regular file", path.display());
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

#[cfg(windows)]
pub fn change_time(path: &Path) -> Option<i64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileBasicInfo,
        GetFileInformationByHandleEx,
    };
    let file = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
        .ok()?;
    let mut info = std::mem::MaybeUninit::<FILE_BASIC_INFO>::uninit();
    let read = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if read == 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    (info.ChangeTime > 0).then_some(info.ChangeTime)
}

pub fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

pub fn temp_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!(".{name}.tmp-{}-{n}", std::process::id()))
}

pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    let temp = temp_path(target);
    let result = (|| -> Result<()> {
        let mut file = open_private(&temp, true)?;
        file.set_len(0)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, target)?;
        if let Some(parent) = target.parent() {
            sync_dir(parent)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn copy_atomic(source: &Path, target: &Path) -> Result<()> {
    copy_atomic_while(source, target, &|| Ok(()))
}

pub fn copy_atomic_while(source: &Path, target: &Path, ask: Ask<'_>) -> Result<()> {
    let temp = temp_path(target);
    let result = (|| -> Result<()> {
        let mut input = File::open(source)?;
        let mut output = open_private(&temp, true)?;
        output.set_len(0)?;
        loop {
            ask()?;
            if std::io::copy(&mut (&mut input).take(STEP_BYTES), &mut output)? < STEP_BYTES {
                break;
            }
            output.sync_data()?;
        }
        ask()?;
        output.sync_all()?;
        drop(output);
        fs::rename(&temp, target)?;
        if let Some(parent) = target.parent() {
            sync_dir(parent)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn remove_temporaries(dir: &Path) -> Result<usize> {
    let mut removed = 0;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && name.contains(".tmp-") && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

pub fn same_dir(left: &Path, right: &Path) -> bool {
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    real(left) == real(right)
}

pub struct StoreLock {
    file: File,
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub fn lock_store(dir: &Path) -> Result<StoreLock> {
    let file = open_private(&dir.join("store.lock"), true)?;
    match file.try_lock() {
        Ok(()) => Ok(StoreLock { file }),
        Err(std::fs::TryLockError::WouldBlock) => {
            fail!("lock_held", "another process holds the store lock")
        }
        Err(std::fs::TryLockError::Error(e)) => fail!("lock_indeterminate", "{e}"),
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn sha256_file(path: &Path) -> Result<(String, u64)> {
    sha256_file_while(path, &|| Ok(()))
}

pub fn sha256_file_while(path: &Path, ask: Ask<'_>) -> Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let (mut total, mut next_step) = (0u64, 0);
    loop {
        if total >= next_step {
            ask()?;
            next_step = total + STEP_BYTES;
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    let mut out = String::with_capacity(64);
    for b in hasher.finalize().iter() {
        out.push_str(&format!("{b:02x}"));
    }
    Ok((out, total))
}

pub fn random_hex(bytes: usize) -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    let mut n = 0u64;
    while out.len() < bytes * 2 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        hasher.write_u32(std::process::id());
        hasher.write_u64(n);
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        out.push_str(&format!("{:016x}", hasher.finish()));
        n += 1;
    }
    out.truncate(bytes * 2);
    out
}
