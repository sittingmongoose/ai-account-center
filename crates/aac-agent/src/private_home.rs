//! The private homes an agent stages for another program: folders only this user can read, named
//! after the process that made them, and deleted after a process that was killed.
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

const STALE_PID_FALLBACK_AGE: Duration = Duration::from_secs(3600);
const STALE_UNTAGGED_AGE: Duration = Duration::from_secs(120);

pub(crate) fn is_owner_private_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        meta.uid() == aac_files::path::uid() && (meta.permissions().mode() & 0o077) == 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(crate) fn is_owned_real_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == aac_files::path::uid()
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(crate) fn ensure_owner_private_dir(path: &Path) -> Result<(), ()> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            if !is_owner_private_dir(path) {
                return Err(());
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            let created = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                builder.create(path)
            };
            #[cfg(not(unix))]
            let created = std::fs::create_dir(path);
            match created {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(()),
            }
            if !is_owner_private_dir(path) {
                return Err(());
            }
        }
        Err(_) => return Err(()),
    }
    Ok(())
}

pub(crate) fn ensure_owned_dir(path: &Path) -> Result<(), ()> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            if !is_owned_real_dir(path) {
                return Err(());
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_owner_private_dir(path)?;
        }
        Err(_) => return Err(()),
    }
    Ok(())
}

/// Delete a folder of ours without following a link out of it.
pub(crate) fn remove_owned_tree(path: &Path) {
    remove_owned_tree_no_follow(path, 0);
}

fn remove_owned_tree_no_follow(path: &Path, depth: u8) {
    if depth > 12 {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != aac_files::path::uid() {
            return;
        }
    }
    if meta.file_type().is_symlink() || !meta.is_dir() {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            remove_owned_tree_no_follow(&entry.path(), depth + 1);
        }
    }
    let _ = std::fs::remove_dir(path);
}

fn entry_pid(name: &str, prefix: &str) -> Option<u32> {
    let rest = name.strip_prefix(prefix)?;
    let (pid_text, _) = rest.split_once('-')?;
    if pid_text.is_empty() || !pid_text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid_text.parse::<u32>().ok().filter(|pid| *pid > 0)
}

/// Delete the homes named `prefix` below `parent` whose process is gone, `leaving` each first. A
/// live process's home, a link and a stranger's folder stay.
pub(crate) fn reclaim_left_homes(parent: &Path, prefix: &str, leaving: impl Fn(&Path)) {
    if !is_owner_private_dir(parent) {
        return;
    }
    let self_pid = std::process::id();
    let now = SystemTime::now();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(prefix) {
            continue;
        }
        let child = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&child) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.uid() != aac_files::path::uid() {
                continue;
            }
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|mtime| now.duration_since(mtime).ok());
        let dead = match entry_pid(&name, prefix) {
            Some(pid) if pid == self_pid => false,
            Some(pid) => {
                aac_files::process::is_dead(pid) || age.is_some_and(|d| d >= STALE_PID_FALLBACK_AGE)
            }
            None => age.is_some_and(|d| d >= STALE_UNTAGGED_AGE),
        };
        if dead {
            leaving(&child);
            remove_owned_tree_no_follow(&child, 0);
        }
    }
}
