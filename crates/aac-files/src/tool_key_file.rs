use crate::claude_profile_settings::{
    check_root_and_dir, read_owner_only_file, read_private_file, write_private_atomic,
};
use crate::credential::{self, Kind};
use crate::{FileLease, ensure_directory, require_absolute, sync_directory, try_lock_file};
use aac_core::{Cause, Failure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const MAX_BYTES: usize = 65_536;
const STORAGE_FOLDER: &str = "logins-tools";
const LOCKS_FOLDER: &str = "locks";
const PREVIOUS_FOLDER: &str = "previous";
const MAX_BACKUP_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tool {
    MistralVibe,
}

impl Tool {
    pub const ALL: [Tool; 1] = [Tool::MistralVibe];

    pub fn admit(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.word() == word)
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::MistralVibe => "mistral-vibe",
        }
    }

    pub fn provider(self) -> &'static str {
        match self {
            Self::MistralVibe => "mistral",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MistralVibe => "Mistral Vibe",
        }
    }

    pub fn for_provider(provider: &str) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|tool| tool.provider() == provider)
            .collect()
    }

    fn folder(self) -> &'static str {
        match self {
            Self::MistralVibe => ".vibe",
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Self::MistralVibe => ".env",
        }
    }

    fn variable(self) -> &'static str {
        match self {
            Self::MistralVibe => "MISTRAL_API_KEY",
        }
    }

    pub fn tool_dir(self, home: &Path) -> PathBuf {
        home.join(self.folder())
    }

    pub fn file_path(self, home: &Path) -> PathBuf {
        self.tool_dir(home).join(self.file_name())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inspect {
    NotInstalled,
    Absent,
    Key(String),
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Applied,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unapplied {
    Restored,
    Removed,
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Backup {
    wrote: String,
    line: Option<String>,
}

fn unsafe_file() -> Failure {
    Failure::new(Cause::PermissionDenied, "tool key file is not private")
}

fn damaged_file() -> Failure {
    Failure::new(Cause::Damaged, "tool key file has an unknown structure")
}

fn changed_file() -> Failure {
    Failure::new(
        Cause::ConfirmationInvalid,
        "tool key file changed since it was confirmed",
    )
}

fn not_installed() -> Failure {
    Failure::new(
        Cause::NotInstalled,
        "the tool is not set up on this computer",
    )
}

fn refused(detail: &'static str) -> Failure {
    Failure::new(Cause::Refused, detail)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Empty,
    Known(String),
    Unknown,
}

#[derive(Debug)]
struct Line<'a> {
    body: &'a str,
    ending: &'a str,
}

struct Parsed<'a> {
    lines: Vec<Line<'a>>,
    found: Option<(usize, Value)>,
}

impl Parsed<'_> {
    fn fingerprint(&self) -> Result<Option<String>, Failure> {
        match &self.found {
            None | Some((_, Value::Empty)) => Ok(None),
            Some((_, Value::Known(value))) => Ok(Some(credential::fingerprint(value))),
            Some((_, Value::Unknown)) => Err(damaged_file()),
        }
    }

    fn line(&self) -> Option<String> {
        self.found
            .as_ref()
            .map(|(index, _)| self.lines[*index].body.to_owned())
    }

    fn ending(&self) -> &'static str {
        if self.lines.iter().any(|line| line.ending == "\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn with_line(&self, replacement: Option<&str>) -> Vec<u8> {
        let mut out = String::new();
        let found = self.found.as_ref().map(|(index, _)| *index);
        for (index, line) in self.lines.iter().enumerate() {
            if Some(index) == found {
                if let Some(text) = replacement {
                    out.push_str(text);
                    out.push_str(line.ending);
                }
                continue;
            }
            out.push_str(line.body);
            out.push_str(line.ending);
        }
        if found.is_none()
            && let Some(text) = replacement
        {
            if self.lines.last().is_some_and(|line| line.ending.is_empty()) {
                out.push_str(self.ending());
            }
            out.push_str(text);
            out.push_str(self.ending());
        }
        out.into_bytes()
    }
}

fn valid_variable_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (body, ending, next) = match rest.find('\n') {
            Some(at) if at > 0 && rest.as_bytes()[at - 1] == b'\r' => {
                (&rest[..at - 1], "\r\n", &rest[at + 1..])
            }
            Some(at) => (&rest[..at], "\n", &rest[at + 1..]),
            None => (rest, "", ""),
        };
        lines.push(Line { body, ending });
        rest = next;
    }
    lines
}

fn quoted_value(raw: &str, quote: u8) -> Result<Value, Failure> {
    let bytes = raw.as_bytes();
    let mut index = 1;
    let mut close = None;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 1 < bytes.len() {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            close = Some(index);
            break;
        }
        index += 1;
    }
    let close = close.ok_or_else(damaged_file)?;
    let after = raw[close + 1..].trim_start();
    if !after.is_empty() && !after.starts_with('#') {
        return Err(damaged_file());
    }
    let inner = &raw[1..close];
    if inner.is_empty() {
        return Ok(Value::Empty);
    }
    if inner.contains('\\') || (quote == b'"' && inner.contains('$')) {
        return Ok(Value::Unknown);
    }
    Ok(Value::Known(inner.to_owned()))
}

fn unquoted_value(raw: &str) -> Value {
    if raw.starts_with('#') {
        return Value::Empty;
    }
    let bytes = raw.as_bytes();
    let cut = bytes
        .windows(2)
        .position(|pair| pair[1] == b'#' && pair[0].is_ascii_whitespace())
        .map_or(raw, |at| &raw[..at]);
    let value = cut.trim_end();
    if value.is_empty() {
        Value::Empty
    } else if value.contains('$') || value.contains('\\') {
        Value::Unknown
    } else {
        Value::Known(value.to_owned())
    }
}

fn parse<'a>(bytes: &'a [u8], variable: &str) -> Result<Parsed<'a>, Failure> {
    let text = std::str::from_utf8(bytes).map_err(|_| damaged_file())?;
    if text.contains('\0') {
        return Err(damaged_file());
    }
    let lines = split_lines(text);
    let mut found = None;
    for (index, line) in lines.iter().enumerate() {
        if line.body.contains('\r') {
            return Err(damaged_file());
        }
        let trimmed = line.body.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let statement = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        let (name, raw) = statement.split_once('=').ok_or_else(damaged_file)?;
        let name = name.trim();
        if !valid_variable_name(name) {
            return Err(damaged_file());
        }
        let raw = raw.trim();
        let value = match raw.as_bytes().first() {
            Some(&quote) if quote == b'\'' || quote == b'"' => quoted_value(raw, quote)?,
            _ => unquoted_value(raw),
        };
        if name == variable {
            if found.is_some() {
                return Err(damaged_file());
            }
            found = Some((index, value));
        }
    }
    Ok(Parsed { lines, found })
}

fn key_line(tool: Tool, key: &str) -> Result<String, Failure> {
    credential::admit_secret(Kind::ApiKey, key).map_err(|_| refused("not a static API key"))?;
    if key.contains('\'') || key.contains('\\') || key.contains('$') {
        return Err(refused("the key cannot be written to that file safely"));
    }
    Ok(format!("{}='{key}'", tool.variable()))
}

fn tool_dir_ready(home: &Path, tool: Tool) -> Result<bool, Failure> {
    require_absolute(home)?;
    check_root_and_dir(home, &tool.tool_dir(home))
}

fn read_parsed(home: &Path, tool: Tool) -> Result<Option<Vec<u8>>, Failure> {
    let path = tool.file_path(home);
    let bytes = read_private_file(home, &path)?;
    if bytes.as_ref().is_some_and(|b| b.len() > MAX_BYTES) {
        return Err(damaged_file());
    }
    Ok(bytes)
}

pub fn inspect(home: &Path, tool: Tool) -> Inspect {
    match tool_dir_ready(home, tool) {
        Ok(false) => return Inspect::NotInstalled,
        Err(_) => return Inspect::Unreadable,
        Ok(true) => {}
    }
    let bytes = match read_parsed(home, tool) {
        Ok(None) => return Inspect::Absent,
        Ok(Some(bytes)) => bytes,
        Err(_) => return Inspect::Unreadable,
    };
    match parse(&bytes, tool.variable()).and_then(|parsed| parsed.fingerprint()) {
        Ok(None) => Inspect::Absent,
        Ok(Some(fp)) => Inspect::Key(fp),
        Err(_) => Inspect::Unreadable,
    }
}

fn lock_tool(ccs_root: &Path, tool: Tool) -> Result<FileLease, Failure> {
    require_absolute(ccs_root)?;
    let locks_dir = ccs_root.join(STORAGE_FOLDER).join(LOCKS_FOLDER);
    ensure_directory(&locks_dir)?;
    let lock_path = locks_dir.join(format!("{}.lock", tool.word()));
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

pub fn written_by_aac(ccs_root: &Path, tool: Tool, fingerprint: &str) -> Result<bool, Failure> {
    require_absolute(ccs_root)?;
    Ok(read_backup(ccs_root, tool)?.is_some_and(|kept| kept.wrote == fingerprint))
}

pub fn backup_path(ccs_root: &Path, tool: Tool) -> PathBuf {
    ccs_root
        .join(STORAGE_FOLDER)
        .join(PREVIOUS_FOLDER)
        .join(format!("{}.json", tool.word()))
}

fn read_backup(ccs_root: &Path, tool: Tool) -> Result<Option<Backup>, Failure> {
    let previous_dir = ccs_root.join(STORAGE_FOLDER).join(PREVIOUS_FOLDER);
    if !check_root_and_dir(ccs_root, &previous_dir)? {
        return Ok(None);
    }
    let Some(bytes) = read_owner_only_file(ccs_root, &backup_path(ccs_root, tool))? else {
        return Ok(None);
    };
    let backup: Backup = serde_json::from_slice(&bytes).map_err(|_| damaged_file())?;
    if !credential::valid_fingerprint(&backup.wrote) {
        return Err(damaged_file());
    }
    Ok(Some(backup))
}

fn write_backup(ccs_root: &Path, tool: Tool, backup: &Backup) -> Result<(), Failure> {
    let previous_dir = ccs_root.join(STORAGE_FOLDER).join(PREVIOUS_FOLDER);
    ensure_directory(&previous_dir)?;
    if !check_root_and_dir(ccs_root, &previous_dir)? {
        return Err(unsafe_file());
    }
    let bytes = serde_json::to_vec(backup)
        .map_err(|_| Failure::new(Cause::Bug, "backup encoding failed"))?;
    if bytes.len() > MAX_BACKUP_BYTES {
        return Err(damaged_file());
    }
    write_private_atomic(
        ccs_root,
        &backup_path(ccs_root, tool),
        &bytes,
        None,
        &mut || {},
    )
}

fn erase_backup(ccs_root: &Path, tool: Tool) -> Result<(), Failure> {
    let previous_dir = ccs_root.join(STORAGE_FOLDER).join(PREVIOUS_FOLDER);
    if !check_root_and_dir(ccs_root, &previous_dir)? {
        return Ok(());
    }
    let path = backup_path(ccs_root, tool);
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

pub fn apply(
    ccs_root: &Path,
    home: &Path,
    tool: Tool,
    key: &str,
    expect: &str,
) -> Result<Applied, Failure> {
    apply_with_hook(ccs_root, home, tool, key, expect, &mut || {})
}

fn apply_with_hook(
    ccs_root: &Path,
    home: &Path,
    tool: Tool,
    key: &str,
    expect: &str,
    before_rename: &mut dyn FnMut(),
) -> Result<Applied, Failure> {
    let new_line = key_line(tool, key)?;
    if expect != "absent" && !credential::valid_fingerprint(expect) {
        return Err(refused("invalid expect fingerprint"));
    }
    if !tool_dir_ready(home, tool)? {
        return Err(not_installed());
    }
    let _lease = lock_tool(ccs_root, tool)?;
    if !tool_dir_ready(home, tool)? {
        return Err(not_installed());
    }
    let current_bytes = read_parsed(home, tool)?;
    let empty = Vec::new();
    let parsed = parse(current_bytes.as_ref().unwrap_or(&empty), tool.variable())?;
    let current_fp = parsed.fingerprint()?;
    let key_fp = credential::fingerprint(key);
    match (current_fp.as_deref(), expect) {
        (Some(current), _) if current == key_fp && (expect == "absent" || expect == key_fp) => {
            return Ok(Applied::Unchanged);
        }
        (None, "absent") => {}
        (Some(current), wanted) if current == wanted => {}
        _ => return Err(changed_file()),
    }
    let new_bytes = parsed.with_line(Some(&new_line));
    if new_bytes.len() > MAX_BYTES {
        return Err(Failure::new(
            Cause::OutputTooLarge,
            "tool key file byte cap exceeded",
        ));
    }
    let prior_backup = read_backup(ccs_root, tool)?;
    let backup = match (&prior_backup, current_fp.as_deref()) {
        (Some(kept), Some(current)) if kept.wrote == current => Backup {
            wrote: key_fp.clone(),
            line: kept.line.clone(),
        },
        _ => Backup {
            wrote: key_fp.clone(),
            line: parsed.line(),
        },
    };
    write_backup(ccs_root, tool, &backup)?;
    if let Err(error) = write_private_atomic(
        home,
        &tool.file_path(home),
        &new_bytes,
        Some(&current_bytes),
        before_rename,
    ) {
        match &prior_backup {
            Some(previous) => {
                let _ = write_backup(ccs_root, tool, previous);
            }
            None => {
                let _ = erase_backup(ccs_root, tool);
            }
        }
        return Err(error);
    }
    Ok(Applied::Applied)
}

pub fn unapply(
    ccs_root: &Path,
    home: &Path,
    tool: Tool,
    expect: &str,
) -> Result<Unapplied, Failure> {
    unapply_with_hook(ccs_root, home, tool, expect, &mut || {})
}

fn unapply_with_hook(
    ccs_root: &Path,
    home: &Path,
    tool: Tool,
    expect: &str,
    before_rename: &mut dyn FnMut(),
) -> Result<Unapplied, Failure> {
    if !credential::valid_fingerprint(expect) {
        return Err(refused("invalid expect fingerprint"));
    }
    let _lease = lock_tool(ccs_root, tool)?;
    if !tool_dir_ready(home, tool)? {
        erase_backup(ccs_root, tool)?;
        return Ok(Unapplied::Absent);
    }
    let Some(current_bytes) = read_parsed(home, tool)? else {
        erase_backup(ccs_root, tool)?;
        return Ok(Unapplied::Absent);
    };
    let parsed = parse(&current_bytes, tool.variable())?;
    match parsed.fingerprint()?.as_deref() {
        None => {
            erase_backup(ccs_root, tool)?;
            return Ok(Unapplied::Absent);
        }
        Some(current) if current == expect => {}
        Some(_) => return Err(changed_file()),
    }
    let previous = match read_backup(ccs_root, tool)? {
        Some(kept) if kept.wrote == expect => kept.line,
        _ => None,
    };
    if let Some(line) = previous.as_deref() {
        let check = parse(line.as_bytes(), tool.variable())?;
        if check.lines.len() != 1 || check.found.is_none() {
            return Err(damaged_file());
        }
    }
    let new_bytes = parsed.with_line(previous.as_deref());
    write_private_atomic(
        home,
        &tool.file_path(home),
        &new_bytes,
        Some(&Some(current_bytes)),
        before_rename,
    )?;
    erase_backup(ccs_root, tool)?;
    Ok(if previous.is_some() {
        Unapplied::Restored
    } else {
        Unapplied::Removed
    })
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
    fn a_finished_key_write_frees_its_lock_while_a_forked_child_still_holds_its_handle() {
        let (_dir, root) = temp_root();
        let lease = lock_tool(&root, Tool::MistralVibe).unwrap();
        let child = crate::forked_child::HeldBeforeExec::fork();
        drop(lease);
        let next = lock_tool(&root, Tool::MistralVibe)
            .map(drop)
            .map_err(|failure| failure.cause);
        child.exec();
        assert_eq!(
            next,
            Ok(()),
            "a child forked during the write and not yet started kept the key lock"
        );
    }

    const KEY_A: &str = "TESTONLYmistralkeyAAAAAAAAAAAAAAAA";
    const KEY_B: &str = "TESTONLYmistralkeyBBBBBBBBBBBBBBBB";
    const KEY_C: &str = "TESTONLYmistralkeyCCCCCCCCCCCCCCCC";

    struct Fixture {
        _dir: tempfile::TempDir,
        home: PathBuf,
        ccs: PathBuf,
    }

    impl Fixture {
        fn env(&self) -> PathBuf {
            Tool::MistralVibe.file_path(&self.home)
        }

        fn read(&self) -> String {
            String::from_utf8(fs::read(self.env()).unwrap()).unwrap()
        }
    }

    fn fixture(with_tool: bool) -> Fixture {
        let (dir, home) = temp_root();
        let ccs = home.join(".ccs");
        if with_tool {
            fs::create_dir_all(Tool::MistralVibe.tool_dir(&home)).unwrap();
        }
        Fixture {
            _dir: dir,
            home,
            ccs,
        }
    }

    fn write_0600(path: &Path, content: &[u8]) {
        #[cfg(windows)]
        if !path.exists() {
            use std::io::Write as _;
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

    fn fp(key: &str) -> String {
        credential::fingerprint(key)
    }

    #[test]
    fn tool_words_round_trip_and_map_to_their_provider() {
        for tool in Tool::ALL {
            assert_eq!(Tool::admit(tool.word()), Some(tool));
        }
        assert_eq!(Tool::admit("opencode"), None);
        assert_eq!(Tool::for_provider("mistral"), vec![Tool::MistralVibe]);
        assert!(Tool::for_provider("zai").is_empty());
        assert!(Tool::for_provider("kimi-code").is_empty());
        assert!(Tool::for_provider("opencode-go").is_empty());
    }

    #[test]
    fn a_missing_tool_folder_is_not_installed_and_never_created() {
        let fx = fixture(false);
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::NotInstalled);
        let err = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap_err();
        assert_eq!(err.cause, Cause::NotInstalled);
        assert!(!Tool::MistralVibe.tool_dir(&fx.home).exists());
        assert!(!fx.ccs.join(STORAGE_FOLDER).exists());
    }

    #[test]
    fn written_by_aac_names_only_the_key_aac_last_wrote() {
        let fx = fixture(true);
        write_0600(&fx.env(), b"B=2\n");
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap();
        assert!(written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_A)).unwrap());
        assert!(!written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_B)).unwrap());
        unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap();
        assert!(!written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_A)).unwrap());
        assert_eq!(fx.read(), "B=2\n");
    }

    #[test]
    fn apply_writes_only_the_key_line_and_keeps_every_other_line() {
        let fx = fixture(true);
        let before = "# vibe\nexport OTHER_TOKEN='keep me'\nVIBE_ACTIVE_MODEL=devstral\n";
        write_0600(&fx.env(), before.as_bytes());
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Absent);

        let applied = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap();
        assert_eq!(applied, Applied::Applied);
        assert_eq!(fx.read(), format!("{before}MISTRAL_API_KEY='{KEY_A}'\n"));
        assert_eq!(
            inspect(&fx.home, Tool::MistralVibe),
            Inspect::Key(fp(KEY_A))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(fx.env()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let again = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_A)).unwrap();
        assert_eq!(again, Applied::Unchanged);
    }

    #[test]
    fn apply_creates_a_private_file_inside_an_existing_tool_folder() {
        let fx = fixture(true);
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap();
        assert_eq!(fx.read(), format!("MISTRAL_API_KEY='{KEY_A}'\n"));
        let removed = unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap();
        assert_eq!(removed, Unapplied::Removed);
        assert_eq!(fx.read(), "");
        assert!(fx.env().exists());
        assert!(!backup_path(&fx.ccs, Tool::MistralVibe).exists());
    }

    #[test]
    fn a_different_key_is_never_overwritten_without_its_confirmed_fingerprint() {
        let fx = fixture(true);
        let before = format!("A=1\nMISTRAL_API_KEY={KEY_B} # mine\nB=2\n");
        write_0600(&fx.env(), before.as_bytes());
        assert_eq!(
            inspect(&fx.home, Tool::MistralVibe),
            Inspect::Key(fp(KEY_B))
        );

        let err = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        let err = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_C)).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fx.read(), before);
        assert!(!format!("{err:?}").contains("TESTONLY"));

        let err = unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fx.read(), before);
    }

    #[test]
    fn unapply_restores_the_line_that_was_there_before_the_first_write() {
        let fx = fixture(true);
        let before = format!("A=1\nMISTRAL_API_KEY={KEY_B} # mine\nB=2\n");
        write_0600(&fx.env(), before.as_bytes());

        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_B)).unwrap();
        assert_eq!(fx.read(), format!("A=1\nMISTRAL_API_KEY='{KEY_A}'\nB=2\n"));
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_C, &fp(KEY_A)).unwrap();
        assert_eq!(fx.read(), format!("A=1\nMISTRAL_API_KEY='{KEY_C}'\nB=2\n"));

        let err = unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);

        let restored = unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_C)).unwrap();
        assert_eq!(restored, Unapplied::Restored);
        assert_eq!(fx.read(), before);
        assert!(!backup_path(&fx.ccs, Tool::MistralVibe).exists());

        let gone = unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_C)).unwrap_err();
        assert_eq!(gone.cause, Cause::ConfirmationInvalid);
    }

    #[test]
    fn a_hand_change_after_apply_starts_a_new_backup_generation() {
        let fx = fixture(true);
        write_0600(&fx.env(), format!("MISTRAL_API_KEY='{KEY_B}'\n").as_bytes());
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_B)).unwrap();
        write_0600(&fx.env(), format!("MISTRAL_API_KEY='{KEY_C}'\n").as_bytes());
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_C)).unwrap();
        unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap();
        assert_eq!(fx.read(), format!("MISTRAL_API_KEY='{KEY_C}'\n"));
    }

    #[test]
    fn unknown_structure_is_refused_and_left_alone() {
        let cases: [&[u8]; 7] = [
            b"MISTRAL_API_KEY='a'\nMISTRAL_API_KEY='b'\n",
            b"MULTI=\"first\nsecond\"\n",
            b"not a statement\n",
            b"1BAD=x\n",
            b"MISTRAL_API_KEY=\"${OTHER}\"\n",
            b"MISTRAL_API_KEY=abc\\def\n",
            b"\xff\xfe=1\n",
        ];
        for content in cases {
            let fx = fixture(true);
            write_0600(&fx.env(), content);
            assert_eq!(
                inspect(&fx.home, Tool::MistralVibe),
                Inspect::Unreadable,
                "{}",
                String::from_utf8_lossy(content)
            );
            let err = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap_err();
            assert_eq!(err.cause, Cause::Damaged);
            assert_eq!(fs::read(fx.env()).unwrap(), content);
        }
    }

    #[test]
    fn an_empty_value_counts_as_absent_and_is_replaced_in_place() {
        let fx = fixture(true);
        write_0600(&fx.env(), b"A=1\r\nMISTRAL_API_KEY=\r\nB=2");
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Absent);
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap();
        assert_eq!(
            fx.read(),
            format!("A=1\r\nMISTRAL_API_KEY='{KEY_A}'\r\nB=2")
        );
        unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap();
        assert_eq!(fx.read(), "A=1\r\nMISTRAL_API_KEY=\r\nB=2");
    }

    #[test]
    fn a_key_that_dotenv_would_change_is_refused() {
        let fx = fixture(true);
        for key in ["TESTONLY'quoted-key-value", "TESTONLY$expanded-key-value"] {
            let err = apply(&fx.ccs, &fx.home, Tool::MistralVibe, key, "absent").unwrap_err();
            assert_eq!(err.cause, Cause::Refused);
        }
        assert!(!fx.env().exists());
    }

    #[test]
    fn a_change_just_before_the_rename_is_refused() {
        let fx = fixture(true);
        write_0600(&fx.env(), b"A=1\n");
        let path = fx.env();
        let err = apply_with_hook(
            &fx.ccs,
            &fx.home,
            Tool::MistralVibe,
            KEY_A,
            "absent",
            &mut || write_0600(&path, b"A=2\n"),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fx.read(), "A=2\n");

        write_0600(&fx.env(), format!("MISTRAL_API_KEY='{KEY_A}'\n").as_bytes());
        let err = unapply_with_hook(
            &fx.ccs,
            &fx.home,
            Tool::MistralVibe,
            &fp(KEY_A),
            &mut || write_0600(&path, b"MISTRAL_API_KEY='other'\n"),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fx.read(), "MISTRAL_API_KEY='other'\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_or_shared_file_is_refused_never_repaired() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture(true);
        write_0600(&fx.env(), b"A=1\n");
        fs::set_permissions(fx.env(), fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Unreadable);
        let err = apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap_err();
        assert_eq!(err.cause, Cause::PermissionDenied);
        let mode = fs::metadata(fx.env()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);

        let fx = fixture(true);
        let outside = fx.home.join("outside.env");
        write_0600(&outside, b"A=1\n");
        std::os::unix::fs::symlink(&outside, fx.env()).unwrap();
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Unreadable);
        assert!(apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"A=1\n");

        let fx = fixture(true);
        write_0600(&fx.env(), b"A=1\n");
        fs::hard_link(fx.env(), fx.home.join("second-link")).unwrap();
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Unreadable);
        assert!(apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").is_err());

        let fx = fixture(false);
        let real = fx.home.join("real-vibe");
        fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, Tool::MistralVibe.tool_dir(&fx.home)).unwrap();
        assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Unreadable);
        assert!(apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").is_err());
        assert!(!real.join(".env").exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_backup_is_private_and_holds_only_the_replaced_line() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture(true);
        write_0600(
            &fx.env(),
            format!("A=1\nMISTRAL_API_KEY={KEY_B}\n").as_bytes(),
        );
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_B)).unwrap();
        let path = backup_path(&fx.ccs, Tool::MistralVibe);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let backup: Backup = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(backup.wrote, fp(KEY_A));
        assert_eq!(
            backup.line.as_deref(),
            Some(format!("MISTRAL_API_KEY={KEY_B}").as_str())
        );
    }

    #[cfg(windows)]
    #[test]
    fn tool_backup_with_system_grant_is_refused_on_windows() {
        let fx = fixture(true);
        write_0600(&fx.env(), b"VIBE_ACTIVE_MODEL=devstral\n");
        apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap();
        let path = backup_path(&fx.ccs, Tool::MistralVibe);
        assert!(written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_A)).unwrap());
        let granted = std::process::Command::new("icacls")
            .arg(&path)
            .args(["/grant", "*S-1-5-18:R"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        assert_eq!(
            written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_A))
                .unwrap_err()
                .cause,
            Cause::PermissionDenied
        );
        assert_eq!(
            unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A))
                .unwrap_err()
                .cause,
            Cause::PermissionDenied
        );
    }

    #[test]
    fn m6_failed_apply_restores_prior_backup_and_erases_new_backup() {
        let fx = fixture(true);
        let original = format!("A=1\nMISTRAL_API_KEY='{KEY_C}'\n");
        write_0600(&fx.env(), original.as_bytes());
        assert_eq!(
            apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, &fp(KEY_C)).unwrap(),
            Applied::Applied
        );
        assert!(written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_A)).unwrap());

        let path = fx.env();
        let raced = format!("A=2\nMISTRAL_API_KEY='{KEY_A}'\n");
        let err = apply_with_hook(
            &fx.ccs,
            &fx.home,
            Tool::MistralVibe,
            KEY_B,
            &fp(KEY_A),
            &mut || write_0600(&path, raced.as_bytes()),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(fx.read(), raced);
        assert!(written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_A)).unwrap());
        assert!(!written_by_aac(&fx.ccs, Tool::MistralVibe, &fp(KEY_B)).unwrap());

        let restored = unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap();
        assert_eq!(restored, Unapplied::Restored);
        assert_eq!(fx.read(), format!("A=2\nMISTRAL_API_KEY='{KEY_C}'\n"));
        assert!(!backup_path(&fx.ccs, Tool::MistralVibe).exists());

        let fresh = fixture(true);
        write_0600(&fresh.env(), b"A=1\n");
        let fresh_path = fresh.env();
        let err = apply_with_hook(
            &fresh.ccs,
            &fresh.home,
            Tool::MistralVibe,
            KEY_A,
            "absent",
            &mut || write_0600(&fresh_path, b"A=2\n"),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(!backup_path(&fresh.ccs, Tool::MistralVibe).exists());
        assert!(!written_by_aac(&fresh.ccs, Tool::MistralVibe, &fp(KEY_A)).unwrap());
    }

    #[test]
    fn l2_comment_only_unquoted_value_counts_as_absent() {
        for content in [
            "A=1\nMISTRAL_API_KEY= # comment\nB=2\n",
            "A=1\nMISTRAL_API_KEY=#comment\nB=2\n",
        ] {
            let fx = fixture(true);
            write_0600(&fx.env(), content.as_bytes());
            assert_eq!(inspect(&fx.home, Tool::MistralVibe), Inspect::Absent);
            assert_eq!(
                apply(&fx.ccs, &fx.home, Tool::MistralVibe, KEY_A, "absent").unwrap(),
                Applied::Applied
            );
            assert_eq!(fx.read(), format!("A=1\nMISTRAL_API_KEY='{KEY_A}'\nB=2\n"));
            assert_eq!(
                unapply(&fx.ccs, &fx.home, Tool::MistralVibe, &fp(KEY_A)).unwrap(),
                Unapplied::Restored
            );
            assert_eq!(fx.read(), content);
        }

        let quoted = fixture(true);
        write_0600(&quoted.env(), b"MISTRAL_API_KEY='#literal'\n");
        assert_eq!(
            inspect(&quoted.home, Tool::MistralVibe),
            Inspect::Key(fp("#literal"))
        );
    }
}
