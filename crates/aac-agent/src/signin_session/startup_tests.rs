#![cfg(test)]
#![allow(clippy::unwrap_used, clippy::expect_used)]
use crate::signin_session::process::{Command, ProcessEvent, spawn};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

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
            "    if len(_calls) < 2:\n",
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
    handle.kill();
    let mut exited = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while exited.is_none() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, handle.events.recv()).await {
            Ok(Some(ProcessEvent::Exit(code, _))) => exited = code,
            Ok(Some(ProcessEvent::Data(_))) => continue,
            Ok(None) | Err(_) => break,
        }
    }
    assert_eq!(
        exited,
        Some(128 + nix::sys::signal::Signal::SIGHUP as i32),
        "the CLI was not ended by the first signal of the stop"
    );
}

#[tokio::test]
async fn a_cli_that_has_been_reaped_is_no_longer_signalled_by_its_number() {
    let dir = tempfile::tempdir().expect("relay fixture");
    let calls = dir.path().join("calls");
    std::fs::write(
        dir.path().join("sitecustomize.py"),
        concat!(
            "import os\n",
            "_calls = open(os.path.join(os.path.dirname(__file__), 'calls'), 'a', buffering=1)\n",
            "def _watched(name):\n",
            "    original = getattr(os, name)\n",
            "    def call(*args):\n",
            "        result = original(*args) if name == 'waitpid' else None\n",
            "        if result is None or result[0]:\n",
            "            _calls.write(name + '\\n')\n",
            "        return result or original(*args)\n",
            "    setattr(os, name, call)\n",
            "for name in ('kill', 'killpg', 'waitpid'):\n",
            "    _watched(name)\n",
        ),
    )
    .expect("relay fixture module");
    let env = BTreeMap::from([
        ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
        ("PYTHONPATH".into(), dir.path().display().to_string()),
    ]);
    let mut handle = spawn(&Command {
        file: "/bin/sh".into(),
        args: vec!["-c".into(), "echo ready; exec sleep 30".into()],
        env,
        pty: true,
    });
    let ready = handle.events.recv().await;
    assert!(matches!(ready, Some(ProcessEvent::Data(_))), "{ready:?}");
    assert!(handle.stop().await, "the end was not seen");
    let calls = std::fs::read_to_string(calls).expect("relay calls");
    let (_, after_the_reap) = calls
        .split_once("waitpid\n")
        .expect("the relay reaped the CLI");
    assert_eq!(after_the_reap, "killpg\n", "{calls}");
}

const START_WITHIN: Duration = Duration::from_secs(20);

async fn started(dir: &std::path::Path) -> bool {
    let mark = dir.join("starting");
    let deadline = tokio::time::Instant::now() + START_WITHIN;
    loop {
        if mark.exists() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn release(dir: &std::path::Path) {
    std::fs::write(dir.join("go"), b"").expect("the relay may go on");
}

#[tokio::test]
async fn a_stop_while_the_relay_is_starting_is_a_seen_end() {
    let dir = tempfile::tempdir().expect("relay fixture");
    std::fs::write(
        dir.path().join("sitecustomize.py"),
        concat!(
            "import os, time\n",
            "_here = os.path.dirname(__file__)\n",
            "open(os.path.join(_here, 'starting'), 'w').write('1')\n",
            "while not os.path.exists(os.path.join(_here, 'go')):\n",
            "    time.sleep(0.005)\n",
        ),
    )
    .expect("startup fixture module");
    let env = BTreeMap::from([
        ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
        ("PYTHONPATH".into(), dir.path().display().to_string()),
    ]);
    let mut handle = spawn(&Command {
        file: "/bin/sh".into(),
        args: vec!["-c".into(), "exec sleep 30".into()],
        env,
        pty: true,
    });
    assert!(started(dir.path()).await, "the relay is starting");
    handle.kill();
    release(dir.path());
    let seen = handle.stop().await;
    assert!(seen, "the end was not seen");
}
