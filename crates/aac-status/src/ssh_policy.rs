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
fn stop_probe(child: &mut std::process::Child) {
    if let Ok(pgid) = i32::try_from(child.id()) {
        #[allow(unsafe_code)]
        unsafe {
            libc::killpg(pgid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn run_probe_option(
    mut child: std::process::Child,
    opt_deadline: Instant,
    now: &impl Fn() -> Instant,
) -> Result<(std::process::ExitStatus, String), ()> {
    use std::os::fd::AsRawFd;
    let mut stderr_pipe = child.stderr.take();
    if let Some(ref pipe) = stderr_pipe
        && !set_nonblocking(pipe.as_raw_fd())
    {
        stop_probe(&mut child);
        return Err(());
    }
    let mut stderr_bytes = Vec::new();
    let status = loop {
        drain_nonblocking(&mut stderr_pipe, &mut stderr_bytes);
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let now = now();
                if now >= opt_deadline {
                    stop_probe(&mut child);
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
                stop_probe(&mut child);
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
        let now = now();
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
    now: &impl Fn() -> Instant,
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
            Ok(None) if now() < opt_deadline => {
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
            let now = now();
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
    now: &impl Fn() -> Instant,
) -> Result<Vec<String>, ()> {
    let mut args = Vec::new();
    for option in CAPABILITY_OPTIONS {
        let Some(opt_deadline) = probe_deadline(deadline, now()) else {
            return Err(());
        };
        let mut command = Command::new(file);
        ssh_environment(&mut command, Some(path_env));
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        let child = command
            .args(["-G", "-F", "none", "-o", option, "--", "localhost"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ())?;
        let (status, stderr) = run_probe_option(child, opt_deadline, now)?;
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
    capabilities_at(path_env, deadline, on_downgrade, Instant::now)
}

fn capabilities_at(
    path_env: &OsStr,
    deadline: Option<Instant>,
    on_downgrade: impl Fn(&str),
    now: impl Fn() -> Instant,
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
            let result = probe(&file, path_env, deadline, &on_downgrade, &now);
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
    use aac_test_support::DrivenClock;

    #[test]
    fn bounded_probe_uses_minus_g_minus_f_none() {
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

        let now = Instant::now();
        let (exe, opts) = capabilities_at(bin.as_os_str(), Some(now + Duration::from_secs(5)), |_| {}, || now)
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
    }

    struct HeldProbe {
        folder: tempfile::TempDir,
        clock: DrivenClock,
    }

    impl HeldProbe {
        fn new(limit: Duration, ending: &str) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let gate = folder.path().join("gate");
            let ready = folder.path().join("ready");
            assert!(Command::new("mkfifo").arg(&gate).status().unwrap().success());
            aac_test_support::write_executable(
                folder.path().join("ssh"),
                format!(
                    r#"#!/usr/bin/python3
import os
probe = os.getpid()
if os.fork() == 0:
    gate = os.open({gate:?}, os.O_RDONLY)
    with open({staged:?}, "w") as staged:
        staged.write(str(probe))
    os.rename({staged:?}, {ready:?})
    if os.read(gate, 1):
        try:
            for _ in range(256):
                os.write(2, b"x" * 4096)
            open({read_on:?}, "w").close()
        except BrokenPipeError:
            pass
    os._exit(0)
{ending}
"#,
                    staged = folder.path().join("staged"),
                    read_on = folder.path().join("read-on"),
                ),
                0o755,
            )
            .unwrap();
            let mut opened = std::fs::OpenOptions::new();
            let opened = opened.read(true).write(true).open(&gate).unwrap();
            let waits_for_exit = ending == EXITS;
            let missing = if waits_for_exit {
                "the ssh probe did not exit and get reaped"
            } else {
                "the ssh probe did not reach its gate"
            };
            let clock = DrivenClock::new(limit, missing, move || {
                std::fs::read_to_string(&ready).is_ok_and(|probe| !waits_for_exit || reaped(probe.parse().unwrap()))
            })
            .at_limit(move || {
                use std::io::Write;
                (&opened).write_all(b"g").unwrap();
            });
            Self { folder, clock }
        }

        fn run(&self, deadline: Option<Instant>) {
            let result = capabilities_at(self.folder.path().as_os_str(), deadline, |_| {}, || self.clock.now());
            self.clock.assert_deadline_kept("the ssh probe");
            assert!(
                !self.folder.path().join("read-on").exists(),
                "the ssh probe read stderr to its end after its deadline"
            );
            self.clock.assert_returned_at_the_deadline("the ssh probe");
            assert_eq!(result.unwrap_err(), "ssh-unavailable");
        }
    }

    const STALLS: &str = r#"os.close(2); os.execv("/bin/sleep", ["sleep", "60"])"#;
    const EXITS: &str = "os._exit(1)";

    fn reaped(pid: i32) -> bool {
        u32::try_from(pid).is_ok_and(aac_test_support::process_is_gone)
    }

    #[test]
    fn a_stalled_probe_ends_at_the_callers_deadline_or_the_probe_limit_whichever_is_first() {
        let tight = Duration::from_millis(250);
        for (given, limit) in [
            (Some(tight), tight),
            (Some(PROBE_TIMEOUT * 3), PROBE_TIMEOUT),
            (None, PROBE_TIMEOUT),
        ] {
            let held = HeldProbe::new(limit, STALLS);
            held.run(given.map(|given| held.clock.start() + given));
        }
    }

    #[test]
    fn an_exited_probe_stops_reading_at_the_deadline_while_a_descendant_holds_stderr() {
        let limit = Duration::from_millis(250);
        let held = HeldProbe::new(limit, EXITS);
        held.run(Some(held.clock.start() + limit));
    }

    #[test]
    fn a_deadline_that_has_passed_never_starts_ssh() {
        type Call = fn(&OsStr, Option<Instant>) -> bool;
        let calls: [(&str, Call); 2] = [
            ("capabilities", |path, deadline| {
                capabilities(path, deadline, |_| {}).is_err()
            }),
            ("verify_launch", |path, deadline| {
                verify_launch(path, &[], deadline, |_| {}).is_err()
            }),
        ];
        for (name, refuses) in calls {
            let folder = tempfile::tempdir().unwrap();
            let started = folder.path().join("started");
            aac_test_support::write_executable(
                folder.path().join("ssh"),
                format!("#!/bin/sh\n: > '{}'\n", started.display()),
                0o755,
            )
            .unwrap();
            let refused = refuses(folder.path().as_os_str(), Some(Instant::now()));
            assert!(
                refused && !started.exists(),
                "{name} ignored a deadline that had passed"
            );
        }
    }

    #[test]
    fn capabilities_stops_a_stalled_probe_at_the_callers_deadline() {
        let folder = tempfile::tempdir().unwrap();
        let bin = folder.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let pids = folder.path().join("pids");
        let finished = folder.path().join("finished");
        aac_test_support::write_executable(
            &bin.join("ssh"),
            format!(
                r#"#!/usr/bin/python3
import os, time
child = os.fork()
if child == 0:
    time.sleep(30)
    open({finished:?}, "w").write("done")
    os._exit(0)
with open({staged:?}, "w") as written:
    written.write("%d\n%d\n" % (os.getpid(), child))
os.rename({staged:?}, {pids:?})
time.sleep(30)
open({finished:?}, "w").write("done")
"#,
                finished = finished.to_string_lossy(),
                staged = pids.with_extension("staged").to_string_lossy(),
                pids = pids.to_string_lossy()
            ),
            0o755,
        )
        .unwrap();
        let limit = Duration::from_millis(250);
        let ready = pids.clone();
        let clock = aac_test_support::DrivenClock::new(limit, "the ssh probe did not write the two pids", move || {
            ready.exists()
        });
        let result = capabilities_at(bin.as_os_str(), Some(clock.start() + limit), |_| {}, || clock.now());
        assert_eq!(
            result.map(|_| ()),
            Err("ssh-unavailable"),
            "capabilities accepted a probe that outlived its deadline"
        );
        clock.assert_returned_at_the_deadline("the ssh probe");
        let written = std::fs::read_to_string(&pids).expect("the stalled probe wrote the two pids");
        let pids: Vec<u32> = written.lines().filter_map(|line| line.trim().parse().ok()).collect();
        assert_eq!(pids.len(), 2, "the probe wrote its own pid and its child's");
        for pid in pids {
            assert!(
                aac_test_support::process_is_gone(pid),
                "capabilities left process {pid} running after its deadline"
            );
        }
        assert!(
            !finished.exists(),
            "capabilities left the stalled probe's child to finish"
        );
    }
}
