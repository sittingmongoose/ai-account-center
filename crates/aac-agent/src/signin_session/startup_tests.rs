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

#[tokio::test]
async fn a_stop_while_the_relay_is_starting_is_a_seen_end() {
    let dir = tempfile::tempdir().expect("relay fixture");
    std::fs::write(
        dir.path().join("sitecustomize.py"),
        concat!(
            "import os, socket\n",
            "_relay = socket.create_connection(\n",
            "    ('127.0.0.1', int(os.environ['AAC_RELAY_STARTING_PORT']))\n",
            ")\n",
            "_relay.recv(1)\n",
        ),
    )
    .expect("startup fixture module");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("relay fixture socket");
    let port = listener
        .local_addr()
        .expect("a port for the fixture")
        .port();
    let env = BTreeMap::from([
        ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
        ("PYTHONPATH".into(), dir.path().display().to_string()),
        ("AAC_RELAY_STARTING_PORT".into(), port.to_string()),
    ]);
    let mut handle = spawn(&Command {
        file: "/bin/sh".into(),
        args: vec!["-c".into(), "exec sleep 30".into()],
        env,
        pty: true,
    });
    let (mut relay, _) = tokio::time::timeout(START_WITHIN, listener.accept())
        .await
        .expect("the relay is starting")
        .expect("the relay connected");
    handle.kill();
    tokio::io::AsyncWriteExt::write_all(&mut relay, b"go")
        .await
        .expect("the relay may go on");
    let seen = handle.stop().await;
    assert!(seen, "the end was not seen");
}

#[tokio::test]
async fn a_session_beside_a_held_job_leaves_the_async_thread_free() {
    use crate::signin_session::{jobs, journal::Journal, verb};

    let dir = tempfile::tempdir_in(aac_test_support::temp_root_without_links()).expect("root");
    let root = dir.path().to_path_buf();
    let id = "job_0123456789abcdef";
    let spec = jobs::Spec {
        provider: "codex".into(),
        kind: jobs::Kind::DeviceCode,
        mode: "add".into(),
        account_id: None,
        profile_name: Some("work".into()),
        platform: "ubuntu".into(),
        allowed_origins: vec!["https://auth.openai.com".into()],
        timeout_ms: 60_000,
        first_output_timeout_ms: 60_000,
        command: Command {
            file: "/bin/sh".into(),
            args: vec!["-c".into(), "exec sleep 60".into()],
            env: BTreeMap::from([("PATH".into(), std::env::var("PATH").unwrap_or_default())]),
            pty: true,
        },
    };
    let (stop, mut controls) = tokio::sync::mpsc::unbounded_channel::<aac_protocol::Control>();
    let (progress, _seen) = tokio::sync::mpsc::unbounded_channel();
    let session = verb::run_session(
        spec,
        root.clone(),
        Some(id.into()),
        None,
        &mut controls,
        progress,
    );
    let watch = async {
        while !root.join(format!("signin-jobs/{id}.json")).exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let holder = std::thread::spawn(move || {
            for _ in 0..4 {
                let held = aac_files::wait_while_busy(Duration::from_secs(5), || {
                    aac_files::registry::claim_as_agent(
                        "signin-jobs",
                        &root,
                        Some(&format!("{id}.json")),
                    )
                })
                .expect("hold the job");
                std::thread::sleep(Duration::from_millis(450));
                drop(held);
                std::thread::sleep(Duration::from_millis(30));
            }
            Journal::open(&root)
                .and_then(|journal| journal.request_cancel(id))
                .expect("ask for the cancel")
        });
        let mut longest = Duration::ZERO;
        while !holder.is_finished() {
            let asleep = std::time::Instant::now();
            tokio::time::sleep(Duration::from_millis(10)).await;
            longest = longest.max(asleep.elapsed());
        }
        assert!(holder.join().expect("the holder").is_some());
        longest
    };
    let (ended, longest) = tokio::join!(session, watch);
    drop(stop);
    let (value, stopped) = ended.expect("the session ends");
    assert!(
        stopped,
        "the cancel asked through the journal stops it: {value}"
    );
    assert!(
        longest < Duration::from_millis(250),
        "the async thread stood still for {longest:?}"
    );
}

async fn answered_and_journaled(id: Option<&str>) -> (String, serde_json::Value) {
    use crate::signin_session::{jobs, journal::Journal, verb};

    let dir = tempfile::tempdir_in(aac_test_support::temp_root_without_links()).expect("root");
    let spec = jobs::Spec {
        provider: "codex".into(),
        kind: jobs::Kind::DeviceCode,
        mode: "add".into(),
        account_id: None,
        profile_name: Some("work".into()),
        platform: "ubuntu".into(),
        allowed_origins: Vec::new(),
        timeout_ms: 60_000,
        first_output_timeout_ms: 60_000,
        command: Command {
            file: "/nonexistent/aac-signin-fixture-cli".into(),
            args: Vec::new(),
            env: BTreeMap::new(),
            pty: false,
        },
    };
    let (_stop, mut controls) = tokio::sync::mpsc::unbounded_channel();
    let (progress, _seen) = tokio::sync::mpsc::unbounded_channel();
    let (answer, _) = verb::run_session(
        spec,
        dir.path().to_path_buf(),
        id.map(str::to_owned),
        None,
        &mut controls,
        progress,
    )
    .await
    .expect("the sign-in starts");
    let started = answer["job"]["id"]
        .as_str()
        .expect("the job's id")
        .to_owned();
    let journal = Journal::open(dir.path()).expect("the journal");
    let record = journal.get(&started, verb::now_ms()).expect("the record");
    (started, record["job"].clone())
}

#[tokio::test]
async fn a_start_without_an_id_is_journaled_under_the_id_it_answers() {
    let (answered, record) = answered_and_journaled(None).await;
    assert_eq!(record["id"], answered.as_str(), "{record}");
    assert_eq!(record["error"]["code"], "tool_missing", "{record}");
}

#[tokio::test]
async fn neighbour_a_start_with_an_id_keeps_that_id() {
    let given = "job_0123456789abcdef";
    let (answered, record) = answered_and_journaled(Some(given)).await;
    assert_eq!(answered, given);
    assert_eq!(record["id"], given, "{record}");
    assert_eq!(record["error"]["code"], "tool_missing", "{record}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_session_leaves_the_process_it_runs_in_as_it_was() {
    let _ = answered_and_journaled(None).await;
    assert_eq!(nix::sys::prctl::get_child_subreaper(), Ok(false));
}
