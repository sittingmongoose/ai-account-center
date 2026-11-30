//! Shared synchronous SSH capability probe and minimal child environment policy.
//!
//! Matches `aac-transport`'s SSH boundary:
//! - Only connection/authentication environment variables reach `ssh`.
//! - Capability probing runs `ssh -G -F none -o <opt> -- localhost` (never reading user SSH config
//!   or executing `Match exec` hooks during the probe), bounded to 2 seconds per option (or any
//!   tighter caller deadline).
//! - Results are cached per canonical executable identity (device, inode, size, mtime, ctime on
//!   Unix) with a 30-second failure TTL, and verified again immediately before spawning.
use std::{
    collections::HashMap,
    ffi::OsStr,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

/// Mandatory OpenSSH isolation options enforced on every SSH invocation.
pub const SSH_ISOLATION: [&str; 13] = [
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
    "ControlMaster=no",
    "ControlPath=none",
];

/// OpenSSH capability options probed with `-G -F none` before use.
pub const CAPABILITY_OPTIONS: [&str; 2] = ["KnownHostsCommand=none", "SetEnv=AAC_SSH_POLICY=1"];

/// Time bound per `-G -F none` capability probe.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Cache lifetime for a failed capability probe so a recovered client is retried.
pub const PROBE_FAILURE_TTL: Duration = Duration::from_secs(30);

struct Probe {
    identity: String,
    result: Result<Vec<String>, ()>,
    at: Instant,
}

static PROBES: Mutex<Option<HashMap<PathBuf, Probe>>> = Mutex::new(None);

/// Restrict an `ssh` subprocess to the transport's minimal connection/auth environment.
pub fn ssh_environment(command: &mut Command, path: Option<&OsStr>) {
    command.env_clear();
    let mut names = vec!["HOME", "USER", "LOGNAME", "LANG", "SSH_AUTH_SOCK"];
    if cfg!(windows) {
        names.extend(["SYSTEMROOT", "USERPROFILE", "WINDIR"]);
    }
    for name in names {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    if let Some(path) = path {
        command.env("PATH", path);
    } else if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
}

fn ssh_executable(candidate: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        CString::new(candidate.as_os_str().as_bytes()).is_ok_and(|path| {
            // SAFETY: `path` is NUL-terminated and remains alive for the `access` call.
            #[allow(unsafe_code)]
            let ok = unsafe { libc::access(path.as_ptr(), libc::X_OK) } == 0;
            ok
        })
    }
    #[cfg(not(unix))]
    candidate.is_file()
}

fn executable_identity(candidate: &Path) -> Result<(PathBuf, String), &'static str> {
    let file = std::fs::canonicalize(candidate).map_err(|_| "ssh-unavailable")?;
    let meta = std::fs::metadata(&file).map_err(|_| "ssh-unavailable")?;
    if !meta.is_file() {
        return Err("ssh-unavailable");
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(unix)]
    let identity = format!(
        "{}\0{}\0{}\0{}\0{}.{}\0{}.{}",
        file.display(),
        meta.dev(),
        meta.ino(),
        meta.size(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec()
    );
    #[cfg(not(unix))]
    let identity = format!(
        "{}\0{}\0{:?}\0{:?}",
        file.display(),
        meta.len(),
        meta.created(),
        meta.modified()
    );
    Ok((file, identity))
}

const STDERR_CAP: usize = 128 * 1024;

#[cfg(unix)]
fn set_nonblocking(fd: std::os::fd::RawFd) -> bool {
    // SAFETY: `fd` is an open pipe file descriptor owned by this process.
    #[allow(unsafe_code)]
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    }
}

#[cfg(unix)]
fn poll_readable(fd: std::os::fd::RawFd, wait: Duration) {
    let ms = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX).max(1);
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` points to one valid `pollfd` struct for an open pipe fd.
    #[allow(unsafe_code)]
    unsafe {
        let _ = libc::poll(&mut pfd, 1, ms);
    }
}

#[cfg(unix)]
fn drain_nonblocking(pipe: &mut Option<std::process::ChildStderr>, out: &mut Vec<u8>) {
    let Some(stderr) = pipe.as_mut() else {
        return;
    };
    let mut buf = [0u8; 4096];
    loop {
        match stderr.read(&mut buf) {
            Ok(0) => {
                *pipe = None;
                break;
            }
            Ok(n) => {
                if out.len() < STDERR_CAP {
                    let keep = (STDERR_CAP - out.len()).min(n);
                    out.extend_from_slice(&buf[..keep]);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                *pipe = None;
                break;
            }
        }
    }
}

#[cfg(unix)]
fn run_probe_option(
    mut child: std::process::Child,
    opt_deadline: Instant,
) -> Result<(std::process::ExitStatus, String), ()> {
    use std::os::fd::AsRawFd;
    let mut stderr_pipe = child.stderr.take();
    if let Some(ref pipe) = stderr_pipe
        && !set_nonblocking(pipe.as_raw_fd())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(());
    }
    let mut stderr_bytes = Vec::new();
    let status = loop {
        drain_nonblocking(&mut stderr_pipe, &mut stderr_bytes);
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let now = Instant::now();
                if now >= opt_deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(stderr_pipe);
                    return Err(());
                }
                let step = opt_deadline
                    .saturating_duration_since(now)
                    .min(Duration::from_millis(5));
                if let Some(ref pipe) = stderr_pipe {
                    poll_readable(pipe.as_raw_fd(), step);
                } else {
                    std::thread::sleep(step);
                }
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(stderr_pipe);
                return Err(());
            }
        }
    };
    if status.success() {
        drop(stderr_pipe);
        return Ok((status, String::new()));
    }
    // Child is reaped. Drain remaining stderr ONLY until EOF, known downgrade text, or the
    // same `opt_deadline`, so a descendant inheriting stderr can never outlive the probe bound.
    loop {
        drain_nonblocking(&mut stderr_pipe, &mut stderr_bytes);
        let Some(ref pipe) = stderr_pipe else {
            break;
        };
        if String::from_utf8_lossy(&stderr_bytes)
            .to_ascii_lowercase()
            .contains("bad configuration option:")
        {
            break;
        }
        let now = Instant::now();
        if now >= opt_deadline {
            break;
        }
        let step = opt_deadline
            .saturating_duration_since(now)
            .min(Duration::from_millis(20));
        poll_readable(pipe.as_raw_fd(), step);
    }
    drop(stderr_pipe);
    Ok((status, String::from_utf8_lossy(&stderr_bytes).into_owned()))
}

#[cfg(not(unix))]
fn run_probe_option(
    mut child: std::process::Child,
    opt_deadline: Instant,
) -> Result<(std::process::ExitStatus, String), ()> {
    let rx = child.stderr.take().map(|mut pipe| {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut total = 0usize;
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if total < STDERR_CAP {
                            let keep = (STDERR_CAP - total).min(n);
                            total += keep;
                            if tx.send(buf[..keep].to_vec()).is_err() {
                                break;
                            }
                        }
                    }
                }
            }
        });
        rx
    });
    let mut stderr_bytes = Vec::new();
    let status = loop {
        if let Some(ref rx) = rx {
            while let Ok(chunk) = rx.try_recv() {
                stderr_bytes.extend_from_slice(&chunk);
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < opt_deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(());
            }
        }
    };
    if status.success() {
        return Ok((status, String::new()));
    }
    if let Some(rx) = rx {
        loop {
            let now = Instant::now();
            if now >= opt_deadline {
                break;
            }
            let step = opt_deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(20));
            match rx.recv_timeout(step) {
                Ok(chunk) => {
                    stderr_bytes.extend_from_slice(&chunk);
                    if String::from_utf8_lossy(&stderr_bytes)
                        .to_ascii_lowercase()
                        .contains("bad configuration option:")
                    {
                        break;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    Ok((status, String::from_utf8_lossy(&stderr_bytes).into_owned()))
}

fn probe(
    file: &Path,
    path_env: &OsStr,
    deadline: Option<Instant>,
    on_downgrade: &impl Fn(&str),
) -> Result<Vec<String>, ()> {
    let mut args = Vec::new();
    for option in CAPABILITY_OPTIONS {
        let now = Instant::now();
        let budget = match deadline {
            Some(limit) => limit.saturating_duration_since(now).min(PROBE_TIMEOUT),
            None => PROBE_TIMEOUT,
        };
        if budget.is_zero() {
            return Err(());
        }
        let mut command = Command::new(file);
        ssh_environment(&mut command, Some(path_env));
        let child = command
            .args(["-G", "-F", "none", "-o", option, "--", "localhost"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ())?;
        let opt_deadline = Instant::now() + budget;
        let (status, stderr) = run_probe_option(child, opt_deadline)?;
        if status.success() {
            args.extend(["-o".to_owned(), option.to_owned()]);
        } else if stderr.to_ascii_lowercase().contains("bad configuration option:") {
            on_downgrade(option);
        } else {
            return Err(());
        }
    }
    Ok(args)
}

/// Resolve the `ssh` binary on `path_env`, run/lookup its bounded capability probe, and verify its
/// file identity did not change during the probe.
pub fn capabilities(
    path_env: &OsStr,
    deadline: Option<Instant>,
    on_downgrade: impl Fn(&str),
) -> Result<(PathBuf, Vec<String>), &'static str> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let executable = std::env::split_paths(path_env)
        .map(|dir| {
            if dir.is_absolute() { dir } else { cwd.join(dir) }.join(if cfg!(windows) { "ssh.exe" } else { "ssh" })
        })
        .find(|candidate| ssh_executable(candidate))
        .ok_or("ssh-unavailable")?;
    for _ in 0..3 {
        let (file, identity) = executable_identity(&executable)?;
        let mut probes = PROBES.lock().map_err(|_| "ssh-unavailable")?;
        let probes = probes.get_or_insert_with(HashMap::new);
        let stale = probes.get(&file).is_none_or(|entry| {
            entry.identity != identity || (entry.result.is_err() && entry.at.elapsed() >= PROBE_FAILURE_TTL)
        });
        if stale {
            let result = probe(&file, path_env, deadline, &on_downgrade);
            probes.insert(
                file.clone(),
                Probe {
                    identity: identity.clone(),
                    result,
                    at: Instant::now(),
                },
            );
        }
        let result = probes
            .get(&file)
            .map(|entry| entry.result.clone())
            .ok_or("ssh-unavailable")?
            .map_err(|()| "ssh-unavailable")?;
        if executable_identity(&executable).ok().map(|(_, id)| id) == Some(identity) {
            return Ok((executable, result));
        }
    }
    Err("ssh-unavailable")
}

/// Re-verify that the current `ssh` executable on `path_env` matches the capability options in `args`.
pub fn verify_launch(
    path_env: &OsStr,
    args: &[String],
    deadline: Option<Instant>,
    on_downgrade: impl Fn(&str),
) -> Result<PathBuf, &'static str> {
    let (file, current) = capabilities(path_env, deadline, on_downgrade)?;
    if CAPABILITY_OPTIONS
        .iter()
        .any(|option| current.iter().any(|a| a == option) != args.iter().any(|a| a == option))
    {
        return Err("ssh-unavailable");
    }
    Ok(file)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn bounded_probe_uses_minus_g_minus_f_none_and_respects_tight_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = dir.path().join("probe.jsonl");
        let ssh = bin.join("ssh");
        std::fs::write(
            &ssh,
            format!(
                "#!/usr/bin/python3\nimport json, sys\nwith open({log:?}, 'a') as f:\n    f.write(json.dumps(sys.argv[1:]) + '\\n')\n",
                log = log.to_string_lossy()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (exe, opts) = capabilities(bin.as_os_str(), Some(Instant::now() + Duration::from_secs(5)), |_| {})
            .expect("probe must succeed");
        assert_eq!(exe, ssh);
        assert_eq!(
            opts,
            vec!["-o", "KnownHostsCommand=none", "-o", "SetEnv=AAC_SSH_POLICY=1"]
        );
        let lines: Vec<Vec<String>> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        for argv in lines {
            assert_eq!(&argv[0..3], &["-G", "-F", "none"]);
        }

        // Hanging ssh binary is killed at the tighter caller deadline instead of blocking.
        let hang_dir = tempfile::tempdir().unwrap();
        let hang_ssh = hang_dir.path().join("ssh");
        std::fs::write(&hang_ssh, "#!/usr/bin/python3\nimport time\ntime.sleep(30)\n").unwrap();
        std::fs::set_permissions(&hang_ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let err = capabilities(
            hang_dir.path().as_os_str(),
            Some(Instant::now() + Duration::from_millis(250)),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(err, "ssh-unavailable");
        assert!(
            start.elapsed() < Duration::from_millis(750),
            "a 250 ms probe deadline must not become a two-second stall (took {:?})",
            start.elapsed()
        );
    }

    #[test]
    fn bounded_probe_does_not_block_when_descendant_holds_stderr_open() {
        let kill_pid = |pid_file: &Path| {
            if let Ok(text) = std::fs::read_to_string(pid_file)
                && let Ok(pid) = text.trim().parse::<i32>()
                && pid > 0
            {
                // SAFETY: sending SIGKILL to the test's own spawned `sleep` descendant.
                #[allow(unsafe_code)]
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        };

        // Case (a): wrapper hangs until killed at deadline while its background descendant holds
        // the inherited stderr pipe open for 8 seconds.
        let d1 = tempfile::tempdir().unwrap();
        let pid1 = d1.path().join("child.pid");
        let ssh1 = d1.path().join("ssh");
        std::fs::write(
            &ssh1,
            format!(
                "#!/bin/sh\n/bin/sleep 8 </dev/null >/dev/null &\necho $! > '{}'\n/bin/sleep 8\n",
                pid1.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ssh1, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path1 = std::env::join_paths([d1.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let start1 = Instant::now();
        let err1 = capabilities(
            path1.as_os_str(),
            Some(Instant::now() + Duration::from_millis(250)),
            |_| {},
        )
        .unwrap_err();
        let elapsed1 = start1.elapsed();
        kill_pid(&pid1);
        assert_eq!(err1, "ssh-unavailable");
        assert!(
            elapsed1 < Duration::from_millis(750),
            "Finding 4: timeout probe must stop reading stderr at deadline (took {elapsed1:?})"
        );

        // Case (b): wrapper exits non-zero immediately while its background descendant keeps the
        // inherited stderr pipe open for 8 seconds.
        let d2 = tempfile::tempdir().unwrap();
        let pid2 = d2.path().join("child.pid");
        let ssh2 = d2.path().join("ssh");
        std::fs::write(
            &ssh2,
            format!(
                "#!/bin/sh\n/bin/sleep 8 </dev/null >/dev/null &\necho $! > '{}'\nexit 1\n",
                pid2.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ssh2, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path2 = std::env::join_paths([d2.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let start2 = Instant::now();
        let err2 = capabilities(
            path2.as_os_str(),
            Some(Instant::now() + Duration::from_millis(250)),
            |_| {},
        )
        .unwrap_err();
        let elapsed2 = start2.elapsed();
        kill_pid(&pid2);
        assert_eq!(err2, "ssh-unavailable");
        assert!(
            elapsed2 < Duration::from_millis(750),
            "Finding 4: exited probe must bound stderr read by deadline (took {elapsed2:?})"
        );
    }
}
