//! The Codex job owns its unique staging name from prepare through cleanup.
use super::{
    path,
    profile_writes::{
        create_file_at, create_private_dir_at, create_private_dir_at_with, ensure_owned_child_dir,
        file_key, open_leaf, open_owned_child_dir, open_owned_dir, owned_directory,
    },
    require_absolute,
};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::symlink_file;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

fn stage_name(name: &str) -> bool {
    name.strip_prefix(".staging-job_").is_some_and(|id| {
        id.len() == 16
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The unique staging folder is private before the CLI is allowed to start.
pub fn prepare(root: &Path, name: &str, shared: &Path) -> io::Result<()> {
    let root_dir = open_owned_dir(root)?;
    if !stage_name(name) || require_absolute(shared).is_err() {
        return Err(io::Error::other("invalid staging layout"));
    }
    let parent_dir = ensure_owned_child_dir(&root_dir, "codex-instances", false)?;
    let stage_dir = create_private_dir_at(&parent_dir, name)?;
    if fs::metadata(shared).is_ok_and(|value| value.is_file()) {
        #[cfg(unix)]
        let _ = rustix::fs::symlinkat(shared, &stage_dir, "config.toml");
        #[cfg(windows)]
        let _ = symlink_file(
            shared,
            root.join("codex-instances").join(name).join("config.toml"),
        );
    }
    #[cfg(unix)]
    {
        let _ = rustix::fs::fsync(&stage_dir);
        let _ = rustix::fs::fsync(&parent_dir);
    }
    #[cfg(windows)]
    let _ = stage_dir;
    Ok(())
}

fn remove(parent: &Path, name: &str, valid: fn(&str) -> bool) -> io::Result<bool> {
    if !valid(name) {
        return Err(io::Error::other("invalid staging name"));
    }
    let target = parent.join(name);
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() && !path::foreign(&meta) => {
            fs::remove_dir_all(target)?;
            Ok(true)
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::remove_file(target)?;
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
        Ok(_) => Err(io::Error::other("unsafe staging entry")),
    }
}

/// Job cleanup is idempotent after a successful promotion.
pub fn cleanup(root: &Path, name: &str) -> io::Result<()> {
    let parent = root.join("codex-instances");
    owned_directory(&parent)?;
    remove(&parent, name, stage_name).map(|_| ())
}

/// Sweep only expired staging directories. Live profiles and symlinks stay in place.
pub fn sweep(root: &Path, now_ms: u64) -> io::Result<usize> {
    sweep_expired(&root.join("codex-instances"), now_ms, stage_name)
}

fn sweep_expired(parent: &Path, now_ms: u64, valid: fn(&str) -> bool) -> io::Result<usize> {
    let cutoff = Duration::from_millis(now_ms).saturating_sub(Duration::from_secs(3600));
    sweep_where(parent, valid, |_, modified| modified <= cutoff)
}

fn sweep_where(
    parent: &Path,
    valid: fn(&str) -> bool,
    doomed: impl Fn(&str, Duration) -> bool,
) -> io::Result<usize> {
    match owned_directory(parent) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
        Ok(()) => {}
    }
    let mut removed = 0;
    for entry in fs::read_dir(parent)?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| valid(name)) else {
            continue;
        };
        let metadata = fs::symlink_metadata(entry.path());
        if !metadata.is_ok_and(|metadata| {
            metadata.is_dir()
                && !path::foreign(&metadata)
                && metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .is_some_and(|modified| doomed(name, modified))
        }) {
            continue;
        }
        if remove(parent, name, valid).unwrap_or(false) {
            removed += 1;
        }
    }
    Ok(removed)
}

const CODEX_SIGNIN_DIR: &str = "codex-signin";
const CODEX_SIGNIN_STALE: Duration = Duration::from_secs(30 * 60);

fn lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn codex_signin_name(name: &str) -> bool {
    name.split_once("-job_")
        .is_some_and(|(account, job)| lower_hex(account, 16) && lower_hex(job, 16))
}

fn codex_signin_leaf(identity: &str, job: &str) -> io::Result<String> {
    let name = format!("{}-{job}", identity.get(..16).unwrap_or_default());
    if !codex_signin_name(&name) {
        return Err(io::Error::other("invalid staging name"));
    }
    Ok(name)
}

/// The private Codex home one sign-in job writes into on the computer that keeps the account's
/// login in a tool's own home: `<root>/codex-signin/<account>-<job>`.
pub fn codex_signin_path(root: &Path, identity: &str, job: &str) -> io::Result<PathBuf> {
    Ok(root
        .join(CODEX_SIGNIN_DIR)
        .join(codex_signin_leaf(identity, job)?))
}

/// Creates that home, owner-only, before the CLI starts.
pub fn prepare_codex_signin(root: &Path, identity: &str, job: &str) -> io::Result<PathBuf> {
    let path = codex_signin_path(root, identity, job)?;
    let mut missing = fs::DirBuilder::new();
    missing.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut missing, 0o700);
    missing.create(root)?;
    let root_dir = open_owned_dir(root)?;
    let parent_dir = ensure_owned_child_dir(&root_dir, CODEX_SIGNIN_DIR, false)?;
    create_private_dir_at(&parent_dir, codex_signin_leaf(identity, job)?)?;
    Ok(path)
}

/// Removes that home; a home already removed by the sign-in itself is fine.
pub fn discard_codex_signin(root: &Path, identity: &str, job: &str) -> io::Result<()> {
    let parent = root.join(CODEX_SIGNIN_DIR);
    let name = codex_signin_leaf(identity, job)?;
    match owned_directory(&parent) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(()) => remove(&parent, &name, codex_signin_name).map(|_| ()),
    }
}

/// Removes sign-in homes no job will return to: every earlier one of this account (only one
/// sign-in per account runs at a time) and any other left for half an hour, past the life of a
/// device code.
pub fn sweep_codex_signins(root: &Path, identity: &str, now_ms: u64) -> io::Result<usize> {
    let account = identity.get(..16).unwrap_or_default();
    let cutoff = Duration::from_millis(now_ms).saturating_sub(CODEX_SIGNIN_STALE);
    sweep_where(
        &root.join(CODEX_SIGNIN_DIR),
        codex_signin_name,
        |name, modified| name.starts_with(account) || modified <= cutoff,
    )
}

fn antigravity_name(name: &str) -> bool {
    name.strip_prefix(".staging-").is_some_and(|id| {
        id.len() == 16
            && id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Prepare the common terminal and dashboard sign-in directory.
pub fn antigravity_root(root: &Path) -> io::Result<()> {
    let root_dir = open_owned_dir(root)?;
    let dir = match create_private_dir_at(&root_dir, "antigravity-signin") {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            open_owned_child_dir(&root_dir, "antigravity-signin", false)?
        }
        Err(error) => return Err(error),
    };
    #[cfg(unix)]
    if dir.metadata()?.mode() & 0o077 != 0 {
        return Err(io::Error::other("sign-in directory is not private"));
    }
    #[cfg(windows)]
    let _ = dir;
    Ok(())
}

pub(crate) fn prepare_antigravity_with(
    root: &Path,
    name: &str,
    bus: &[u8],
    between: &mut dyn FnMut(),
) -> io::Result<()> {
    let root_dir = open_owned_dir(root)?;
    let parent_dir = open_owned_child_dir(&root_dir, "antigravity-signin", false)?;
    if !antigravity_name(name) || bus.is_empty() || bus.len() > 4096 {
        return Err(io::Error::other("invalid staging layout"));
    }
    let stage_dir = create_private_dir_at_with(&parent_dir, name, between)?;
    let created = (|| -> io::Result<()> {
        let home_dir = create_private_dir_at(&stage_dir, "home")?;
        let mask_dir = create_private_dir_at(&home_dir, ".gemini")?;
        let cli_dir = create_private_dir_at(&mask_dir, "antigravity-cli")?;
        let _log_dir = create_private_dir_at(&cli_dir, "log")?;
        let _signin_dir = create_private_dir_at(&mask_dir, "AAC-signin")?;
        let stubs_dir = create_private_dir_at(&stage_dir, "browser-stubs")?;
        for stub in [
            "xdg-open",
            "open",
            "sensible-browser",
            "x-www-browser",
            "www-browser",
        ] {
            let _ = create_file_at(&stubs_dir, stub, b"#!/bin/sh\nexit 0\n", 0o700)?;
        }
        let _ = create_file_at(&stage_dir, "session-bus.conf", bus, 0o600)?;
        #[cfg(unix)]
        {
            let _ = rustix::fs::fsync(&stage_dir);
            let _ = rustix::fs::fsync(&parent_dir);
        }
        Ok(())
    })();
    drop(stage_dir);
    drop(parent_dir);
    drop(root_dir);
    if let Err(error) = created {
        let _ = remove(&root.join("antigravity-signin"), name, antigravity_name);
        return Err(error);
    }
    Ok(())
}

/// Create the isolated Antigravity home and fixed browser stubs, never a login file.
pub fn prepare_antigravity(root: &Path, name: &str, bus: &[u8]) -> io::Result<()> {
    prepare_antigravity_with(root, name, bus, &mut || {})
}

/// Remove only the Antigravity staging folder named by this job.
pub fn cleanup_antigravity(root: &Path, name: &str) -> io::Result<()> {
    let parent = root.join("antigravity-signin");
    owned_directory(&parent)?;
    remove(&parent, name, antigravity_name).map(|_| ())
}

/// Expire only abandoned Antigravity staging folders.
pub fn sweep_antigravity(root: &Path, now_ms: u64) -> io::Result<usize> {
    sweep_expired(&root.join("antigravity-signin"), now_ms, antigravity_name)
}

fn marker_name(name: &str) -> bool {
    name.strip_suffix(".running").is_some_and(|profile| {
        profile
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
            && profile.len() <= 48
            && profile.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte)
            })
    })
}

fn marker_temp(name: &str) -> bool {
    name.strip_prefix(".marker-").is_some_and(|id| {
        id.len() == 16
            && id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Install a complete marker by exclusive hard link, refusing a competing claim.
pub fn claim_antigravity_marker(
    root: &Path,
    name: &str,
    temp: &str,
    holder: &[u8],
) -> io::Result<bool> {
    let root_dir = open_owned_dir(root)?;
    let parent_dir = open_owned_child_dir(&root_dir, "antigravity-signin", false)?;
    if !marker_name(name) || !marker_temp(temp) || holder.is_empty() || holder.len() > 512 {
        return Err(io::Error::other("invalid sign-in marker"));
    }
    let file = create_file_at(&parent_dir, temp, holder, 0o600)?;
    #[cfg(unix)]
    {
        drop(file);
        let result = match rustix::fs::linkat(
            &parent_dir,
            temp,
            &parent_dir,
            name,
            rustix::fs::AtFlags::empty(),
        ) {
            Ok(()) => Ok(true),
            Err(rustix::io::Errno::EXIST) => Ok(false),
            Err(error) => Err(io::Error::from(error)),
        };
        let _ = rustix::fs::unlinkat(&parent_dir, temp, rustix::fs::AtFlags::empty());
        let _ = rustix::fs::fsync(&parent_dir);
        result
    }
    #[cfg(windows)]
    {
        drop(file);
        let parent = root.join("antigravity-signin");
        let path = parent.join(temp);
        let result = match fs::hard_link(&path, parent.join(name)) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(error),
        };
        let _ = fs::remove_file(path);
        result
    }
}

/// Remove only the previously judged marker inode, never an intervening claim.
pub fn remove_antigravity_marker(root: &Path, name: &str, dev: u64, ino: u64) -> io::Result<bool> {
    let root_dir = open_owned_dir(root)?;
    let parent_dir = open_owned_child_dir(&root_dir, "antigravity-signin", false)?;
    if !marker_name(name) && !marker_temp(name) {
        return Err(io::Error::other("invalid sign-in marker"));
    }
    #[cfg(unix)]
    {
        use rustix::fs::{AtFlags, Mode, OFlags};
        let file = match rustix::fs::openat(
            &parent_dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fs::File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(false),
            Err(error) => return Err(io::Error::from(error)),
        };
        if !file.metadata()?.is_file() {
            return Ok(false);
        }
        let (device, inode, _) = file_key(&file)?;
        if (device, inode) != (dev, ino) {
            return Ok(false);
        }
        rustix::fs::unlinkat(&parent_dir, name, AtFlags::empty()).map_err(io::Error::from)?;
        let _ = rustix::fs::fsync(&parent_dir);
        Ok(true)
    }
    #[cfg(windows)]
    {
        let file = match super::windows_acl::open_file_at(&parent_dir, std::ffi::OsStr::new(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let (device, inode, _) = file_key(&file)?;
        drop(file);
        if (device, inode) != (dev, ino) {
            return Ok(false);
        }
        fs::remove_file(root.join("antigravity-signin").join(name))?;
        Ok(true)
    }
}

/// The current marker identity, without following links.
pub fn marker_identity(path: &Path) -> io::Result<(u64, u64)> {
    let (device, inode, _) = file_key(&open_leaf(path, false)?)?;
    Ok((device, inode))
}

/// Validate and read the complete staged login without accepting linked credentials.
pub fn antigravity_token(root: &Path, staging_name: &str) -> Option<Vec<u8>> {
    if !antigravity_name(staging_name) {
        return None;
    }
    let path = root
        .join("antigravity-signin")
        .join(staging_name)
        .join("home/.gemini/antigravity-cli/antigravity-oauth-token");
    let policy = super::read::ReadPolicy::capped(16_384)
        .mode(super::read::Mode::Private)
        .owner(super::read::Owner::Mine)
        .ancestors(super::read::Ancestors::NoLinkBelow(root));
    let held = open_leaf(&path, false).ok()?;
    let files = file_key(&held).ok()?;
    if files.2 != 1 {
        return None;
    }
    let super::read::Read::Bytes(bytes, _metadata) = super::read::read(&path, &policy) else {
        return None;
    };
    if bytes.is_empty() || file_key(&open_leaf(&path, false).ok()?).ok()? != files {
        return None;
    }
    #[cfg(unix)]
    if _metadata.dev() != files.0 || _metadata.ino() != files.1 || _metadata.mode() & 0o777 != 0o600
    {
        return None;
    }
    Some(bytes)
}

/// Sweep expired Antigravity marker drafts and markers whose holder is gone or
/// silent. The caller supplies the provider's holder-record decoder.
pub fn sweep_antigravity_markers(
    root: &Path,
    now_ms: u64,
    mut holder_stale: impl FnMut(&[u8], u64) -> Option<bool>,
) -> io::Result<usize> {
    let parent = root.join("antigravity-signin");
    owned_directory(&parent)?;
    let mut count = 0;
    for entry in fs::read_dir(&parent)?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let Some(modified) = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|time| u64::try_from(time.as_millis()).ok())
        else {
            continue;
        };
        let age = now_ms.saturating_sub(modified);
        let stale = if marker_name(name) {
            super::read_bounded(&entry.path(), 512)
                .ok()
                .and_then(|bytes| holder_stale(&bytes, modified))
                .unwrap_or(age > 30 * 60_000)
        } else {
            marker_temp(name) && meta.is_file() && age > 60 * 60_000
        };
        if stale
            && let Ok((device, inode)) = marker_identity(&entry.path())
            && remove_antigravity_marker(root, name, device, inode).unwrap_or(false)
        {
            count += 1;
        }
    }
    Ok(count)
}
