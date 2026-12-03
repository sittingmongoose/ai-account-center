//! Delete old unreferenced key files under the registered key-folder lease.
use crate::registry;
use aac_core::{Cause, Failure};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

const MIN_AGE_MS: u64 = 60 * 60_000;

fn key_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Sweep one provider under its workflow queue and inherited folder lease.
/// Callers obtain the named keys from a validated v2 registry before invoking
/// this function. Key bytes are never read.
#[cfg(unix)]
pub fn sweep(
    root: &Path,
    provider: &str,
    named: &[String],
    now_ms: u64,
    lease: fs::File,
) -> Result<usize, Failure> {
    let marker = format!("{provider}-00000000.json");
    let store = registry::inherit_writer("account-keys", root, Some(&marker), lease)?;
    sweep_held(&store, provider, named, now_ms)
}

/// Sweep one provider from the in-process owner while its workflow queue is held.
pub fn sweep_owned(
    root: &Path,
    owners: &registry::Owners,
    provider: &str,
    named: &[String],
    now_ms: u64,
) -> Result<usize, Failure> {
    let marker = format!("{provider}-00000000.json");
    let store = owners.claim(registry::rows()?, "account-keys", root, Some(&marker))?;
    sweep_held(&store, provider, named, now_ms)
}

#[cfg(unix)]
fn stat_modified(stat: &rustix::fs::Stat) -> Option<SystemTime> {
    let nanos = u32::try_from(stat.st_mtime_nsec).ok()?;
    if stat.st_mtime >= 0 {
        let secs = u64::try_from(stat.st_mtime).ok()?;
        SystemTime::UNIX_EPOCH.checked_add(Duration::new(secs, nanos))
    } else {
        let abs_secs = stat.st_mtime.unsigned_abs();
        if nanos == 0 {
            SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs(abs_secs))
        } else {
            SystemTime::UNIX_EPOCH.checked_sub(Duration::new(
                abs_secs.checked_sub(1)?,
                1_000_000_000_u32.checked_sub(nanos)?,
            ))
        }
    }
}

fn sweep_held(
    store: &crate::OwnedStore,
    provider: &str,
    named: &[String],
    now_ms: u64,
) -> Result<usize, Failure> {
    let refused = || Failure::new(Cause::Refused, "invalid key sweep inputs");
    if provider.is_empty()
        || provider.len() > 32
        || !provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || named.iter().any(|id| !key_id(id))
    {
        return Err(refused());
    }
    let Some(cutoff) = SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(
        now_ms.checked_sub(MIN_AGE_MS).ok_or_else(refused)?,
    )) else {
        return Err(refused());
    };
    let prefix = format!("{provider}-");
    let named: HashSet<_> = named.iter().map(String::as_str).collect();
    let mut count = 0;
    #[cfg(unix)]
    {
        use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
        let dir = store.dir();
        let scan_fd = rustix::fs::openat(
            dir,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from)?;
        for entry in Dir::read_from(&scan_fd)
            .map_err(std::io::Error::from)?
            .flatten()
        {
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            let id = name
                .strip_prefix(&prefix)
                .and_then(|name| name.strip_suffix(".json"));
            if !id.is_some_and(|id| key_id(id) && !named.contains(id)) {
                continue;
            }
            let Ok(stat) = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat_modified(&stat).is_some_and(|time| time <= cutoff)
                && rustix::fs::unlinkat(dir, name, AtFlags::empty()).is_ok()
            {
                count += 1;
            }
        }
        if count > 0 {
            let _ = dir.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let parent = store.path.parent().ok_or_else(refused)?;
        for entry in fs::read_dir(parent)?.flatten() {
            let name = entry.file_name();
            let id = name
                .to_str()
                .and_then(|name| name.strip_prefix(&prefix))
                .and_then(|name| name.strip_suffix(".json"));
            if !id.is_some_and(|id| key_id(id) && !named.contains(id)) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_file()
                && meta.modified().is_ok_and(|time| time <= cutoff)
                && fs::remove_file(&path).is_ok()
            {
                count += 1;
            }
        }
        if count > 0 {
            let _ = crate::sync_directory(parent);
        }
    }
    Ok(count)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn sweep_unlinks_through_the_leased_folder_descriptor_after_path_swap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonicalize");
        let store = registry::claim_as_agent("account-keys", &root, Some("zai-00000000.json"))
            .expect("claim account-keys");
        let keys = root.join("account-usage/keys");
        let leased_stale = keys.join("zai-11111111.json");
        fs::write(&leased_stale, b"{}").expect("write stale key");
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        fs::File::options()
            .write(true)
            .open(&leased_stale)
            .expect("open stale key")
            .set_modified(old)
            .expect("age stale key");

        let moved = root.join("account-usage/keys-leased");
        fs::rename(&keys, &moved).expect("rename leased keys");
        fs::create_dir(&keys).expect("create decoy keys");
        let decoy = keys.join("zai-22222222.json");
        fs::write(&decoy, b"{}").expect("write decoy key");
        fs::File::options()
            .write(true)
            .open(&decoy)
            .expect("open decoy key")
            .set_modified(old)
            .expect("age decoy key");

        let now_ms = 1_700_010_000_000;
        let removed = sweep_held(&store, "zai", &[], now_ms).expect("sweep held");
        assert_eq!(removed, 1);
        assert!(
            !moved.join("zai-11111111.json").exists(),
            "stale key in leased folder must be removed"
        );
        assert!(
            decoy.exists(),
            "decoy key in unleased replacement folder must not be touched"
        );
    }
}
