//! Real agent cancellation, relay stopping and exit-bound tests against fake CLIs.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const JOB_ID: &str = "job_0123456789abcdef";
const DEVICE_OUTPUT: &str = "Open this link\n   https://auth.openai.com/codex/device?state=PRIVATE\nEnter this code\n   ABCD-12345\n";

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

fn write_script(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("fake-cli");
    fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&path, permissions).unwrap();
    path
}

fn signin_script(dir: &Path, traps: &str, output: bool, exit_marker: bool) -> String {
    let cli_pid = shell_quote(&dir.join("cli.pid"));
    let child_pid = shell_quote(&dir.join("child.pid"));
    let exited = shell_quote(&dir.join("exited"));
    let mut script = format!("{traps}\n");
    if exit_marker {
        script.push_str(&format!("trap 'touch {exited}; exit 0' TERM\n"));
    }
    script.push_str(&format!(
        "echo $$ > {cli_pid}\nsleep 30 &\necho $! > {child_pid}\n"
    ));
    if output {
        script.push_str(&format!("printf '{DEVICE_OUTPUT}'\n"));
    }
    script.push_str("wait\n");
    if exit_marker {
        script.push_str(&format!("touch {exited}\n"));
    }
    script
}

fn read_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(target_os = "linux")]
fn process_running(pid: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some((_, rest)) = stat.rsplit_once(") ") else {
        return true;
    };
    !matches!(rest.as_bytes().first(), Some(b'Z') | Some(b'X'))
}

#[cfg(not(target_os = "linux"))]
fn process_running(pid: u32) -> bool {
    let output = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .output();
    output.is_ok_and(|output| {
        let state = String::from_utf8_lossy(&output.stdout).trim().to_string();
        output.status.success()
            && !state.is_empty()
            && !state.starts_with('Z')
            && !state.starts_with('X')
    })
}

fn kill_pid(pid: u32) {
    let Ok(raw) = i32::try_from(pid) else {
        return;
    };
    if raw <= 0 {
        return;
    }
    let pid = nix::unistd::Pid::from_raw(raw);
    let _ = nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL);
    let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL);
}

fn marker_processes(dir: &Path) -> Vec<u32> {
    let mut found = Vec::new();
    #[cfg(target_os = "linux")]
    {
        let marker = dir.as_os_str().as_bytes();
        let Ok(entries) = fs::read_dir("/proc") else {
            return found;
        };
        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            if pid == std::process::id() {
                continue;
            }
            let Ok(cmdline) = fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            if cmdline.windows(marker.len()).any(|window| window == marker) {
                found.push(pid);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let Ok(output) = Command::new("/bin/ps")
            .args(["-axo", "pid=,command="])
            .output()
        else {
            return found;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let marker = dir.to_string_lossy();
        for line in text.lines() {
            let line = line.trim_start();
            let Some(end) = line.find(char::is_whitespace) else {
                continue;
            };
            let Ok(pid) = line[..end].parse::<u32>() else {
                continue;
            };
            if pid != std::process::id() && line[end..].contains(marker.as_ref()) {
                found.push(pid);
            }
        }
    }
    found
}

struct ProcessGuard {
    dir: PathBuf,
    tracked: Vec<PathBuf>,
    armed: bool,
}

impl ProcessGuard {
    fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            tracked: Vec::new(),
            armed: true,
        }
    }

    fn track(&mut self, path: PathBuf) {
        self.tracked.push(path);
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    fn kill_tracked(&self) {
        for path in &self.tracked {
            if let Some(pid) = read_pid(path) {
                kill_pid(pid);
            }
        }
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        self.kill_tracked();
        if self.armed {
            let own = std::process::id();
            let own_group = nix::unistd::getpgid(None).ok().map(|pid| pid.as_raw());
            for pid in marker_processes(&self.dir) {
                if pid == own {
                    continue;
                }
                if let Ok(raw) = i32::try_from(pid) {
                    let nix_pid = nix::unistd::Pid::from_raw(raw);
                    if let Ok(group) = nix::unistd::getpgid(Some(nix_pid))
                        && Some(group.as_raw()) != own_group
                    {
                        let _ = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
                    }
                    let _ = nix::sys::signal::kill(nix_pid, nix::sys::signal::Signal::SIGKILL);
                }
            }
        }
    }
}

struct AgentSession {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<Value>,
    reader: Option<JoinHandle<()>>,
}

impl AgentSession {
    fn send(&mut self, value: &Value) {
        let stdin = self.stdin.as_mut().expect("agent stdin");
        let mut bytes = serde_json::to_vec(value).expect("control JSON");
        bytes.push(b'\n');
        stdin.write_all(&bytes).expect("agent control");
        stdin.flush().expect("agent control flush");
    }

    fn cancel(&mut self) {
        self.send(&json!({"cancel": true}));
    }

    fn recv(&mut self, deadline: Instant) -> Value {
        let remaining = deadline.saturating_duration_since(Instant::now());
        self.events
            .recv_timeout(remaining)
            .unwrap_or_else(|_| panic!("agent event timeout"))
    }

    fn wait_job_state(&mut self, state: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            let event = self.recv(deadline);
            match event["type"].as_str() {
                Some("progress") => {
                    if event["data"]["job"]["state"].as_str() == Some(state) {
                        return;
                    }
                }
                Some("result" | "failure") => panic!("session ended before {state}: {event}"),
                _ => panic!("unexpected agent event: {event}"),
            }
        }
    }

    fn wait_terminal(&mut self, timeout: Duration) -> (Value, Vec<Value>) {
        let deadline = Instant::now() + timeout;
        let mut jobs = Vec::new();
        loop {
            let event = self.recv(deadline);
            match event["type"].as_str() {
                Some("progress") => jobs.push(event["data"]["job"].clone()),
                Some("result" | "failure") => return (event, jobs),
                _ => panic!("unexpected agent event: {event}"),
            }
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("agent wait") {
                return status;
            }
            if Instant::now() >= deadline {
                panic!("agent did not exit");
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for AgentSession {
    fn drop(&mut self) {
        self.stdin.take();
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn spawn_agent(root: &Path, ccs: &Path, args: Value) -> AgentSession {
    let request = json!({
        "protocol": 1,
        "verb": "signin-session",
        "id": "signin-cancel-fixture",
        "deadlineMs": 900_000,
        "args": args,
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("HOME", root)
        .env("CCS_HOME", ccs)
        .spawn()
        .expect("agent process");
    let stdout = child.stdout.take().expect("agent stdout");
    let stdin = child.stdin.take().expect("agent stdin");
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let value = serde_json::from_str(trimmed)
                        .unwrap_or_else(|_| json!({"type": "invalid", "line": trimmed}));
                    if tx.send(value).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut session = AgentSession {
        child,
        stdin: Some(stdin),
        events: rx,
        reader: Some(reader),
    };
    session.send(&request);
    session
}

fn command_json(
    dir: &Path,
    script: &Path,
    extra_env: &BTreeMap<String, String>,
    driver: Option<(&Path, &str)>,
) -> Value {
    let mut env = serde_json::Map::new();
    env.insert(
        "PATH".into(),
        json!(std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into())),
    );
    env.insert("PYTHONPATH".into(), json!(dir.to_string_lossy()));
    for (key, value) in extra_env {
        env.insert(key.clone(), json!(value));
    }
    let mut command = json!({
        "file": script.to_string_lossy(),
        "args": [],
        "env": env,
        "pty": driver.is_none(),
    });
    if let Some((token_path, origin)) = driver {
        command["antigravityDriver"] = json!({
            "tokenPath": token_path.to_string_lossy(),
            "origin": origin,
        });
    }
    command
}

fn signin_args(ccs: &Path, provider: &str, kind: &str, origins: &[&str], command: Value) -> Value {
    json!({
        "action": "start",
        "ccs": ccs.to_string_lossy(),
        "provider": provider,
        "kind": kind,
        "mode": "add",
        "profileName": "fixture",
        "platform": "ubuntu",
        "allowedOrigins": origins,
        "timeoutMs": 900_000,
        "firstOutputTimeoutMs": 30_000,
        "jobId": JOB_ID,
        "frontDoorPid": std::process::id(),
        "command": command,
    })
}

fn wait_files(paths: &[&Path], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if paths.iter().all(|path| path.exists()) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn wait_gone(pids: &[u32], timeout: Duration) -> Vec<u32> {
    let deadline = Instant::now() + timeout;
    loop {
        let alive: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| process_running(*pid))
            .collect();
        if alive.is_empty() || Instant::now() >= deadline {
            return alive;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn pids_in(dir: &Path) -> Vec<u32> {
    ["cli.pid", "child.pid"]
        .iter()
        .filter_map(|name| read_pid(&dir.join(name)))
        .collect()
}

fn assert_cancelled(event: &Value) {
    assert_eq!(event["type"], "failure", "{event}");
    assert_eq!(event["failure"]["cause"], "cancelled", "{event}");
}

fn start_codex_case(
    root: &Path,
    dir: &Path,
    script: &Path,
    extra_env: &BTreeMap<String, String>,
) -> (ProcessGuard, AgentSession) {
    let mut guard = ProcessGuard::new(dir);
    guard.track(dir.join("cli.pid"));
    guard.track(dir.join("child.pid"));
    let ccs = dir.join("ccs");
    fs::create_dir_all(&ccs).unwrap();
    let command = command_json(dir, script, extra_env, None);
    let args = signin_args(
        &ccs,
        "codex",
        "device-code",
        &["https://auth.openai.com"],
        command,
    );
    let session = spawn_agent(root, &ccs, args);
    (guard, session)
}

fn start_antigravity_case(root: &Path, dir: &Path, script: &Path) -> (ProcessGuard, AgentSession) {
    let mut guard = ProcessGuard::new(dir);
    guard.track(dir.join("cli.pid"));
    guard.track(dir.join("child.pid"));
    let ccs = dir.join("ccs");
    fs::create_dir_all(&ccs).unwrap();
    let token = dir.join("token.json");
    let command = command_json(
        dir,
        script,
        &BTreeMap::new(),
        Some((&token, "https://accounts.google.com")),
    );
    let args = signin_args(
        &ccs,
        "antigravity",
        "supervised-cli",
        &["https://accounts.google.com"],
        command,
    );
    let session = spawn_agent(root, &ccs, args);
    (guard, session)
}

struct TestRoot {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl TestRoot {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        Self { _dir: dir, path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

#[test]
fn relay_held_one_second_behind_the_fork_stops_a_hup_ignoring_cli_after_cancel() {
    let root = TestRoot::new();
    let dir = root.path().join("case");
    fs::create_dir(&dir).unwrap();
    let fork_marker = dir.join("forked");
    fs::write(
        dir.join("sitecustomize.py"),
        concat!(
            "import os, pty, time\n",
            "_original_fork = pty.fork\n",
            "def _fork():\n",
            "    pid, fd = _original_fork()\n",
            "    if pid != 0:\n",
            "        open(os.environ['AAC_FORK_MARKER'], 'w').close()\n",
            "        time.sleep(1)\n",
            "    return pid, fd\n",
            "pty.fork = _fork\n",
        ),
    )
    .unwrap();
    let script = write_script(&dir, &signin_script(&dir, "trap '' HUP", false, false));
    let mut extra = BTreeMap::new();
    extra.insert(
        "AAC_FORK_MARKER".into(),
        fork_marker.to_string_lossy().into_owned(),
    );
    let (mut guard, mut session) = start_codex_case(root.path(), &dir, &script, &extra);
    assert!(
        wait_files(
            &[&dir.join("cli.pid"), &dir.join("child.pid")],
            Duration::from_secs(5)
        ),
        "the CLI started behind the fork gate"
    );
    session.cancel();
    let started = Instant::now();
    let (event, jobs) = session.wait_terminal(Duration::from_secs(6));
    let elapsed = started.elapsed();
    assert_cancelled(&event);
    assert_eq!(jobs.last().unwrap()["state"], "cancelled");
    let status = session.wait_exit(Duration::from_secs(3));
    assert_eq!(status.code(), Some(1));
    let pids = pids_in(&dir);
    let alive = wait_gone(&pids, Duration::from_secs(2));
    assert!(
        alive.is_empty(),
        "CLI survived after the held-fork cancel: {alive:?}"
    );
    println!("held_fork_cancel_ms={}", elapsed.as_millis());
    guard.disarm();
}

#[test]
fn program_ignoring_hup_and_term_is_stopped_after_cancel() {
    let root = TestRoot::new();
    let dir = root.path().join("case");
    fs::create_dir(&dir).unwrap();
    let script = write_script(&dir, &signin_script(&dir, "trap '' HUP TERM", false, false));
    let (mut guard, mut session) = start_codex_case(root.path(), &dir, &script, &BTreeMap::new());
    assert!(
        wait_files(
            &[&dir.join("cli.pid"), &dir.join("child.pid")],
            Duration::from_secs(3)
        ),
        "the ignoring CLI started"
    );
    session.cancel();
    let started = Instant::now();
    let (event, jobs) = session.wait_terminal(Duration::from_secs(6));
    let elapsed = started.elapsed();
    assert_cancelled(&event);
    assert_eq!(jobs.last().unwrap()["state"], "cancelled");
    let status = session.wait_exit(Duration::from_secs(3));
    assert_eq!(status.code(), Some(1));
    let pids = pids_in(&dir);
    let alive = wait_gone(&pids, Duration::from_secs(2));
    assert!(
        alive.is_empty(),
        "signal-ignoring CLI survived after cancel: {alive:?}"
    );
    println!("ignore_both_cancel_ms={}", elapsed.as_millis());
    guard.disarm();
}

#[test]
fn antigravity_program_ignoring_signals_is_stopped_after_cancel() {
    let root = TestRoot::new();
    let dir = root.path().join("case");
    fs::create_dir(&dir).unwrap();
    let script = write_script(&dir, &signin_script(&dir, "trap '' HUP TERM", false, false));
    let (mut guard, mut session) = start_antigravity_case(root.path(), &dir, &script);
    assert!(
        wait_files(
            &[&dir.join("cli.pid"), &dir.join("child.pid")],
            Duration::from_secs(5)
        ),
        "the Antigravity CLI started"
    );
    session.cancel();
    let started = Instant::now();
    let (event, jobs) = session.wait_terminal(Duration::from_secs(6));
    let elapsed = started.elapsed();
    assert_cancelled(&event);
    assert_eq!(jobs.last().unwrap()["state"], "cancelled");
    let status = session.wait_exit(Duration::from_secs(3));
    assert_eq!(status.code(), Some(1));
    let pids = pids_in(&dir);
    let alive = wait_gone(&pids, Duration::from_secs(2));
    assert!(
        alive.is_empty(),
        "signal-ignoring Antigravity CLI survived after cancel: {alive:?}"
    );
    println!("antigravity_ignore_cancel_ms={}", elapsed.as_millis());
    guard.disarm();
}

#[test]
fn normal_signin_finishes() {
    let root = TestRoot::new();
    let dir = root.path().join("case");
    fs::create_dir(&dir).unwrap();
    let script = write_script(&dir, &format!("printf '{DEVICE_OUTPUT}'\nexit 0\n"));
    let (_guard, mut session) = start_codex_case(root.path(), &dir, &script, &BTreeMap::new());
    let (event, jobs) = session.wait_terminal(Duration::from_secs(8));
    assert_eq!(event["type"], "result", "{event}");
    assert_eq!(event["value"]["installPending"], true);
    assert_eq!(event["value"]["job"]["state"], "verifying");
    assert_eq!(
        event["value"]["job"]["verification"]["userCode"],
        "ABCD-12345"
    );
    assert!(jobs.iter().any(|job| job["state"] == "waiting"));
    let status = session.wait_exit(Duration::from_secs(3));
    assert_eq!(status.code(), Some(0));
}

#[test]
fn cancel_of_an_instant_stop_cli_is_timed() {
    let root = TestRoot::new();
    let dir = root.path().join("case");
    fs::create_dir(&dir).unwrap();
    let script = write_script(
        &dir,
        &signin_script(&dir, "trap 'exit 0' HUP TERM", true, false),
    );
    let (mut guard, mut session) = start_codex_case(root.path(), &dir, &script, &BTreeMap::new());
    session.wait_job_state("waiting", Duration::from_secs(5));
    assert!(
        wait_files(
            &[&dir.join("cli.pid"), &dir.join("child.pid")],
            Duration::from_secs(2)
        ),
        "the instant-stop CLI started"
    );
    let cancel_sent = Instant::now();
    session.cancel();
    let (event, jobs) = session.wait_terminal(Duration::from_secs(5));
    let terminal = cancel_sent.elapsed();
    assert_cancelled(&event);
    assert_eq!(jobs.last().unwrap()["state"], "cancelled");
    let status = session.wait_exit(Duration::from_secs(3));
    let exit = cancel_sent.elapsed();
    assert_eq!(status.code(), Some(1));
    let pids = pids_in(&dir);
    let alive = wait_gone(&pids, Duration::from_secs(2));
    assert!(alive.is_empty(), "instant-stop CLI survived: {alive:?}");
    assert!(
        exit < Duration::from_millis(750),
        "instant-stop cancel took {exit:?}"
    );
    println!(
        "instant_stop_cancel_terminal_ms={} exit_ms={}",
        terminal.as_millis(),
        exit.as_millis()
    );
    guard.disarm();
}

#[test]
fn cancel_sweep_from_zero_to_98_ms_leaves_no_cli() {
    let root = TestRoot::new();
    let mut survivors = Vec::new();
    let mut started = 0usize;
    for index in 0..300u64 {
        let delay = Duration::from_micros((index * 98_000) / 299);
        let dir = root.path().join(format!("case-{index}"));
        fs::create_dir(&dir).unwrap();
        let script = write_script(&dir, &signin_script(&dir, "trap '' HUP", false, true));
        let (mut guard, mut session) =
            start_codex_case(root.path(), &dir, &script, &BTreeMap::new());
        thread::sleep(delay);
        session.cancel();
        let (event, _jobs) = session.wait_terminal(Duration::from_secs(5));
        assert_eq!(event["type"], "failure", "sweep {index}: {event}");
        assert_eq!(
            event["failure"]["cause"], "cancelled",
            "sweep {index}: {event}"
        );
        let status = session.wait_exit(Duration::from_secs(3));
        assert_eq!(status.code(), Some(1), "sweep {index}");
        let cli_pid_file = dir.join("cli.pid");
        let observed = wait_files(&[&cli_pid_file], Duration::from_millis(150));
        if observed {
            started += 1;
            if !dir.join("exited").exists() {
                let pids = pids_in(&dir);
                let alive: Vec<u32> = pids
                    .into_iter()
                    .filter(|pid| process_running(*pid))
                    .collect();
                if !alive.is_empty() {
                    survivors.push((index, delay, alive));
                    guard.armed = false;
                    guard.kill_tracked();
                }
            }
        }
        guard.disarm();
    }
    println!("sweep_started={started}");
    assert!(
        survivors.is_empty(),
        "cancel sweep left CLIs running: {survivors:?}"
    );
}
