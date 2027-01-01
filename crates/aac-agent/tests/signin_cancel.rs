//! The real agent and relay against fake CLIs in temporary folders.
//!
//! Every process a case starts holds the write end of one pipe: the fake CLIs report their
//! pids on it, and its end of file is the moment the last of them is gone. A CLI on another
//! computer runs behind a real SSH client and server on 127.0.0.1 and opens that pipe by name.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use aac_agent::signin_session::jobs::{self, Kind, SessionEvent, Spec};
use aac_agent::signin_session::process::{self, relay_argv};
use nix::sys::signal::Signal::{self, SIGKILL};
use nix::sys::time::{TimeVal, TimeValLike};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const JOB_ID: &str = "job_0123456789abcdef";
const FAMILY_FD: i32 = 200;
const HANG: Duration = Duration::from_secs(60);
const CODE_PAGE: &str = "printf 'Open this link\\n   https://auth.openai.com/codex/device?state=PRIVATE\\nEnter this code\\n   ABCD-12345\\n'\n";
const RUN_FOREVER: &str =
    "echo cli $$ > /dev/fd/200\nsleep 100000 &\necho child $! > /dev/fd/200\nwait\n";
const HELPER_ON_THE_TERMINAL: &str = "import os, sys, time; os.setsid(); os.write(200, b\"helper %d\\n\" % os.getpid()); os.write(1, sys.argv[1].encode() + b\"\\n\"); time.sleep(100000)";
const HOLD_THE_NAMED_PIPE: &str = "import os, sys; os.dup2(os.open(sys.argv[1], os.O_WRONLY), 200); os.execv(sys.argv[2], sys.argv[2:])";
const RELAY_HELD_AFTER_THE_FORK: &str = "import os, pty, time\n_fork = pty.fork\ndef fork():\n    pid, fd = _fork()\n    if pid:\n        time.sleep(float(os.environ['FIXTURE_HOLD']))\n    return pid, fd\npty.fork = fork\n";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Shape {
    #[default]
    Relay,
    Piped,
    Far,
    Away,
}
use Shape::{Away, Far, Piped, Relay};

struct Fixture<'a> {
    script: &'a str,
    file: Option<&'a str>,
    shape: Shape,
    supervised: bool,
    hold: f64,
    timeout_ms: u64,
}

impl Default for Fixture<'_> {
    fn default() -> Self {
        Self {
            script: "",
            file: None,
            shape: Relay,
            supervised: false,
            hold: 0.0,
            timeout_ms: 900_000,
        }
    }
}

struct Stage {
    dir: tempfile::TempDir,
    sshd: Option<Child>,
    command: Value,
    writer: Option<std::io::PipeWriter>,
    family: Receiver<String>,
    pids: Vec<(String, i32)>,
}

struct Case {
    stage: Stage,
    agent: Child,
    input: Option<ChildStdin>,
    events: Receiver<Value>,
}

impl std::ops::Deref for Case {
    type Target = Stage;

    fn deref(&self) -> &Stage {
        &self.stage
    }
}

impl std::ops::DerefMut for Case {
    fn deref_mut(&mut self) -> &mut Stage {
        &mut self.stage
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn ssh_server(root: &Path) -> (Child, u16) {
    for name in ["host", "key"] {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(root.join(name))
            .status()
            .unwrap();
        assert!(made.success());
    }
    loop {
        let port = free_port();
        let at = root.display();
        std::fs::write(
            root.join("sshd_config"),
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {at}/host\nAuthorizedKeysFile {at}/key.pub\nStrictModes no\nUsePAM no\nPidFile none\nPasswordAuthentication no\n"
            ),
        )
        .unwrap();
        let mut server = Command::new("/usr/sbin/sshd")
            .args(["-D", "-e", "-f"])
            .arg(root.join("sshd_config"))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let log = lines(server.stderr.take().unwrap(), str::to_owned);
        while let Ok(line) = log.recv_timeout(HANG) {
            if line.contains("Server listening") {
                thread::spawn(move || log.iter().count());
                return (server, port);
            }
        }
        let _ = server.kill();
        let _ = server.wait();
    }
}

fn ssh_command(root: &Path, port: u16, cli: Vec<String>) -> (PathBuf, Vec<String>) {
    let far = cli
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let key = root.join("key").display().to_string();
    let port = port.to_string();
    let args = [
        "-T",
        "-F",
        "none",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-i",
        &key,
        "-p",
        &port,
        "127.0.0.1",
        &far,
    ];
    ("/usr/bin/ssh".into(), args.map(str::to_owned).to_vec())
}

impl Stage {
    fn set(fixture: &Fixture) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let script = root.join("fake-cli");
        aac_test_support::write_executable(
            &script,
            format!("#!/bin/sh\n{}", fixture.script),
            0o700,
        )
        .unwrap();
        if fixture.hold > 0.0 {
            std::fs::write(root.join("sitecustomize.py"), RELAY_HELD_AFTER_THE_FORK).unwrap();
        }
        let mut file = fixture.file.map_or(script.clone(), PathBuf::from);
        let mut args = Vec::new();
        let mut sshd = None;
        let mut writer = None;
        let family = if matches!(fixture.shape, Far | Away) {
            let pipe = root.join("family");
            nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
            let cli = if let Some(file) = fixture.file {
                file.to_owned()
            } else {
                format!(
                    "exec /usr/bin/python3 -c '{HOLD_THE_NAMED_PIPE}' '{}' '{}'",
                    pipe.display(),
                    script.display()
                )
            };
            let cli = vec!["/bin/sh".to_owned(), "-c".to_owned(), cli];
            let cli = relay_argv(false, cli);
            let port = if fixture.shape == Far {
                let (server, port) = ssh_server(&root);
                sshd = Some(server);
                port
            } else {
                free_port()
            };
            (file, args) = ssh_command(&root, port, cli);
            if fixture.shape == Away || fixture.file.is_some() {
                mpsc::channel().1
            } else {
                named_lines(pipe)
            }
        } else {
            let (family, end) = std::io::pipe().unwrap();
            writer = Some(end);
            if fixture.shape == Piped {
                let cli = relay_argv(false, [file.display().to_string()]);
                file = PathBuf::from(&cli[0]);
                args = cli[1..].to_vec();
            }
            lines(family, str::to_owned)
        };
        let command = json!({
            "file": file,
            "args": args,
            "env": {
                "PATH": std::env::var("PATH").unwrap(),
                "PYTHONPATH": root,
                "FIXTURE_HOLD": fixture.hold.to_string(),
            },
            "pty": fixture.shape == Relay,
        });
        Self {
            dir,
            sshd,
            command,
            writer,
            family,
            pids: Vec::new(),
        }
    }

    fn note(&mut self, line: &str) {
        let (name, pid) = line.split_once(' ').unwrap();
        self.pids.push((name.to_owned(), pid.parse().unwrap()));
    }

    fn pid(&mut self, name: &str) -> i32 {
        loop {
            if let Some((_, pid)) = self.pids.iter().find(|(known, _)| known == name) {
                return *pid;
            }
            let line = self.family.recv_timeout(HANG).expect(name);
            self.note(&line);
        }
    }

    fn all_end(&mut self) -> Result<(), String> {
        loop {
            match self.family.recv_timeout(HANG) {
                Ok(line) => self.note(&line),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    let left: Vec<_> = self.pids.iter().filter(|(_, pid)| running(*pid)).collect();
                    return Err(format!("still running: {left:?}"));
                }
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        while let Ok(line) = self.family.try_recv() {
            self.note(&line);
        }
        for (_, pid) in &self.pids {
            for target in [-*pid, *pid] {
                signal(target, SIGKILL);
            }
        }
        if let Some(server) = &mut self.sshd {
            let _ = server.kill();
            let _ = server.wait();
        }
    }
}

fn named_lines(pipe: PathBuf) -> Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let pipe = std::fs::File::open(pipe).unwrap();
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
    });
    receiver
}

fn lines<T: Send + 'static>(
    source: impl Read + Send + 'static,
    parse: impl Fn(&str) -> T + Send + 'static,
) -> Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(source).lines().map_while(Result::ok) {
            if sender.send(parse(&line)).is_err() {
                return;
            }
        }
    });
    receiver
}

fn agent_command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aac-agent"));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("HOME", root)
        .env("CCS_HOME", root);
    command
}

fn request(args: Value) -> String {
    json!({
        "protocol": 1, "verb": "signin-session", "id": "signin-fixture",
        "deadlineMs": 900_000, "args": args,
    })
    .to_string()
        + "\n"
}

impl Case {
    fn start(fixture: &Fixture) -> Self {
        let mut stage = Stage::set(fixture);
        let root = stage.dir.path().canonicalize().unwrap();
        let command = stage.command.clone();
        let (provider, origin) = if fixture.shape == Piped {
            ("antigravity", "https://accounts.google.com")
        } else {
            ("codex", "https://auth.openai.com")
        };
        let kind = if fixture.shape == Piped || fixture.supervised {
            "supervised-cli"
        } else {
            "device-code"
        };
        let writer = stage.writer.take();
        let writer_fd = writer.as_ref().map(AsRawFd::as_raw_fd);
        let mut agent = agent_command(&root);
        #[allow(unsafe_code)]
        unsafe {
            agent.pre_exec(move || {
                if let Some(fd) = writer_fd
                    && libc::dup2(fd, FAMILY_FD) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut agent = agent.spawn().unwrap();
        drop(writer);
        let mut input = agent.stdin.take().unwrap();
        input
            .write_all(
                request(json!({
                    "action": "start", "ccs": root, "provider": provider, "kind": kind,
                    "mode": "add", "profileName": "fixture", "platform": "ubuntu",
                    "allowedOrigins": [origin], "timeoutMs": fixture.timeout_ms,
                    "jobId": JOB_ID, "frontDoorPid": std::process::id(), "command": command,
                }))
                .as_bytes(),
            )
            .unwrap();
        let events = lines(agent.stdout.take().unwrap(), |line| {
            serde_json::from_str(line).unwrap()
        });
        Self {
            stage,
            agent,
            input: Some(input),
            events,
        }
    }

    fn send(&mut self, control: Value) {
        let line = control.to_string() + "\n";
        self.input
            .as_mut()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
    }

    fn cancel(&mut self) {
        self.send(json!({"cancel": true}));
    }

    fn event(&mut self) -> Value {
        self.events.recv_timeout(HANG).expect("agent event")
    }

    fn wait_for(&mut self, state: &str) {
        loop {
            let event = self.event();
            assert_eq!(event["type"], "progress", "before {state}: {event}");
            if event["data"]["job"]["state"] == state {
                return;
            }
        }
    }

    fn answer(&mut self) -> String {
        let mut last = Value::Null;
        loop {
            let Ok(event) = self.events.recv_timeout(HANG) else {
                return "no answer".into();
            };
            match event["type"].as_str() {
                Some("progress") => last = event["data"]["job"].clone(),
                Some("result") => {
                    let job = &event["value"]["job"];
                    return format!(
                        "{}/{}{}",
                        job["state"].as_str().unwrap(),
                        job["error"]["code"].as_str().unwrap_or("-"),
                        if event["value"]["installPending"] == true {
                            "/install"
                        } else {
                            ""
                        }
                    );
                }
                _ => {
                    assert_eq!(event["failure"]["cause"], "cancelled", "{event}");
                    assert_eq!(last["state"], "cancelled", "{event}");
                    return "cancelled".into();
                }
            }
        }
    }

    fn process_in_the_journal(&self) -> i32 {
        let journal = self.dir.path().join(format!("signin-jobs/{JOB_ID}.json"));
        let deadline = Instant::now() + HANG;
        loop {
            let named = std::fs::read(&journal)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|entry| entry["relay"]["pid"].as_i64());
            if let Some(pid) = named {
                return i32::try_from(pid).unwrap();
            }
            assert!(Instant::now() < deadline, "the journal names no process");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn second_call(&self, action: &str) {
        let root = self.dir.path().canonicalize().unwrap();
        let mut agent = agent_command(&root).spawn().unwrap();
        let args = json!({"action": action, "ccs": root, "jobId": JOB_ID});
        agent
            .stdin
            .take()
            .unwrap()
            .write_all(request(args).as_bytes())
            .unwrap();
        assert!(agent.wait().unwrap().success(), "{action}");
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = self.agent.kill();
        let _ = self.agent.wait();
    }
}

fn signal(pid: i32, signal: Signal) {
    let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), signal);
}

fn running(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

fn stop(case: &Case) {
    signal(i32::try_from(case.agent.id()).unwrap(), SIGKILL);
}

fn together<T: Sync>(cases: &[T], check: impl Fn(&T) -> Result<(), String> + Sync) {
    let failures = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for case in cases {
            scope.spawn(|| {
                if let Err(failure) = check(case) {
                    failures.lock().unwrap().push(failure);
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_cancel_leaves_no_cli_and_claims_only_a_seen_end() {
    let mut cases = Vec::new();
    for ignored in ["HUP", "HUP TERM"] {
        cases.push((ignored, Piped, 0.0));
        cases.push((ignored, Far, 0.0));
        for hold in [0.0, 0.3, 0.6, 1.0, 2.0, 3.0] {
            cases.push((ignored, Relay, hold));
        }
    }
    together(&cases, |(ignored, shape, hold)| {
        let named = format!("ignoring {ignored}, {shape:?}, held {hold} s");
        let script = format!("trap '' {ignored}\n{RUN_FOREVER}");
        let mut case = Case::start(&Fixture {
            script: &script,
            shape: *shape,
            hold: *hold,
            ..Default::default()
        });
        let cli = case.pid("cli");
        case.pid("child");
        case.cancel();
        let answer = case.answer();
        let running_at_the_answer = running(cli);
        case.all_end()
            .map_err(|left| format!("{named}: answered {answer}, {left}"))?;
        match answer.as_str() {
            "cancelled" if running_at_the_answer => {
                Err(format!("{named}: answered cancelled while the CLI ran"))
            }
            "cancelled" | "failed/still_running" => Ok(()),
            other => Err(format!("{named}: answered {other}")),
        }
    });
}

#[test]
fn the_relay_ends_the_cli_when_its_agent_is_gone() {
    let quiet = format!("trap '' HUP TERM\n{RUN_FOREVER}");
    let chatty = "trap '' HUP TERM\necho cli $$ > /dev/fd/200\nwhile :; do echo output; done\n";
    let cases = [
        ("quiet, not cancelled", quiet.as_str(), 0.0, None),
        ("chatty, not cancelled", chatty, 0.0, None),
        ("at the cancel", quiet.as_str(), 0.0, Some(0)),
        ("in the grace", quiet.as_str(), 0.0, Some(300)),
        ("in the grace, chatty", chatty, 0.0, Some(300)),
        ("relay held", quiet.as_str(), 2.0, Some(300)),
    ];
    together(&cases, |(name, script, hold, cancelled_ms)| {
        let mut case = Case::start(&Fixture {
            script,
            hold: *hold,
            ..Default::default()
        });
        case.pid("cli");
        if let Some(ms) = cancelled_ms {
            case.cancel();
            thread::sleep(Duration::from_millis(*ms));
        }
        stop(&case);
        case.all_end().map_err(|left| format!("{name}: {left}"))
    });
}

#[test]
fn a_second_call_never_takes_the_relay_from_a_running_cli() {
    let script = format!("trap '' HUP TERM\n{RUN_FOREVER}");
    let cases = [
        ("get", Relay, true, 0.0),
        ("get", Relay, true, 3.0),
        ("get", Piped, true, 0.0),
        ("cancel", Relay, false, 3.0),
    ];
    together(&cases, |(action, shape, agent_dies, hold)| {
        let mut case = Case::start(&Fixture {
            script: &script,
            shape: *shape,
            hold: *hold,
            ..Default::default()
        });
        case.pid("cli");
        case.process_in_the_journal();
        if *agent_dies {
            stop(&case);
            let _ = case.agent.wait();
        }
        case.second_call(action);
        case.all_end()
            .map_err(|left| format!("{action}, {shape:?}, held {hold} s: {left}"))
    });
}

#[test]
fn a_helper_on_the_terminal_does_not_delay_the_end() {
    let page = CODE_PAGE.trim_end();
    let cases = [
        ("cancel", Relay, "wait\n", "cancelled"),
        ("cancel", Far, "wait\n", "cancelled"),
        ("exit 0", Relay, "exit 0\n", "verifying/-/install"),
        ("exit 0", Far, "exit 0\n", "verifying/-/install"),
        ("exit 1", Relay, "exit 1\n", "failed/provider_denied"),
    ];
    together(&cases, |(name, shape, end, expected)| {
        let gate = tempfile::tempdir().unwrap();
        let release = gate.path().join("release");
        nix::unistd::mkfifo(&release, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let script = format!(
            "echo cli $$ > /dev/fd/200\npage=$({page})\n/usr/bin/python3 -c '{HELPER_ON_THE_TERMINAL}' \"$page\" &\nread line < '{}'\n{end}",
            release.display()
        );
        let mut case = Case::start(&Fixture {
            script: &script,
            shape: *shape,
            ..Default::default()
        });
        case.wait_for("waiting");
        let helper = case.pid("helper");
        std::fs::write(&release, "go\n").unwrap();
        if *name == "cancel" {
            case.cancel();
        }
        let answer = case.answer();
        if !running(helper) {
            return Err(format!(
                "{name}: the helper ended, so the case proves nothing"
            ));
        }
        signal(helper, SIGKILL);
        if answer != *expected {
            return Err(format!(
                "{name}, {shape:?}: answered {answer}, expected {expected}"
            ));
        }
        case.all_end().map_err(|left| format!("{name}: {left}"))
    });
}

#[test]
fn a_closed_input_waits_for_the_stop_without_spinning() {
    let script = format!("trap '' HUP TERM\n{RUN_FOREVER}");
    let mut case = Case::start(&Fixture {
        script: &script,
        ..Default::default()
    });
    case.pid("child");
    case.input.take();
    assert_eq!(case.answer(), "failed/server_restarted");
    #[allow(unsafe_code)]
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        let pid = i32::try_from(case.agent.id()).unwrap();
        assert_eq!(
            libc::wait4(pid, std::ptr::null_mut(), 0, &raw mut usage),
            pid
        );
        usage
    };
    let spent: i64 = [usage.ru_utime, usage.ru_stime]
        .into_iter()
        .map(|time| TimeVal::from(time).num_milliseconds())
        .sum();
    println!("closed_input_cpu_ms={spent}");
    assert!(spent < 500, "the wait used {spent} ms of processor time");
    case.all_end().unwrap();
}

#[test]
fn every_other_ending_keeps_its_answer() {
    let url = "printf 'https://auth.openai.com/authorize\\n'\n";
    let page = |end: &str| format!("{CODE_PAGE}{end}");
    let plain = |script: String| Fixture {
        script: Box::leak(script.into_boxed_str()),
        ..Default::default()
    };
    let far = |script: String| Fixture {
        shape: Far,
        ..plain(script)
    };
    let cases = [
        (plain(page("exit 0\n")), "verifying/-/install"),
        (plain(page("exit 1\n")), "failed/provider_denied"),
        (plain("exit 0\n".into()), "failed/unexpected_output"),
        (plain("exit 127\n".into()), "failed/tool_missing"),
        (
            Fixture {
                file: Some("/nonexistent/fake-cli"),
                ..Default::default()
            },
            "failed/tool_missing",
        ),
        (
            Fixture {
                file: Some("/nonexistent/fake-cli"),
                shape: Piped,
                ..Default::default()
            },
            "failed/tool_missing",
        ),
        (far(page("exit 0\n")), "verifying/-/install"),
        (far(page("exit 1\n")), "failed/provider_denied"),
        (
            Fixture {
                file: Some("/nonexistent/fake-cli"),
                shape: Far,
                ..Default::default()
            },
            "failed/tool_missing",
        ),
        (
            Fixture {
                shape: Away,
                ..Default::default()
            },
            "failed/unexpected_output",
        ),
        (
            plain("echo https://elsewhere.example/x\nsleep 100000\n".into()),
            "failed/unexpected_output",
        ),
        (
            Fixture {
                timeout_ms: 1_500,
                ..plain(page("sleep 100000\n"))
            },
            "expired/timeout",
        ),
        (
            Fixture {
                supervised: true,
                ..plain(format!("{url}read code\n[ \"$code\" = right ]\n"))
            },
            "failed/provider_denied",
        ),
        (
            plain(format!(
                "trap 'exit 0' HUP TERM\necho cli $$ > /dev/fd/200\n{CODE_PAGE}while :; do sleep 0.1; done\n"
            )),
            "cancelled",
        ),
    ];
    together(&cases, |(fixture, expected)| {
        let mut case = Case::start(fixture);
        if fixture.supervised {
            case.wait_for("awaiting_code");
            case.send(json!({"input": "wrong"}));
        } else if *expected == "cancelled" {
            case.wait_for("waiting");
            case.cancel();
        }
        let answer = case.answer();
        if answer != *expected {
            return Err(format!(
                "{:?}: answered {answer}, expected {expected}",
                fixture.script
            ));
        }
        case.all_end()
            .map_err(|left| format!("{:?}: {left}", fixture.script))
    });
}

#[test]
fn a_cli_on_another_computer_ends_with_its_sign_in() {
    let endings = ["cancel", "cut", "agent killed", "second call"];
    together(&endings, |ending| {
        let folder = tempfile::tempdir().unwrap();
        let login = folder.path().join("login");
        let script = format!(
            "trap '' HUP TERM\necho cli $$ > /dev/fd/200\n{CODE_PAGE}sleep 5\necho saved > '{}'\n",
            login.display()
        );
        let mut case = Case::start(&Fixture {
            script: &script,
            shape: Far,
            ..Default::default()
        });
        let cli = case.pid("cli");
        case.wait_for("waiting");
        let client = case.process_in_the_journal();
        match *ending {
            "cancel" => case.cancel(),
            "cut" => signal(client, SIGKILL),
            "agent killed" => stop(&case),
            _ => case.second_call("cancel"),
        }
        if *ending != "agent killed" {
            let answer = case.answer();
            let seen = answer == "cancelled" && !running(cli);
            if answer != "failed/still_running" && !(seen && *ending != "cut") {
                return Err(format!("{ending}: answered {answer}"));
            }
        }
        case.all_end().map_err(|left| format!("{ending}: {left}"))?;
        if login.exists() {
            return Err(format!("{ending}: the CLI saved its login afterwards"));
        }
        Ok(())
    });
}

#[test]
fn an_expiry_after_the_page_ends_the_cli_and_stays_an_expiry() {
    let stubborn =
        format!("trap '' HUP TERM\necho cli $$ > /dev/fd/200\n{CODE_PAGE}sleep 100000\n");
    let page = CODE_PAGE.trim_end();
    let helper = format!(
        "echo cli $$ > /dev/fd/200\npage=$({page})\n/usr/bin/python3 -c '{HELPER_ON_THE_TERMINAL}' \"$page\" &\nwait\n"
    );
    let cases = [
        (Relay, &stubborn, false),
        (Relay, &helper, true),
        (Far, &stubborn, false),
        (Piped, &stubborn, false),
    ];
    together(&cases, |(shape, script, helped)| {
        let mut stage = Stage::set(&Fixture {
            script,
            shape: *shape,
            ..Default::default()
        });
        let mut command = process::Command {
            file: stage.command["file"].as_str().unwrap().to_owned(),
            args: serde_json::from_value(stage.command["args"].clone()).unwrap(),
            env: serde_json::from_value(stage.command["env"].clone()).unwrap(),
            pty: *shape == Relay,
        };
        if matches!(shape, Relay | Piped) {
            let pipe = stage.dir.path().join("family");
            nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
            let cli = command.args.pop().unwrap_or(command.file);
            let mut held = vec![
                "/usr/bin/python3".to_owned(),
                "-c".into(),
                HOLD_THE_NAMED_PIPE.into(),
                pipe.display().to_string(),
                cli,
            ];
            if *shape == Piped {
                held = relay_argv(false, held);
            }
            command.file = held.remove(0);
            command.args = held;
            stage.writer = None;
            stage.family = named_lines(pipe);
        }
        let expiry = Duration::from_secs(900);
        let spec = Spec {
            provider: "codex".into(),
            kind: Kind::DeviceCode,
            mode: "add".into(),
            account_id: None,
            profile_name: Some("fixture".into()),
            platform: "ubuntu".into(),
            allowed_origins: vec!["https://auth.openai.com".into()],
            timeout_ms: u64::try_from(expiry.as_millis()).unwrap(),
            first_output_timeout_ms: jobs::FIRST_OUTPUT_TIMEOUT_MS,
            command,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let answer = runtime.block_on(async {
            let spawner: jobs::Spawner = std::sync::Arc::new(process::spawn);
            let (_control, mut events) =
                jobs::start(JOB_ID.into(), spec, jobs::system_clock(), spawner, None);
            loop {
                match events.recv().await.unwrap() {
                    SessionEvent::Job(job) if job["state"] == "waiting" => {
                        tokio::time::pause();
                        tokio::time::advance(expiry).await;
                        tokio::time::resume();
                    }
                    SessionEvent::Job(_) => {}
                    SessionEvent::Result(value) => {
                        let job = &value["job"];
                        return format!("{}/{}", job["state"], job["error"]["code"]);
                    }
                    SessionEvent::Stopped => return "stopped".to_owned(),
                }
            }
        });
        if *helped {
            signal(stage.pid("helper"), SIGKILL);
        }
        if answer != r#""expired"/"timeout""# {
            return Err(format!("{shape:?}: answered {answer}"));
        }
        stage.all_end().map_err(|left| format!("{shape:?}: {left}"))
    });
}

#[test]
fn a_relay_that_others_end_is_not_a_seen_end() {
    let script = format!(
        "trap '' HUP TERM\nsleep 100000 &\necho child $! > /dev/fd/200\necho cli $$ > /dev/fd/200\ntrap 'kill -9 $PPID' TERM\n{CODE_PAGE}while :; do wait; done\n"
    );
    together(&[true, false], |cancelled| {
        let mut case = Case::start(&Fixture {
            script: &script,
            ..Default::default()
        });
        let cli = case.pid("cli");
        case.wait_for("waiting");
        if *cancelled {
            case.cancel();
        } else {
            signal(case.process_in_the_journal(), SIGKILL);
        }
        let answer = case.answer();
        if answer != "failed/still_running" || !running(cli) {
            return Err(format!(
                "cancelled: {cancelled}: answered {answer}, the CLI runs: {}",
                running(cli)
            ));
        }
        Ok(())
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_the_cli_abandons_becomes_the_agents_own() {
    let mut case = Case::start(&Fixture {
        script: "(sh -c 'echo orphan $$ > /dev/fd/200; exec sleep 100000' &)\necho cli $$ > /dev/fd/200\nexec sleep 100000\n",
        ..Default::default()
    });
    case.pid("cli");
    let orphan = case.pid("orphan");
    let status = std::fs::read_to_string(format!("/proc/{orphan}/status")).unwrap();
    let parent = status
        .lines()
        .find_map(|line| line.strip_prefix("PPid:"))
        .unwrap();
    assert_eq!(parent.trim(), case.agent.id().to_string());
}

#[test]
fn a_child_that_still_saves_after_a_successful_end_keeps_its_chance() {
    let mut shapes = vec![Far];
    if cfg!(target_os = "linux") {
        shapes.push(Relay);
    }
    together(&shapes, |shape| {
        let folder = tempfile::tempdir().unwrap();
        let login = folder.path().join("login");
        let script = format!(
            "trap '' HUP\n{CODE_PAGE}(sleep 0.2; echo saved > '{}') &\nexit 0\n",
            login.display()
        );
        let mut case = Case::start(&Fixture {
            script: &script,
            shape: *shape,
            ..Default::default()
        });
        let answer = case.answer();
        if answer != "verifying/-/install" || !login.exists() {
            return Err(format!(
                "{shape:?}: answered {answer}, saved by then: {}",
                login.exists()
            ));
        }
        case.all_end().map_err(|left| format!("{shape:?}: {left}"))
    });
}

#[test]
fn three_hundred_cancels_around_the_start_leave_no_cli() {
    const TRIALS: u32 = 300;
    let script = format!("trap '' HUP\n{RUN_FOREVER}");
    let start = || {
        Case::start(&Fixture {
            script: &script,
            ..Default::default()
        })
    };
    let start_times = Mutex::new(Vec::new());
    together(&[(); 4], |()| {
        let asked = Instant::now();
        let mut case = start();
        case.pid("cli");
        start_times.lock().unwrap().push(asked.elapsed());
        Ok(())
    });
    let slowest_start = start_times.into_inner().unwrap().into_iter().max().unwrap();
    let window = (slowest_start * 2).max(Duration::from_millis(98));
    let next = AtomicU32::new(0);
    let started = AtomicU32::new(0);
    let unconfirmed = AtomicU32::new(0);
    together(&[(); 4], |()| {
        loop {
            let trial = next.fetch_add(1, Ordering::SeqCst);
            if trial >= TRIALS {
                return Ok(());
            }
            let mut case = start();
            if trial.is_multiple_of(10) {
                case.pid("cli");
            } else {
                thread::sleep(window * trial / TRIALS);
            }
            case.cancel();
            let answer = case.answer();
            if answer == "failed/still_running" {
                unconfirmed.fetch_add(1, Ordering::SeqCst);
            } else if answer != "cancelled" {
                return Err(format!("trial {trial}: answered {answer}"));
            }
            case.all_end()
                .map_err(|left| format!("trial {trial}: answered {answer}, {left}"))?;
            if !case.pids.is_empty() {
                started.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    println!(
        "sweep_window_ms={} sweep_started={} sweep_unconfirmed={}",
        window.as_millis(),
        started.load(Ordering::SeqCst),
        unconfirmed.load(Ordering::SeqCst)
    );
}
