//! The Windows spelling of an owned directory.
//!
//! `owned_directory` refuses a folder whose canonical spelling is not the spelling it was given, so
//! a link or junction that leads elsewhere cannot pass as the folder itself. On Windows
//! `fs::canonicalize` always answers in the verbatim `\\?\C:\…` form (measured), which never equals
//! the plain spelling a caller writes — so before this seat every profile write, rename and staging
//! step on a Windows host was refused, and `crates/aac-http`'s Windows failures along these routes
//! were the symptom.
#![cfg(windows)]
use aac_files::profile_staging;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const HELPER_TIMEOUT: Duration = Duration::from_secs(15);

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn run_bounded_status(mut command: Command, label: &str) -> ExitStatus {
    let mut guard = ChildGuard(None);
    let child = command
        .stdin(Stdio::null())
        .spawn()
        .unwrap_or_else(|err| panic!("failed to start {label}: {err}"));
    guard.0 = Some(child);
    let deadline = Instant::now() + HELPER_TIMEOUT;
    loop {
        let Some(child) = guard.0.as_mut() else {
            panic!("{label} missing child handle");
        };
        match child
            .try_wait()
            .unwrap_or_else(|err| panic!("failed while waiting for {label}: {err}"))
        {
            Some(status) => {
                guard.0 = None;
                return status;
            }
            None if Instant::now() >= deadline => {
                panic!("{label} timed out after {}s", HELPER_TIMEOUT.as_secs());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[allow(unsafe_code)]
fn short_path_name(path: &Path) -> io::Result<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut buffer = vec![0u16; 512];
    loop {
        let written =
            unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
                as usize;
        if written == 0 {
            return Err(io::Error::last_os_error());
        }
        if written < buffer.len() {
            return Ok(PathBuf::from(OsString::from_wide(&buffer[..written])));
        }
        buffer.resize(written + 1, 0);
    }
}

fn require_short_alias(long: &Path, short: &Path) -> Result<(), String> {
    let short_leaf = short
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if short != long && short_leaf.contains('~') {
        Ok(())
    } else {
        Err(format!(
            "test volume created no 8.3 short alias for {} (GetShortPathNameW returned {}); enable 8.3 names on the test volume (fsutil 8dot3name)",
            long.display(),
            short.display(),
        ))
    }
}

#[test]
fn a_plain_windows_directory_is_prepared_as_a_staging_root() {
    let root = tempfile::tempdir().expect("create the fixture root");
    let shared = root.path().join("config.toml");
    std::fs::write(&shared, "model = \"fixture\"\n").expect("write the fixture config");
    profile_staging::prepare(root.path(), ".staging-job_0123456789abcdef", &shared)
        .expect("a plain Windows directory is an owned directory");
    assert!(
        root.path()
            .join("codex-instances/.staging-job_0123456789abcdef")
            .is_dir(),
        "the staging folder was not created"
    );
}

#[test]
fn a_directory_reached_through_a_junction_is_refused() {
    let outside = tempfile::tempdir().expect("create the outside fixture root");
    let root = tempfile::tempdir().expect("create the fixture root");
    let shared = outside.path().join("config.toml");
    std::fs::write(&shared, "model = \"fixture\"\n").expect("write the fixture config");
    let link = root.path().join("linked");
    let mut command = Command::new("cmd");
    command
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(outside.path());
    let status = run_bounded_status(command, "cmd /c mklink /J");
    assert!(status.success(), "mklink /J did not create the junction");
    assert!(
        profile_staging::prepare(&link, ".staging-job_0123456789abcdef", &shared).is_err(),
        "a junction leading to another folder must not pass as the folder"
    );
}

#[test]
fn a_directory_spelled_with_its_short_name_is_prepared_as_a_staging_root() {
    let root = tempfile::tempdir().expect("create the fixture root");
    let long = root.path().join("a-folder-with-a-long-name");
    std::fs::create_dir(&long).expect("create the long-named folder");
    let shared = long.join("config.toml");
    std::fs::write(&shared, "model = \"fixture\"\n").expect("write the fixture config");
    let short = short_path_name(&long)
        .unwrap_or_else(|err| panic!("GetShortPathNameW failed for {}: {err}", long.display()));
    require_short_alias(&long, &short).unwrap_or_else(|message| panic!("{message}"));
    profile_staging::prepare(&short, ".staging-job_0123456789abcdef", &shared)
        .expect("a short alias of a plain directory is an owned directory");
    assert!(
        long.join("codex-instances/.staging-job_0123456789abcdef")
            .is_dir(),
        "the staging folder was not created"
    );
}

#[test]
fn a_volume_without_8dot3_aliases_fails_with_a_clear_message() {
    let long = Path::new(r"C:\fixture\a-folder-with-a-long-name");
    let error = require_short_alias(long, long).expect_err("identical path must fail clearly");
    assert!(error.contains("no 8.3 short alias"), "{error}");
    assert!(error.contains("GetShortPathNameW"), "{error}");
    assert!(error.contains("fsutil 8dot3name"), "{error}");
}
