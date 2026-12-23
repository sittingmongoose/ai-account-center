//! The real agent, relay and Antigravity driver against fake CLIs in temporary folders.
//!
//! Every process a case starts inherits the write end of one pipe: the fake CLIs report their
//! pids on it, and its end of file is the moment the last of them is gone.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nix::sys::time::{TimeVal, TimeValLike};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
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
const RELAY_HELD_AFTER_THE_FORK: &str = "import os, pty, time\n_fork = pty.fork\ndef fork():\n    pid, fd = _fork()\n    if pid:\n        time.sleep(float(os.environ['FIXTURE_HOLD']))\n    return pid, fd\npty.fork = fork\n";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Shape {
    #[default]
    Relay,
    Antigravity,
    Pipes,
}
use Shape::{Antigravity, Pipes, Relay};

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

struct Case {
    dir: tempfile::TempDir,
    agent: Child,
    input: Option<ChildStdin>,
    events: Receiver<Value>,
    family: Receiver<String>,
    pids: Vec<(String, i32)>,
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
        let mut command = json!({
            "file": fixture.file.map_or_else(|| json!(script), |file| json!(file)),
            "args": [],
            "env": {
                "PATH": std::env::var("PATH").unwrap(),
                "PYTHONPATH": root,
                "FIXTURE_HOLD": fixture.hold.to_string(),
            },
            "pty": fixture.shape == Relay,
        });
        let (provider, origin) = if fixture.shape == Antigravity {
            ("antigravity", "https://accounts.google.com")
        } else {
            ("codex", "https://auth.openai.com")
        };
        if fixture.shape == Antigravity {
            command["antigravityDriver"] =
                json!({"tokenPath": root.join("token.json"), "origin": origin});
        }
        let kind = if fixture.shape == Antigravity || fixture.supervised {
            "supervised-cli"
        } else {
            "device-code"
        };
        let (family, writer) = std::io::pipe().unwrap();
        let writer_fd = writer.as_raw_fd();
        let mut agent = agent_command(&root);
        #[allow(unsafe_code)]
        unsafe {
            agent.pre_exec(move || {
                if libc::dup2(writer_fd, FAMILY_FD) == -1 {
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
            dir,
            agent,
            input: Some(input),
            events,
            family: lines(family, str::to_owned),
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

    fn reaches_before_expiry(&mut self, state: &str) -> bool {
        loop {
            let event = self.event();
            if event["value"]["job"]["state"] == "expired" {
                return false;
            }
            assert_eq!(event["type"], "progress", "before {state}: {event}");
            if event["data"]["job"]["state"] == state {
                return true;
            }
        }
    }

    fn wait_for(&mut self, state: &str) {
        assert!(self.reaches_before_expiry(state), "expired before {state}");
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

    fn wait_until_the_journal_names_the_process(&self) {
        let journal = self.dir.path().join(format!("signin-jobs/{JOB_ID}.json"));
        let deadline = Instant::now() + HANG;
        while !std::fs::read(&journal)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|entry| entry["relayPid"].is_u64())
        {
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

impl Drop for Case {
    fn drop(&mut self) {
        let _ = self.agent.kill();
        let _ = self.agent.wait();
        while let Ok(line) = self.family.try_recv() {
            self.note(&line);
        }
        for (_, pid) in &self.pids {
            for target in [-*pid, *pid] {
                let _ = nix::sys::signal::kill(
                    nix::unistd::Pid::from_raw(target),
                    nix::sys::signal::Signal::SIGKILL,
                );
            }
        }
    }
}

fn running(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

fn stop(case: &mut Case) {
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(i32::try_from(case.agent.id()).unwrap()),
        nix::sys::signal::Signal::SIGKILL,
    )
    .unwrap();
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
        cases.push((ignored, Antigravity, 0.0));
        cases.push((ignored, Pipes, 0.0));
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
        stop(&mut case);
        case.all_end().map_err(|left| format!("{name}: {left}"))
    });
}

#[test]
fn a_second_call_never_takes_the_relay_from_a_running_cli() {
    let script = format!("trap '' HUP TERM\n{RUN_FOREVER}");
    let cases = [
        ("get", Relay, true, 0.0),
        ("get", Relay, true, 3.0),
        ("get", Antigravity, true, 0.0),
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
        case.wait_until_the_journal_names_the_process();
        if *agent_dies {
            stop(&mut case);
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
        ("cancel", Relay, "wait\n", 900_000, "cancelled"),
        ("cancel", Pipes, "wait\n", 900_000, "cancelled"),
        ("expiry", Relay, "wait\n", 4_000, "expired/timeout"),
        ("exit 0", Relay, "exit 0\n", 900_000, "verifying/-/install"),
        (
            "exit 1",
            Relay,
            "exit 1\n",
            900_000,
            "failed/provider_denied",
        ),
    ];
    together(&cases, |(name, shape, end, timeout_ms, expected)| {
        let gate = tempfile::tempdir().unwrap();
        let release = gate.path().join("release");
        nix::unistd::mkfifo(&release, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let script = format!(
            "echo cli $$ > /dev/fd/200\npage=$({page})\n/usr/bin/python3 -c '{HELPER_ON_THE_TERMINAL}' \"$page\" &\nread line < '{}'\n{end}",
            release.display()
        );
        let mut timeout_ms = *timeout_ms;
        let mut case = loop {
            let mut case = Case::start(&Fixture {
                script: &script,
                shape: *shape,
                timeout_ms,
                ..Default::default()
            });
            if case.reaches_before_expiry("waiting") {
                break case;
            }
            timeout_ms *= 2;
        };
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
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(helper),
            nix::sys::signal::Signal::SIGKILL,
        )
        .unwrap();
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
                shape: Antigravity,
                ..Default::default()
            },
            "failed/tool_missing",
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
