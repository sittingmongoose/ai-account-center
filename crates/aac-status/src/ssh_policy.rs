use std::{
    collections::HashMap,
    ffi::OsStr,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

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

pub const CAPABILITY_OPTIONS: [&str; 2] = ["KnownHostsCommand=none", "SetEnv=AAC_SSH_POLICY=1"];

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

pub const PROBE_FAILURE_TTL: Duration = Duration::from_secs(30);

struct Probe {
    identity: String,
    result: Result<Vec<String>, ()>,
    at: Instant,
}

static PROBES: Mutex<Option<HashMap<PathBuf, Probe>>> = Mutex::new(None);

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

fn probe_deadline(deadline: Option<Instant>, now: Instant) -> Option<Instant> {
    let limit = deadline.map_or(now + PROBE_TIMEOUT, |limit| limit.min(now + PROBE_TIMEOUT));
    (limit > now).then_some(limit)
}

fn probe(
    file: &Path,
    path_env: &OsStr,
    deadline: Option<Instant>,
    on_downgrade: &impl Fn(&str),
) -> Result<Vec<String>, ()> {
    probe_observed(file, path_env, deadline, on_downgrade, |_| {})
}

fn probe_observed(
    file: &Path,
    path_env: &OsStr,
    deadline: Option<Instant>,
    on_downgrade: &impl Fn(&str),
    mut observed: impl FnMut(Instant),
) -> Result<Vec<String>, ()> {
    let mut args = Vec::new();
    for option in CAPABILITY_OPTIONS {
        let Some(opt_deadline) = probe_deadline(deadline, Instant::now()) else {
            return Err(());
        };
        let mut command = Command::new(file);
        ssh_environment(&mut command, Some(path_env));
        let child = command
            .args(["-G", "-F", "none", "-o", option, "--", "localhost"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ())?;
        observed(opt_deadline);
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

    #[test]
    fn bounded_probe_uses_minus_g_minus_f_none_and_respects_tight_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = dir.path().join("probe.jsonl");
        let ssh = bin.join("ssh");
        aac_test_support::write_executable(&ssh, format!(
                "#!/usr/bin/python3\nimport json, sys\nwith open({log:?}, 'a') as f:\n    f.write(json.dumps(sys.argv[1:]) + '\\n')\n",
                log = log.to_string_lossy()
            ), 0o755)
        .unwrap();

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

        let hang_dir = tempfile::tempdir().unwrap();
        let hang_ssh = hang_dir.path().join("ssh");
        let hang_done = hang_dir.path().join("finished");
        aac_test_support::write_executable(
            &hang_ssh,
            format!(
                "#!/usr/bin/python3\nimport time\ntime.sleep(30)\nwith open({done:?}, 'w') as f:\n    f.write('done')\n",
                done = hang_done.to_string_lossy()
            ),
            0o755,
        )
        .unwrap();
        let limit = Instant::now() + Duration::from_millis(250);
        let mut seen = None;
        let err = probe_observed(
            &hang_ssh,
            hang_dir.path().as_os_str(),
            Some(limit),
            &|_| {},
            |deadline| seen = Some(deadline),
        )
        .unwrap_err();
        assert_eq!(err, "ssh-unavailable");
        assert_eq!(seen, Some(limit), "the probe must use the caller's 250 ms deadline");
        assert!(
            !hang_done.exists(),
            "a 250 ms probe deadline waited for the stalled ssh process"
        );
    }

    #[test]
    fn probe_deadline_uses_the_caller_budget_under_probe_timeout() {
        let now = Instant::now();
        assert_eq!(
            probe_deadline(Some(now + Duration::from_millis(250)), now),
            Some(now + Duration::from_millis(250))
        );
        assert_eq!(
            probe_deadline(Some(now + Duration::from_secs(5)), now),
            Some(now + PROBE_TIMEOUT)
        );
        assert_eq!(probe_deadline(None, now), Some(now + PROBE_TIMEOUT));
        assert_eq!(probe_deadline(Some(now), now), None);
    }

    #[test]
    fn bounded_probe_does_not_block_when_descendant_holds_stderr_open() {
        let kill_pid = |pid_file: &Path| {
            if let Ok(text) = std::fs::read_to_string(pid_file)
                && let Ok(pid) = text.trim().parse::<i32>()
                && pid > 0
            {
                #[allow(unsafe_code)]
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        };

        let d1 = tempfile::tempdir().unwrap();
        let pid1 = d1.path().join("child.pid");
        let release1 = d1.path().join("release.fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&release1)
                .status()
                .unwrap()
                .success()
        );
        let ssh1 = d1.path().join("ssh");
        aac_test_support::write_executable(
            &ssh1,
            format!(
                "#!/bin/sh\n( read _ < '{}' ) >/dev/null &\necho $! > '{}'\nexec /bin/sleep 30\n",
                release1.display(),
                pid1.display()
            ),
            0o755,
        )
        .unwrap();
        let path1 = std::env::join_paths([d1.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let err1 = capabilities(
            path1.as_os_str(),
            Some(Instant::now() + Duration::from_millis(250)),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(err1, "ssh-unavailable");
        let pid = std::fs::read_to_string(&pid1).unwrap().trim().parse::<i32>().unwrap();
        #[allow(unsafe_code)]
        let alive = unsafe { libc::kill(pid, 0) == 0 };
        assert!(
            alive,
            "the probe read stderr to the end instead of returning while the descendant held it"
        );
        {
            use std::io::Write;
            let mut release = std::fs::OpenOptions::new().write(true).open(&release1).unwrap();
            release.write_all(b"x\n").unwrap();
        }
        kill_pid(&pid1);

        let d2 = tempfile::tempdir().unwrap();
        let pid2 = d2.path().join("child.pid");
        let done2 = d2.path().join("finished");
        let ssh2 = d2.path().join("ssh");
        aac_test_support::write_executable(
            &ssh2,
            format!(
                "#!/bin/sh\n( /bin/sleep 30; echo done > '{}' ) </dev/null >/dev/null &\necho $! > '{}'\nexit 1\n",
                done2.display(),
                pid2.display()
            ),
            0o755,
        )
        .unwrap();
        let path2 = std::env::join_paths([d2.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let err2 = capabilities(
            path2.as_os_str(),
            Some(Instant::now() + Duration::from_millis(250)),
            |_| {},
        )
        .unwrap_err();
        kill_pid(&pid2);
        assert_eq!(err2, "ssh-unavailable");
        assert!(
            !done2.exists(),
            "Finding 4: exited probe waited for its stderr holder past the deadline"
        );
    }
}
