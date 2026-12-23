#![allow(clippy::unwrap_used, clippy::expect_used)]
use crate::signin_session::jobs::{self, Kind, Spec, State};
use crate::signin_session::process::{Command, ProcessEvent, process_alive, signal_group, spawn};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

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

#[tokio::test]
async fn cancel_before_the_relay_forks_ends_the_session_without_starting_a_cli() {
    let dir = tempfile::tempdir().expect("relay startup fixture");
    let ready = dir.path().join("ready");
    std::fs::write(
        dir.path().join("sitecustomize.py"),
        concat!(
            "import os\n",
            "open(os.environ['AAC_RELAY_STARTUP_READY'], 'w').close()\n",
            "os.read(0, 1)\n",
        ),
    )
    .expect("startup fixture module");
    let pid_file = dir.path().join("cli.pid");
    let mut env = BTreeMap::new();
    env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
    env.insert(
        "PYTHONPATH".into(),
        dir.path().to_string_lossy().into_owned(),
    );
    env.insert(
        "AAC_RELAY_STARTUP_READY".into(),
        ready.to_string_lossy().into_owned(),
    );
    let script = format!(
        "trap '' HUP; echo $$ > {}; sleep 30 & echo $! >> {}; wait",
        pid_file.display(),
        pid_file.display()
    );
    let relay_slot: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
    let spawner_slot = Arc::clone(&relay_slot);
    let spawner: jobs::Spawner = Arc::new(move |command| {
        let handle = spawn(command);
        if let Ok(mut slot) = spawner_slot.lock() {
            *slot = handle.pid();
        }
        handle
    });
    let stop_slot = Arc::clone(&relay_slot);
    let external_stop: jobs::StopRequest = Arc::new(move || {
        let pid = stop_slot.lock().ok().and_then(|slot| *slot)?;
        (!process_alive(pid)).then_some((State::Cancelled, None))
    });
    let spec = Spec {
        provider: "codex".into(),
        kind: Kind::DeviceCode,
        mode: "add".into(),
        account_id: None,
        profile_name: Some("fixture".into()),
        platform: "ubuntu".into(),
        allowed_origins: vec!["https://auth.openai.com".into()],
        timeout_ms: 900_000,
        first_output_timeout_ms: jobs::FIRST_OUTPUT_TIMEOUT_MS,
        command: Command {
            file: "/bin/sh".into(),
            args: vec!["-c".into(), script],
            env,
            pty: true,
            antigravity_driver: None,
        },
    };
    let (_session, mut events) = jobs::start(
        "job_0123456789abcdef".into(),
        spec,
        jobs::system_clock(),
        spawner,
        Some(external_stop),
    );
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ready.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(ready.exists(), "the relay reached Python startup");
    let relay = relay_slot
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .expect("the relay was spawned");
    assert!(process_alive(relay), "the relay runs before the fork");
    assert!(!pid_file.exists(), "no CLI started before the relay forked");
    assert!(
        signal_group(relay, nix::sys::signal::Signal::SIGTERM),
        "the early cancel reaches the relay group"
    );
    let (last, stopped) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let mut last = None;
        let mut stopped = false;
        while let Some(event) = events.recv().await {
            match event {
                jobs::SessionEvent::Job(job) => last = Some(job),
                jobs::SessionEvent::Stopped => stopped = true,
                jobs::SessionEvent::Result(_) => {}
            }
        }
        (last, stopped)
    })
    .await
    .expect("the session ended after the early cancel");
    assert!(stopped, "the session reads the early cancel as cancelled");
    assert_eq!(
        last.expect("final job")["state"],
        "cancelled",
        "the cancelled job is reported"
    );
    assert!(
        !pid_file.exists(),
        "the relay never forked a CLI before the cancel"
    );
}
