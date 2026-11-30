//! G16c: the read-only command runner the Status collectors use.
//!
//! One helper process at a time, without a shell, never rejects, always settles: a child
//! that ignores the deadline's kill is waited for; output past the cap is a failure, never
//! a truncated reading. The environment is the dashboard's allowlist (no session or T3
//! thread variables leak into a probe) with this process's own PATH plus `~/.local/bin`;
//! ssh gets the isolation options the front door's policy sets (BatchMode, host-key
//! checking, no forwarding) and the fixed keepalives the collectors ask for.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// One command's outcome, as the collectors read it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Run {
    /// The exit code, or null when the child did not finish (missing, killed, overflow).
    pub code: Option<i32>,
    pub stdout: String,
    pub timed_out: bool,
    /// The program was not found.
    pub missing: bool,
}

/// The allowlist of the environment a child sees; `CLAUDE_*`/`T3*` session variables never
/// reach it.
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
        // Win32-OpenSSH opens its system config directory before it reads any option: measured on
        // Windows 11 with OpenSSH_for_Windows_10.0p2, `ssh -G -F none -o … -- localhost` exits 255
        // with empty stderr when `ProgramData` is absent, so every probe against a remote computer
        // from a Windows host would be refused.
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

/// One Status helper process at a time, across machines, pins and tool state readers.
static HELPER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One synchronous read-only command under the same gate as [`run`].
pub(crate) fn run_sync(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let _guard = HELPER_LOCK.blocking_lock();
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
    let mut stdout = Vec::new();
    let Some(child_stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Run::default();
    };
    let mut reader = std::io::BufReader::new(child_stdout);
    let mut buffer = [0_u8; 8192];
    loop {
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Run {
                timed_out: true,
                ..Run::default()
            };
        }
        match std::io::Read::read(&mut reader, &mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                stdout.extend_from_slice(&buffer[..count]);
                if stdout.len() > max_bytes {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Run::default();
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Run::default();
            }
        }
    }
    let code = child.wait().ok().and_then(|status| status.code());
    Run {
        code,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        timed_out: false,
        missing: false,
    }
}

/// One read-only command with a deadline and an output cap.
pub(crate) async fn run(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let _guard = HELPER_LOCK.lock().await;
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

/// The single-value SSH policy the front door applies to every read-only probe.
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

/// `sshArgv(host, command, {interval, countMax})`: the isolation options, the keepalives
/// and the fixed alias and the one remote command.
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

    /// The same three answers from a Windows child: over the cap is no answer at all, a clean run
    /// keeps its code and bytes, and a child that outlives its deadline is reported timed out.
    /// `cmd /c` is the only shell a Windows host is guaranteed to have.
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

    /// A Windows host that starts helper children without `ProgramData` cannot reach a remote
    /// computer: Win32-OpenSSH exits 255 before it reads its options (measured, see `child_env`).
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
