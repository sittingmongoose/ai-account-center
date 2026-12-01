//! The built Windows agent must stop both levels of a host worker before leaving the request.
#![cfg(windows)]

use aac_core::Cause;
use aac_protocol::Event;
use serde_json::json;
use std::{
    fs, io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::{Instant, sleep, timeout},
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::SYNCHRONIZE,
    System::Threading::{OpenProcess, WaitForSingleObject},
};

#[derive(Clone, Copy)]
enum Finish {
    Cancel,
    Deadline,
    Complete,
}

struct Release(PathBuf);
impl Drop for Release {
    fn drop(&mut self) {
        let _ = fs::write(&self.0, b"");
    }
}

#[allow(unsafe_code)]
fn process_handle(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: OpenProcess takes a numeric pid. The fixture keeps this process alive until release.
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh owned process handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[allow(unsafe_code)]
fn wait(process: &OwnedHandle, ms: u32) -> u32 {
    // SAFETY: the caller holds a live SYNCHRONIZE handle throughout the wait.
    unsafe { WaitForSingleObject(process.as_raw_handle(), ms) }
}

async fn observe_workers(root: &Path) -> io::Result<Vec<OwnedHandle>> {
    let until = Instant::now() + Duration::from_secs(3);
    let ready = root.join("ready");
    let text = loop {
        match fs::read_to_string(&ready) {
            Ok(text) => break text,
            Err(error) if error.kind() == io::ErrorKind::NotFound && Instant::now() < until => {
                sleep(Duration::from_millis(10)).await;
            }
            Err(error) => return Err(error),
        }
    };
    text.lines()
        .map(|line| {
            let pid = line
                .parse()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            process_handle(pid)
        })
        .collect()
}

async fn exercise(finish: Finish) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let agent = dir.join("aac-agent.exe");
    fs::copy(env!("CARGO_BIN_EXE_aac-agent"), &agent)?;
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compiled = Command::new(rustc)
        .args(["--edition", "2024"])
        .arg("tests/fixtures/windows_claude_worker.rs")
        .arg("-o")
        .arg(dir.join("powershell.exe"))
        .status()?;
    assert!(compiled.success(), "build the scratch worker");

    // Select the recorder from the copied executable's directory and redirect every root the
    // session script uses, even if the real PowerShell is found instead of the recorder.
    let mut child = tokio::process::Command::new(&agent)
        .current_dir(dir)
        .env_clear()
        .env("PATH", dir)
        .env("APPDATA", dir)
        .env("LOCALAPPDATA", dir)
        .env("USERPROFILE", dir)
        .env("CCS_HOME", dir)
        .env("AAC_CLAUDE_WORKER_FIXTURE", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let release = Release(dir.join("release"));
    let mut input = child.stdin.take().expect("agent input");
    let mut output = BufReader::new(child.stdout.take().expect("agent output"));
    let request = json!({
        "protocol": 1, "verb": "claude-host", "id": "fixture",
        "deadlineMs": if matches!(finish, Finish::Deadline) { 4000 } else { 10000 },
        "args": {
            "host": "windows", "op": "session",
            "launcher": {
                "launcherName": "Claude fixture",
                "sshHost": "fixture",
                "profilePath": dir.join("Claude-fixture").to_string_lossy()
            }
        }
    });
    input.write_all(format!("{request}\n").as_bytes()).await?;
    let workers = observe_workers(dir).await?;
    assert_eq!(
        workers.len(),
        2,
        "the worker and its child both reported pids"
    );
    for worker in &workers {
        assert_eq!(wait(worker, 0), WAIT_TIMEOUT, "fixture worker is running");
    }

    match finish {
        Finish::Cancel => input.write_all(b"{\"cancel\":true}\n").await?,
        Finish::Deadline => {}
        Finish::Complete => fs::write(&release.0, b"")?,
    }
    let mut line = String::new();
    timeout(Duration::from_secs(6), output.read_line(&mut line)).await??;
    let status = timeout(Duration::from_secs(2), child.wait()).await??;
    // The liveness witness is measured before releasing a survivor. Release and wait before
    // asserting so a regression leaves neither fixture process running.
    let stopped = workers
        .iter()
        .all(|worker| wait(worker, 1000) == WAIT_OBJECT_0);
    drop(release);
    for worker in &workers {
        assert_eq!(wait(worker, 3000), WAIT_OBJECT_0, "fixture process drained");
    }
    assert!(
        stopped,
        "the host worker or its child survived the terminal reply"
    );

    let event: Event = serde_json::from_str(&line)?;
    match finish {
        Finish::Cancel | Finish::Deadline => {
            assert_eq!(status.code(), Some(1));
            let expected = if matches!(finish, Finish::Cancel) {
                Cause::Cancelled
            } else {
                Cause::Timeout
            };
            assert!(matches!(event, Event::Failure { failure, .. } if failure.cause == expected));
        }
        Finish::Complete => {
            assert!(status.success());
            assert!(
                matches!(event, Event::Result {value, ..} if value == json!({"signedIn":false}))
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_cancel_stops_the_windows_host_worker_and_its_child() {
    exercise(Finish::Cancel).await.expect("native cancel");
}

#[tokio::test]
async fn the_deadline_stops_the_windows_host_worker_and_its_child() {
    exercise(Finish::Deadline).await.expect("native deadline");
}

#[tokio::test]
async fn the_windows_host_worker_can_finish_normally() {
    exercise(Finish::Complete).await.expect("native success");
}
