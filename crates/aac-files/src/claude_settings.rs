#![allow(missing_docs)]
use crate::credential::{self, Kind};
use crate::read::{self, Ancestors, Mode, Owner, Read, ReadPolicy};
use crate::{FileLease, single_link, sync_directory, try_lock_file};
use aac_core::{Cause, Failure};
use serde_json::{Map, Value};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub const FILE_NAME: &str = "settings.json";
pub const MAX_BYTES: usize = 65_536;
pub const UNSAFE_ERROR: &str = "settings file is not private";
const OVERSIZED_SCAN_BYTES: u64 = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Symlink,
    NotPrivate,
    Foreign,
    HardLinked,
    NotRegular,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inspection {
    Absent,
    NoToken,
    Token(String),
    Unsafe(Problem),
    Unreadable(io::ErrorKind),
}

fn unsafe_settings() -> Failure {
    Failure::new(Cause::Refused, UNSAFE_ERROR)
}

fn strict_policy(root: &Path) -> ReadPolicy<'_> {
    ReadPolicy::capped(MAX_BYTES as u64)
        .mode(Mode::OwnerOnly)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(root))
}

fn inspect_policy(root: &Path) -> ReadPolicy<'_> {
    ReadPolicy::capped(MAX_BYTES as u64)
        .mode(Mode::Private)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(root))
}

#[cfg(windows)]
fn read_inspection(path: &Path, policy: &ReadPolicy) -> Read {
    use std::io::Read as _;
    let (file, meta) = match read::open(path, policy) {
        Ok(opened) => opened,
        Err(outcome) => return outcome,
    };
    if let Err(outcome) = crate::windows_acl::admit_grantees(
        &file,
        crate::windows_acl::Grantees::OwnerSystemAndAdministrators,
    ) {
        return outcome;
    }
    let mut bytes = Vec::new();
    if let Err(error) = (&file)
        .take(policy.cap.saturating_add(1))
        .read_to_end(&mut bytes)
    {
        return Read::Unreadable(error.kind());
    }
    if bytes.len() as u64 > policy.cap {
        return Read::TooLarge;
    }
    Read::Bytes(bytes, Box::new(meta))
}

#[cfg(not(windows))]
fn read_inspection(path: &Path, policy: &ReadPolicy) -> Read {
    read::read(path, policy)
}

fn extract_token(bytes: &[u8]) -> Option<String> {
    let value = serde_json::from_slice::<Value>(bytes).ok()?;
    let token = value.get("env")?.get("CLAUDE_CODE_OAUTH_TOKEN")?.as_str()?;
    let shape = token.as_bytes();
    (!shape.is_empty() && shape.len() <= 4096 && shape.iter().all(u8::is_ascii_graphic))
        .then(|| token.to_owned())
}

fn has_any_token(bytes: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    value
        .get("env")
        .and_then(|env| env.get("CLAUDE_CODE_OAUTH_TOKEN"))
        .and_then(Value::as_str)
        .is_some_and(|token| !token.is_empty())
}

fn existing_fingerprint(object: &Map<String, Value>) -> Option<String> {
    let token = object
        .get("env")
        .and_then(Value::as_object)
        .and_then(|env| env.get("CLAUDE_CODE_OAUTH_TOKEN"))
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())?;
    Some(credential::fingerprint(token))
}

fn check_non_strict_token(
    roots: [&Path; 2],
    file: &Path,
    problem: Problem,
    cap: u64,
) -> Inspection {
    let canon_file = match fs::canonicalize(file) {
        Ok(canon) => canon,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Inspection::NoToken,
        Err(error) => return Inspection::Unreadable(error.kind()),
    };
    let inside = roots.iter().any(|root| {
        fs::canonicalize(root).is_ok_and(|canon_root| canon_file.starts_with(&canon_root))
    });
    if !inside {
        return Inspection::NoToken;
    }
    let policy = ReadPolicy::capped(cap)
        .mode(Mode::Any)
        .owner(Owner::Any)
        .ancestors(Ancestors::Any);
    match read::read(&canon_file, &policy) {
        Read::Bytes(bytes, _) if has_any_token(&bytes) => Inspection::Unsafe(problem),
        Read::Unreadable(kind) | Read::ChainUnreadable(kind) => Inspection::Unreadable(kind),
        _ => Inspection::NoToken,
    }
}

pub fn inspect(root: &Path, dir: &Path) -> Inspection {
    inspect_within(root, root, dir)
}

pub fn inspect_within(root: &Path, other_root: &Path, dir: &Path) -> Inspection {
    let roots = [root, other_root];
    let loose =
        |problem| check_non_strict_token(roots, &dir.join(FILE_NAME), problem, MAX_BYTES as u64);
    let file = dir.join(FILE_NAME);
    match read_inspection(&file, &inspect_policy(root)) {
        Read::Absent | Read::Unreadable(io::ErrorKind::NotADirectory) => Inspection::Absent,
        Read::Unreadable(kind) => Inspection::Unreadable(kind),
        Read::Bytes(bytes, _) => {
            if !has_any_token(&bytes) {
                return Inspection::NoToken;
            }
            if !single_link(&file) {
                return Inspection::Unsafe(Problem::HardLinked);
            }
            match extract_token(&bytes) {
                Some(token) => Inspection::Token(credential::fingerprint(&token)),
                None => Inspection::NoToken,
            }
        }
        Read::BadMode => {
            let mode_any = ReadPolicy::capped(MAX_BYTES as u64)
                .mode(Mode::Any)
                .owner(Owner::Mine)
                .ancestors(Ancestors::NoLinkBelow(root));
            match read::read(&file, &mode_any) {
                Read::Bytes(bytes, _) => {
                    if !has_any_token(&bytes) {
                        Inspection::NoToken
                    } else if !single_link(&file) {
                        Inspection::Unsafe(Problem::HardLinked)
                    } else {
                        Inspection::Unsafe(Problem::NotPrivate)
                    }
                }
                Read::Absent | Read::Unreadable(io::ErrorKind::NotADirectory) => Inspection::Absent,
                Read::Unreadable(kind) => Inspection::Unreadable(kind),
                Read::Link => loose(Problem::Symlink),
                Read::Foreign => loose(Problem::Foreign),
                Read::TooLarge => {
                    check_non_strict_token(roots, &file, Problem::Unreadable, OVERSIZED_SCAN_BYTES)
                }
                Read::ChainUnreadable(kind) => Inspection::Unreadable(kind),
                _ => Inspection::NoToken,
            }
        }
        Read::Link => loose(Problem::Symlink),
        Read::Foreign => loose(Problem::Foreign),
        Read::TooLarge => {
            check_non_strict_token(roots, &file, Problem::Unreadable, OVERSIZED_SCAN_BYTES)
        }
        Read::ChainUnreadable(kind) => Inspection::Unreadable(kind),
        Read::Directory | Read::NotRegular | Read::Unproved => Inspection::NoToken,
    }
}

fn real_dir(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    if crate::windows_reparse_point(meta) {
        return false;
    }
    meta.is_dir() && !meta.file_type().is_symlink()
}

fn verify_dir(root: &Path, dir: &Path) -> Result<(), Failure> {
    if !root.is_absolute() || !dir.is_absolute() {
        return Err(unsafe_settings());
    }
    let rest = dir.strip_prefix(root).map_err(|_| unsafe_settings())?;
    let mut current = root.to_path_buf();
    for component in rest.components() {
        let std::path::Component::Normal(part) = component else {
            return Err(unsafe_settings());
        };
        current.push(part);
        let meta = fs::symlink_metadata(&current).map_err(|_| unsafe_settings())?;
        if !real_dir(&meta) {
            return Err(unsafe_settings());
        }
    }
    let meta = fs::symlink_metadata(dir).map_err(|_| unsafe_settings())?;
    if !real_dir(&meta) {
        return Err(unsafe_settings());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != crate::path::uid() {
            return Err(unsafe_settings());
        }
    }
    Ok(())
}

fn lock_settings(dir: &Path) -> Result<FileLease, Failure> {
    let path = dir.join(".settings.json.lock");
    crate::wait_while_busy(crate::BUSY_WAIT, || try_lock_file(&path))
}

fn read_object_for_write(root: &Path, file: &Path) -> Result<Option<Map<String, Value>>, Failure> {
    match read::read(file, &strict_policy(root)) {
        Read::Absent => Ok(None),
        Read::Bytes(bytes, _) if single_link(file) => {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(map)) => Ok(Some(map)),
                _ => Err(Failure::new(
                    Cause::Damaged,
                    "settings file is not a valid JSON object",
                )),
            }
        }
        _ => Err(unsafe_settings()),
    }
}

fn atomic_replace_private(
    root: &Path,
    dir: &Path,
    file: &Path,
    bytes: &[u8],
) -> Result<(), Failure> {
    if bytes.len() > MAX_BYTES {
        return Err(Failure::new(
            Cause::OutputTooLarge,
            "settings byte cap exceeded",
        ));
    }
    verify_dir(root, dir)?;
    let staged = stage_private(dir, bytes)?;
    verify_dir(root, dir)?;
    match read::read(file, &strict_policy(root)) {
        Read::Absent => {}
        Read::Bytes(_, _) if single_link(file) => {}
        _ => return Err(unsafe_settings()),
    }
    staged.persist(file)?;
    sync_directory(dir)
}

#[cfg(not(windows))]
struct Staged(tempfile::NamedTempFile);

#[cfg(not(windows))]
fn stage_private(dir: &Path, bytes: &[u8]) -> Result<Staged, Failure> {
    let mut staged = tempfile::Builder::new()
        .prefix(".settings.json.")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    crate::set_private(staged.as_file())?;
    staged.as_file_mut().write_all(bytes)?;
    staged.as_file_mut().flush()?;
    staged.as_file().sync_all()?;
    Ok(Staged(staged))
}

#[cfg(not(windows))]
impl Staged {
    fn persist(self, file: &Path) -> Result<(), Failure> {
        self.0
            .persist(file)
            .map(drop)
            .map_err(|_| Failure::new(Cause::NotWritable, "atomic replacement failed"))
    }
}

#[cfg(windows)]
struct Staged(Option<std::path::PathBuf>);

#[cfg(windows)]
fn stage_private(dir: &Path, bytes: &[u8]) -> Result<Staged, Failure> {
    stage_private_with(dir, |file| {
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()
    })
}

#[cfg(windows)]
fn stage_private_with(
    dir: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<Staged, Failure> {
    let parent = crate::windows_acl::open_dir(dir).map_err(|_| unsafe_settings())?;
    let name = format!(
        ".settings.json.{}.tmp",
        crate::profile_writes::random_hex_16()?
    );
    let mut staged = Staged(None);
    {
        let mut file =
            crate::windows_acl::create_owner_only_file_at(&parent, std::ffi::OsStr::new(&name))?;
        staged.0 = Some(dir.join(&name));
        write(&mut file)?;
    }
    Ok(staged)
}

#[cfg(windows)]
impl Staged {
    fn persist(mut self, file: &Path) -> Result<(), Failure> {
        if !self
            .0
            .as_deref()
            .is_some_and(|path| fs::rename(path, file).is_ok())
        {
            return Err(Failure::new(
                Cause::NotWritable,
                "atomic replacement failed",
            ));
        }
        self.0 = None;
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn write_token(
    root: &Path,
    dir: &Path,
    token: &str,
    decide: impl FnOnce(Option<&str>) -> Result<(), Failure>,
) -> Result<String, Failure> {
    credential::admit_secret(Kind::ClaudeToken, token)
        .map_err(|_| Failure::new(Cause::Refused, "not a static Claude token"))?;
    verify_dir(root, dir)?;
    let _lease = lock_settings(dir)?;
    let file = dir.join(FILE_NAME);
    let mut object = read_object_for_write(root, &file)?.unwrap_or_default();
    let existing = existing_fingerprint(&object);
    decide(existing.as_deref())?;
    let env_value = object
        .entry("env".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(env) = env_value.as_object_mut() else {
        return Err(Failure::new(
            Cause::Damaged,
            "settings env field is not an object",
        ));
    };
    env.insert(
        "CLAUDE_CODE_OAUTH_TOKEN".to_owned(),
        Value::String(token.to_owned()),
    );
    let mut bytes = serde_json::to_vec_pretty(&Value::Object(object))
        .map_err(|_| Failure::new(Cause::Refused, "settings encoding failed"))?;
    bytes.push(b'\n');
    atomic_replace_private(root, dir, &file, &bytes)?;
    Ok(credential::fingerprint(token))
}

pub fn remove_token(
    root: &Path,
    dir: &Path,
    decide: impl FnOnce(&str) -> Result<(), Failure>,
) -> Result<bool, Failure> {
    verify_dir(root, dir)?;
    let _lease = lock_settings(dir)?;
    let file = dir.join(FILE_NAME);
    let Some(mut object) = read_object_for_write(root, &file)? else {
        return Ok(false);
    };
    let Some(existing) = existing_fingerprint(&object) else {
        return Ok(false);
    };
    decide(&existing)?;
    if let Some(env) = object.get_mut("env").and_then(Value::as_object_mut) {
        env.remove("CLAUDE_CODE_OAUTH_TOKEN");
    }
    let mut bytes = serde_json::to_vec_pretty(&Value::Object(object))
        .map_err(|_| Failure::new(Cause::Refused, "settings encoding failed"))?;
    bytes.push(b'\n');
    atomic_replace_private(root, dir, &file, &bytes)?;
    Ok(true)
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_finished_settings_write_frees_its_lock_while_a_forked_child_still_holds_its_handle() {
        let dir = tempfile::tempdir().unwrap();
        let lease = lock_settings(dir.path()).unwrap();
        let child = crate::forked_child::HeldBeforeExec::fork();
        drop(lease);
        let next = lock_settings(dir.path())
            .map(drop)
            .map_err(|failure| failure.cause);
        child.exec();
        assert_eq!(
            next,
            Ok(()),
            "a child forked during the write and not yet started kept the settings lock"
        );
    }
    use std::os::unix::fs::PermissionsExt;

    const TOKEN: &str = "sk-ant-oat01-TESTONLY-settings-token-cccccccccc";

    fn write_private(path: &Path, value: &Value) {
        fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn a_token_in_an_oversized_settings_file_is_flagged_and_a_token_free_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let home = crate::path::node::absolute(dir.path()).unwrap();
        let profile = home.join(".claude-t3/huge");
        fs::create_dir_all(&profile).unwrap();
        let pad = "x".repeat(MAX_BYTES + 128);
        write_private(
            &profile.join(FILE_NAME),
            &serde_json::json!({"pad": pad, "env": {"CLAUDE_CODE_OAUTH_TOKEN": TOKEN}}),
        );
        assert_eq!(
            inspect(&home, &profile),
            Inspection::Unsafe(Problem::Unreadable)
        );
        write_private(&profile.join(FILE_NAME), &serde_json::json!({"pad": pad}));
        assert_eq!(inspect(&home, &profile), Inspection::NoToken);
    }

    #[test]
    fn a_settings_link_into_a_file_this_reader_cannot_open_is_unreadable_not_token_free() {
        let dir = tempfile::tempdir().unwrap();
        let home = crate::path::node::absolute(dir.path()).unwrap();
        let profile = home.join(".claude-t3/closed");
        let target = home.join(".claude-t3/closed-target.json");
        fs::create_dir_all(&profile).unwrap();
        write_private(
            &target,
            &serde_json::json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": TOKEN}}),
        );
        fs::set_permissions(&target, fs::Permissions::from_mode(0o000)).unwrap();
        std::os::unix::fs::symlink(&target, profile.join(FILE_NAME)).unwrap();
        assert_eq!(
            inspect(&home, &profile),
            Inspection::Unreadable(io::ErrorKind::PermissionDenied),
            "a settings file this reader cannot open says so, rather than saying it holds no token"
        );
    }

    #[test]
    fn a_home_profile_linked_into_the_other_allowed_root_is_still_checked() {
        let dir = tempfile::tempdir().unwrap();
        let base = crate::path::node::absolute(dir.path()).unwrap();
        let home = base.join("home");
        let ccs = base.join("ccs");
        let profile = home.join(".claude-t3/work");
        let shared = ccs.join("shared");
        fs::create_dir_all(&profile).unwrap();
        fs::create_dir_all(&shared).unwrap();
        write_private(
            &shared.join(FILE_NAME),
            &serde_json::json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": TOKEN}}),
        );
        std::os::unix::fs::symlink(shared.join(FILE_NAME), profile.join(FILE_NAME)).unwrap();
        assert_eq!(inspect(&home, &profile), Inspection::NoToken);
        assert_eq!(
            inspect_within(&home, &ccs, &profile),
            Inspection::Unsafe(Problem::Symlink)
        );
        let outside = base.join("elsewhere");
        fs::create_dir_all(&outside).unwrap();
        assert_eq!(
            inspect_within(&home, &outside, &profile),
            Inspection::NoToken
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::credential;
    use std::path::PathBuf;

    const TOKEN: &str = "sk-ant-oat01-TESTONLY-r74-windows-settings";

    fn run_icacls(path: &Path, args: &[&str]) -> io::Result<()> {
        let output = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "icacls {:?} failed: stdout={} stderr={}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        Ok(())
    }

    fn write_owned_settings(path: &Path, bytes: &[u8], owner: &str) -> io::Result<()> {
        {
            let mut file = crate::windows_acl::create_owner_only(path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        run_icacls(path, &["/grant", "*S-1-5-18:F", "*S-1-5-32-544:F"])?;
        run_icacls(path, &["/setowner", owner])?;
        Ok(())
    }

    fn settings_body() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "env": { "CLAUDE_CODE_OAUTH_TOKEN": TOKEN }
        }))
        .expect("serialize settings")
    }

    fn profile_with_settings(home: &Path, name: &str, owner: &str) -> io::Result<PathBuf> {
        let profile = home.join(".claude-t3").join(name);
        fs::create_dir_all(&profile)?;
        write_owned_settings(&profile.join(FILE_NAME), &settings_body(), owner)?;
        Ok(profile)
    }

    #[test]
    fn r74_windows_settings_accept_system_and_administrators_but_refuse_loose_or_foreign()
    -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let home = crate::path::node::absolute(dir.path()).expect("absolute tempdir");
        let expected = Inspection::Token(credential::fingerprint(TOKEN));

        for (name, owner) in [("administrators", "*S-1-5-32-544"), ("system", "*S-1-5-18")] {
            let profile = profile_with_settings(&home, name, owner)?;
            assert_eq!(inspect(&home, &profile), expected);
        }

        for (name, grant) in [("users", "*S-1-5-32-545:R"), ("everyone", "*S-1-1-0:R")] {
            let profile = profile_with_settings(&home, name, "*S-1-5-32-544")?;
            run_icacls(&profile.join(FILE_NAME), &["/grant", grant])?;
            assert!(matches!(inspect(&home, &profile), Inspection::Unsafe(_)));
        }

        let foreign = profile_with_settings(&home, "foreign", "*S-1-5-20")?;
        assert!(matches!(inspect(&home, &foreign), Inspection::Unsafe(_)));
        Ok(())
    }

    #[test]
    fn a_settings_file_whose_rights_deny_this_reader_is_unreadable_not_token_free() -> io::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let home = crate::path::node::absolute(dir.path()).expect("absolute tempdir");
        let denied = profile_with_settings(&home, "denied", "*S-1-5-32-544")?;
        run_icacls(&denied.join(FILE_NAME), &["/deny", "*S-1-5-32-545:R"])?;
        assert_eq!(
            inspect(&home, &denied),
            Inspection::Unreadable(io::ErrorKind::PermissionDenied),
            "a settings file this reader may not open says so, rather than saying it holds no token"
        );
        Ok(())
    }

    #[test]
    fn a_settings_file_aac_wrote_is_private_to_this_reader() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let home = crate::path::node::absolute(dir.path()).expect("absolute tempdir");
        let profile = home.join(".claude-t3").join("me");
        fs::create_dir_all(&profile)?;
        write_token(&home, &profile, TOKEN, |_| Ok(())).expect("write token");
        assert_eq!(
            inspect(&home, &profile),
            Inspection::Token(credential::fingerprint(TOKEN)),
            "AAC's own write installs a private ACL, so a loose settings file came from another writer"
        );
        Ok(())
    }

    #[test]
    fn r71_l3_a_windows_failed_stage_write_leaves_no_tmp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let profile = fs::canonicalize(dir.path()).expect("canonicalize");
        let failed = stage_private_with(&profile, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("simulated write failure"))
        });
        assert!(failed.is_err());
        let leftovers: Vec<_> = fs::read_dir(&profile)
            .expect("read_dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
