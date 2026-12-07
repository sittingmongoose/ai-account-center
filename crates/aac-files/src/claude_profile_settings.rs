use crate::credential::{self, Kind};
use crate::read::{self, Ancestors, Mode, Owner, Read, ReadPolicy};
use crate::step3_switch::valid_name;
use crate::{
    FileLease, ensure_directory, require_absolute, single_link_file, sync_directory, try_lock_file,
};
use aac_core::{Cause, Failure};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read as _, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const FILE_NAME: &str = "settings.json";
pub const SIGNIN_FILE_NAME: &str = ".credentials.json";
pub const ENV_KEY: &str = "env";
pub const TOKEN_KEY: &str = "CLAUDE_CODE_OAUTH_TOKEN";
pub const MAX_BYTES: usize = 65_536;
const STORAGE_FOLDER: &str = "logins-settings";
const LOCKS_FOLDER: &str = "locks";
const PREVIOUS_FOLDER: &str = "previous";
const CREATED_FOLDER: &str = "created";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inspect {
    Absent,
    Token(String),
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Applied,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unapplied {
    Removed,
    Absent,
}

fn unsafe_file() -> Failure {
    Failure::new(Cause::PermissionDenied, "settings file is not private")
}

fn damaged_file() -> Failure {
    Failure::new(Cause::Damaged, "settings file is not valid")
}

fn changed_file() -> Failure {
    Failure::new(
        Cause::ConfirmationInvalid,
        "settings changed since it was confirmed",
    )
}

fn refused(detail: &'static str) -> Failure {
    Failure::new(Cause::Refused, detail)
}

pub fn profile_present(profile_dir: &Path) -> bool {
    fs::symlink_metadata(profile_dir).is_ok()
}

fn hash_folder_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("folder-{hex}")
}

fn normalize_folder_bytes(raw: &[u8], fold_case: bool) -> Vec<u8> {
    let replaced: Vec<u8> = raw
        .iter()
        .map(|&b| if b == b'\\' { b'/' } else { b })
        .collect();
    let (unc, body) = if let Some(rest) = replaced.strip_prefix(b"//?/") {
        if rest.len() >= 4 && rest[..3].eq_ignore_ascii_case(b"unc") && rest[3] == b'/' {
            (true, &rest[4..])
        } else {
            (false, rest)
        }
    } else if fold_case && replaced.starts_with(b"//") {
        (true, &replaced[2..])
    } else {
        (false, replaced.as_slice())
    };
    let leading_slash = !unc && body.starts_with(b"/");
    let segments: Vec<&[u8]> = body
        .split(|&b| b == b'/')
        .filter(|part| !part.is_empty() && *part != b".")
        .collect();
    let mut normalized = Vec::with_capacity(replaced.len());
    if unc {
        normalized.extend_from_slice(b"//");
    } else if leading_slash {
        normalized.push(b'/');
    }
    for (idx, part) in segments.iter().enumerate() {
        if idx > 0 {
            normalized.push(b'/');
        }
        normalized.extend_from_slice(part);
    }
    if fold_case
        && !unc
        && !leading_slash
        && segments.len() == 1
        && segments[0].len() == 2
        && segments[0][0].is_ascii_alphabetic()
        && segments[0][1] == b':'
        && body.ends_with(b"/")
    {
        normalized.push(b'/');
    }
    if fold_case {
        match std::str::from_utf8(&normalized) {
            Ok(text) => text.to_lowercase().into_bytes(),
            Err(_) => normalized
                .into_iter()
                .map(|b| b.to_ascii_lowercase())
                .collect(),
        }
    } else {
        normalized
    }
}

fn folder_key_for_rules(profile_dir: &Path, fold_case: bool) -> String {
    let normalized = normalize_folder_bytes(profile_dir.as_os_str().as_encoded_bytes(), fold_case);
    hash_folder_bytes(&normalized)
}

/// Stable hashed storage key for a Claude profile folder.
pub fn folder_key(profile_dir: &Path) -> String {
    folder_key_for_rules(profile_dir, cfg!(windows))
}

/// Returns true when `key` matches the `folder-<32 lowercase hex>` format.
pub fn valid_folder_key(key: &str) -> bool {
    key.strip_prefix("folder-").is_some_and(|hex| {
        hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn legacy_folder_keys_for_rules(
    profile_dir: &Path,
    current_key: &str,
    windows: bool,
) -> Vec<String> {
    let mut out = Vec::new();
    let raw = profile_dir.as_os_str().as_encoded_bytes();
    let raw_key = hash_folder_bytes(raw);
    if raw_key != current_key {
        out.push(raw_key);
    }
    if windows {
        let backslashes: Vec<u8> = raw
            .iter()
            .map(|&b| if b == b'/' { b'\\' } else { b })
            .collect();
        let trimmed = backslashes.strip_prefix(b"\\\\?\\").unwrap_or(&backslashes);
        let win_key = hash_folder_bytes(trimmed);
        if win_key != current_key && !out.contains(&win_key) {
            out.push(win_key);
        }
    }
    out
}

fn legacy_folder_keys(profile_dir: &Path, current_key: &str) -> Vec<String> {
    legacy_folder_keys_for_rules(profile_dir, current_key, cfg!(windows))
}

pub fn backup_path(ccs_root: &Path, profile_dir: &Path) -> PathBuf {
    ccs_root
        .join(STORAGE_FOLDER)
        .join(PREVIOUS_FOLDER)
        .join(format!("{}.json", folder_key(profile_dir)))
}

fn settings_policy(root: &Path) -> ReadPolicy<'_> {
    ReadPolicy::capped(MAX_BYTES as u64)
        .mode(Mode::Private)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(root))
}

pub(crate) fn check_root_and_dir(allowed_root: &Path, profile_dir: &Path) -> Result<bool, Failure> {
    require_absolute(allowed_root)?;
    require_absolute(profile_dir)?;
    let rel = profile_dir
        .strip_prefix(allowed_root)
        .map_err(|_| refused("profile folder outside allowed root"))?;
    if rel.as_os_str().is_empty() {
        return Err(refused("profile folder outside allowed root"));
    }
    if !fs::metadata(allowed_root).is_ok_and(|meta| meta.is_dir()) {
        return Err(unsafe_file());
    }
    let mut current = allowed_root.to_path_buf();
    for part in rel.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() =>
            {
                #[cfg(windows)]
                if crate::windows_reparse_point(&meta) {
                    return Err(unsafe_file());
                }
            }
            Ok(_) => return Err(unsafe_file()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(unsafe_file()),
        }
    }
    let meta = fs::symlink_metadata(profile_dir).map_err(|_| unsafe_file())?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(unsafe_file());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != crate::path::uid() || meta.mode() & 0o002 != 0 {
            return Err(unsafe_file());
        }
    }
    #[cfg(windows)]
    if crate::windows_reparse_point(&meta) {
        return Err(unsafe_file());
    }
    Ok(true)
}

pub(crate) fn read_private_file(
    allowed_root: &Path,
    path: &Path,
) -> Result<Option<Vec<u8>>, Failure> {
    read_with_policy(allowed_root, path, false, &mut || {})
}

pub(crate) fn read_owner_only_file(
    allowed_root: &Path,
    path: &Path,
) -> Result<Option<Vec<u8>>, Failure> {
    read_with_policy(allowed_root, path, true, &mut || {})
}

fn read_with_policy(
    allowed_root: &Path,
    path: &Path,
    owner_only: bool,
    after_open: &mut dyn FnMut(),
) -> Result<Option<Vec<u8>>, Failure> {
    let (file, meta) = match read::open(path, &settings_policy(allowed_root)) {
        Ok(opened) => opened,
        Err(Read::Absent) => return Ok(None),
        Err(Read::Directory | Read::NotRegular | Read::TooLarge) => return Err(damaged_file()),
        Err(_) => return Err(unsafe_file()),
    };
    after_open();
    #[cfg(windows)]
    {
        let grantees = if owner_only {
            crate::windows_acl::Grantees::OwnerOnly
        } else {
            crate::windows_acl::Grantees::OwnerSystemAndAdministrators
        };
        crate::windows_acl::admit_grantees(&file, grantees).map_err(|_| unsafe_file())?;
    }
    #[cfg(not(windows))]
    let _ = owner_only;
    if !single_link_file(&file, &meta) {
        return Err(unsafe_file());
    }
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unsafe_file())?;
    if bytes.len() > MAX_BYTES {
        return Err(damaged_file());
    }
    Ok(Some(bytes))
}

fn parse_settings(bytes: &[u8]) -> Result<(Map<String, Value>, Option<String>), Failure> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| damaged_file())?;
    let Value::Object(map) = value else {
        return Err(damaged_file());
    };
    let current_fp = match map.get(ENV_KEY) {
        None => None,
        Some(Value::Object(env)) => match env.get(TOKEN_KEY) {
            None => None,
            Some(Value::String(token))
                if !token.is_empty()
                    && token.len() <= 4096
                    && token.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                Some(credential::fingerprint(token))
            }
            Some(_) => return Err(damaged_file()),
        },
        Some(_) => return Err(damaged_file()),
    };
    Ok((map, current_fp))
}

pub fn inspect(allowed_root: &Path, profile_dir: &Path) -> Inspect {
    match check_root_and_dir(allowed_root, profile_dir) {
        Ok(false) => return Inspect::Absent,
        Err(_) => return Inspect::Unreadable,
        Ok(true) => {}
    }
    let path = profile_dir.join(FILE_NAME);
    match read_private_file(allowed_root, &path) {
        Ok(None) => Inspect::Absent,
        Err(_) => Inspect::Unreadable,
        Ok(Some(bytes)) => match parse_settings(&bytes) {
            Ok((_, None)) => Inspect::Absent,
            Ok((_, Some(fp))) => Inspect::Token(fp),
            Err(_) => Inspect::Unreadable,
        },
    }
}

pub fn has_signin_file(allowed_root: &Path, profile_dir: &Path) -> bool {
    if require_absolute(allowed_root).is_err()
        || require_absolute(profile_dir).is_err()
        || !profile_dir.starts_with(allowed_root)
    {
        return false;
    }
    let path = profile_dir.join(SIGNIN_FILE_NAME);
    let policy = ReadPolicy::capped(1024 * 1024).ancestors(Ancestors::NoLinkBelow(allowed_root));
    !matches!(
        read::read(&path, &policy),
        Read::Absent | Read::Unreadable(io::ErrorKind::NotADirectory)
    )
}

fn lock_profile(ccs_root: &Path, key: &str) -> Result<FileLease, Failure> {
    require_absolute(ccs_root)?;
    let locks_dir = ccs_root.join(STORAGE_FOLDER).join(LOCKS_FOLDER);
    ensure_directory(&locks_dir)?;
    let lock_path = locks_dir.join(format!("{key}.lock"));
    let start = Instant::now();
    loop {
        match try_lock_file(&lock_path) {
            Err(error)
                if error.cause == Cause::Busy && start.elapsed() < Duration::from_secs(2) =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

#[cfg(windows)]
struct RemoveOnDrop(Option<PathBuf>);

#[cfg(windows)]
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(windows)]
fn stage_private_with(
    parent: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<(PathBuf, RemoveOnDrop), Failure> {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).map_err(|_| refused("no random source"))?;
    let suffix: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let temp_path = parent.join(format!(".settings.json.{suffix}.tmp"));
    let mut guard = RemoveOnDrop(None);
    {
        let mut file = crate::windows_acl::create_owner_only(&temp_path)?;
        guard.0 = Some(temp_path.clone());
        write(&mut file)?;
    }
    Ok((temp_path, guard))
}

pub(crate) fn write_private_atomic(
    allowed_root: &Path,
    target: &Path,
    bytes: &[u8],
    expected_before: Option<&Option<Vec<u8>>>,
    before_rename: &mut dyn FnMut(),
) -> Result<(), Failure> {
    if bytes.len() > MAX_BYTES {
        return Err(Failure::new(
            Cause::OutputTooLarge,
            "settings byte cap exceeded",
        ));
    }
    let parent = target.parent().ok_or_else(unsafe_file)?;
    #[cfg(unix)]
    {
        let mut staged = tempfile::Builder::new()
            .prefix(".settings.json.")
            .suffix(".tmp")
            .tempfile_in(parent)?;
        crate::set_private(staged.as_file())?;
        staged.as_file_mut().write_all(bytes)?;
        staged.as_file_mut().flush()?;
        staged.as_file().sync_all()?;
        before_rename();
        if let Some(expected) = expected_before {
            let current = read_private_file(allowed_root, target)?;
            if &current != expected {
                return Err(changed_file());
            }
        }
        staged
            .persist(target)
            .map_err(|_| Failure::new(Cause::NotWritable, "atomic replacement failed"))?;
        sync_directory(parent)?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let (temp_path, mut guard) = stage_private_with(parent, |file| {
            file.write_all(bytes)?;
            file.flush()?;
            file.sync_all()
        })?;
        before_rename();
        if let Some(expected) = expected_before {
            let current = read_private_file(allowed_root, target)?;
            if &current != expected {
                return Err(changed_file());
            }
        }
        fs::rename(&temp_path, target)
            .map_err(|_| Failure::new(Cause::NotWritable, "atomic replacement failed"))?;
        guard.0 = None;
        sync_directory(parent)?;
        Ok(())
    }
}

fn read_backup(ccs_root: &Path, key: &str) -> Result<Option<Vec<u8>>, Failure> {
    let previous_dir = ccs_root.join(STORAGE_FOLDER).join(PREVIOUS_FOLDER);
    if !check_root_and_dir(ccs_root, &previous_dir)? {
        return Ok(None);
    }
    read_owner_only_file(ccs_root, &previous_dir.join(format!("{key}.json")))
}

fn write_backup(ccs_root: &Path, key: &str, bytes: &[u8]) -> Result<(), Failure> {
    let previous_dir = ccs_root.join(STORAGE_FOLDER).join(PREVIOUS_FOLDER);
    ensure_directory(&previous_dir)?;
    let path = previous_dir.join(format!("{key}.json"));
    let _ = read_owner_only_file(ccs_root, &path)?;
    write_private_atomic(ccs_root, &path, bytes, None, &mut || {})
}

fn erase_backup(ccs_root: &Path, key: &str) -> Result<(), Failure> {
    let previous_dir = ccs_root.join(STORAGE_FOLDER).join(PREVIOUS_FOLDER);
    if !check_root_and_dir(ccs_root, &previous_dir)? {
        return Ok(());
    }
    let path = previous_dir.join(format!("{key}.json"));
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            fs::remove_file(&path)?;
            sync_directory(&previous_dir)?;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(unsafe_file()),
    }
}

fn write_created_marker(ccs_root: &Path, key: &str) -> Result<(), Failure> {
    let created_dir = ccs_root.join(STORAGE_FOLDER).join(CREATED_FOLDER);
    ensure_directory(&created_dir)?;
    let path = created_dir.join(format!("{key}.flag"));
    let _ = read_owner_only_file(ccs_root, &path)?;
    write_private_atomic(ccs_root, &path, b"1\n", None, &mut || {})
}

fn has_created_marker(ccs_root: &Path, key: &str) -> bool {
    let created_dir = ccs_root.join(STORAGE_FOLDER).join(CREATED_FOLDER);
    let Ok(true) = check_root_and_dir(ccs_root, &created_dir) else {
        return false;
    };
    let path = created_dir.join(format!("{key}.flag"));
    read_owner_only_file(ccs_root, &path)
        .ok()
        .flatten()
        .is_some()
}

fn erase_created_marker(ccs_root: &Path, key: &str) -> Result<(), Failure> {
    let created_dir = ccs_root.join(STORAGE_FOLDER).join(CREATED_FOLDER);
    if !check_root_and_dir(ccs_root, &created_dir)? {
        return Ok(());
    }
    let path = created_dir.join(format!("{key}.flag"));
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            fs::remove_file(&path)?;
            sync_directory(&created_dir)?;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(unsafe_file()),
    }
}

struct StorageKeys<'a> {
    current: &'a str,
    legacy: &'a [String],
}

struct ProfileTarget<'a> {
    ccs_root: &'a Path,
    allowed_root: &'a Path,
    profile_dir: &'a Path,
    profile_name: &'a str,
}

fn read_backup_for(ccs_root: &Path, keys: &StorageKeys<'_>) -> Result<Option<Vec<u8>>, Failure> {
    if let Some(bytes) = read_backup(ccs_root, keys.current)? {
        return Ok(Some(bytes));
    }
    for old in keys.legacy {
        if let Some(bytes) = read_backup(ccs_root, old)? {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

fn erase_backup_for(ccs_root: &Path, keys: &StorageKeys<'_>) -> Result<(), Failure> {
    erase_backup(ccs_root, keys.current)?;
    for old in keys.legacy {
        erase_backup(ccs_root, old)?;
    }
    Ok(())
}

fn has_created_marker_for(ccs_root: &Path, keys: &StorageKeys<'_>) -> bool {
    has_created_marker(ccs_root, keys.current)
        || keys
            .legacy
            .iter()
            .any(|old| has_created_marker(ccs_root, old))
}

fn erase_created_marker_for(ccs_root: &Path, keys: &StorageKeys<'_>) -> Result<(), Failure> {
    erase_created_marker(ccs_root, keys.current)?;
    for old in keys.legacy {
        erase_created_marker(ccs_root, old)?;
    }
    Ok(())
}

pub fn apply(
    ccs_root: &Path,
    allowed_root: &Path,
    profile_dir: &Path,
    profile_name: &str,
    token: &str,
    expect: &str,
) -> Result<Applied, Failure> {
    apply_with_hook(
        ccs_root,
        allowed_root,
        profile_dir,
        profile_name,
        token,
        expect,
        &mut || {},
    )
}

fn apply_with_hook(
    ccs_root: &Path,
    allowed_root: &Path,
    profile_dir: &Path,
    profile_name: &str,
    token: &str,
    expect: &str,
    before_rename: &mut dyn FnMut(),
) -> Result<Applied, Failure> {
    let current = folder_key(profile_dir);
    let legacy = legacy_folder_keys(profile_dir, &current);
    let keys = StorageKeys {
        current: &current,
        legacy: &legacy,
    };
    apply_with_keys(
        &ProfileTarget {
            ccs_root,
            allowed_root,
            profile_dir,
            profile_name,
        },
        token,
        expect,
        &keys,
        before_rename,
    )
}

fn apply_with_keys(
    target: &ProfileTarget<'_>,
    token: &str,
    expect: &str,
    keys: &StorageKeys<'_>,
    before_rename: &mut dyn FnMut(),
) -> Result<Applied, Failure> {
    let ccs_root = target.ccs_root;
    let allowed_root = target.allowed_root;
    let profile_dir = target.profile_dir;
    let profile_name = target.profile_name;
    if !valid_name(profile_name) {
        return Err(refused("invalid profile name"));
    }
    credential::admit_secret(Kind::ClaudeToken, token)
        .map_err(|_| refused("not a Claude static token"))?;
    if expect != "absent" && !credential::valid_fingerprint(expect) {
        return Err(refused("invalid expect fingerprint"));
    }
    let _lease = lock_profile(ccs_root, keys.current)?;
    if !check_root_and_dir(allowed_root, profile_dir)? {
        return Err(refused("profile folder does not exist"));
    }
    let path = profile_dir.join(FILE_NAME);
    let current_bytes = read_private_file(allowed_root, &path)?;
    let (mut map, current_fp) = match current_bytes.as_deref() {
        Some(bytes) => parse_settings(bytes)?,
        None => (Map::new(), None),
    };
    let token_fp = credential::fingerprint(token);
    match (current_fp.as_deref(), expect) {
        (Some(cur), "absent") if cur == token_fp => return Ok(Applied::Unchanged),
        (Some(cur), exp) if cur == token_fp && exp == token_fp => return Ok(Applied::Unchanged),
        (None, "absent") => {}
        (Some(cur), exp) if cur == exp => {}
        _ => return Err(changed_file()),
    }
    let env_entry = map
        .entry(ENV_KEY.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(env_map) = env_entry else {
        return Err(damaged_file());
    };
    env_map.insert(TOKEN_KEY.to_owned(), Value::String(token.to_owned()));
    let mut new_bytes = serde_json::to_vec_pretty(&Value::Object(map))
        .map_err(|_| Failure::new(Cause::Bug, "settings encoding failed"))?;
    new_bytes.push(b'\n');
    if new_bytes.len() > MAX_BYTES {
        return Err(Failure::new(
            Cause::OutputTooLarge,
            "settings byte cap exceeded",
        ));
    }
    let created_file = current_bytes.is_none();
    let prior_backup = if current_bytes.is_some() {
        read_backup_for(ccs_root, keys)?
    } else {
        None
    };
    if let Some(old) = current_bytes.as_deref() {
        write_backup(ccs_root, keys.current, old)?;
    }
    if let Err(error) = write_private_atomic(
        allowed_root,
        &path,
        &new_bytes,
        Some(&current_bytes),
        before_rename,
    ) {
        if current_bytes.is_some() {
            match prior_backup.as_deref() {
                Some(previous) => {
                    let _ = write_backup(ccs_root, keys.current, previous);
                }
                None => {
                    let _ = erase_backup(ccs_root, keys.current);
                }
            }
        }
        return Err(error);
    }
    if created_file {
        write_created_marker(ccs_root, keys.current)?;
        erase_backup_for(ccs_root, keys)?;
    } else {
        for old in keys.legacy {
            erase_backup(ccs_root, old)?;
        }
        if current_fp.is_none() {
            erase_created_marker_for(ccs_root, keys)?;
        }
    }
    Ok(Applied::Applied)
}

pub fn unapply(
    ccs_root: &Path,
    allowed_root: &Path,
    profile_dir: &Path,
    profile_name: &str,
    expect: &str,
) -> Result<Unapplied, Failure> {
    unapply_with_hook(
        ccs_root,
        allowed_root,
        profile_dir,
        profile_name,
        expect,
        &mut || {},
    )
}

fn unapply_with_hook(
    ccs_root: &Path,
    allowed_root: &Path,
    profile_dir: &Path,
    profile_name: &str,
    expect: &str,
    before_rename: &mut dyn FnMut(),
) -> Result<Unapplied, Failure> {
    let current = folder_key(profile_dir);
    let legacy = legacy_folder_keys(profile_dir, &current);
    let keys = StorageKeys {
        current: &current,
        legacy: &legacy,
    };
    unapply_with_keys(
        ccs_root,
        allowed_root,
        profile_dir,
        profile_name,
        expect,
        &keys,
        before_rename,
    )
}

fn unapply_with_keys(
    ccs_root: &Path,
    allowed_root: &Path,
    profile_dir: &Path,
    profile_name: &str,
    expect: &str,
    keys: &StorageKeys<'_>,
    before_rename: &mut dyn FnMut(),
) -> Result<Unapplied, Failure> {
    if !valid_name(profile_name) {
        return Err(refused("invalid profile name"));
    }
    if !credential::valid_fingerprint(expect) {
        return Err(refused("invalid expect fingerprint"));
    }
    let _lease = lock_profile(ccs_root, keys.current)?;
    if !check_root_and_dir(allowed_root, profile_dir)? {
        erase_backup_for(ccs_root, keys)?;
        erase_created_marker_for(ccs_root, keys)?;
        return Ok(Unapplied::Absent);
    }
    let path = profile_dir.join(FILE_NAME);
    let Some(current_bytes) = read_private_file(allowed_root, &path)? else {
        erase_backup_for(ccs_root, keys)?;
        erase_created_marker_for(ccs_root, keys)?;
        return Ok(Unapplied::Absent);
    };
    let (mut map, current_fp) = parse_settings(&current_bytes)?;
    match current_fp.as_deref() {
        None => {
            erase_backup_for(ccs_root, keys)?;
            erase_created_marker_for(ccs_root, keys)?;
            return Ok(Unapplied::Absent);
        }
        Some(cur) if cur == expect => {}
        Some(_) => return Err(changed_file()),
    }
    let remove_env = match map.get_mut(ENV_KEY) {
        Some(Value::Object(env_map)) => {
            env_map.remove(TOKEN_KEY);
            env_map.is_empty()
        }
        _ => return Err(damaged_file()),
    };
    if remove_env {
        map.remove(ENV_KEY);
    }
    if map.is_empty() && has_created_marker_for(ccs_root, keys) {
        before_rename();
        let latest = read_private_file(allowed_root, &path)?;
        if latest.as_deref() != Some(current_bytes.as_slice()) {
            return Err(changed_file());
        }
        fs::remove_file(&path)?;
        sync_directory(profile_dir)?;
    } else {
        let mut new_bytes = serde_json::to_vec_pretty(&Value::Object(map))
            .map_err(|_| Failure::new(Cause::Bug, "settings encoding failed"))?;
        new_bytes.push(b'\n');
        write_private_atomic(
            allowed_root,
            &path,
            &new_bytes,
            Some(&Some(current_bytes)),
            before_rename,
        )?;
    }
    erase_backup_for(ccs_root, keys)?;
    erase_created_marker_for(ccs_root, keys)?;
    Ok(Unapplied::Removed)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn temp_root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        (dir, root)
    }

    #[cfg(unix)]
    #[test]
    fn a_finished_profile_write_frees_its_lock_while_a_forked_child_still_holds_its_handle() {
        let (_dir, root) = temp_root();
        let lease = lock_profile(&root, "fixture-profile").unwrap();
        let child = crate::forked_child::HeldBeforeExec::fork();
        drop(lease);
        let next = lock_profile(&root, "fixture-profile")
            .map(drop)
            .map_err(|failure| failure.cause);
        child.exec();
        assert_eq!(
            next,
            Ok(()),
            "a child forked during the write and not yet started kept the profile lock"
        );
    }
    use serde_json::json;

    const TOKEN_A: &str = "sk-ant-oat01-TESTONLY-settings-token-aaaaaaaaaa";
    const TOKEN_B: &str = "sk-ant-oat01-TESTONLY-settings-token-bbbbbbbbbb";

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let (dir, home) = temp_root();
        let ccs = home.join(".ccs");
        let profile = home.join(".claude-t3").join("work");
        fs::create_dir_all(&profile).unwrap();
        (dir, home, ccs, profile)
    }

    fn write_0600(path: &Path, content: &[u8]) {
        #[cfg(windows)]
        if !path.exists() {
            let mut file = crate::windows_acl::create_owner_only(path).unwrap();
            file.write_all(content).unwrap();
            drop(file);
            let granted = std::process::Command::new("icacls")
                .arg(path)
                .args(["/grant", "*S-1-5-18:F", "*S-1-5-32-544:F"])
                .output()
                .unwrap();
            assert!(granted.status.success(), "grant SYSTEM and Administrators");
            return;
        }
        fs::write(path, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    #[test]
    fn apply_writes_only_token_key_keeps_others_backs_up_and_unapply_erases_backup() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        let original = serde_json::to_vec_pretty(&json!({
            "theme": "dark",
            "permissions": {"allow": ["Read"]},
            "env": {"KEEP_ME": "yes"}
        }))
        .unwrap();
        write_0600(&settings, &original);

        assert_eq!(inspect(&home, &profile), Inspect::Absent);
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::symlink_metadata(&settings)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let after: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["permissions"]["allow"][0], "Read");
        assert_eq!(after["env"]["KEEP_ME"], "yes");
        assert_eq!(after["env"][TOKEN_KEY], TOKEN_A);
        assert_eq!(
            inspect(&home, &profile),
            Inspect::Token(credential::fingerprint(TOKEN_A))
        );

        let backup = backup_path(&ccs, &profile);
        assert_eq!(fs::read(&backup).unwrap(), original);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::symlink_metadata(&backup).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Unchanged
        );
        assert_eq!(
            apply(
                &ccs,
                &home,
                &profile,
                "work",
                TOKEN_A,
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Applied::Unchanged
        );

        assert_eq!(
            unapply(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(settings.exists());
        assert!(!backup.exists());
        let cleaned: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(cleaned["theme"], "dark");
        assert_eq!(cleaned["permissions"]["allow"][0], "Read");
        assert_eq!(cleaned["env"]["KEEP_ME"], "yes");
        assert!(cleaned["env"].get(TOKEN_KEY).is_none());
        assert_eq!(inspect(&home, &profile), Inspect::Absent);
        assert_eq!(
            unapply(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Absent
        );
    }

    #[test]
    fn changed_or_foreign_token_is_never_overwritten_and_unapply_leaves_different_token_alone() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        write_0600(
            &settings,
            &serde_json::to_vec(&json!({"env": {TOKEN_KEY: TOKEN_B}, "keep": 1})).unwrap(),
        );
        let err = apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(!serde_json::to_string(&err).unwrap().contains("TESTONLY"));

        let err = unapply(
            &ccs,
            &home,
            &profile,
            "work",
            &credential::fingerprint(TOKEN_A),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        let stayed: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(stayed["env"][TOKEN_KEY], TOKEN_B);
        assert_eq!(stayed["keep"], 1);

        assert_eq!(
            apply(
                &ccs,
                &home,
                &profile,
                "work",
                TOKEN_A,
                &credential::fingerprint(TOKEN_B)
            )
            .unwrap(),
            Applied::Applied
        );
        let replaced: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(replaced["env"][TOKEN_KEY], TOKEN_A);
        assert_eq!(replaced["keep"], 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_settings_file_other_users_can_read_is_refused_on_windows() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        write_0600(&settings, b"{\"theme\":\"light\"}");
        assert_eq!(inspect(&home, &profile), Inspect::Absent);
        for grantee in ["*S-1-5-32-545:R", "*S-1-1-0:R"] {
            let granted = std::process::Command::new("icacls")
                .arg(&settings)
                .args(["/grant", grantee])
                .output()
                .unwrap();
            assert!(granted.status.success(), "grant {grantee}");
            assert_eq!(inspect(&home, &profile), Inspect::Unreadable);
            assert_eq!(
                apply(&ccs, &home, &profile, "work", TOKEN_A, "absent")
                    .unwrap_err()
                    .cause,
                Cause::PermissionDenied
            );
            let removed = std::process::Command::new("icacls")
                .arg(&settings)
                .args(["/remove:g", &grantee[..grantee.len() - 2]])
                .output()
                .unwrap();
            assert!(removed.status.success(), "remove {grantee}");
        }
        assert_eq!(fs::read(&settings).unwrap(), b"{\"theme\":\"light\"}");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_group_readable_hard_linked_and_invalid_settings_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);

        let target = home.join("other.json");
        write_0600(&target, b"{}");
        std::os::unix::fs::symlink(&target, &settings).unwrap();
        assert_eq!(inspect(&home, &profile), Inspect::Unreadable);
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent")
                .unwrap_err()
                .cause,
            Cause::PermissionDenied
        );
        assert_eq!(fs::read(&target).unwrap(), b"{}");
        fs::remove_file(&settings).unwrap();

        fs::write(&settings, b"{\"theme\":\"light\"}").unwrap();
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(inspect(&home, &profile), Inspect::Unreadable);
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent")
                .unwrap_err()
                .cause,
            Cause::PermissionDenied
        );
        assert_eq!(
            fs::symlink_metadata(&settings)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );

        fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();
        let extra = profile.join("hardlink.json");
        fs::hard_link(&settings, &extra).unwrap();
        assert_eq!(inspect(&home, &profile), Inspect::Unreadable);
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent")
                .unwrap_err()
                .cause,
            Cause::PermissionDenied
        );
        fs::remove_file(&extra).unwrap();

        write_0600(&settings, b"[1, 2, 3]");
        assert_eq!(inspect(&home, &profile), Inspect::Unreadable);
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent")
                .unwrap_err()
                .cause,
            Cause::Damaged
        );
        assert_eq!(fs::read(&settings).unwrap(), b"[1, 2, 3]");
    }

    #[test]
    fn concurrent_modification_before_rename_is_refused() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        write_0600(&settings, b"{\"theme\":\"dark\"}\n");
        let concurrent = b"{\"theme\":\"light\",\"extra\":true}\n";
        let settings_clone = settings.clone();
        let err = apply_with_hook(
            &ccs,
            &home,
            &profile,
            "work",
            TOKEN_A,
            "absent",
            &mut || {
                write_0600(&settings_clone, concurrent);
            },
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fs::read(&settings).unwrap(), concurrent);
    }

    #[test]
    fn a_profile_name_that_moves_to_another_folder_does_not_carry_the_created_marker() {
        let (_dir, home, ccs, first) = fixture();
        let second = home.join(".claude-other").join("work");
        fs::create_dir_all(&second).unwrap();
        assert_eq!(
            apply(&ccs, &home, &first, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        let moved = second.join(FILE_NAME);
        write_0600(
            &moved,
            &serde_json::to_vec_pretty(&json!({"env": {TOKEN_KEY: TOKEN_A}})).unwrap(),
        );
        assert_eq!(
            unapply(
                &ccs,
                &home,
                &second,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(moved.exists());
        let left: Value = serde_json::from_slice(&fs::read(&moved).unwrap()).unwrap();
        assert_eq!(left, json!({}));
        assert_eq!(
            unapply(
                &ccs,
                &home,
                &first,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(!first.join(FILE_NAME).exists());
    }

    #[test]
    fn unapply_deletes_only_empty_file_that_apply_created() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        assert!(settings.exists());
        assert_eq!(
            apply(
                &ccs,
                &home,
                &profile,
                "work",
                TOKEN_B,
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Applied::Applied
        );
        assert_eq!(
            unapply(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_B)
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(!settings.exists());
        assert!(!backup_path(&ccs, &profile).exists());

        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        let concurrent = serde_json::to_vec_pretty(&json!({
            "theme": "dark",
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        let settings_clone = settings.clone();
        let err = unapply_with_hook(
            &ccs,
            &home,
            &profile,
            "work",
            &credential::fingerprint(TOKEN_A),
            &mut || {
                write_0600(&settings_clone, &concurrent);
            },
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(settings.exists());
        assert_eq!(
            unapply(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(settings.exists());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&settings).unwrap()).unwrap(),
            json!({"theme": "dark"})
        );

        write_0600(&settings, b"{}\n");
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        assert_eq!(
            unapply(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(settings.exists());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&settings).unwrap()).unwrap(),
            json!({})
        );
    }

    #[test]
    fn apply_and_unapply_preserve_json_key_order() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        write_0600(
            &settings,
            b"{\n  \"zebra\": 1,\n  \"alpha\": 2,\n  \"env\": {\n    \"Z_KEY\": \"z\",\n    \"A_KEY\": \"a\"\n  },\n  \"middle\": 3\n}\n",
        );
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        let during = String::from_utf8(fs::read(&settings).unwrap()).unwrap();
        assert!(during.find("\"zebra\"").unwrap() < during.find("\"alpha\"").unwrap());
        assert!(during.find("\"alpha\"").unwrap() < during.find("\"env\"").unwrap());
        assert!(during.find("\"env\"").unwrap() < during.find("\"middle\"").unwrap());
        assert!(during.find("\"Z_KEY\"").unwrap() < during.find("\"A_KEY\"").unwrap());

        assert_eq!(
            unapply(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap(),
            Unapplied::Removed
        );
        let after = String::from_utf8(fs::read(&settings).unwrap()).unwrap();
        assert!(after.find("\"zebra\"").unwrap() < after.find("\"alpha\"").unwrap());
        assert!(after.find("\"alpha\"").unwrap() < after.find("\"env\"").unwrap());
        assert!(after.find("\"env\"").unwrap() < after.find("\"middle\"").unwrap());
        assert!(after.find("\"Z_KEY\"").unwrap() < after.find("\"A_KEY\"").unwrap());
        assert!(!after.contains(TOKEN_KEY));
    }

    #[test]
    fn apply_refuses_missing_profile_folder_without_creating_it() {
        let (_dir, home, ccs, _profile) = fixture();
        let missing = home.join(".claude");
        assert!(!missing.exists());
        let err = apply(&ccs, &home, &missing, "default", TOKEN_A, "absent").unwrap_err();
        assert_eq!(err.cause, Cause::Refused);
        assert!(!missing.exists());
    }

    #[test]
    fn has_signin_file_detects_credentials_without_modifying_it() {
        let (_dir, home, _ccs, profile) = fixture();
        assert!(!has_signin_file(&home, &profile));
        let creds = profile.join(SIGNIN_FILE_NAME);
        write_0600(&creds, b"{\"claudeAiOauth\":{}}");
        assert!(has_signin_file(&home, &profile));
        assert!(creds.exists());
    }

    #[cfg(windows)]
    #[test]
    fn backup_and_created_marker_with_system_grant_are_refused_on_windows() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        write_0600(&settings, b"{\"theme\":\"dark\"}\n");
        assert_eq!(
            apply(&ccs, &home, &profile, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        let backup = backup_path(&ccs, &profile);
        let granted = std::process::Command::new("icacls")
            .arg(&backup)
            .args(["/grant", "*S-1-5-18:R"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        assert_eq!(
            apply(
                &ccs,
                &home,
                &profile,
                "work",
                TOKEN_B,
                &credential::fingerprint(TOKEN_A)
            )
            .unwrap_err()
            .cause,
            Cause::PermissionDenied
        );
        assert_eq!(
            inspect(&home, &profile),
            Inspect::Token(credential::fingerprint(TOKEN_A))
        );

        let fresh = home.join(".claude-t3").join("fresh");
        fs::create_dir_all(&fresh).unwrap();
        assert_eq!(
            apply(&ccs, &home, &fresh, "fresh", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        let fresh_key = folder_key(&fresh);
        assert!(has_created_marker(&ccs, &fresh_key));
        let marker = ccs
            .join(STORAGE_FOLDER)
            .join(CREATED_FOLDER)
            .join(format!("{fresh_key}.flag"));
        let granted_marker = std::process::Command::new("icacls")
            .arg(&marker)
            .args(["/grant", "*S-1-5-18:R"])
            .output()
            .unwrap();
        assert!(granted_marker.status.success());
        assert!(!has_created_marker(&ccs, &fresh_key));
        assert_eq!(
            write_created_marker(&ccs, &fresh_key).unwrap_err().cause,
            Cause::PermissionDenied
        );
    }

    #[test]
    fn hard_linked_file_swapped_after_open_is_still_refused() {
        let (_dir, home, _ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        let hardlink = profile.join("hardlink.json");
        let moved = profile.join("moved.json");
        let decoy = profile.join("decoy.json");
        write_0600(&settings, b"{\"theme\":\"linked\"}");
        fs::hard_link(&settings, &hardlink).unwrap();
        write_0600(&decoy, b"{\"theme\":\"decoy\"}");
        let err = read_with_policy(&home, &settings, false, &mut || {
            fs::rename(&settings, &moved).unwrap();
            fs::rename(&decoy, &settings).unwrap();
        })
        .unwrap_err();
        assert_eq!(err.cause, Cause::PermissionDenied);
    }

    #[test]
    fn l3_failed_apply_restores_or_erases_settings_backup() {
        let (_dir, home, ccs, profile) = fixture();
        let settings = profile.join(FILE_NAME);
        let with_token_a = serde_json::to_vec(&json!({
            "theme": "dark",
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        write_0600(&settings, &with_token_a);
        let backup = backup_path(&ccs, &profile);
        let settings_clone = settings.clone();
        let raced = serde_json::to_vec(&json!({
            "theme": "light",
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        let raced_clone = raced.clone();
        let err = apply_with_hook(
            &ccs,
            &home,
            &profile,
            "work",
            TOKEN_B,
            &credential::fingerprint(TOKEN_A),
            &mut || write_0600(&settings_clone, &raced_clone),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(!backup.exists());

        let (_dir2, home2, ccs2, profile2) = fixture();
        let settings2 = profile2.join(FILE_NAME);
        let original = b"{\"theme\":\"dark\"}\n";
        write_0600(&settings2, original);
        assert_eq!(
            apply(&ccs2, &home2, &profile2, "work", TOKEN_A, "absent").unwrap(),
            Applied::Applied
        );
        let backup2 = backup_path(&ccs2, &profile2);
        assert_eq!(fs::read(&backup2).unwrap(), original);
        let settings2_clone = settings2.clone();
        let raced2 = serde_json::to_vec(&json!({
            "theme": "light",
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        let raced2_clone = raced2.clone();
        let err = apply_with_hook(
            &ccs2,
            &home2,
            &profile2,
            "work",
            TOKEN_B,
            &credential::fingerprint(TOKEN_A),
            &mut || write_0600(&settings2_clone, &raced2_clone),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fs::read(&backup2).unwrap(), original);
        let kept = String::from_utf8(fs::read(&backup2).unwrap()).unwrap();
        assert!(!kept.contains("TESTONLY"));
    }

    #[cfg(windows)]
    #[test]
    fn r72_l4_windows_failed_atomic_write_leaves_no_tmp() {
        let (_dir, _home, _ccs, profile) = fixture();
        let failed = stage_private_with(&profile, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("simulated write failure"))
        });
        assert!(failed.is_err());
        let leftovers: Vec<_> = fs::read_dir(&profile)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn r74_folder_key_normalizes_separators_and_reads_legacy_keys() {
        let slash = Path::new("/home/user/.claude-t3/work");
        let backslash = Path::new("/home/user\\.claude-t3\\work");
        let trailing = Path::new("/home/user/.claude-t3/work/");
        let collapsed = Path::new("/home/user//.claude-t3/./work/");
        assert_eq!(folder_key(slash), folder_key(backslash));
        assert_eq!(folder_key(slash), folder_key(trailing));
        assert_eq!(folder_key(slash), folder_key(collapsed));
        assert!(valid_folder_key(&folder_key(slash)));
        assert!(!valid_folder_key("work"));
        assert!(!valid_folder_key("folder-short"));
        assert!(!valid_folder_key("folder-0123456789ABCDEF0123456789abcdef"));
        assert_ne!(
            folder_key(slash),
            folder_key(Path::new("/home/user/.claude-t3/other"))
        );
        assert_ne!(
            folder_key_for_rules(Path::new("/home/User/.claude-t3/work"), false),
            folder_key_for_rules(Path::new("/home/user/.claude-t3/work"), false)
        );

        let win_backslash = Path::new(r"C:\Users\Alice\.claude-t3\work");
        let win_slash = Path::new("c:/users/alice/.claude-t3/work/");
        let win_verbatim = Path::new(r"\\?\C:\Users\ALICE\.claude-t3\work");
        assert_eq!(
            folder_key_for_rules(win_backslash, true),
            folder_key_for_rules(win_slash, true)
        );
        assert_eq!(
            folder_key_for_rules(win_backslash, true),
            folder_key_for_rules(win_verbatim, true)
        );
        assert_eq!(
            folder_key_for_rules(Path::new(r"\\?\UNC\Host\Share\Work\"), true),
            folder_key_for_rules(Path::new("//host/share/work"), true)
        );

        let win_key = folder_key_for_rules(win_backslash, true);
        let win_legacy = legacy_folder_keys_for_rules(win_backslash, &win_key, true);
        assert_eq!(
            win_legacy,
            vec![hash_folder_bytes(
                win_backslash.as_os_str().as_encoded_bytes()
            )]
        );
        let win_slash_legacy = legacy_folder_keys_for_rules(
            Path::new("C:/Users/Alice/.claude-t3/work"),
            &win_key,
            true,
        );
        assert!(win_slash_legacy.contains(&hash_folder_bytes(
            win_backslash.as_os_str().as_encoded_bytes()
        )));

        let (_dir, home, ccs, profile) = fixture();
        let new_key = folder_key(&profile);
        let old_key = hash_folder_bytes(format!("{}/", profile.display()).as_bytes());
        assert_ne!(new_key, old_key);
        let settings = profile.join(FILE_NAME);
        let token_only = serde_json::to_vec(&json!({
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        write_0600(&settings, &token_only);
        write_created_marker(&ccs, &old_key).unwrap();
        assert_eq!(
            unapply_with_keys(
                &ccs,
                &home,
                &profile,
                "work",
                &credential::fingerprint(TOKEN_A),
                &StorageKeys {
                    current: &new_key,
                    legacy: std::slice::from_ref(&old_key),
                },
                &mut || {},
            )
            .unwrap(),
            Unapplied::Removed
        );
        assert!(!settings.exists());
        assert!(!has_created_marker(&ccs, &old_key));
        assert!(!has_created_marker(&ccs, &new_key));

        let (_dir2, home2, ccs2, profile2) = fixture();
        let new_key2 = folder_key(&profile2);
        let old_key2 = hash_folder_bytes(format!("{}/", profile2.display()).as_bytes());
        assert_ne!(new_key2, old_key2);
        let settings2 = profile2.join(FILE_NAME);
        let original = b"{\"theme\":\"dark\"}\n";
        let with_token_a = serde_json::to_vec(&json!({
            "theme": "dark",
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        write_0600(&settings2, &with_token_a);
        write_backup(&ccs2, &old_key2, original).unwrap();
        let settings2_clone = settings2.clone();
        let raced = serde_json::to_vec(&json!({
            "theme": "light",
            "env": {TOKEN_KEY: TOKEN_A}
        }))
        .unwrap();
        let raced_clone = raced.clone();
        let err = apply_with_keys(
            &ProfileTarget {
                ccs_root: &ccs2,
                allowed_root: &home2,
                profile_dir: &profile2,
                profile_name: "work",
            },
            TOKEN_B,
            &credential::fingerprint(TOKEN_A),
            &StorageKeys {
                current: &new_key2,
                legacy: std::slice::from_ref(&old_key2),
            },
            &mut || write_0600(&settings2_clone, &raced_clone),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fs::read(backup_path(&ccs2, &profile2)).unwrap(), original);

        #[cfg(windows)]
        {
            let (_dir3, home3, ccs3, profile3) = fixture();
            let raw_old = hash_folder_bytes(profile3.as_os_str().as_encoded_bytes());
            assert_ne!(raw_old, folder_key(&profile3));
            let settings3 = profile3.join(FILE_NAME);
            write_0600(&settings3, &token_only);
            write_created_marker(&ccs3, &raw_old).unwrap();
            assert_eq!(
                unapply(
                    &ccs3,
                    &home3,
                    &profile3,
                    "work",
                    &credential::fingerprint(TOKEN_A)
                )
                .unwrap(),
                Unapplied::Removed
            );
            assert!(!settings3.exists());
            assert!(!has_created_marker(&ccs3, &raw_old));
        }
    }
}
