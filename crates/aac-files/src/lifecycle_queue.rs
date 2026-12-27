//! Filesystem leases shared by lifecycle maintenance and requested provider effects.
use crate::{path, require_absolute};
use aac_core::{Cause, Failure};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{fs::File, path::Path};
#[cfg(not(unix))]
use std::{
    fs::{self, OpenOptions},
    path::PathBuf,
};

fn refused() -> Failure {
    Failure::new(Cause::Refused, "invalid lifecycle queue lease")
}

fn lock_name(root: &Path, scope: &str) -> Result<String, Failure> {
    require_absolute(root)?;
    let name = if scope == "claude-purge" || scope == "logins" {
        scope.to_owned()
    } else {
        let provider = scope.strip_prefix("key:").ok_or_else(refused)?;
        if provider.is_empty()
            || provider.len() > 32
            || !provider
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(refused());
        }
        format!("key-{provider}")
    };
    Ok(format!("lifecycle-{name}.lock"))
}

#[cfg(unix)]
fn open_run_dir(root: &Path) -> Result<File, Failure> {
    use rustix::fs::{Mode, OFlags};
    let root_dir = crate::open_existing_private_directory(root).map_err(|_| refused())?;
    match rustix::fs::mkdirat(&root_dir, "run", Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(error) => return Err(std::io::Error::from(error).into()),
    }
    let fd = rustix::fs::openat(
        &root_dir,
        "run",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| refused())?;
    let dir = File::from(fd);
    let meta = dir.metadata()?;
    if !meta.is_dir() || meta.mode() & 0o777 != 0o700 || meta.uid() != path::uid() {
        return Err(refused());
    }
    Ok(dir)
}

#[cfg(not(unix))]
fn filename(root: &Path, scope: &str) -> Result<PathBuf, Failure> {
    let lock = lock_name(root, scope)?;
    let run = root.join("run");
    let volume_root = run.ancestors().last().ok_or_else(refused)?;
    if path::linked_within(volume_root, &run) {
        return Err(refused());
    }
    match crate::private_builder().create(&run) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let meta = fs::symlink_metadata(&run)?;
    if !meta.is_dir() {
        return Err(refused());
    }
    Ok(run.join(lock))
}

/// A native lifecycle owner opens the same 0600 marker as the compatibility
/// front door. Keep the descriptor until the whole effect and rollback settle.
pub fn open(root: &Path, scope: &str) -> Result<File, Failure> {
    open_with(root, scope, &mut || {})
}

fn open_with(root: &Path, scope: &str, between: &mut dyn FnMut()) -> Result<File, Failure> {
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags};
        let lock = lock_name(root, scope)?;
        let dir = open_run_dir(root)?;
        between();
        let fd = rustix::fs::openat(
            &dir,
            &lock,
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(std::io::Error::from)?;
        let file = File::from(fd);
        verify_at(&dir, &lock, &file)?;
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        let path = filename(root, scope)?;
        between();
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        options.custom_flags(0x0020_0000);
        let file = options.open(&path)?;
        verify(&path, &file)?;
        Ok(file)
    }
}

#[cfg(unix)]
fn verify_at(dir: &File, lock: &str, file: &File) -> Result<(), Failure> {
    use rustix::fs::{AtFlags, FileType};
    let expected =
        rustix::fs::statat(dir, lock, AtFlags::SYMLINK_NOFOLLOW).map_err(std::io::Error::from)?;
    let actual = file.metadata()?;
    if FileType::from_raw_mode(expected.st_mode) != FileType::RegularFile
        || !actual.is_file()
        || actual.len() != 0
    {
        return Err(refused());
    }
    if actual.uid() != path::uid()
        || actual.mode() & 0o777 != 0o600
        || actual.nlink() != 1
        || i128::from(expected.st_dev) != i128::from(actual.dev())
        || expected.st_ino != actual.ino()
    {
        return Err(refused());
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify(path: &Path, file: &File) -> Result<(), Failure> {
    let expected = fs::symlink_metadata(path)?;
    let actual = file.metadata()?;
    if !expected.is_file() || !actual.is_file() || actual.len() != 0 {
        return Err(refused());
    }
    Ok(())
}

/// Lock the caller's open file description. Its retained descriptor keeps the
/// workflow serialized after this process exits.
#[cfg(unix)]
pub fn lock_inherited(root: &Path, scope: &str, file: &File) -> Result<(), Failure> {
    let lock = lock_name(root, scope)?;
    let dir = open_run_dir(root)?;
    verify_at(&dir, &lock, file)?;
    file.lock()?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn open_pins_the_run_directory_handle_against_swap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonicalize");
        let run = root.join("run");
        let attacker = root.join("attacker");
        fs::create_dir(&attacker).expect("create attacker");
        fs::set_permissions(&attacker, fs::Permissions::from_mode(0o700)).expect("mode attacker");
        let moved = root.join("run-moved");
        let file = open_with(&root, "logins", &mut || {
            let _ = fs::rename(&run, &moved);
            let _ = symlink(&attacker, &run);
        })
        .expect("open lifecycle queue lock");
        assert!(
            !attacker.join("lifecycle-logins.lock").exists(),
            "swapped run symlink must not receive the lifecycle lock"
        );
        assert!(moved.join("lifecycle-logins.lock").is_file());
        drop(file);
        let missing_root = root.join("does-not-exist");
        assert!(open(&missing_root, "logins").is_err());
        assert!(!missing_root.exists());
    }

    #[test]
    fn a_queue_lease_that_is_refused_says_why() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonicalize");
        let err = open(&root, "escape").expect_err("a scope the queue does not know is refused");
        assert_eq!(err.cause, Cause::Refused, "{err:?}");
        assert_eq!(
            err.detail.as_str(),
            "invalid lifecycle queue lease",
            "{err:?}"
        );
    }

    #[test]
    fn neighbour_a_queue_lease_of_a_private_root_opens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonicalize");
        let file = open(&root, "logins").expect("open the queue lease");
        assert!(root.join("run/lifecycle-logins.lock").is_file());
        drop(file);
    }
}
