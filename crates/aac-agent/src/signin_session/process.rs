//! The sign-in CLI process layer, ported from `signin-process.ts` (CONTRACT-registry-lifecycle
//! 6.6). Fixed argv, no shell, the complete environment and nothing else, stdio never inherited.
//!
//! Every CLI runs under a fixed Python relay on its own computer that alone ends it. With
//! `pty: true` the relay is started here and gives the CLI a pseudo-terminal without echo.
//! Otherwise the command is an SSH client whose far command already names the relay.
//!
//! The relay, its decoder and the command fields exist for the unix spawn only; on
//! Windows `spawn` refuses before any child starts, so those pieces are unused there.
#![cfg_attr(not(unix), allow(dead_code))]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc;

/// What the relay leaves a CLI between the stop and the forced kill.
pub const STOP_GRACE: std::time::Duration = std::time::Duration::from_millis(1_000);
/// How long a stop may take before its answer is that the CLI may still run.
pub const STOP_ANSWER: std::time::Duration =
    std::time::Duration::from_millis(STOP_GRACE.as_millis() as u64 * 3 / 2);
/// The relay interpreter (`PTY_PYTHON`).
pub const PTY_PYTHON: &str = "/usr/bin/python3";

/// The relay exits with the CLI's code or 128 plus its signal, never with an SSH client's 255.
const RELAY_LOST: i32 = 255;

/// Fixed relay program (`PTY_RELAY_PROGRAM`); its argv after `-c <program>` is the stop grace in
/// seconds, `terminal` or `socket`, then the CLI argv.
pub const PTY_RELAY_PROGRAM: &str = concat!(
    "import fcntl, os, pty, select, signal, socket, struct, sys, termios, time\n",
    "grace = float(sys.argv[1])\n",
    "argv = sys.argv[3:]\n",
    "handoff = (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)\n",
    "signal.pthread_sigmask(signal.SIG_BLOCK, handoff)\n",
    "if sys.argv[2] == 'terminal':\n",
    "    pid, fd = pty.fork()\n",
    "else:\n",
    "    near, far = socket.socketpair()\n",
    "    pid, fd = os.fork(), near.fileno()\n",
    "    if pid == 0:\n",
    "        os.setsid()\n",
    "        signal.signal(signal.SIGPIPE, signal.SIG_DFL)\n",
    "        for name in range(3):\n",
    "            os.dup2(far.fileno(), name)\n",
    "    far.close()\n",
    "if pid == 0:\n",
    "    signal.pthread_sigmask(signal.SIG_UNBLOCK, handoff)\n",
    "    try:\n",
    "        attrs = termios.tcgetattr(0)\n",
    "        attrs[3] &= ~termios.ECHO\n",
    "        termios.tcsetattr(0, termios.TCSANOW, attrs)\n",
    "    except Exception:\n",
    "        pass\n",
    "    try:\n",
    "        os.execvp(argv[0], argv)\n",
    "    except Exception:\n",
    "        os._exit(127)\n",
    "try:\n",
    "    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 160, 0, 0))\n",
    "except Exception:\n",
    "    pass\n",
    "def signal_child(signum):\n",
    "    try:\n",
    "        os.killpg(pid, signum)\n",
    "    except ProcessLookupError:\n",
    "        try:\n",
    "            if status is None:\n",
    "                os.kill(pid, signum)\n",
    "        except Exception:\n",
    "            pass\n",
    "    except Exception:\n",
    "        pass\n",
    "def force(signum, frame):\n",
    "    signal_child(signal.SIGKILL)\n",
    "status = None\n",
    "stopping = []\n",
    "def stop(signum=None, frame=None):\n",
    "    if stopping:\n",
    "        return\n",
    "    stopping.append(True)\n",
    "    signal.setitimer(signal.ITIMER_REAL, grace)\n",
    "    signal_child(signal.SIGHUP)\n",
    "    signal_child(signal.SIGTERM)\n",
    "    os.dup2(nowhere, 1)\n",
    "def relay_output():\n",
    "    try:\n",
    "        data = os.read(fd, 4096)\n",
    "    except OSError:\n",
    "        data = b''\n",
    "    try:\n",
    "        os.write(1, data)\n",
    "    except OSError:\n",
    "        stop()\n",
    "    return bool(data)\n",
    "nowhere = os.open(os.devnull, os.O_WRONLY)\n",
    "wake, waker = os.pipe()\n",
    "os.set_blocking(waker, False)\n",
    "signal.set_wakeup_fd(waker, warn_on_full_buffer=False)\n",
    "signal.signal(signal.SIGCHLD, lambda signum, frame: None)\n",
    "signal.signal(signal.SIGALRM, force)\n",
    "for name in handoff:\n",
    "    signal.signal(name, stop)\n",
    "signal.pthread_sigmask(signal.SIG_UNBLOCK, handoff)\n",
    "source = sys.stdin.fileno()\n",
    "watch = [fd, source, wake]\n",
    "last = None\n",
    "while True:\n",
    "    if status is None:\n",
    "        ended, result = os.waitpid(pid, os.WNOHANG)\n",
    "        if ended:\n",
    "            status = os.waitstatus_to_exitcode(result)\n",
    "            last = time.monotonic() + (0 if status else grace)\n",
    "    left = None if status is None else last - time.monotonic()\n",
    "    if left is not None and (left <= 0 or stopping or fd not in watch):\n",
    "        break\n",
    "    ready, _, _ = select.select(watch, [], [], left)\n",
    "    if wake in ready:\n",
    "        os.read(wake, 4096)\n",
    "    if fd in ready and not relay_output():\n",
    "        watch.remove(fd)\n",
    "    if source in ready:\n",
    "        data = os.read(source, 4096)\n",
    "        if data:\n",
    "            try:\n",
    "                os.write(fd, data)\n",
    "            except OSError:\n",
    "                pass\n",
    "        else:\n",
    "            watch.remove(source)\n",
    "            stop()\n",
    "if stopping:\n",
    "    signal_child(signal.SIGKILL)\n",
    "unread_pty_reads = (1 << 20) // 4096\n",
    "while fd in watch and unread_pty_reads and select.select([fd], [], [], 0)[0]:\n",
    "    unread_pty_reads -= 1\n",
    "    if not relay_output():\n",
    "        break\n",
    "sys.exit(min(status, 254) if status >= 0 else 128 - status)\n",
);

/// The argv that runs one CLI under the relay, on this computer or on the far side of SSH.
pub fn relay_argv(terminal: bool, cli: impl IntoIterator<Item = String>) -> Vec<String> {
    [
        PTY_PYTHON.to_owned(),
        "-c".to_owned(),
        PTY_RELAY_PROGRAM.to_owned(),
        STOP_GRACE.as_secs_f64().to_string(),
        if terminal { "terminal" } else { "socket" }.to_owned(),
    ]
    .into_iter()
    .chain(cli)
    .collect()
}

/// One sign-in CLI launch (`SignInCommand`).
#[derive(Clone, Debug)]
pub struct Command {
    /// The executable, never a shell.
    pub file: String,
    /// The fixed argv after the executable.
    pub args: Vec<String>,
    /// The complete environment; nothing else is inherited.
    pub env: BTreeMap<String, String>,
    /// Start the relay here, with a pseudo-terminal; otherwise the far side of `file` has it.
    pub pty: bool,
}

impl Command {
    pub(crate) fn starts_a_relay(&self) -> bool {
        self.pty
            || (self.file == PTY_PYTHON
                && self.args.get(1).map(String::as_str) == Some(PTY_RELAY_PROGRAM))
    }
}

/// Why a spawn failed (`SignInSpawnFailure`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnFailure {
    /// The executable is absent (ENOENT).
    Missing,
    /// Any other spawn error.
    Failed,
}

/// One child event: decoded output or the exit (`onData` / `onExit`).
#[derive(Clone, Debug)]
pub enum ProcessEvent {
    /// A decoded output chunk; stdout and stderr share the listener, in arrival order.
    Data(String),
    /// The CLI ended: its exit code, or the spawn failure. With neither, its relay was lost
    /// before it told the end, so the CLI may still run.
    Exit(Option<i32>, Option<SpawnFailure>),
}

/// The group-kill side of a handle (`kill`). Implementations must be idempotent.
pub trait Killer: Send + Sync {
    /// Ask the process to stop; no-op once exited.
    fn kill(&self);
    /// SIGKILL the group of a child that has no relay; no-op for a relay and once exited.
    fn force(&self);
}

/// A spawned sign-in process (`SignInProcessHandle`): output events, input writes and kill.
pub struct Handle {
    /// Output and exit events, in order; the exit event is last.
    pub events: mpsc::UnboundedReceiver<ProcessEvent>,
    /// Input writes; a send error means the input is no longer open (`write` returns false).
    pub input: mpsc::UnboundedSender<String>,
    killer: Arc<dyn Killer>,
    killed: AtomicBool,
    pid: Option<u32>,
}

impl Handle {
    /// Write to the CLI's input; false when it is no longer open.
    pub fn write(&self, text: &str) -> bool {
        self.input.send(text.to_string()).is_ok()
    }

    /// The child's pid (the process-group leader), when a child exists.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Ask the process to stop, once.
    pub fn kill(&self) {
        if !self.killed.swap(true, Ordering::SeqCst) {
            self.killer.kill();
        }
    }

    pub(crate) async fn stop(&mut self) -> bool {
        self.kill();
        let asked = tokio::time::Instant::now();
        if self.ended_by(asked + STOP_GRACE).await {
            return true;
        }
        self.killer.force();
        self.ended_by(asked + STOP_ANSWER).await
    }

    async fn ended_by(&mut self, deadline: tokio::time::Instant) -> bool {
        let ended = async {
            while let Some(event) = self.events.recv().await {
                if let ProcessEvent::Exit(code, failure) = event {
                    return code.is_some() || failure.is_some();
                }
            }
            false
        };
        tokio::time::timeout_at(deadline, ended)
            .await
            .unwrap_or(false)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.kill();
        self.killer.force();
    }
}

/// A fake handle for the runner's unit tests (the TS tests' FakeProcess shape).
#[cfg(test)]
pub fn test_handle(
    events: mpsc::UnboundedReceiver<ProcessEvent>,
    input: mpsc::UnboundedSender<String>,
    killer: Arc<dyn Killer>,
) -> Handle {
    Handle {
        events,
        input,
        killer,
        killed: AtomicBool::new(false),
        pid: None,
    }
}

/// Incremental UTF-8 decoder with Node `StringDecoder` semantics: an incomplete trailing
/// sequence waits for the next chunk; invalid bytes become U+FFFD (WHATWG replacement).
#[derive(Default)]
pub struct Utf8Decoder {
    pending: Vec<u8>,
}

impl Utf8Decoder {
    /// Decode one chunk, buffering only a valid incomplete trailing sequence.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let buf = std::mem::take(&mut self.pending);
        match std::str::from_utf8(&buf) {
            Ok(text) => text.to_string(),
            Err(error) => {
                let valid = error.valid_up_to();
                if error.error_len().is_none() {
                    self.pending = buf[valid..].to_vec();
                    String::from_utf8_lossy(&buf[..valid]).into_owned()
                } else {
                    String::from_utf8_lossy(&buf).into_owned()
                }
            }
        }
    }

    /// The stream ended: flush any buffered bytes with replacement.
    pub fn flush(&mut self) -> String {
        let buf = std::mem::take(&mut self.pending);
        String::from_utf8_lossy(&buf).into_owned()
    }
}

/// Spawn one sign-in CLI. Unix only: the relay and the group signals are the proven Unix
/// path; the TypeScript runner never starts sign-in jobs on Windows either.
#[cfg(unix)]
pub fn spawn(command: &Command) -> Handle {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let (event_tx, events) = mpsc::unbounded_channel();
    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<String>();

    let cli = std::iter::once(&command.file).chain(&command.args).cloned();
    let argv = if command.pty {
        relay_argv(true, cli)
    } else {
        cli.collect()
    };
    let mut build = tokio::process::Command::new(&argv[0]);
    build.args(&argv[1..]);
    build.env_clear();
    build.envs(&command.env);
    build
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(!command.starts_a_relay());

    let child = match build.spawn() {
        Ok(child) => child,
        Err(error) => {
            let failure = if error.kind() == std::io::ErrorKind::NotFound {
                SpawnFailure::Missing
            } else {
                SpawnFailure::Failed
            };
            let _ = event_tx.send(ProcessEvent::Exit(None, Some(failure)));
            return Handle {
                events,
                input: input_tx,
                killer: Arc::new(NoChild),
                killed: AtomicBool::new(false),
                pid: None,
            };
        }
    };
    let pid = child.id();
    let mut child = child;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let writer = stdin.map(|mut stdin| {
        tokio::spawn(async move {
            while let Some(text) = input_rx.recv().await {
                if stdin.write_all(text.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        })
    });

    let out_tx = event_tx.clone();
    let out_reader = stdout.map(|mut stdout| {
        tokio::spawn(async move {
            let mut decoder = Utf8Decoder::default();
            let mut buf = [0u8; 4096];
            loop {
                match stdout.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = decoder.push(&buf[..n]);
                        if !text.is_empty() && out_tx.send(ProcessEvent::Data(text)).is_err() {
                            break;
                        }
                    }
                }
            }
            let text = decoder.flush();
            if !text.is_empty() {
                let _ = out_tx.send(ProcessEvent::Data(text));
            }
        })
    });
    let err_tx = event_tx.clone();
    let err_reader = stderr.map(|mut stderr| {
        tokio::spawn(async move {
            let mut decoder = Utf8Decoder::default();
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = decoder.push(&buf[..n]);
                        if !text.is_empty() && err_tx.send(ProcessEvent::Data(text)).is_err() {
                            break;
                        }
                    }
                }
            }
            let text = decoder.flush();
            if !text.is_empty() {
                let _ = err_tx.send(ProcessEvent::Data(text));
            }
        })
    });

    let killer = Arc::new(RelayPipes(
        [&writer, &out_reader, &err_reader]
            .into_iter()
            .flatten()
            .map(tokio::task::JoinHandle::abort_handle)
            .collect(),
    ));

    tokio::spawn(async move {
        let status = child.wait().await;
        if let Some(reader) = out_reader {
            let _ = reader.await;
        }
        if let Some(reader) = err_reader {
            let _ = reader.await;
        }
        let code = status
            .ok()
            .and_then(|s| s.code())
            .filter(|code| *code != RELAY_LOST);
        let _ = event_tx.send(ProcessEvent::Exit(code, None));
    });

    Handle {
        events,
        input: input_tx,
        killer,
        killed: AtomicBool::new(false),
        pid,
    }
}

/// The spawn refusal on platforms without the relay (the TS runner never runs there).
#[cfg(not(unix))]
pub fn spawn(_command: &Command) -> Handle {
    let (event_tx, events) = mpsc::unbounded_channel();
    let (input_tx, input_rx) = mpsc::unbounded_channel::<String>();
    drop(input_rx);
    let _ = event_tx.send(ProcessEvent::Exit(None, Some(SpawnFailure::Missing)));
    Handle {
        events,
        input: input_tx,
        killer: Arc::new(NoChild),
        killed: AtomicBool::new(false),
        pid: None,
    }
}

struct NoChild;
impl Killer for NoChild {
    fn kill(&self) {}
    fn force(&self) {}
}

#[cfg(unix)]
struct RelayPipes(Vec<tokio::task::AbortHandle>);

#[cfg(unix)]
impl Killer for RelayPipes {
    fn kill(&self) {
        for pipe in &self.0 {
            pipe.abort();
        }
    }

    fn force(&self) {}
}

/// Signal a process group by id (the journal's cancel and stray-cleanup path).
#[cfg(unix)]
pub fn signal_group(pgid: u32, signal: nix::sys::signal::Signal) -> bool {
    match i32::try_from(pgid) {
        Ok(pid) => nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pid), signal).is_ok(),
        Err(_) => false,
    }
}

/// Whether every program left in group `pgid` names, in its own environment or its own command
/// line, the home this job's sign-in was staged in: a path below `root` whose last part ends with
/// `-job`. A group is never signalled on its number alone, and a computer that cannot list a
/// group's programs proves nothing: the answer is then no.
#[cfg(unix)]
pub fn group_names_the_job(pgid: u32, root: &Path, job: &str) -> bool {
    if !group_alive(pgid) {
        return false;
    }
    let Some(members) = aac_files::process::group_members(pgid) else {
        return false;
    };
    if members.is_empty() {
        return false;
    }
    members
        .iter()
        .all(|member| aac_files::process::names_home_of(*member, root, job))
}

/// Whether a process group still exists (`killpg` with no signal).
#[cfg(unix)]
pub fn group_alive(pgid: u32) -> bool {
    match i32::try_from(pgid) {
        Ok(pid) => nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pid), None).is_ok(),
        Err(_) => false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use aac_files::profile_writes::{ProcessMark, Whereabouts};

    #[test]
    fn decoder_buffers_split_code_points() {
        let mut decoder = Utf8Decoder::default();
        let euro = "€".as_bytes();
        assert_eq!(decoder.push(&euro[..1]), "");
        assert_eq!(decoder.push(&euro[1..2]), "");
        assert_eq!(decoder.push(&euro[2..]), "€");
        assert_eq!(decoder.flush(), "");
    }

    #[test]
    fn decoder_replaces_invalid_bytes() {
        let mut decoder = Utf8Decoder::default();
        assert_eq!(decoder.push(b"a\xffb"), "a\u{fffd}b");
    }

    #[test]
    fn decoder_flushes_incomplete_tail() {
        let mut decoder = Utf8Decoder::default();
        assert_eq!(decoder.push(&"€".as_bytes()[..1]), "");
        assert_eq!(decoder.flush(), "\u{fffd}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn relay_runs_cli_and_reports_exit() {
        let mut env = BTreeMap::new();
        env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
        let mut handle = spawn(&Command {
            file: "/bin/sh".into(),
            args: vec!["-c".into(), "printf 'hello\\n'; exit 3".into()],
            env,
            pty: true,
        });
        let mut data = String::new();
        let mut exit = None;
        while let Some(event) = handle.events.recv().await {
            match event {
                ProcessEvent::Data(text) => data.push_str(&text),
                ProcessEvent::Exit(code, failure) => {
                    exit = Some((code, failure));
                    break;
                }
            }
        }
        assert!(data.contains("hello"), "{data:?}");
        assert_eq!(exit, Some((Some(3), None)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn missing_executable_reports_missing() {
        let mut handle = spawn(&Command {
            file: "/nonexistent/aac-signin-fixture-cli".into(),
            args: vec![],
            env: BTreeMap::new(),
            pty: false,
        });
        let event = handle.events.recv().await;
        assert!(matches!(
            event,
            Some(ProcessEvent::Exit(None, Some(SpawnFailure::Missing)))
        ));
    }

    #[cfg(unix)]
    struct CliGroupOnFailure(Option<nix::unistd::Pid>);

    #[cfg(unix)]
    impl CliGroupOnFailure {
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

    #[cfg(unix)]
    impl Drop for CliGroupOnFailure {
        fn drop(&mut self) {
            if let Some(group) = self.0.take() {
                let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn catches_term(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("SigCgt:"))
                    .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
            })
            .is_some_and(|mask| mask & (1 << (libc::SIGTERM - 1)) != 0)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kill_stops_the_group() {
        let mut env = BTreeMap::new();
        env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
        let dir = tempfile::tempdir().expect("pid dir");
        let pid_file = dir.path().join("sleep.pid");
        let script = format!(
            "trap '' HUP; sleep 90 & echo $! > {}; wait",
            pid_file.display()
        );
        let mut handle = spawn(&Command {
            file: "/bin/sh".into(),
            args: vec!["-c".into(), script],
            env,
            pty: true,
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
        let mut leftover = CliGroupOnFailure::new(sleep_pid);
        assert_eq!(
            ProcessMark::of(sleep_pid).whereabouts(),
            Whereabouts::TheProgram,
            "the sleep is running before the kill: {sleep_pid}"
        );
        #[cfg(target_os = "linux")]
        {
            let relay = handle.pid().expect("relay pid");
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            while !catches_term(relay) {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "the relay {relay} did not install its stop handler within 10 s"
                );
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
        handle.kill();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut exit = None;
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(std::time::Duration::from_secs(30), handle.events.recv())
                .await
            {
                Ok(Some(ProcessEvent::Exit(code, failure))) => {
                    exit = Some((code, failure));
                    break;
                }
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => break,
            }
        }
        assert!(exit.is_some(), "relay did not exit after kill");
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        while ProcessMark::of(sleep_pid).whereabouts() == Whereabouts::TheProgram
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            ProcessMark::of(sleep_pid).whereabouts() == Whereabouts::NotTheProgram,
            "the sleep outlived the group kill: {sleep_pid} still running"
        );
        leftover.disarm();
    }

    #[cfg(target_os = "linux")]
    fn a_group_of_two(child_names_the_job: bool) -> (tempfile::TempDir, u32, std::path::PathBuf) {
        use std::os::unix::process::CommandExt;
        let scope = tempfile::tempdir_in(aac_test_support::temp_root_without_links()).unwrap();
        let root = scope.path().join("ccs");
        std::fs::create_dir_all(&root).unwrap();
        let named = root.join("aaaa-job_0000000000000001");
        let script = if child_names_the_job {
            "sleep 30 & sleep 30"
        } else {
            "env -u AAC_SIGNIN_HOME sleep 30 & sleep 30"
        };
        let leader = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .env("AAC_SIGNIN_HOME", &named)
            .process_group(0)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the group");
        let group = leader.id();
        std::mem::forget(leader);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while aac_files::process::group_members(group).is_none_or(|members| members.len() < 2)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        (scope, group, root)
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_group_is_the_jobs_only_when_every_member_names_it() {
        let (_scope, group, root) = a_group_of_two(true);
        assert!(
            group_names_the_job(group, &root, "job_0000000000000001"),
            "a group whose members all name the job is the job's"
        );
        let _ = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(i32::try_from(group).unwrap()),
            nix::sys::signal::Signal::SIGKILL,
        );

        let (_scope, group, root) = a_group_of_two(false);
        assert!(
            !group_names_the_job(group, &root, "job_0000000000000001"),
            "one member that names another home keeps the whole group out: {group}"
        );
        let _ = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(i32::try_from(group).unwrap()),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
}
