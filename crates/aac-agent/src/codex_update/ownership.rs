//! Linux ownership proof for the one app-server process AAC launched.

use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::unix::AsyncFd;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct FileIdentity {
    device: u64,
    inode: u64,
}

impl FileIdentity {
    pub(super) fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LaunchRecord {
    pid: i32,
    start_ticks: u64,
    boot_id: String,
    pid_namespace: FileIdentity,
    executable: FileIdentity,
    home: PathBuf,
    launch_id: String,
}

impl LaunchRecord {
    pub(super) fn read(state: &Path, name: &str, home: &Path) -> Option<Self> {
        use aac_files::read::{Mode, Owner, Read, ReadPolicy, read};
        let policy = ReadPolicy::capped(16 * 1024)
            .owner(Owner::Mine)
            .mode(Mode::Private);
        let Read::Bytes(bytes, _) = read(&state.join(name), &policy) else {
            return None;
        };
        let record: Self = serde_json::from_slice(&bytes).ok()?;
        (record.home == home && record.pid > 0 && record.start_ticks > 0).then_some(record)
    }

    pub(super) fn write(&self, state: &Path, name: &str) -> io::Result<()> {
        crate::apps::updater::common::private_dir(state)?;
        aac_files::share::write_atomically(state, name, &serde_json::to_string(self)?, 0o600)
    }

    pub(super) fn pid(&self) -> i32 {
        self.pid
    }

    pub(super) fn uses_executable(&self, path: &Path) -> bool {
        FileIdentity::read(path).is_ok_and(|file| file == self.executable)
    }

    pub(super) fn start_ticks(&self) -> u64 {
        self.start_ticks
    }

    /// Capture only the PID supplied by the direct spawn or its own systemd service.
    pub(super) fn capture(
        pid: i32,
        executable: FileIdentity,
        home: &Path,
        launch_id: &str,
        unit: Option<&str>,
    ) -> io::Result<Self> {
        let proc_dir = proc_dir(pid)?;
        let proc_path = proc_path(&proc_dir);
        if let Some(unit) = unit {
            let cgroup = aac_files::kernel::read_text(&proc_path.join("cgroup"), 64 * 1024)?;
            if !cgroup.lines().any(|line| {
                line.split_once("::")
                    .or_else(|| line.split_once(":name=systemd:"))
                    .is_some_and(|(_, path)| path.split('/').next_back() == Some(unit))
            }) {
                return Err(io::Error::other("unexpected launch unit"));
            }
        }
        let record = Self::inspect(pid, home, launch_id, &proc_path)?;
        if record.executable != executable {
            return Err(io::Error::other("unexpected launch executable"));
        }
        Ok(record)
    }

    fn inspect(pid: i32, home: &Path, launch_id: &str, proc: &Path) -> io::Result<Self> {
        let stat = aac_files::kernel::read_text(&proc.join("stat"), 64 * 1024)?;
        let (_, fields) = stat
            .rsplit_once(") ")
            .ok_or_else(|| io::Error::other("missing process stat"))?;
        let mut fields = fields.split_ascii_whitespace();
        match fields.next() {
            Some("Z" | "X") => return Err(io::ErrorKind::NotFound.into()),
            None => return Err(io::Error::other("missing process state")),
            _ => {}
        }
        let start_ticks = fields
            .nth(18)
            .and_then(|ticks| ticks.parse().ok())
            .ok_or_else(|| io::Error::other("missing process start ticks"))?;
        let executable = FileIdentity::read(&proc.join("exe"))?;
        let pid_namespace = FileIdentity::read(&proc.join("ns/pid"))?;
        let boot_id =
            aac_files::kernel::read_text(Path::new("/proc/sys/kernel/random/boot_id"), 80)?;
        // Only consult the explicit value set by the launcher. Relative values and
        // implicit homes cannot prove they are the recorded launch.
        use io::Read as _;
        let mut environment = Vec::new();
        aac_files::kernel::open_held(&proc.join("environ"))?
            .take(1_048_577)
            .read_to_end(&mut environment)?;
        let exact = |key: &[u8], expected: &OsStr| {
            let mut values = environment
                .split(|byte| *byte == 0)
                .filter_map(|item| item.strip_prefix(key));
            values.next().map(OsStr::from_bytes) == Some(expected) && values.next().is_none()
        };
        if environment.len() > 1_048_576
            || !exact(b"CODEX_HOME=", home.as_os_str())
            || !exact(b"AAC_CODEX_HELPER_LAUNCH=", OsStr::new(launch_id))
        {
            return Err(io::Error::other("unexpected launch context"));
        }
        Ok(Self {
            pid,
            start_ticks,
            boot_id: boot_id.trim().into(),
            pid_namespace,
            executable,
            home: home.to_owned(),
            launch_id: launch_id.to_owned(),
        })
    }

    pub(super) fn matches(&self) -> bool {
        proc_dir(self.pid).is_ok_and(|dir| {
            Self::inspect(self.pid, &self.home, &self.launch_id, &proc_path(&dir))
                .is_ok_and(|live| live == *self)
        })
    }

    #[allow(unsafe_code)]
    pub(super) fn target(&self) -> io::Result<Option<SignalTarget<'_>>> {
        if !self.matches() {
            return Ok(None);
        }
        let pidfd = match pidfd_open(self.pid) {
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return Ok(None),
            result => result?,
        };
        // A PID can be recycled between inspection and pidfd_open. Recheck the
        // record after the kernel has bound the signal handle to this process.
        if !self.matches() {
            return Ok(None);
        }
        // SAFETY: the registration owns this valid FD. SignalTarget never
        // replaces or closes it while it is registered.
        let pidfd =
            unsafe { AsyncFd::register_with_interest(pidfd, tokio::io::Interest::READABLE) }?;
        Ok(Some(SignalTarget {
            record: self,
            pidfd,
        }))
    }
}

fn proc_dir(pid: i32) -> io::Result<File> {
    let dir = aac_files::kernel::open_held(Path::new(&format!("/proc/{pid}")))?;
    if dir.metadata()?.uid() != nix::unistd::getuid().as_raw() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn proc_path(dir: &File) -> PathBuf {
    // Holding the directory FD keeps all reads bound to one proc entry even
    // if the process exits and the kernel reuses its numeric PID.
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

#[allow(unsafe_code)]
fn pidfd_open(pid: i32) -> io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes scalar arguments and on success returns a new FD.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful syscall transferred ownership of this FD.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

pub(super) struct SignalTarget<'a> {
    record: &'a LaunchRecord,
    pidfd: AsyncFd<OwnedFd>,
}

impl SignalTarget<'_> {
    #[allow(unsafe_code)]
    pub(super) fn signal(&self, signal: libc::c_int) -> io::Result<()> {
        if !self.record.matches() {
            return Err(io::Error::other("launch identity changed"));
        }
        // SAFETY: the borrowed pidfd pins the kernel process. Null siginfo
        // requests normal signal delivery, and the flags argument is zero.
        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.pidfd.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0u32,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(error)
        }
    }

    pub(super) async fn exited(&self, timeout: Duration) -> io::Result<bool> {
        match tokio::time::timeout(timeout, self.pidfd.readable()).await {
            Ok(result) => result.map(|_| true),
            Err(_) => Ok(false),
        }
    }
}
