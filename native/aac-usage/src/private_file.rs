use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(crate) const TEMP_SUFFIX: &str = ".next";

pub(crate) struct Writer(pub(crate) Vec<u8>);

impl Writer {
    pub(crate) fn u8(&mut self, value: u8) {
        self.0.push(value);
    }
    pub(crate) fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    pub(crate) fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    pub(crate) fn f64(&mut self, value: f64) {
        self.0.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    pub(crate) fn str(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.0.extend_from_slice(value.as_bytes());
    }
    pub(crate) fn varint(&mut self, mut value: u64) {
        while value >= 0x80 {
            self.0.push((value as u8) | 0x80);
            value >>= 7;
        }
        self.0.push(value as u8);
    }
    pub(crate) fn sealed(mut self) -> Vec<u8> {
        let sum = Sha256::digest(&self.0);
        self.0.extend_from_slice(&sum);
        self.0.shrink_to_fit();
        self.0
    }
}

pub(crate) struct Reader<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.data.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }
    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
    }
    pub(crate) fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .map(|b| u64::from_le_bytes(b.try_into().expect("eight bytes")))
    }
    pub(crate) fn f64(&mut self) -> Option<f64> {
        self.u64().map(f64::from_bits)
    }
    pub(crate) fn str(&mut self) -> Option<&'a str> {
        let len = self.u32()? as usize;
        std::str::from_utf8(self.take(len)?).ok()
    }
    pub(crate) fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            let part = u64::from(byte & 0x7f);
            if shift == 63 && part > 1 {
                return None;
            }
            value |= part << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
    pub(crate) fn count(&mut self, min_item: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.checked_mul(min_item)? <= self.data.len() - self.at).then_some(n)
    }
}

pub(crate) fn unsealed(bytes: &[u8], magic: &[u8; 8]) -> Option<usize> {
    let body = bytes.len().checked_sub(32)?;
    if body < magic.len() || &bytes[..magic.len()] != magic {
        return None;
    }
    (Sha256::digest(&bytes[..body]).as_slice() == &bytes[body..]).then_some(body)
}

pub(crate) fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    if fs::symlink_metadata(path).ok()?.file_type().is_symlink() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(cap + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

pub(crate) fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options
}

pub(crate) fn write_temp(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let temp = dir.join(format!("{name}{TEMP_SUFFIX}"));
    let written = private_options().open(&temp).and_then(|mut file| {
        file.set_len(0)?;
        file.write_all(bytes)
    });
    match written {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

pub(crate) fn write_replacing(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let temp = write_temp(dir, name, bytes)?;
    fs::rename(temp, dir.join(name))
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
mod tests {
    use super::*;
    use std::io::{BufRead, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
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
