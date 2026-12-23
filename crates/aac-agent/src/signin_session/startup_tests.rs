#![allow(clippy::unwrap_used, clippy::expect_used)]
use crate::signin_session::process::{Command, ProcessEvent, process_alive, spawn};
use std::collections::BTreeMap;

struct LeftoverGroup(Option<nix::unistd::Pid>);

impl LeftoverGroup {
    fn new(member: u32) -> Self {
        let member = nix::unistd::Pid::from_raw(i32::try_from(member).expect("pid"));
        Self(Some(
            nix::unistd::getpgid(Some(member)).expect("the CLI group of a running process"),
        ))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for LeftoverGroup {
    fn drop(&mut self) {
        if let Some(group) = self.0.take() {
            let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        }
    }
}

#[tokio::test]
async fn cancel_while_the_relay_starts_still_stops_a_hup_ignoring_cli() {
    let dir = tempfile::tempdir().expect("relay startup fixture");
    std::fs::write(
        dir.path().join("sitecustomize.py"),
        concat!(
            "import os, pty\n",
            "_original_fork = pty.fork\n",
            "def fork():\n",
            "    pid, fd = _original_fork()\n",
            "    if pid != 0:\n",
            "        os.read(0, 1)\n",
            "    return pid, fd\n",
            "pty.fork = fork\n",
        ),
    )
    .expect("startup fixture module");
    let mut env = BTreeMap::new();
    env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
    env.insert(
        "PYTHONPATH".into(),
        dir.path().to_string_lossy().into_owned(),
    );
    let pid_file = dir.path().join("sleep.pid");
    let script = format!(
        "trap '' HUP; sleep 30 & echo $! > {}; wait",
        pid_file.display()
    );
    let mut handle = spawn(&Command {
        file: "/bin/sh".into(),
        args: vec!["-c".into(), script],
        env,
        pty: true,
        antigravity_driver: None,
    });
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut sleep_pid = None;
    while tokio::time::Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<u32>()
        {
            sleep_pid = Some(pid);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let sleep_pid = sleep_pid.expect("the shell wrote its sleep pid");
    let mut leftover = LeftoverGroup::new(sleep_pid);
    assert!(
        process_alive(sleep_pid),
        "the sleep is running before the cancel"
    );
    handle.kill();
    assert!(handle.write("g"), "the startup gate reaches the relay");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    while process_alive(sleep_pid) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        !process_alive(sleep_pid),
        "the CLI ignoring SIGHUP outlived the early cancel: {sleep_pid} still running"
    );
    leftover.disarm();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut exited = false;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(std::time::Duration::from_secs(1), handle.events.recv()).await {
            Ok(Some(ProcessEvent::Exit(_, _))) => {
                exited = true;
                break;
            }
            Ok(Some(_)) => continue,
            Ok(None) | Err(_) => break,
        }
    }
    assert!(exited, "the relay did not exit after the early cancel");
}
