use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

#[derive(Clone)]
pub(crate) struct RunCancel {
    token: aac_transport::CancellationToken,
    deadline: Option<tokio::time::Instant>,
}

impl RunCancel {
    pub(crate) fn disabled() -> Self {
        Self {
            token: aac_transport::CancellationToken::new(),
            deadline: None,
        }
    }

    pub(crate) fn new(
        token: aac_transport::CancellationToken,
        deadline: Option<tokio::time::Instant>,
    ) -> Self {
        Self { token, deadline }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub timed_out: bool,
    pub missing: bool,
}

pub(crate) fn child_env() -> Vec<(String, String)> {
    let allowed = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "SSH_AUTH_SOCK",
        "USERPROFILE",
        "SystemRoot",
        "ComSpec",
        "PATHEXT",
        "ProgramData",
    ];
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| allowed.iter().any(|key| key.eq_ignore_ascii_case(name)))
        .collect();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        let local = Path::new(&home).join(".local/bin");
        if !dirs.contains(&local) {
            dirs.push(local);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        env.retain(|(name, _)| !name.eq_ignore_ascii_case("PATH"));
        env.push(("PATH".to_owned(), path.to_string_lossy().into_owned()));
    }
    env
}

static HELPER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn reap_child(child: &mut std::process::Child, grace: Duration) -> bool {
    let until = std::time::Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(None) => return false,
            Err(_) => return true,
        }
    }
}

fn finish_child(mut child: std::process::Child) {
    let _ = child.kill();
    if !reap_child(&mut child, Duration::from_millis(250)) {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

enum PipeEvent {
    Bytes(Vec<u8>),
    End,
    Error,
}

pub(crate) fn run_sync(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let mut command = std::process::Command::new(file);
    command
        .args(args)
        .env_clear()
        .envs(child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Run {
                missing: true,
                ..Run::default()
            };
        }
        Err(_) => return Run::default(),
    };
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms);
    let Some(child_stdout) = child.stdout.take() else {
        finish_child(child);
        return Run::default();
    };
    let (events, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut reader = std::io::BufReader::new(child_stdout);
        let mut buffer = [0_u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => {
                    let _ = events.send(PipeEvent::End);
                    return;
                }
                Ok(count) => {
                    if events
                        .send(PipeEvent::Bytes(buffer[..count].to_vec()))
                        .is_err()
                    {
                        return;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => {
                    let _ = events.send(PipeEvent::Error);
                    return;
                }
            }
        }
    });
    let mut stdout = Vec::new();
    let mut pipe_open = true;
    let mut exited = false;
    let mut code = None;
    loop {
        if !exited {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exited = true;
                    code = status.code();
                }
                Ok(None) => {}
                Err(_) => {
                    finish_child(child);
                    return Run::default();
                }
            }
        }
        if exited && !pipe_open {
            return Run {
                code,
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                timed_out: false,
                missing: false,
            };
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            finish_child(child);
            return Run {
                timed_out: true,
                ..Run::default()
            };
        }
        let wait = (deadline - now).min(Duration::from_millis(5));
        if !pipe_open {
            std::thread::sleep(wait);
            continue;
        }
        match rx.recv_timeout(wait) {
            Ok(PipeEvent::Bytes(bytes)) => {
                stdout.extend_from_slice(&bytes);
                if stdout.len() > max_bytes {
                    finish_child(child);
                    return Run::default();
                }
            }
            Ok(PipeEvent::End) => pipe_open = false,
            Ok(PipeEvent::Error) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                finish_child(child);
                return Run::default();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

pub(crate) async fn run(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let _guard = HELPER_LOCK.lock().await;
    run_unlocked(file, args, timeout_ms, max_bytes).await
}

pub(crate) async fn run_machine(
    file: &Path,
    args: &[String],
    timeout_ms: u64,
    max_bytes: usize,
) -> Run {
    run_unlocked(file, args, timeout_ms, max_bytes).await
}

pub(crate) async fn run_machine_cancellable(
    file: &Path,
    args: &[String],
    timeout_ms: u64,
    max_bytes: usize,
    cancel: RunCancel,
) -> Run {
    let _ = cancel;
    run_unlocked(file, args, timeout_ms, max_bytes).await
}

async fn run_unlocked(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let mut command = tokio::process::Command::new(file);
    command
        .args(args)
        .env_clear()
        .envs(child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Run {
                missing: true,
                ..Run::default()
            };
        }
        Err(_) => {
            return Run {
                code: None,
                ..Run::default()
            };
        }
    };
    match tokio::time::timeout(Duration::from_millis(timeout_ms), child.wait_with_output()).await {
        Ok(Ok(output)) => {
            if output.stdout.len() > max_bytes {
                return Run::default();
            }
            Run {
                code: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                timed_out: false,
                missing: false,
            }
        }
        Ok(Err(_)) => Run::default(),
        Err(_) => Run {
            timed_out: true,
            ..Run::default()
        },
    }
}

const SSH_ISOLATION: [&str; 11] = [
    "BatchMode=yes",
    "ConnectTimeout=5",
    "ConnectionAttempts=1",
    "StrictHostKeyChecking=yes",
    "VerifyHostKeyDNS=no",
    "UpdateHostKeys=no",
    "ForwardAgent=no",
    "ForwardX11=no",
    "GlobalKnownHostsFile=none",
    "PermitLocalCommand=no",
    "ClearAllForwardings=yes",
];

#[must_use]
pub(crate) fn ssh_argv(host: &str, command: &str, keepalive: Option<(u64, u64)>) -> Vec<String> {
    let mut args = vec!["-T".to_owned()];
    for option in SSH_ISOLATION {
        args.push("-o".to_owned());
        args.push(option.to_owned());
    }
    if let Some((interval, count_max)) = keepalive {
        args.push("-o".to_owned());
        args.push(format!("ServerAliveInterval={interval}"));
        args.push("-o".to_owned());
        args.push(format!("ServerAliveCountMax={count_max}"));
    }
    args.push("--".to_owned());
    args.push(host.to_owned());
    args.push(command.to_owned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_isolates_the_connection_and_ends_with_the_alias_and_command() {
        let args = ssh_argv("nas1-agent", "true", Some((5, 2)));
        assert!(args.contains(&"BatchMode=yes".to_owned()));
        assert!(args.contains(&"ServerAliveInterval=5".to_owned()));
        assert_eq!(&args[args.len() - 3..], ["--", "nas1-agent", "true"]);
    }

    fn quoted(path: &Path) -> String {
        let text = path.to_string_lossy();
        assert!(!text.contains('\''), "test path contains a single quote");
        format!("'{text}'")
    }

    fn read_pid_capped(path: &Path) -> u32 {
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        loop {
            if let Ok(text) = std::fs::read_to_string(path)
                && let Ok(pid) = text.trim().parse::<u32>()
            {
                return pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the helper child did not write its pid within 1 second"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        std::process::Command::new("/bin/kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    fn process_exists(pid: u32) -> bool {
        let wanted = format!("\"{pid}\"");
        std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/FI"])
            .arg(format!("PID eq {pid}"))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).contains(&wanted))
            .unwrap_or(false)
    }

    fn assert_process_gone(pid: u32) {
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        while process_exists(pid) {
            assert!(
                std::time::Instant::now() < deadline,
                "the helper child was still alive 500 ms after the timeout"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn run_sync_timeout_case(close_stdout: bool) {
        let scratch = tempfile::tempdir().expect("test scratch");
        let pid_file = scratch.path().join("child.pid");
        #[cfg(unix)]
        let (program, args) = {
            let pid_path = quoted(&pid_file);
            let script = if close_stdout {
                format!("printf '%s' \"$$\" > {pid_path}; exec sleep 2 1>&-")
            } else {
                format!("printf '%s' \"$$\" > {pid_path}; exec sleep 2")
            };
            (PathBuf::from("/bin/sh"), vec!["-c".to_owned(), script])
        };
        #[cfg(windows)]
        let (program, args) = {
            let path = pid_file.to_string_lossy().replace('\'', "''");
            let script = if close_stdout {
                format!(
                    "$o=[System.Console]::OpenStandardOutput(); [System.IO.File]::WriteAllText('{path}',$PID); $o.Close(); Start-Sleep -Seconds 2"
                )
            } else {
                format!("[System.IO.File]::WriteAllText('{path}',$PID); Start-Sleep -Seconds 2")
            };
            (
                PathBuf::from("powershell.exe"),
                vec![
                    "-NoProfile".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-Command".to_owned(),
                    script,
                ],
            )
        };
        let started = std::time::Instant::now();
        let timeout_ms = if cfg!(windows) { 1_000 } else { 100 };
        let result = run_sync(&program, &args, timeout_ms, 1024);
        let elapsed = started.elapsed();
        assert!(
            result.timed_out,
            "run_sync did not time out: {result:?} after {elapsed:?}"
        );
        assert!(!result.missing);
        assert!(result.stdout.is_empty());
        assert!(
            elapsed < Duration::from_millis(if cfg!(windows) { 2_500 } else { 1_000 }),
            "run_sync returned after {elapsed:?} with a {timeout_ms} ms deadline"
        );
        let pid = read_pid_capped(&pid_file);
        assert_process_gone(pid);
    }

    #[test]
    fn run_sync_times_out_when_stdout_stays_open_without_writes() {
        run_sync_timeout_case(false);
    }

    #[test]
    fn run_sync_times_out_when_stdout_closes_but_the_child_stays_alive() {
        run_sync_timeout_case(true);
    }

    #[cfg(unix)]
    fn kill_fixture_process(pid: u32) {
        let _ = std::process::Command::new("/bin/kill")
            .arg("-9")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    #[cfg(windows)]
    fn kill_fixture_process(pid: u32) {
        let _ = std::process::Command::new("taskkill")
            .arg("/PID")
            .arg(pid.to_string())
            .args(["/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    struct FixtureProcess(u32);

    impl Drop for FixtureProcess {
        fn drop(&mut self) {
            kill_fixture_process(self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn stdout_pipe_inode(pid: u32) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let fd = Path::new("/proc").join(pid.to_string()).join("fd/1");
        loop {
            if let Ok(target) = std::fs::read_link(&fd) {
                let text = target.to_string_lossy().into_owned();
                if text.starts_with("pipe:[") {
                    return text;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the descendant did not inherit a stdout pipe within 1 second"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(target_os = "linux")]
    fn this_process_holds_pipe(pipe: &str) -> bool {
        std::fs::read_dir("/proc/self/fd")
            .map(|entries| {
                entries.filter_map(Result::ok).any(|entry| {
                    std::fs::read_link(entry.path())
                        .map(|target| target.to_string_lossy() == pipe)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn run_sync_kills_a_quiet_descendant_and_closes_its_pipe_reader() {
        let scratch = tempfile::tempdir().expect("test scratch");
        let pid_file = scratch.path().join("descendant.pid");
        let pid_path = quoted(&pid_file);
        let script = format!("sleep 30 & printf '%s' \"$!\" > {pid_path}; wait");
        let args = vec!["-c".to_owned(), script];
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = run_sync(Path::new("/bin/sh"), &args, 180, 1024);
            let _ = done_tx.send(result);
        });
        let pid = read_pid_capped(&pid_file);
        let fixture = FixtureProcess(pid);
        let pipe = stdout_pipe_inode(pid);
        let result = done_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("run_sync did not return within 3 seconds");
        worker
            .join()
            .expect("the run_sync worker thread did not finish");
        assert!(
            result.timed_out,
            "run_sync did not time out behind the quiet descendant: {result:?}"
        );
        let descendant_alive = process_exists(pid);
        let pipe_still_open = this_process_holds_pipe(&pipe);
        drop(fixture);
        assert!(
            !descendant_alive && !pipe_still_open,
            "after run_sync returned, descendant_alive={descendant_alive} pipe_still_open={pipe_still_open}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn run_sync_kills_a_descendant_in_its_job() {
        let scratch = tempfile::tempdir().expect("test scratch");
        let pid_file = scratch.path().join("descendant.pid");
        let path = pid_file.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$p = Start-Process powershell.exe -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 30' -PassThru -WindowStyle Hidden; [System.IO.File]::WriteAllText('{path}', $p.Id); Wait-Process -Id $p.Id"
        );
        let args = vec![
            "-NoProfile".to_owned(),
            "-NonInteractive".to_owned(),
            "-Command".to_owned(),
            script,
        ];
        let result = run_sync(Path::new("powershell.exe"), &args, 1_000, 1024);
        assert!(
            result.timed_out,
            "run_sync did not time out behind the descendant: {result:?}"
        );
        let pid = read_pid_capped(&pid_file);
        let fixture = FixtureProcess(pid);
        let descendant_alive = process_exists(pid);
        drop(fixture);
        assert!(
            !descendant_alive,
            "the descendant was still alive when run_sync returned"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_missing_program_is_named_and_a_slow_one_times_out() {
        let missing = run(Path::new("/definitely/not/a/program"), &[], 1_000, 1024).await;
        assert!(missing.missing);
        let slow = run(
            Path::new("/bin/sh"),
            &["-c".to_owned(), "sleep 5".to_owned()],
            100,
            1024,
        )
        .await;
        assert!(slow.timed_out);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_past_the_cap_is_a_failure() {
        let over = run(
            Path::new("/bin/sh"),
            &["-c".to_owned(), "printf 'abcdefghij'".to_owned()],
            1_000,
            4,
        )
        .await;
        assert_eq!(over.code, None);
        let ok = run(
            Path::new("/bin/sh"),
            &["-c".to_owned(), "printf 'ok'".to_owned()],
            1_000,
            4,
        )
        .await;
        assert_eq!(ok.code, Some(0));
        assert_eq!(ok.stdout, "ok");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_windows_child_is_capped_and_times_out() {
        let over = run(
            Path::new("cmd"),
            &["/c".to_owned(), "echo abcdefghij".to_owned()],
            1_000,
            4,
        )
        .await;
        assert_eq!(over.code, None);
        assert_eq!(over.stdout, "");
        let ok = run(
            Path::new("cmd"),
            &["/c".to_owned(), "echo ok".to_owned()],
            1_000,
            64,
        )
        .await;
        assert_eq!(ok.code, Some(0));
        assert_eq!(ok.stdout, "ok\r\n");
        let slow = run(
            Path::new("cmd"),
            &["/c".to_owned(), "ping -n 3 127.0.0.1 >NUL".to_owned()],
            100,
            1024,
        )
        .await;
        assert!(slow.timed_out);
        assert!(!slow.missing);
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_child_environment_carries_programdata() {
        assert!(
            std::env::var_os("ProgramData").is_some(),
            "a Windows host always sets ProgramData; the ssh client needs it"
        );
        assert!(
            child_env()
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("ProgramData")),
            "the helper environment dropped ProgramData"
        );
    }
}
