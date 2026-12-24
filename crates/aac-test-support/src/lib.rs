mod clock;
pub use clock::{DrivenClock, Heartbeat};

use std::path::PathBuf;
#[cfg(unix)]
use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

pub fn temp_root_without_links() -> PathBuf {
    let given = std::env::temp_dir();
    #[cfg(unix)]
    let given = std::fs::canonicalize(given).expect("the temporary folder exists");
    given
}

#[cfg(unix)]
pub fn write_executable(
    path: impl AsRef<Path>,
    body: impl AsRef<[u8]>,
    mode: u32,
) -> io::Result<()> {
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            include_str!("../../../tests/support/write-executable.sh"),
            "write-executable",
        ])
        .arg(path.as_ref())
        .arg(format!("{mode:o}"))
        .stdin(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .expect("piped fixture input")
        .write_all(body.as_ref());
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "executable fixture writer exited with {status}"
        )));
    }
    written
}

#[cfg(target_os = "linux")]
pub fn gated_read_shim(folder: &Path) -> io::Result<PathBuf> {
    let shim = folder.join("gated-read.so");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gated-read.c");
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&shim)
        .arg(&source)
        .arg("-ldl")
        .status()?;
    if !built.success() {
        return Err(io::Error::other("the gated-read shim needs a C compiler"));
    }
    Ok(shim)
}

pub fn process_is_gone(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some(rest) = stat.rsplit(')').next()
    {
        let state = rest.trim_start().chars().next();
        if matches!(state, Some('Z' | 'X')) {
            return true;
        }
    }
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else {
            return true;
        };
        #[allow(unsafe_code)]
        let alive = unsafe { libc::kill(pid, 0) == 0 };
        !alive
    }
    #[cfg(windows)]
    {
        windows_alive::pid_alive(pid) == Some(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

pub fn wait_until_gone(pid: u32, budget: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + budget;
    loop {
        if process_is_gone(pid) {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::yield_now();
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows_alive {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };

    pub(super) fn pid_alive(pid: u32) -> Option<bool> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return Some(false);
        }
        let mut status = 0u32;
        let running = unsafe { GetExitCodeProcess(handle, &mut status) } != 0 && status == 259;
        unsafe { CloseHandle(handle) };
        Some(running)
    }
}
