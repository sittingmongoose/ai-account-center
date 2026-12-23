#![allow(clippy::unwrap_used, clippy::expect_used)]
use crate::signin_session::process::{Command, ProcessEvent, spawn};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

struct KillGroupOnExit(AtomicU32);

impl KillGroupOnExit {
    fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    fn arm(&self, pid: u32) {
        self.0.store(pid, Ordering::SeqCst);
    }
}

impl Drop for KillGroupOnExit {
    fn drop(&mut self) {
        let pid = self.0.swap(0, Ordering::SeqCst);
        if let Ok(pid) = i32::try_from(pid)
            && pid > 0
        {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
}

#[tokio::test]
async fn a_stop_before_the_cli_has_its_session_reaches_the_cli_pid() {
    let dir = tempfile::tempdir().expect("relay fixture");
    std::fs::write(
        dir.path().join("sitecustomize.py"),
        concat!(
            "import os\n",
            "_original_killpg = os.killpg\n",
            "_calls = []\n",
            "def _killpg(group, signal):\n",
            "    if not _calls:\n",
            "        _calls.append(True)\n",
            "        raise ProcessLookupError\n",
            "    return _original_killpg(group, signal)\n",
            "os.killpg = _killpg\n",
        ),
    )
    .expect("startup fixture module");
    let mut env = BTreeMap::new();
    env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
    env.insert(
        "PYTHONPATH".into(),
        dir.path().to_string_lossy().into_owned(),
    );
    let mut handle = spawn(&Command {
        file: "/bin/sh".into(),
        args: vec!["-c".into(), "printf '%s\\n' $$; exec sleep 30".into()],
        env,
        pty: true,
        antigravity_driver: None,
    });
    let guard = KillGroupOnExit::new();
    let mut ready = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while ready.trim().parse::<u32>().is_err() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, handle.events.recv()).await {
            Ok(Some(ProcessEvent::Data(text))) => ready.push_str(&text),
            Ok(Some(ProcessEvent::Exit(_, _))) | Ok(None) | Err(_) => {
                panic!("the CLI did not report its pid before the stop: {ready:?}")
            }
        }
    }
    let pid: u32 = ready.trim().parse().expect("CLI pid");
    guard.arm(pid);
    let started = Instant::now();
    handle.kill();
    let mut exited = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !exited {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, handle.events.recv()).await {
            Ok(Some(ProcessEvent::Exit(_, _))) => exited = true,
            Ok(Some(ProcessEvent::Data(_))) => continue,
            Ok(None) | Err(_) => break,
        }
    }
    assert!(exited, "the relay did not exit after the stop");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "the stop waited for the forced kill instead of signalling the pid: {:?}",
        started.elapsed()
    );
}
