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
        let mut child = command
            .args(["-G", "-F", "none", "-o", option, "--", "localhost"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| ())?;
        let stderr_reader = child.stderr.take().map(|pipe| {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = pipe.take(128 * 1024).read_to_string(&mut text);
                text
            })
        });
        let opt_deadline = Instant::now() + budget;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < opt_deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(reader) = stderr_reader {
                        let _ = reader.join();
                    }
                    return Err(());
                }
            }
        };
        let stderr = stderr_reader.and_then(|reader| reader.join().ok()).unwrap_or_default();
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
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
