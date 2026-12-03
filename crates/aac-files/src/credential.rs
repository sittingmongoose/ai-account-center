//! The `credential` file class (Central Logins step 2): one owner-only file per static login a
//! computer holds, under `logins/` in the AAC private folder (registry row `login-credentials`).
//!
//! **Static only.** The class knows the login kinds by name: a kind that never rotates (a Claude
//! `setup-token` token, a provider API key) may be written; every kind whose tool refreshes it (a
//! Claude or Codex sign-in, an Antigravity, Muse or Cursor sign-in, a pasted web session) is
//! refused by its type, before any byte is read or written. A secret whose shape is a rotating
//! credential (a refresh token, a JWT, a whole JSON sign-in file) is refused the same way.
//!
//! **Writes.** Every write holds the file's kernel lease from the read to the rename: the caller
//! sees the current bytes and decides (compare before replace), the old file is first copied to
//! `logins/previous/<name>` (one generation, 0600), then the new bytes are staged with `O_EXCL`
//! beside the target at 0600, fsynced, renamed and the folder fsynced ([`OwnedStore::write`]).
//! A file that is a link, has a second hard link, belongs to another user or carries a group or
//! other bit is refused, never repaired.
//!
//! **No secret leaves through a summary.** [`Summary`] has no field for the secret, and
//! [`Record`]'s `Debug` prints none. On Windows the secret is sealed with DPAPI (`CurrentUser`).
use crate::read::{self, Ancestors, Mode, Owner, Read, ReadPolicy};
use crate::{OwnedStore, registry, single_link};
use aac_core::{Cause, Failure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Path, PathBuf};

/// The registry row of the class.
pub const ROW_ID: &str = "login-credentials";
/// The folder under the private root.
pub const FOLDER: &str = "logins";
/// The one-generation backup folder under [`FOLDER`].
pub const PREVIOUS: &str = "previous";
/// A record's byte cap (the row's `maxBytes`).
pub const MAX_BYTES: usize = 8192;
/// The most credential files one listing reads.
pub const MAX_FILES: usize = 256;
const MAX_SCAN_ENTRIES: usize = MAX_FILES * 16;

/// The kind of a login, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Claude Code's one-year `claude setup-token` token (`CLAUDE_CODE_OAUTH_TOKEN`); it never
    /// rotates, so it may sit on every computer.
    ClaudeToken,
    /// A provider API key (Z.ai, Kimi Code, OpenCode Go, ...): static until revoked.
    ApiKey,
}

/// Why a kind name is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A sign-in its tool refreshes: copying it makes a second holder.
    Rotating,
    /// Not a kind this class knows.
    Unknown,
}

/// Kinds whose tool refreshes the sign-in. They are named so the refusal says why.
pub const ROTATING_KINDS: [&str; 7] = [
    "claude-signin",
    "codex-signin",
    "antigravity-signin",
    "muse-signin",
    "cursor-signin",
    "qwen-signin",
    "web-session",
];

impl Kind {
    /// Admit a kind by name: static kinds only, every rotating one refused by its type.
    pub fn admit(word: &str) -> Result<Self, Refusal> {
        match word {
            "claude-token" => Ok(Self::ClaudeToken),
            "api-key" => Ok(Self::ApiKey),
            word if ROTATING_KINDS.contains(&word) => Err(Refusal::Rotating),
            _ => Err(Refusal::Unknown),
        }
    }

    /// The wire spelling.
    pub fn word(self) -> &'static str {
        match self {
            Self::ClaudeToken => "claude-token",
            Self::ApiKey => "api-key",
        }
    }
}

/// Admit a secret for a kind: one line of printable ASCII, 8 to 512 bytes, and not the shape of
/// a rotating credential (a refresh token, a JWT access token, a Google token, a JSON sign-in
/// file). A Claude token must have the `setup-token` prefix.
pub fn admit_secret(kind: Kind, secret: &str) -> Result<(), Refusal> {
    let printable =
        (8..=512).contains(&secret.len()) && secret.bytes().all(|b| (0x21..=0x7e).contains(&b));
    if !printable {
        return Err(Refusal::Unknown);
    }
    let lower = secret.to_ascii_lowercase();
    let jwt = secret.starts_with("eyJ") && secret.matches('.').count() == 2;
    let rotating = secret.starts_with("sk-ant-ort")
        || secret.starts_with('{')
        || secret.starts_with('[')
        || secret.starts_with("ya29.")
        || secret.starts_with("1//")
        || lower.contains("refresh")
        || jwt;
    if rotating {
        return Err(Refusal::Rotating);
    }
    match kind {
        Kind::ClaudeToken if !secret.starts_with("sk-ant-oat01-") => Err(Refusal::Unknown),
        Kind::ApiKey if secret.starts_with("sk-ant-oat") => Err(Refusal::Rotating),
        _ => Ok(()),
    }
}

/// The public fingerprint of a secret: `sha256:` and the first 16 hex digits of its SHA-256 (the
/// account-key receipt's rule). It identifies a secret without revealing it.
pub fn fingerprint(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// A fingerprint's shape.
pub fn valid_fingerprint(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 16
            && hex
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

/// A login id: 8 lowercase hex digits (the dashboard's registry assigns it).
pub fn valid_login_id(value: &str) -> bool {
    value.len() == 8
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// A provider id: a lowercase word.
pub fn valid_provider(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// The account a login belongs to: the dashboard's opaque account key, printable ASCII without
/// spaces or quotes, at most 128 bytes.
pub fn valid_account(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|c| (0x21..=0x7e).contains(&c) && !b"\"'\\`".contains(&c))
}

/// An ISO UTC second stamp `YYYY-MM-DDTHH:MM:SSZ`.
pub fn valid_stamp(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

/// The file name of one login: `<provider>-<loginId>.json`.
pub fn file_name(provider: &str, login_id: &str) -> Option<String> {
    (valid_provider(provider) && valid_login_id(login_id))
        .then(|| format!("{provider}-{login_id}.json"))
}

/// A login's facts without its secret: what an inventory or a receipt may carry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Summary {
    /// The dashboard's login id.
    pub login_id: String,
    /// The kind.
    pub kind: Kind,
    /// The provider id.
    pub provider: String,
    /// The account key.
    pub account: String,
    /// The secret's fingerprint.
    pub fingerprint: String,
    /// When the secret ends, if known (ISO second stamp).
    pub expires_at: Option<String>,
    /// When this computer received it (ISO second stamp).
    pub written_at: String,
}

impl Summary {
    fn valid(&self) -> bool {
        valid_login_id(&self.login_id)
            && valid_provider(&self.provider)
            && valid_account(&self.account)
            && valid_fingerprint(&self.fingerprint)
            && self.expires_at.as_deref().is_none_or(valid_stamp)
            && valid_stamp(&self.written_at)
            && (self.kind != Kind::ClaudeToken || self.provider == "claude")
    }

    /// The same login: id, kind, provider and account all equal.
    pub fn same_identity(&self, other: &Summary) -> bool {
        self.login_id == other.login_id
            && self.kind == other.kind
            && self.provider == other.provider
            && self.account == other.account
    }
}

/// One stored login: its facts and its secret. `Debug` never prints the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    /// The facts.
    pub summary: Summary,
    secret: String,
}

impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("summary", &self.summary)
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl Record {
    /// A new record; refuses a rotating kind's shape, a mismatched fingerprint or bad facts.
    pub fn new(summary: Summary, secret: String) -> Result<Self, Refusal> {
        admit_secret(summary.kind, &secret)?;
        if !summary.valid() || summary.fingerprint != fingerprint(&secret) {
            return Err(Refusal::Unknown);
        }
        Ok(Self { summary, secret })
    }

    /// The same login with the same secret and end; only the arrival time may differ.
    pub fn same_content(&self, other: &Record) -> bool {
        self.summary.same_identity(&other.summary)
            && self.summary.fingerprint == other.summary.fingerprint
            && self.summary.expires_at == other.summary.expires_at
            && self.secret == other.secret
    }

    /// The secret, for the one caller that hands it to another computer's agent.
    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// The bytes on disk.
    pub fn encode(&self) -> Result<Vec<u8>, Failure> {
        let refused = || Failure::new(Cause::Refused, "login could not be stored safely");
        #[cfg(windows)]
        let (encoding, secret, ciphertext) = {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let sealed = crate::web_session::dpapi::protect_with(ENTROPY, self.secret.as_bytes())
                .ok_or_else(refused)?;
            ("dpapi-v1", None, Some(STANDARD.encode(sealed)))
        };
        #[cfg(not(windows))]
        let (encoding, secret, ciphertext) = ("plain", Some(self.secret.clone()), None::<String>);
        let disk = Disk {
            version: 1,
            summary: self.summary.clone(),
            encoding: encoding.into(),
            secret,
            ciphertext,
        };
        let mut bytes = serde_json::to_vec(&disk).map_err(|_| refused())?;
        bytes.push(b'\n');
        if bytes.len() > MAX_BYTES {
            return Err(refused());
        }
        Ok(bytes)
    }

    /// Read the bytes on disk back, checking every fact again.
    pub fn decode(bytes: &[u8]) -> Result<Self, Failure> {
        let damaged = || Failure::new(Cause::Damaged, "stored login is not valid");
        let disk: Disk = serde_json::from_slice(bytes).map_err(|_| damaged())?;
        if disk.version != 1 {
            return Err(damaged());
        }
        let secret = match (disk.encoding.as_str(), disk.secret, disk.ciphertext) {
            ("plain", Some(secret), None) => secret,
            #[cfg(windows)]
            ("dpapi-v1", None, Some(sealed)) => {
                use base64::{Engine, engine::general_purpose::STANDARD};
                let blob = STANDARD.decode(sealed).map_err(|_| damaged())?;
                let plain = crate::web_session::dpapi::unprotect_with(ENTROPY, &blob)
                    .ok_or_else(damaged)?;
                String::from_utf8(plain).map_err(|_| damaged())?
            }
            _ => return Err(damaged()),
        };
        Self::new(disk.summary, secret).map_err(|_| damaged())
    }
}

#[cfg(windows)]
const ENTROPY: &[u8] = b"AAC/login/v1";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Disk {
    version: u32,
    #[serde(flatten)]
    summary: Summary,
    encoding: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ciphertext: Option<String>,
}

/// What a write did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// A new file.
    Created,
    /// An existing file was backed up and replaced.
    Replaced,
    /// The file already held exactly these bytes.
    Unchanged,
}

/// One login file held under its writer lease.
#[derive(Debug)]
pub struct CredentialFile {
    store: OwnedStore,
    root: PathBuf,
    name: String,
}

fn policy(root: &Path) -> ReadPolicy<'_> {
    ReadPolicy::capped(MAX_BYTES as u64)
        .mode(Mode::Private)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(root))
}

fn unsafe_file() -> Failure {
    Failure::new(Cause::Refused, "login file is not private")
}

fn read_private(root: &Path, file: &Path) -> Result<Option<Vec<u8>>, Failure> {
    match read::read(file, &policy(root)) {
        Read::Absent => Ok(None),
        Read::Bytes(bytes, _) if single_link(file) => Ok(Some(bytes)),
        _ => Err(unsafe_file()),
    }
}

impl CredentialFile {
    /// The agent's claim on one login file under `root` (the computer's AAC private folder).
    pub fn claim_as_agent(root: &Path, provider: &str, login_id: &str) -> Result<Self, Failure> {
        let name = file_name(provider, login_id)
            .ok_or_else(|| Failure::new(Cause::Refused, "invalid login name"))?;
        let store = registry::claim_as_agent(ROW_ID, root, Some(&name))?;
        Ok(Self {
            store,
            root: root.to_path_buf(),
            name,
        })
    }

    /// The current record, if any (refused when the file is not private or not valid).
    pub fn read(&self) -> Result<Option<Record>, Failure> {
        read_private(&self.root, self.store.path())?
            .map(|bytes| Record::decode(&bytes))
            .transpose()
    }

    /// Replace the record. `decide` sees the current record (read under this lease) and refuses
    /// by returning an error, so nothing changes; the old file is backed up before the rename.
    pub fn replace(
        &self,
        record: &Record,
        decide: impl FnOnce(Option<&Record>) -> Result<(), Failure>,
    ) -> Result<Written, Failure> {
        let current_bytes = read_private(&self.root, self.store.path())?;
        let current = current_bytes.as_deref().map(Record::decode).transpose()?;
        decide(current.as_ref())?;
        if current.as_ref().is_some_and(|c| c.same_content(record)) {
            return Ok(Written::Unchanged);
        }
        let bytes = record.encode()?;
        let written = match current_bytes {
            Some(old) => {
                self.backup(&old)?;
                Written::Replaced
            }
            None => Written::Created,
        };
        self.store.write(&bytes)?;
        Ok(written)
    }

    /// Writes `record` only after `decide` accepts the current record (or the backup when none), backing up the old file first.
    pub fn replace_with_backup(
        &self,
        record: &Record,
        decide: impl FnOnce(Option<&Record>, Option<&Record>) -> Result<(), Failure>,
    ) -> Result<Written, Failure> {
        let current_bytes = read_private(&self.root, self.store.path())?;
        let current = current_bytes.as_deref().map(Record::decode).transpose()?;
        let previous_bytes = if current.is_none() {
            self.read_backup()?
        } else {
            None
        };
        let previous = previous_bytes.as_deref().map(Record::decode).transpose()?;
        decide(current.as_ref(), previous.as_ref())?;
        if current.as_ref().is_some_and(|c| c.same_content(record)) {
            return Ok(Written::Unchanged);
        }
        let bytes = record.encode()?;
        let written = match current_bytes {
            Some(old) => {
                self.backup(&old)?;
                Written::Replaced
            }
            None => Written::Created,
        };
        self.store.write(&bytes)?;
        Ok(written)
    }

    #[allow(missing_docs)]
    pub fn remove(
        &self,
        decide: impl FnOnce(&Record) -> Result<(), Failure>,
    ) -> Result<bool, Failure> {
        if let Some(old) = read_private(&self.root, self.store.path())? {
            decide(&Record::decode(&old)?)?;
            self.erase_backup()?;
            self.store.remove()?;
            return Ok(true);
        }
        if let Some(previous) = self.read_backup()? {
            decide(&Record::decode(&previous)?)?;
            self.erase_backup()?;
            return Ok(true);
        }
        Ok(false)
    }

    fn backup_dir(&self) -> Result<PathBuf, Failure> {
        let parent = self
            .store
            .path()
            .parent()
            .ok_or_else(|| Failure::new(Cause::Refused, "missing login folder"))?;
        Ok(parent.join(PREVIOUS))
    }

    fn read_backup(&self) -> Result<Option<Vec<u8>>, Failure> {
        let dir = self.backup_dir()?;
        match std::fs::symlink_metadata(&dir) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            _ => return Err(unsafe_file()),
        }
        read_private(&self.root, &dir.join(&self.name))
    }

    fn erase_backup(&self) -> Result<(), Failure> {
        let dir = self.backup_dir()?;
        match std::fs::symlink_metadata(&dir) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            _ => return Err(unsafe_file()),
        }
        let path = dir.join(&self.name);
        if read_private(&self.root, &path)?.is_none() {
            return Ok(());
        }
        match std::fs::remove_file(&path) {
            Ok(()) => crate::sync_directory(&dir),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn backup(&self, bytes: &[u8]) -> Result<(), Failure> {
        let previous_dir = self.backup_dir()?;
        let path = previous_dir.join(&self.name);
        let lock = match &self.store._lock {
            crate::StoreLock::Kernel { file, .. } => file.try_clone()?,
            crate::StoreLock::Config { .. } | crate::StoreLock::Folder { .. } => {
                return Err(unsafe_file());
            }
        };
        if read_private(&self.root, &path).is_err() {
            return Err(unsafe_file());
        }
        #[cfg(unix)]
        let dir = {
            crate::ensure_directory(&previous_dir)?;
            crate::open_folder(&previous_dir)?
        };
        let backup = OwnedStore {
            path,
            max_size: MAX_BYTES,
            parents: crate::Parents::Private,
            mode: 0o600,
            _lock: crate::StoreLock::Kernel {
                file: lock,
                #[cfg(unix)]
                dir,
                inherited: true,
            },
        };
        backup.write(bytes)
    }
}

/// One listed file: its name and its facts, or why it could not be read safely.
pub type Listed = (String, Result<Summary, Failure>);

fn list_in(root: &Path, folder: &Path) -> Result<Vec<Listed>, Failure> {
    let entries = match read::entries(folder, MAX_SCAN_ENTRIES) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    let row = registry::row(ROW_ID)?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| Failure::new(Cause::OutputTooLarge, "too many logins"))?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if row.file(Some(&name)).is_err() {
            continue;
        }
        if out.len() == MAX_FILES {
            return Err(Failure::new(Cause::OutputTooLarge, "too many logins"));
        }
        let read = read_private(root, &folder.join(&name)).and_then(|bytes| {
            let bytes = bytes.ok_or_else(|| Failure::new(Cause::Damaged, "login vanished"))?;
            let record = Record::decode(&bytes)?;
            if file_name(&record.summary.provider, &record.summary.login_id).as_deref()
                != Some(name.as_str())
            {
                return Err(Failure::new(Cause::Damaged, "login file name differs"));
            }
            Ok(record.summary)
        });
        out.push((name, read));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Every login file on this computer, by name, each read by the class's rules: a file that
/// cannot be read safely is listed as an error, never skipped silently or repaired.
pub fn list(root: &Path) -> Result<Vec<Listed>, Failure> {
    list_in(root, &root.join(FOLDER))
}

#[allow(missing_docs)]
pub fn list_previous(root: &Path) -> Result<Vec<Listed>, Failure> {
    let parent = root.join(FOLDER);
    match std::fs::symlink_metadata(&parent) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
        _ => return Err(unsafe_file()),
    }
    let folder = parent.join(PREVIOUS);
    match std::fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
        _ => return Err(unsafe_file()),
    }
    list_in(root, &folder)
}

/// The registry row of this computer's login identity (`login-computer.json`).
pub const COMPUTER_ROW_ID: &str = "login-computer";

/// This computer's identity for login delivery: a random key made once by its agent, plus its
/// host name. The dashboard pins both when the owner checks the computers, and every write names
/// the pinned key, so a request routed to another computer is refused before a file is touched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputerId {
    /// 32 lowercase hex digits.
    pub key: String,
    /// The computer's host name (1-64 of letters, digits, `.`, `_`, `-`).
    pub host: String,
}

/// A computer key's shape.
pub fn valid_computer_key(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// A host name's shape.
pub fn valid_host(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ComputerDisk {
    version: u32,
    key: String,
}

fn parse_key(bytes: &[u8]) -> Result<String, Failure> {
    let disk: ComputerDisk = serde_json::from_slice(bytes)
        .map_err(|_| Failure::new(Cause::Damaged, "computer key is not valid"))?;
    if disk.version != 1 || !valid_computer_key(&disk.key) {
        return Err(Failure::new(Cause::Damaged, "computer key is not valid"));
    }
    Ok(disk.key)
}

/// This computer's key under `root`, made (0600, under its lease) the first time it is asked.
/// A file that is not private, or not valid, is refused, never replaced.
pub fn computer_key(root: &Path) -> Result<String, Failure> {
    let row = registry::row(COMPUTER_ROW_ID)?;
    let path = root.join(&row.path);
    if let Ok(Some(bytes)) = read_private(root, &path) {
        return parse_key(&bytes);
    }
    let start = std::time::Instant::now();
    let store = loop {
        match registry::claim_as_agent(COMPUTER_ROW_ID, root, None) {
            Err(e)
                if e.cause == Cause::Busy
                    && start.elapsed() < std::time::Duration::from_secs(2) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            other => break other?,
        }
    };
    match read::read(store.path(), &policy(root)) {
        Read::Bytes(bytes, _) if single_link(store.path()) => parse_key(&bytes),
        Read::Absent => {
            let mut raw = [0u8; 16];
            getrandom::fill(&mut raw)
                .map_err(|_| Failure::new(Cause::Refused, "no random source"))?;
            let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            let mut bytes = serde_json::to_vec(&ComputerDisk {
                version: 1,
                key: key.clone(),
            })
            .map_err(|_| Failure::new(Cause::Bug, "computer key encoding"))?;
            bytes.push(b'\n');
            store.write(&bytes)?;
            Ok(key)
        }
        _ => Err(unsafe_file()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const TOKEN: &str = "sk-ant-oat01-TESTONLY-not-a-real-token-0000000000";

    fn summary(secret: &str) -> Summary {
        Summary {
            login_id: "0a1b2c3d".into(),
            kind: Kind::ClaudeToken,
            provider: "claude".into(),
            account: "claude:test-account".into(),
            fingerprint: fingerprint(secret),
            expires_at: Some("2027-11-27T00:00:00Z".into()),
            written_at: "2026-11-27T05:00:00Z".into(),
        }
    }

    #[cfg(unix)]
    fn root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::path::node::absolute(dir.path())
            .unwrap()
            .join(".ccs");
        (dir, root)
    }

    #[test]
    fn rotating_kinds_are_refused_by_type() {
        for word in ROTATING_KINDS {
            assert_eq!(Kind::admit(word), Err(Refusal::Rotating), "{word}");
        }
        assert_eq!(Kind::admit("auth-json"), Err(Refusal::Unknown));
        assert_eq!(Kind::admit("claude-token"), Ok(Kind::ClaudeToken));
        assert_eq!(Kind::admit("api-key"), Ok(Kind::ApiKey));
    }

    #[test]
    fn rotating_shapes_are_refused_whatever_the_kind() {
        for secret in [
            "sk-ant-ort01-TESTONLY-refresh",
            "{\"access_token\":\"x\",\"refresh_token\":\"y\"}",
            "eyJhbGciOiJub25lIn0.eyJzdWIiOiJ0In0.c2ln",
            "ya29.TESTONLY-google-access",
            "1//TESTONLY-google-refresh",
            "key-with-refresh-inside",
        ] {
            for kind in [Kind::ClaudeToken, Kind::ApiKey] {
                assert_eq!(
                    admit_secret(kind, secret),
                    Err(Refusal::Rotating),
                    "{secret}"
                );
            }
        }
        assert_eq!(
            admit_secret(Kind::ApiKey, "sk-ant-oat01-TESTONLY-as-key"),
            Err(Refusal::Rotating)
        );
        assert_eq!(
            admit_secret(Kind::ClaudeToken, "zai-TESTONLY-key-000"),
            Err(Refusal::Unknown)
        );
        assert_eq!(admit_secret(Kind::ClaudeToken, TOKEN), Ok(()));
        assert_eq!(admit_secret(Kind::ApiKey, "zai.TESTONLY.key0000"), Ok(()));
        assert_eq!(
            admit_secret(Kind::ApiKey, "two words"),
            Err(Refusal::Unknown)
        );
    }

    #[test]
    fn a_record_never_debugs_its_secret_and_round_trips() {
        let record = Record::new(summary(TOKEN), TOKEN.into()).unwrap();
        assert!(!format!("{record:?}").contains("TESTONLY"));
        let bytes = record.encode().unwrap();
        assert_eq!(Record::decode(&bytes).unwrap(), record);
        let mut wrong = summary(TOKEN);
        wrong.fingerprint = fingerprint("other");
        assert!(Record::new(wrong, TOKEN.into()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_replace_compares_backs_up_and_writes_0600() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root) = root();
        let first = Record::new(summary(TOKEN), TOKEN.into()).unwrap();
        let file = CredentialFile::claim_as_agent(&root, "claude", "0a1b2c3d").unwrap();
        assert_eq!(
            file.replace(&first, |current| {
                assert!(current.is_none());
                Ok(())
            })
            .unwrap(),
            Written::Created
        );
        let path = root.join("logins/claude-0a1b2c3d.json");
        let mode = std::fs::symlink_metadata(&path)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            file.replace(&first, |_| Ok(())).unwrap(),
            Written::Unchanged
        );
        let other = "sk-ant-oat01-TESTONLY-second-token-1111111111";
        let second = Record::new(summary(other), other.into()).unwrap();
        assert!(
            file.replace(&second, |_| Err(Failure::new(
                Cause::ConfirmationInvalid,
                "changed"
            )))
            .is_err()
        );
        assert_eq!(file.read().unwrap().unwrap(), first);
        assert_eq!(
            file.replace(&second, |_| Ok(())).unwrap(),
            Written::Replaced
        );
        assert_eq!(file.read().unwrap().unwrap(), second);
        let backup = root.join("logins/previous/claude-0a1b2c3d.json");
        let kept = Record::decode(&crate::read_bounded(&backup, MAX_BYTES).unwrap()).unwrap();
        assert_eq!(kept, first);
        let mode = std::fs::symlink_metadata(&backup)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let listed = list(&root).unwrap();
        assert_eq!(listed.len(), 1);
        let text = serde_json::to_string(listed[0].1.as_ref().unwrap()).unwrap();
        assert!(!text.contains("TESTONLY"));
        assert!(file.remove(|_| Ok(())).unwrap());
        assert!(!backup.exists());
        assert!(file.read().unwrap().is_none());
        assert!(!file.remove(|_| Ok(())).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_loose_or_linked_file_is_refused_not_repaired() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root) = root();
        let record = Record::new(summary(TOKEN), TOKEN.into()).unwrap();
        let file = CredentialFile::claim_as_agent(&root, "claude", "0a1b2c3d").unwrap();
        file.replace(&record, |_| Ok(())).unwrap();
        let path = root.join("logins/claude-0a1b2c3d.json");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(file.read().is_err());
        assert!(file.replace(&record, |_| Ok(())).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::hard_link(&path, root.join("logins/extra")).unwrap();
        assert!(file.read().is_err());
        assert!(list(&root).unwrap()[0].1.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn l2_m2_retired_lock_files_do_not_spend_the_credential_inventory() {
        let (_dir, root) = root();
        let write = |login_id: &str| {
            let secret = format!("sk-ant-oat01-TESTONLY-inventory-{login_id}");
            let mut summary = summary(&secret);
            summary.login_id = login_id.into();
            let record = Record::new(summary, secret).unwrap();
            let file = CredentialFile::claim_as_agent(&root, "claude", login_id).unwrap();
            file.replace(&record, |_| Ok(())).unwrap();
            file
        };
        for i in 0x00..0x40 {
            let login_id = format!("{i:08x}");
            let file = write(&login_id);
            assert!(file.remove(|_| Ok(())).unwrap());
        }
        for i in 0x40..0xc0 {
            let login_id = format!("{i:08x}");
            write(&login_id);
        }
        let replaced_secret = "sk-ant-oat01-TESTONLY-inventory-replaced-00000040";
        let mut replaced_summary = summary(replaced_secret);
        replaced_summary.login_id = "00000040".into();
        let replaced_record = Record::new(replaced_summary, replaced_secret.into()).unwrap();
        let active_first = CredentialFile::claim_as_agent(&root, "claude", "00000040").unwrap();
        active_first.replace(&replaced_record, |_| Ok(())).unwrap();
        drop(active_first);
        let folder = root.join("logins");
        let raw_entries = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(raw_entries, 321);
        assert!(
            raw_entries > MAX_FILES + 64,
            "the regression must exceed the old raw cap"
        );
        assert!(folder.join("claude-00000000.json.lock").exists());
        assert!(folder.join("claude-000000bf.json.lock").exists());

        let listed = list(&root).unwrap();
        assert_eq!(listed.len(), 128);
        assert!(listed.iter().all(|(_, read)| read.is_ok()));
        assert!(
            listed
                .iter()
                .any(|(name, _)| name == "claude-00000040.json")
        );
        assert!(!listed.iter().any(|(name, _)| name.ends_with(".lock")));

        let file = CredentialFile::claim_as_agent(&root, "claude", "00000040").unwrap();
        assert!(
            file.remove(|record| {
                assert_eq!(record.summary.login_id, "00000040");
                Ok(())
            })
            .unwrap()
        );
        assert_eq!(list(&root).unwrap().len(), 127);
        assert!(folder.join("claude-00000040.json.lock").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_unchanged_write_keeps_the_file_and_its_backup() {
        let (_dir, root) = root();
        let other = "sk-ant-oat01-TESTONLY-second-token-1111111111";
        let file = CredentialFile::claim_as_agent(&root, "claude", "0a1b2c3d").unwrap();
        file.replace(&Record::new(summary(TOKEN), TOKEN.into()).unwrap(), |_| {
            Ok(())
        })
        .unwrap();
        let second = Record::new(summary(other), other.into()).unwrap();
        file.replace(&second, |_| Ok(())).unwrap();
        let backup = root.join("logins/previous/claude-0a1b2c3d.json");
        let before = crate::read_bounded(&backup, MAX_BYTES).unwrap();
        let mut later = summary(other);
        later.written_at = "2026-11-28T05:00:00Z".into();
        let repeat = Record::new(later, other.into()).unwrap();
        assert_eq!(
            file.replace(&repeat, |_| Ok(())).unwrap(),
            Written::Unchanged
        );
        assert_eq!(crate::read_bounded(&backup, MAX_BYTES).unwrap(), before);
        assert_eq!(file.read().unwrap().unwrap(), second);
    }

    #[cfg(unix)]
    #[test]
    fn a_computer_key_is_made_once_and_kept() {
        let (_dir, root) = root();
        let key = computer_key(&root).unwrap();
        assert!(valid_computer_key(&key));
        assert_eq!(computer_key(&root).unwrap(), key);
    }

    #[test]
    fn the_registry_row_is_a_private_agent_credential_row() {
        let row = registry::row(ROW_ID).unwrap();
        assert_eq!(row.class, crate::Class::Credential);
        assert_eq!(row.mode, "0600");
        assert!(row.agent);
        assert_eq!(row.max_bytes, MAX_BYTES as u64);
        assert!(row.file(Some("claude-0a1b2c3d.json")).is_ok());
        assert!(row.file(Some("claude-0a1b2c3d.json.lock")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn f1_remove_erases_live_and_previous_backup_and_lists_leftovers() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root) = root();
        let other = "sk-ant-oat01-TESTONLY-second-token-2222222222";
        let first = Record::new(summary(TOKEN), TOKEN.into()).unwrap();
        let second = Record::new(summary(other), other.into()).unwrap();
        let file = CredentialFile::claim_as_agent(&root, "claude", "0a1b2c3d").unwrap();
        file.replace(&first, |_| Ok(())).unwrap();
        file.replace(&second, |_| Ok(())).unwrap();
        let live = root.join("logins/claude-0a1b2c3d.json");
        let backup = root.join("logins/previous/claude-0a1b2c3d.json");
        assert!(live.exists());
        assert!(backup.exists());
        let prev = list_previous(&root).unwrap();
        assert_eq!(prev.len(), 1);
        assert_eq!(prev[0].1.as_ref().unwrap().fingerprint, fingerprint(TOKEN));
        let prev_json = serde_json::to_string(prev[0].1.as_ref().unwrap()).unwrap();
        assert!(!prev_json.contains("TESTONLY"));

        assert!(file.remove(|_| Ok(())).unwrap());
        assert!(!live.exists());
        assert!(!backup.exists());
        assert!(list(&root).unwrap().is_empty());
        assert!(list_previous(&root).unwrap().is_empty());

        file.replace(&first, |_| Ok(())).unwrap();
        file.replace(&second, |_| Ok(())).unwrap();
        std::fs::remove_file(&live).unwrap();
        assert_eq!(list_previous(&root).unwrap().len(), 1);
        assert!(
            file.remove(|_| Err(Failure::new(Cause::ConfirmationInvalid, "mismatch")))
                .is_err()
        );
        assert!(backup.exists());
        assert!(
            file.remove(|record| {
                assert_eq!(record.summary.fingerprint, fingerprint(TOKEN));
                Ok(())
            })
            .unwrap()
        );
        assert!(!backup.exists());
        assert!(list_previous(&root).unwrap().is_empty());

        file.replace(&first, |_| Ok(())).unwrap();
        file.replace(&second, |_| Ok(())).unwrap();
        std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(list_previous(&root).unwrap()[0].1.is_err());
        assert!(file.remove(|_| Ok(())).is_err());
        assert!(live.exists());
        assert!(backup.exists());
    }

    #[test]
    fn r73_m3_replace_with_backup_checks_live_and_backup_under_lease() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::path::node::absolute(dir.path()).unwrap();
        let other = "sk-ant-oat01-TESTONLY-second-token-2222222222";
        let third = "sk-ant-oat01-TESTONLY-third-token-33333333333";
        let first = Record::new(summary(TOKEN), TOKEN.into()).unwrap();
        let second = Record::new(summary(other), other.into()).unwrap();
        let replacement = Record::new(summary(third), third.into()).unwrap();
        let file = CredentialFile::claim_as_agent(&root, "claude", "0a1b2c3d").unwrap();
        file.replace(&first, |_| Ok(())).unwrap();
        file.replace(&second, |_| Ok(())).unwrap();
        let live = root.join("logins/claude-0a1b2c3d.json");
        std::fs::remove_file(&live).unwrap();

        let refused = file.replace_with_backup(&replacement, |current, previous| {
            assert!(current.is_none());
            assert_eq!(previous.unwrap().summary.fingerprint, fingerprint(TOKEN));
            Err(Failure::new(Cause::ConfirmationInvalid, "backup changed"))
        });
        assert!(refused.is_err());
        assert!(!live.exists());

        let written = file
            .replace_with_backup(&replacement, |current, previous| {
                assert!(current.is_none());
                assert_eq!(previous.unwrap().summary.fingerprint, fingerprint(TOKEN));
                Ok(())
            })
            .unwrap();
        assert_eq!(written, Written::Created);
        assert_eq!(
            file.read().unwrap().unwrap().summary.fingerprint,
            fingerprint(third)
        );
    }

    #[cfg(unix)]
    #[test]
    fn f2_claude_settings_private_write_atomic_replace_and_check() {
        use crate::claude_settings::{self, Inspection, Problem};
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let home = crate::path::node::absolute(dir.path()).unwrap();
        let profile = home.join(".claude-t3/work");
        std::fs::create_dir_all(&profile).unwrap();
        let settings = profile.join("settings.json");

        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Absent
        );

        let fp1 = claude_settings::write_token(&home, &profile, TOKEN, |existing| {
            assert!(existing.is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(fp1, fingerprint(TOKEN));
        assert!(!fp1.contains("TESTONLY"));
        let mode = std::fs::symlink_metadata(&settings)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Token(fp1.clone())
        );

        let existing = serde_json::json!({
            "model": "opus",
            "env": {
                "CLAUDE_CODE_OAUTH_TOKEN": TOKEN,
                "OTHER": "kept"
            }
        });
        std::fs::write(&settings, serde_json::to_vec(&existing).unwrap()).unwrap();
        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o600)).unwrap();

        let other = "sk-ant-oat01-TESTONLY-settings-second-11111111";
        assert!(
            claude_settings::write_token(&home, &profile, other, |_| {
                Err(Failure::new(Cause::ConfirmationInvalid, "changed"))
            })
            .is_err()
        );
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Token(fp1.clone())
        );

        let fp2 = claude_settings::write_token(&home, &profile, other, |existing| {
            assert_eq!(existing, Some(fp1.as_str()));
            Ok(())
        })
        .unwrap();
        assert_eq!(fp2, fingerprint(other));
        let mode = std::fs::symlink_metadata(&settings)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let parsed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(parsed["model"], "opus");
        assert_eq!(parsed["env"]["OTHER"], "kept");
        assert_eq!(parsed["env"]["CLAUDE_CODE_OAUTH_TOKEN"], other);

        assert!(
            claude_settings::write_token(&home, &profile, "sk-ant-ort01-TESTONLY-refresh", |_| {
                Ok(())
            })
            .is_err()
        );

        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Unsafe(Problem::NotPrivate)
        );
        assert!(claude_settings::write_token(&home, &profile, TOKEN, |_| Ok(())).is_err());

        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            claude_settings::remove_token(&home, &profile, |existing| {
                assert_eq!(existing, fp2);
                Ok(())
            })
            .unwrap()
        );
        let after_remove: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(after_remove["model"], "opus");
        assert_eq!(after_remove["env"]["OTHER"], "kept");
        assert!(after_remove["env"].get("CLAUDE_CODE_OAUTH_TOKEN").is_none());
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::NoToken
        );

        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::NoToken
        );
        assert!(claude_settings::write_token(&home, &profile, TOKEN, |_| Ok(())).is_err());

        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::hard_link(&settings, profile.join("extra-link")).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::NoToken
        );
        assert!(claude_settings::write_token(&home, &profile, TOKEN, |_| Ok(())).is_err());
        std::fs::write(&settings, serde_json::to_vec(&existing).unwrap()).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Unsafe(Problem::HardLinked)
        );
        std::fs::remove_file(profile.join("extra-link")).unwrap();

        let target = home.join("outside-settings.json");
        std::fs::write(&target, serde_json::to_vec(&existing).unwrap()).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::remove_file(&settings).unwrap();
        std::os::unix::fs::symlink(&target, &settings).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::Unsafe(Problem::Symlink)
        );
        assert!(claude_settings::write_token(&home, &profile, other, |_| Ok(())).is_err());
        let untouched: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(untouched["env"]["CLAUDE_CODE_OAUTH_TOKEN"], TOKEN);

        let clean_target = home.join("dotfiles-settings.json");
        std::fs::write(
            &clean_target,
            serde_json::to_vec(&serde_json::json!({"model": "opus"})).unwrap(),
        )
        .unwrap();
        std::fs::remove_file(&settings).unwrap();
        std::os::unix::fs::symlink(&clean_target, &settings).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &profile),
            Inspection::NoToken
        );

        let dotfiles_dir = home.join("dotfiles/claude");
        std::fs::create_dir_all(&dotfiles_dir).unwrap();
        std::fs::write(
            dotfiles_dir.join("settings.json"),
            serde_json::to_vec(&serde_json::json!({"model": "opus"})).unwrap(),
        )
        .unwrap();
        let linked_profile = home.join(".claude");
        std::os::unix::fs::symlink(&dotfiles_dir, &linked_profile).unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &linked_profile),
            Inspection::NoToken
        );

        let huge_profile = home.join(".claude-t3/huge");
        std::fs::create_dir_all(&huge_profile).unwrap();
        let huge = serde_json::json!({
            "model": "opus",
            "pad": "x".repeat(claude_settings::MAX_BYTES + 128)
        });
        std::fs::write(
            huge_profile.join("settings.json"),
            serde_json::to_vec(&huge).unwrap(),
        )
        .unwrap();
        assert_eq!(
            claude_settings::inspect(&home, &huge_profile),
            Inspection::NoToken
        );
    }
}
