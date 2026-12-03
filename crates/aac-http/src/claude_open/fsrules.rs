use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

fn process_uid() -> u32 {
    #[cfg(unix)]
    {
        static UID: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
            fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|status| {
                    status.lines().find_map(|line| {
                        line.strip_prefix("Uid:")
                            .and_then(|rest| rest.split_whitespace().next())
                            .and_then(|real| real.parse().ok())
                    })
                })
                .unwrap_or(u32::MAX)
        });
        *UID
    }
    #[cfg(not(unix))]
    {
        u32::MAX
    }
}

pub(super) fn owner_ok(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        meta.uid() == process_uid()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

pub(super) fn private_mode(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        meta.permissions().mode() & 0o077 == 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

pub(super) fn owned_private(meta: &fs::Metadata, directory: bool) -> bool {
    #[cfg(unix)]
    {
        let file_type = meta.file_type();
        let right_kind = if directory {
            file_type.is_dir()
        } else {
            file_type.is_file()
        };
        right_kind
            && !file_type.is_symlink()
            && meta.uid() == process_uid()
            && meta.permissions().mode() & 0o777 == if directory { 0o700 } else { 0o600 }
            && (directory || meta.nlink() == 1)
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, directory);
        false
    }
}

pub(super) fn file_identity(meta: &fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        (meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        (0, 0)
    }
}

pub(super) fn same_file(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        left.len() == right.len() && left.modified().ok() == right.modified().ok()
    }
}

pub(super) fn mtime_ms(meta: &fs::Metadata) -> f64 {
    #[cfg(unix)]
    {
        meta.mtime() as f64 * 1000.0 + meta.mtime_nsec() as f64 / 1_000_000.0
    }
    #[cfg(not(unix))]
    {
        epoch_ms(meta.modified().ok())
    }
}

pub(super) fn ctime_ms(meta: &fs::Metadata) -> f64 {
    #[cfg(unix)]
    {
        meta.ctime() as f64 * 1000.0 + meta.ctime_nsec() as f64 / 1_000_000.0
    }
    #[cfg(not(unix))]
    {
        epoch_ms(meta.created().ok().or_else(|| meta.modified().ok()))
    }
}

#[cfg(not(unix))]
fn epoch_ms(at: Option<std::time::SystemTime>) -> f64 {
    at.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

pub(super) fn open_read_no_follow(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options.open(path)
}

pub(super) fn open_create_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
    }
    options.open(path)
}

pub(super) fn sync_directory(directory: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(directory)?;
        file.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

pub(super) fn set_private_directory(directory: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}
